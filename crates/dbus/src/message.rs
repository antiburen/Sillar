//! La cabecera de los mensajes. El cuerpo se guarda como llega y solo se lee el de los que interesan.

use crate::Malformed;
use crate::wire::{MAX_MESSAGE, Reader, Value, Writer, signature_of};

/// Bytes que hay que tener para saber lo que ocupa un mensaje.
pub(crate) const FIXED: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Call,
    Return,
    Error,
    Signal,
    /// Uno que la especificacion aun no tenia: se ignora.
    Other,
}

#[derive(Debug, Clone, Default)]
pub struct Message {
    pub kind: Kind,
    pub serial: u32,
    pub reply_serial: Option<u32>,
    pub path: Option<String>,
    pub interface: Option<String>,
    pub member: Option<String>,
    pub error_name: Option<String>,
    pub destination: Option<String>,
    pub sender: Option<String>,
    signature: String,
    body: Vec<u8>,
    big: bool,
}

/// Lo que ocupa el mensaje que empieza por `head`.
pub(crate) fn length(head: &[u8; FIXED]) -> Result<usize, Malformed> {
    let number = |at: usize| {
        let bytes = [head[at], head[at + 1], head[at + 2], head[at + 3]];
        if head[0] == b'B' { u32::from_be_bytes(bytes) } else { u32::from_le_bytes(bytes) }
    };
    if !matches!(head[0], b'l' | b'B') || head[3] != 1 {
        return Err(Malformed("no es un mensaje de la version 1"));
    }
    let (body, fields) = (number(4) as usize, number(12) as usize);
    let total = fields.checked_next_multiple_of(8).and_then(|f| f.checked_add(FIXED)).and_then(|f| f.checked_add(body));
    total.filter(|&t| t <= MAX_MESSAGE).ok_or(Malformed("mensaje demasiado largo"))
}

impl Message {
    pub fn call(destination: &str, path: &str, interface: &str, member: &str, args: &[Value]) -> Result<Message, Malformed> {
        let head = Message { kind: Kind::Call, destination: Some(destination.into()), ..Message::default() };
        head.on(path, interface, member).with(args)
    }

    pub fn signal(path: &str, interface: &str, member: &str, args: &[Value]) -> Result<Message, Malformed> {
        Message { kind: Kind::Signal, ..Message::default() }.on(path, interface, member).with(args)
    }

    /// La respuesta a `call`.
    pub fn reply(call: &Message, args: &[Value]) -> Result<Message, Malformed> {
        let head = Message { kind: Kind::Return, reply_serial: Some(call.serial), destination: call.sender.clone(), ..Message::default() };
        head.with(args)
    }

    pub fn error(call: &Message, name: &str) -> Result<Message, Malformed> {
        let head = Message { kind: Kind::Error, reply_serial: Some(call.serial), error_name: Some(name.into()), ..Message::default() };
        head.with(&[])
    }

    fn on(mut self, path: &str, interface: &str, member: &str) -> Message {
        (self.path, self.interface, self.member) = (Some(path.into()), Some(interface.into()), Some(member.into()));
        self
    }

    fn with(mut self, args: &[Value]) -> Result<Message, Malformed> {
        let mut body = Writer::default();
        for v in args {
            body.value(v)?;
        }
        (self.signature, self.body, self.big) = (signature_of(args), body.bytes, false);
        Ok(self)
    }

    /// Los valores del cuerpo.
    pub fn args(&self) -> Result<Vec<Value>, Malformed> {
        let mut reader = Reader::new(&self.body, self.big);
        let values = reader.values(&self.signature)?;
        if reader.at_end() { Ok(values) } else { Err(Malformed("el cuerpo no es lo que dice su firma")) }
    }

    /// El primer argumento, si es una cadena (o ruta).
    pub fn first_str(&self) -> Option<String> {
        self.args().ok()?.first()?.as_str().map(str::to_owned)
    }

