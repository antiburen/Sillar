//! Los valores segun su firma, alineados, en cualquiera de los dos ordenes de bytes. La especificacion admite
//! mensajes de 128 MiB y 64 niveles; aqui, menos.

use crate::Malformed;

/// Bytes de un mensaje entero.
pub const MAX_MESSAGE: usize = 4 * 1024 * 1024;
/// Contenedores unos dentro de otros, contando los variantes.
pub const MAX_DEPTH: usize = 32;
/// Valores que salen de un mensaje: acota la memoria, que por valor es mas que en el cable.
pub const MAX_VALUES: usize = 65_536;

/// Un valor de D-Bus. Los descriptores (`h`) no se usan: solo su indice.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Byte(u8),
    Bool(bool),
    Int16(i16),
    Uint16(u16),
    Int32(i32),
    Uint32(u32),
    Int64(i64),
    Uint64(u64),
    Double(f64),
    Str(String),
    Path(String),
    Signature(String),
    Fd(u32),
    /// La firma de un elemento y los elementos.
    Array(String, Vec<Value>),
    Struct(Vec<Value>),
    /// Una pareja de diccionario; solo como elemento de una lista.
    Entry(Box<Value>, Box<Value>),
    Variant(Box<Value>),
}

impl Value {
    /// La cadena, ruta de objeto o firma que es.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) | Value::Path(s) | Value::Signature(s) => Some(s),
            _ => None,
        }
    }

    /// Lo que hay dentro de los variantes que lo envuelvan.
    pub fn unwrapped(&self) -> &Value {
        let mut value = self;
        while let Value::Variant(inner) = value {
            value = inner;
        }
        value
    }

    fn signature(&self, out: &mut String) {
        let simple = match self {
            Value::Byte(_) => 'y',
            Value::Bool(_) => 'b',
            Value::Int16(_) => 'n',
            Value::Uint16(_) => 'q',
            Value::Int32(_) => 'i',
            Value::Uint32(_) => 'u',
            Value::Int64(_) => 'x',
            Value::Uint64(_) => 't',
            Value::Double(_) => 'd',
            Value::Str(_) => 's',
            Value::Path(_) => 'o',
            Value::Signature(_) => 'g',
            Value::Fd(_) => 'h',
            Value::Variant(_) => 'v',
            Value::Array(item, _) => {
                out.push('a');
                out.push_str(item);
                return;
            }
            Value::Struct(fields) => {
                out.push('(');
                fields.iter().for_each(|f| f.signature(out));
                out.push(')');
                return;
            }
            Value::Entry(key, value) => {
                out.push('{');
                key.signature(out);
                value.signature(out);
                out.push('}');
                return;
            }
        };
        out.push(simple);
    }
}

/// La firma de una lista de valores.
pub(crate) fn signature_of(values: &[Value]) -> String {
    let mut out = String::new();
    values.iter().for_each(|v| v.signature(&mut out));
    out
}

fn alignment(code: u8) -> usize {
    match code {
        b'y' | b'g' | b'v' => 1,
        b'n' | b'q' => 2,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 4,
    }
}

fn basic(code: u8) -> bool {
    b"ybnqiuxtdsogh".contains(&code)
}

/// Lo que ocupa en `signature` el primer tipo completo.
pub(crate) fn complete(signature: &[u8], depth: usize) -> Result<usize, Malformed> {
    let bad = Malformed("firma invalida");
    if depth > MAX_DEPTH {
        return Err(Malformed("demasiados niveles"));
    }
    match *signature.first().ok_or(bad)? {
        c if basic(c) || c == b'v' => Ok(1),
        b'a' if signature.get(1) == Some(&b'{') => {
            // Una clave simple, un valor y el cierre.
            if !signature.get(2).is_some_and(|&k| basic(k)) {
                return Err(bad);
            }
            let value = complete(&signature[3..], depth + 2)?;
            if signature.get(3 + value) != Some(&b'}') {
                return Err(bad);
            }
            Ok(4 + value)
        }
        b'a' => Ok(1 + complete(&signature[1..], depth + 1)?),
        b'(' => {
            let mut at = 1;
            while signature.get(at) != Some(&b')') {
                at += complete(&signature[at..], depth + 1)?;
            }
            if at == 1 { Err(bad) } else { Ok(at + 1) }
        }
        _ => Err(bad),
    }
}

