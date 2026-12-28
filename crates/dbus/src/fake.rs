//! Un bus de mentira con su portal (solo pruebas): lo que se le escribe lo atiende al momento y lo que contesta
//! se lee de el. Sirve en memoria y, con [`serve`], al otro lado de un socket.

use crate::conn::BUS;
use crate::message::{self, FIXED, Kind, Message};
use crate::wire::Value;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex, PoisonError};

const PORTAL: &str = "org.freedesktop.portal.Desktop";

/// Un usuario delante de los dialogos: lo que contesta a cada uno, en orden, y lo que le pidieron.
#[derive(Default)]
pub struct Desk {
    pub answers: VecDeque<Vec<String>>,
    pub asked: Vec<Message>,
}

pub struct Bus {
    /// Lo que da `ReadAll`: espacio, clave y valor.
    pub settings: Vec<(String, String, Value)>,
    /// El nombre propio de quien atiende el portal; vacio, no hay portal.
    pub owner: String,
    /// Lo que contesta a `AUTH`.
    pub auth: &'static str,
    /// El codigo de `Response` a una peticion; `None`, no llega nunca.
    pub response: Option<u32>,
    /// Llamadas que este escritorio no tiene.
    pub missing: &'static [&'static str],
    /// Lo que otros mandan entre la respuesta a `Inhibit` y el `Response` de verdad, con su remitente.
    pub decoys: Vec<(Message, &'static str)>,
    /// Sin nadie con su nombre, el portal se puede arrancar.
    pub activatable: bool,
    /// La version del selector de archivos; 0, no lo hay.
    pub chooser: u32,
    /// Lo que da como elegido.
    pub chosen: Vec<String>,
    /// Las llamadas recibidas.
    pub calls: Vec<Message>,
    /// Lo que se elige en cada dialogo, compartido entre las conexiones; sin el, siempre `chosen`.
    pub desk: Option<Arc<Mutex<Desk>>>,
    pub(crate) input: Vec<u8>,
    pub(crate) output: VecDeque<u8>,
    pub(crate) greeted: bool,
    pub(crate) began: bool,
    pub(crate) serial: u32,
}

impl Default for Bus {
    fn default() -> Bus {
        Bus {
            settings: Vec::new(),
            owner: ":1.7".into(),
            auth: "OK 0123456789abcdef",
            response: Some(0),
            missing: &[],
            decoys: Vec::new(),
            activatable: false,
            chooser: 4,
            chosen: Vec::new(),
            calls: Vec::new(),
            desk: None,
            input: Vec::new(),
            output: VecDeque::new(),
            greeted: false,
            began: false,
            serial: 0,
        }
    }
}

fn dict(entries: Vec<(String, Value)>, item: &str) -> Value {
    let entry = |(k, v)| Value::Entry(Box::new(Value::Str(k)), Box::new(v));
    Value::Array(item.into(), entries.into_iter().map(entry).collect())
}

impl Bus {
    /// Los nombres de las llamadas recibidas.
    pub fn members(&self) -> Vec<&str> {
        self.calls.iter().filter_map(|c| c.member.as_deref()).collect()
    }

    /// Deja `message` para que se lea, como venido de `sender`.
    pub fn send(&mut self, mut message: Message, sender: &str) {
        message.sender = Some(sender.into());
        self.serial += 1;
        if let Ok(bytes) = message.encode(self.serial) {
            self.output.extend(bytes);
        }
    }

    /// Bytes tal cual, para lo que no cuadra.
    pub fn raw(&mut self, bytes: &[u8]) {
        self.output.extend(bytes);
    }

    /// Un `SettingChanged` de `sender`.
    pub fn change(&mut self, namespace: &str, key: &str, value: Value, sender: &str) {
        let args = [Value::Str(namespace.into()), Value::Str(key.into()), Value::Variant(Box::new(value))];
        if let Ok(m) = Message::signal("/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings", "SettingChanged", &args) {
            self.send(m, sender);
        }
    }

    /// El portal cambia de manos.
    pub fn owner_changed(&mut self, new: &str) {
        let args = [Value::Str(PORTAL.into()), Value::Str(std::mem::replace(&mut self.owner, new.into())), Value::Str(new.into())];
        if let Ok(m) = Message::signal("/org/freedesktop/DBus", BUS, "NameOwnerChanged", &args) {
            self.send(m, BUS);
        }
    }

    fn answer(&mut self, call: &Message, args: &[Value], sender: &str) {
        if let Ok(reply) = Message::reply(call, args) {
            self.send(reply, sender);
        }
    }