    /// Los bytes del mensaje con el numero `serial`.
    pub fn encode(&self, serial: u32) -> Result<Vec<u8>, Malformed> {
        let kind = match self.kind {
            Kind::Call => 1,
            Kind::Return => 2,
            Kind::Error => 3,
            Kind::Signal => 4,
            Kind::Other => return Err(Malformed("tipo de mensaje que no se manda")),
        };
        let field = |code: u8, value: Value| Value::Struct(vec![Value::Byte(code), Value::Variant(Box::new(value))]);
        let text = |v: &Option<String>| v.clone().map(Value::Str);
        let fields = [
            (1, self.path.clone().map(Value::Path)),
            (2, text(&self.interface)),
            (3, text(&self.member)),
            (4, text(&self.error_name)),
            (5, self.reply_serial.map(Value::Uint32)),
            (6, text(&self.destination)),
            (7, text(&self.sender)),
            (8, (!self.signature.is_empty()).then(|| Value::Signature(self.signature.clone()))),
        ];
        let fields = fields.into_iter().filter_map(|(code, v)| v.map(|v| field(code, v))).collect();
        let mut out = Writer { bytes: vec![b'l', kind, 0, 1] };
        out.value(&Value::Uint32(self.body.len() as u32))?;
        out.value(&Value::Uint32(serial))?;
        out.value(&Value::Array("(yv)".into(), fields))?;
        out.align(8);
        out.bytes.extend_from_slice(&self.body);
        if out.bytes.len() > MAX_MESSAGE {
            return Err(Malformed("mensaje demasiado largo"));
        }
        Ok(out.bytes)
    }

    /// Un mensaje entero, ni un byte mas ni menos.
    pub fn decode(bytes: &[u8]) -> Result<Message, Malformed> {
        let head: &[u8; FIXED] = bytes.first_chunk().ok_or(Malformed("se acaba antes de tiempo"))?;
        if length(head)? != bytes.len() {
            return Err(Malformed("mide otra cosa que lo que dice"));
        }
        let big = bytes[0] == b'B';
        let mut reader = Reader::new(bytes, big);
        // Los cuatro primeros bytes ya se han mirado.
        let fixed = reader.values("yyyyuua(yv)")?;
        reader.align(8)?;
        let [_, Value::Byte(kind), _, _, Value::Uint32(body), Value::Uint32(serial), Value::Array(_, fields)] = &fixed[..] else {
            return Err(Malformed("cabecera invalida"));
        };
        let mut message = Message {
            kind: match kind {
                1 => Kind::Call,
                2 => Kind::Return,
                3 => Kind::Error,
                4 => Kind::Signal,
                0 => return Err(Malformed("tipo de mensaje invalido")),
                _ => Kind::Other,
            },
            serial: *serial,
            body: bytes[bytes.len() - *body as usize..].to_vec(),
            big,
            ..Message::default()
        };
        if *serial == 0 {
            return Err(Malformed("numero de mensaje cero"));
        }
        for field in fields {
            let Value::Struct(pair) = field else { return Err(Malformed("cabecera invalida")) };
            let [Value::Byte(code), Value::Variant(value)] = &pair[..] else { return Err(Malformed("cabecera invalida")) };
            let slot = match (code, &**value) {
                (1, Value::Path(v)) => (&mut message.path, v),
                (2, Value::Str(v)) => (&mut message.interface, v),
                (3, Value::Str(v)) => (&mut message.member, v),
                (4, Value::Str(v)) => (&mut message.error_name, v),
                (6, Value::Str(v)) => (&mut message.destination, v),
                (7, Value::Str(v)) => (&mut message.sender, v),
                (5, Value::Uint32(v)) => {
                    message.reply_serial = Some(*v);
                    continue;
                }
                (8, Value::Signature(v)) => {
                    message.signature.clone_from(v);
                    continue;
                }
                // Los campos que no se conocen se ignoran; uno conocido con otro tipo, no.
                (1..=8, _) => return Err(Malformed("campo de cabecera de otro tipo")),
                _ => continue,
            };
            *slot.0 = Some(slot.1.clone());
        }
        let has = |v: &Option<String>| v.is_some();
        let complete = match message.kind {
            Kind::Call => has(&message.path) && has(&message.member),
            Kind::Return => message.reply_serial.is_some(),
            Kind::Error => message.reply_serial.is_some() && has(&message.error_name),
            Kind::Signal => has(&message.path) && has(&message.interface) && has(&message.member),
            Kind::Other => true,
        };
        if complete { Ok(message) } else { Err(Malformed("faltan campos en la cabecera")) }
    }
}