pub(crate) fn valid_path(path: &str) -> bool {
    let element = |e: &str| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    path == "/" || path.strip_prefix('/').is_some_and(|rest| rest.split('/').all(element))
}

/// Lee valores de `bytes`, que empieza en una posicion multiplo de 8 del mensaje.
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    big: bool,
    values: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8], big: bool) -> Reader<'a> {
        Reader { bytes, at: 0, big, values: 0 }
    }

    pub(crate) fn at_end(&self) -> bool {
        self.at == self.bytes.len()
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Malformed> {
        let end = self.at.checked_add(n).filter(|&end| end <= self.bytes.len()).ok_or(Malformed("se acaba antes de tiempo"))?;
        let bytes = &self.bytes[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    pub(crate) fn align(&mut self, to: usize) -> Result<(), Malformed> {
        let padding = self.take(self.at.next_multiple_of(to) - self.at)?;
        if padding.iter().any(|&b| b != 0) { Err(Malformed("relleno que no es cero")) } else { Ok(()) }
    }

    fn number<const N: usize>(&mut self) -> Result<[u8; N], Malformed> {
        self.align(N)?;
        let mut bytes = [0; N];
        bytes.copy_from_slice(self.take(N)?);
        if self.big {
            bytes.reverse();
        }
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32, Malformed> {
        Ok(u32::from_le_bytes(self.number()?))
    }

    /// `len` bytes de texto y su NUL.
    fn text(&mut self, len: usize) -> Result<String, Malformed> {
        let text = self.take(len)?;
        if self.take(1)? != [0] || text.contains(&0) {
            return Err(Malformed("cadena mal terminada"));
        }
        std::str::from_utf8(text).map(str::to_owned).map_err(|_| Malformed("cadena que no es UTF-8"))
    }

    fn signature(&mut self) -> Result<String, Malformed> {
        let len = usize::from(self.take(1)?[0]);
        self.text(len)
    }

    /// Los valores de una firma entera.
    pub(crate) fn values(&mut self, signature: &str) -> Result<Vec<Value>, Malformed> {
        let mut rest = signature.as_bytes();
        let mut out = Vec::new();
        while !rest.is_empty() {
            let len = complete(rest, 0)?;
            out.push(self.value(&rest[..len], 0)?);
            rest = &rest[len..];
        }
        Ok(out)
    }

    /// Un valor del tipo completo `signature`, ya comprobado.
    fn value(&mut self, signature: &[u8], depth: usize) -> Result<Value, Malformed> {
        self.values += 1;
        if self.values > MAX_VALUES || depth > MAX_DEPTH {
            return Err(Malformed("demasiados valores o niveles"));
        }
        let code = signature[0];
        Ok(match code {
            b'y' => Value::Byte(self.take(1)?[0]),
            b'b' => match self.u32()? {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                _ => return Err(Malformed("booleano que no es 0 ni 1")),
            },
            b'n' => Value::Int16(i16::from_le_bytes(self.number()?)),
            b'q' => Value::Uint16(u16::from_le_bytes(self.number()?)),
            b'i' => Value::Int32(i32::from_le_bytes(self.number()?)),
            b'u' => Value::Uint32(self.u32()?),
            b'h' => Value::Fd(self.u32()?),
            b'x' => Value::Int64(i64::from_le_bytes(self.number()?)),
            b't' => Value::Uint64(u64::from_le_bytes(self.number()?)),
            b'd' => Value::Double(f64::from_le_bytes(self.number()?)),
            b's' | b'o' => {
                let len = self.u32()? as usize;
                let text = self.text(len)?;
                if code == b's' {
                    Value::Str(text)
                } else if valid_path(&text) {
                    Value::Path(text)
                } else {
                    return Err(Malformed("ruta de objeto invalida"));
                }
            }
            b'g' => Value::Signature(self.signature()?),
            b'v' => {
                let inner = self.signature()?;
                if inner.is_empty() || complete(inner.as_bytes(), depth)? != inner.len() {
                    return Err(Malformed("variante con otra cosa que un tipo"));
                }
                Value::Variant(Box::new(self.value(inner.as_bytes(), depth + 1)?))
            }
            b'a' => {
                let len = self.u32()? as usize;
                let item = &signature[1..];
                self.align(alignment(item[0]))?;
                let end = self.at.checked_add(len).filter(|&end| end <= self.bytes.len()).ok_or(Malformed("lista mas larga que el mensaje"))?;
                let mut items = Vec::new();
                while self.at < end {
                    items.push(self.value(item, depth + 1)?);
                }
                if self.at != end {
                    return Err(Malformed("lista que no acaba donde dice"));
                }
                Value::Array(String::from_utf8_lossy(item).into_owned(), items)
            }
            b'(' => {
                self.align(8)?;
                let mut rest = &signature[1..signature.len() - 1];
                let mut fields = Vec::new();
                while !rest.is_empty() {
                    let len = complete(rest, depth)?;
                    fields.push(self.value(&rest[..len], depth + 1)?);
                    rest = &rest[len..];
                }
                Value::Struct(fields)
            }
            b'{' => {
                self.align(8)?;
                let key = self.value(&signature[1..2], depth + 1)?;
                let value = self.value(&signature[2..signature.len() - 1], depth + 1)?;
                Value::Entry(Box::new(key), Box::new(value))
            }
            _ => return Err(Malformed("firma invalida")),
        })
    }
}

/// Escribe en orden little-endian lo que construimos nosotros.
#[derive(Default)]
pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
}

impl Writer {
    pub(crate) fn align(&mut self, to: usize) {
        self.bytes.resize(self.bytes.len().next_multiple_of(to), 0);
    }

    fn number(&mut self, bytes: &[u8]) {
        self.align(bytes.len());
        self.bytes.extend_from_slice(bytes);
    }

    fn signature(&mut self, text: &str) -> Result<(), Malformed> {
        // La longitud va en un byte: 255 como mucho, que es el tope de la especificacion.
        let len = u8::try_from(text.len()).map_err(|_| Malformed("firma demasiado larga"))?;
        self.bytes.push(len);
        self.bytes.extend_from_slice(text.as_bytes());
        self.bytes.push(0);
        Ok(())
    }

    pub(crate) fn value(&mut self, value: &Value) -> Result<(), Malformed> {
        match value {
            Value::Byte(v) => self.bytes.push(*v),
            Value::Bool(v) => self.number(&u32::from(*v).to_le_bytes()),
            Value::Int16(v) => self.number(&v.to_le_bytes()),
            Value::Uint16(v) => self.number(&v.to_le_bytes()),
            Value::Int32(v) => self.number(&v.to_le_bytes()),
            Value::Uint32(v) | Value::Fd(v) => self.number(&v.to_le_bytes()),
            Value::Int64(v) => self.number(&v.to_le_bytes()),
            Value::Uint64(v) => self.number(&v.to_le_bytes()),
            Value::Double(v) => self.number(&v.to_le_bytes()),
            Value::Str(v) | Value::Path(v) => {
                if v.len() > MAX_MESSAGE || v.contains('\0') {
                    return Err(Malformed("cadena que no se puede mandar"));
                }
                self.number(&(v.len() as u32).to_le_bytes());
                self.bytes.extend_from_slice(v.as_bytes());
                self.bytes.push(0);
            }
            Value::Signature(v) => self.signature(v)?,
            Value::Variant(inner) => {
                let mut signature = String::new();
                inner.signature(&mut signature);
                self.signature(&signature)?;
                self.value(inner)?;
            }
            Value::Array(item, items) => {
                self.number(&0u32.to_le_bytes());
                let length_at = self.bytes.len() - 4;
                self.align(item.bytes().next().map_or(1, alignment));
                let start = self.bytes.len();
                for v in items {
                    self.value(v)?;
                }
                let len = (self.bytes.len() - start) as u32;
                self.bytes[length_at..length_at + 4].copy_from_slice(&len.to_le_bytes());
            }
            Value::Struct(fields) => {
                self.align(8);
                for v in fields {
                    self.value(v)?;
                }
            }
            Value::Entry(key, value) => {
                self.align(8);
                self.value(key)?;
                self.value(value)?;
            }
        }
        Ok(())
    }
}