    /// Contesta una peticion con su ruta, manda los senuelos y despues la respuesta.
    fn request(&mut self, call: &Message, token: &str, results: Vec<(String, Value)>) {
        let owner = self.owner.clone();
        let path = format!("/org/freedesktop/portal/desktop/request/1_42/{token}");
        self.answer(call, &[Value::Path(path.clone())], &owner);
        for (decoy, sender) in std::mem::take(&mut self.decoys) {
            self.send(decoy, sender);
        }
        if let Some(code) = self.response {
            let args = [Value::Uint32(code), dict(results, "{sv}")];
            if let Ok(m) = Message::signal(&path, "org.freedesktop.portal.Request", "Response", &args) {
                self.send(m, &owner);
            }
        }
    }

    fn handle(&mut self, mut call: Message) {
        if call.kind != Kind::Call {
            return;
        }
        call.sender = Some(":1.42".into());
        self.calls.push(call.clone());
        let owner = self.owner.clone();
        let missing = call.member.as_deref().is_some_and(|m| self.missing.contains(&m));
        match call.member.as_deref().filter(|_| !missing) {
            Some("Hello") => self.answer(&call, &[Value::Str(":1.42".into())], BUS),
            Some("AddMatch") => self.answer(&call, &[], BUS),
            // El nombre es de quien lo pide.
            Some("RequestName") => self.answer(&call, &[Value::Uint32(1)], BUS),
            Some("StartServiceByName") => self.answer(&call, &[Value::Uint32(1)], BUS),
            Some("GetNameOwner") if !owner.is_empty() => self.answer(&call, &[Value::Str(owner)], BUS),
            Some("ReadAll") => {
                let mut namespaces: Vec<(String, Vec<(String, Value)>)> = Vec::new();
                for (space, key, value) in &self.settings {
                    let entry = (key.clone(), Value::Variant(Box::new(value.clone())));
                    match namespaces.iter_mut().find(|n| n.0 == *space) {
                        Some(n) => n.1.push(entry),
                        None => namespaces.push((space.clone(), vec![entry])),
                    }
                }
                let namespaces = namespaces.into_iter().map(|(space, keys)| (space, dict(keys, "{sv}"))).collect();
                self.answer(&call, &[dict(namespaces, "{sa{sv}}")], &owner);
            }
            Some("ListActivatableNames") => {
                let names = self.activatable.then(|| Value::Str(PORTAL.into())).into_iter().collect();
                self.answer(&call, &[Value::Array("s".into(), names)], BUS);
            }
            Some("Inhibit") => self.request(&call, "sillar", Vec::new()),
            Some("Get") if self.chooser > 0 => self.answer(&call, &[Value::Variant(Box::new(Value::Uint32(self.chooser)))], &owner),
            Some("OpenFile" | "SaveFile") => {
                if let Some(desk) = &self.desk {
                    let mut desk = desk.lock().unwrap_or_else(PoisonError::into_inner);
                    desk.asked.push(call.clone());
                    self.chosen = desk.answers.pop_front().unwrap_or_default();
                    // Sin nada que elegir, el usuario lo cancela.
                    self.response = Some(u32::from(self.chosen.is_empty()));
                }
                let uris = Value::Array("s".into(), self.chosen.iter().cloned().map(Value::Str).collect());
                self.request(&call, "sillar", vec![("uris".into(), Value::Variant(Box::new(uris)))]);
            }
            _ => {
                let name = if missing { "org.freedesktop.DBus.Error.UnknownMethod" } else { "org.freedesktop.DBus.Error.Failed" };
                if let Ok(error) = Message::error(&call, name) {
                    self.send(error, BUS);
                }
            }
        }
    }

    fn process(&mut self) {
        while !self.began {
            let Some(end) = self.input.windows(2).position(|w| w == b"\r\n") else { return };
            let line: Vec<u8> = self.input.drain(..end + 2).collect();
            if line.starts_with(b"\0AUTH EXTERNAL ") && !self.greeted {
                self.greeted = true;
                self.output.extend(format!("{}\r\n", self.auth).bytes());
            } else if line == b"BEGIN\r\n" {
                self.began = true;
            }
        }
        while let Some(head) = self.input.first_chunk::<FIXED>() {
            let Ok(len) = message::length(head) else { return };
            if self.input.len() < len {
                return;
            }
            let bytes: Vec<u8> = self.input.drain(..len).collect();
            if let Ok(call) = Message::decode(&bytes) {
                self.handle(call);
            }
        }
    }
}

impl Write for Bus {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.input.extend_from_slice(bytes);
        self.process();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Sin nada que decir, se ha acabado: quien espera de mas recibe un error y no se queda colgado.
impl Read for Bus {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.output.read(buf)
    }
}

/// Atiende `stream` hasta haber contestado a una llamada `until` (o hasta que cierre).
pub fn serve(stream: &mut (impl Read + Write), bus: &mut Bus, until: &str) -> io::Result<()> {
    let mut buf = [0; 4096];
    loop {
        let done = bus.members().contains(&until);
        let mut out = Vec::new();
        bus.read_to_end(&mut out)?;
        stream.write_all(&out)?;
        if done {
            return Ok(());
        }
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        bus.write_all(&buf[..n])?;
    }
}
