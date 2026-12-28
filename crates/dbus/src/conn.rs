//! La conexion con el bus: identificarse (`EXTERNAL`: el nucleo dice quien somos), `Hello`, mandar, recibir y
//! llamar esperando la respuesta. Los plazos los pone quien abre el socket.

use crate::message::{self, FIXED, Kind, Message};
use crate::wire::Value;
use std::collections::VecDeque;
use std::io::{self, Read, Write};

pub(crate) const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
/// Lo que se guarda mientras se espera una respuesta; de lo demas se olvida lo mas viejo.
pub const MAX_PENDING: usize = 64;
/// Mensajes ajenos que se leen como mucho esperando algo.
pub(crate) const MAX_UNRELATED: usize = 1024;
/// La linea mas larga que se admite al identificarse.
const MAX_LINE: usize = 512;

pub struct Conn<S> {
    stream: S,
    serial: u32,
    name: String,
    pending: VecDeque<Message>,
}

/// El error de D-Bus `name`: lo que no esta (un portal que este escritorio no da) es `Unsupported`.
fn failure(name: &str) -> io::Error {
    let absent = ["UnknownMethod", "UnknownInterface", "UnknownObject", "ServiceUnknown", "NameHasNoOwner"];
    let missing = name.strip_prefix("org.freedesktop.DBus.Error.").is_some_and(|n| absent.contains(&n));
    let kind = if missing { io::ErrorKind::Unsupported } else { io::ErrorKind::Other };
    io::Error::new(kind, format!("D-Bus contesta {name}"))
}

impl<S> std::fmt::Debug for Conn<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Conn").field("name", &self.name).finish_non_exhaustive()
    }
}

impl<S: Read + Write> Conn<S> {
    /// Sobre un socket recien conectado, como el usuario `uid`.
    pub fn connect(mut stream: S, uid: u32) -> io::Result<Conn<S>> {
        let hex: String = uid.to_string().bytes().map(|b| format!("{b:02x}")).collect();
        stream.write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes())?;
        let mut line = Vec::new();
        while !line.ends_with(b"\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            line.push(byte[0]);
            if line.len() > MAX_LINE {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "el bus contesta una linea sin fin"));
            }
        }
        if !line.starts_with(b"OK ") {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "el bus no nos admite"));
        }
        stream.write_all(b"BEGIN\r\n")?;
        let mut conn = Conn { stream, serial: 0, name: String::new(), pending: VecDeque::new() };
        let reply = conn.bus("Hello", &[])?;
        conn.name = reply.first_str().filter(|n| n.starts_with(':')).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Hello sin nombre"))?;
        Ok(conn)
    }

    /// El nombre que nos ha puesto el bus.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn stream(&self) -> &S {
        &self.stream
    }

    pub fn stream_mut(&mut self) -> &mut S {
        &mut self.stream
    }

    /// Manda y devuelve el numero con el que ha salido.
    pub fn send(&mut self, message: &Message) -> io::Result<u32> {
        self.serial = self.serial.checked_add(1).unwrap_or(1);
        self.stream.write_all(&message.encode(self.serial)?)?;
        Ok(self.serial)
    }

    fn read(&mut self) -> io::Result<Message> {
        let mut head = [0; FIXED];
        self.stream.read_exact(&mut head)?;
        let mut bytes = vec![0; message::length(&head)?];
        bytes[..FIXED].copy_from_slice(&head);
        self.stream.read_exact(&mut bytes[FIXED..])?;
        Ok(Message::decode(&bytes)?)
    }

    /// El siguiente mensaje, esperandolo.
    pub fn receive(&mut self) -> io::Result<Message> {
        match self.pending.pop_front() {
            Some(message) => Ok(message),
            None => self.read(),
        }
    }

    /// Manda una llamada y espera su respuesta, que tiene que venir de `from` (o del bus, que contesta por quien
    /// no esta). Un error de D-Bus es un error de aqui, con su nombre.
    pub fn call(&mut self, message: &Message, from: &str) -> io::Result<Message> {
        let serial = self.send(message)?;
        for _ in 0..MAX_UNRELATED {
            let reply = self.read()?;
            let answers = matches!(reply.kind, Kind::Return | Kind::Error) && reply.reply_serial == Some(serial);
            if answers && reply.sender.as_deref().is_some_and(|s| s == from || s == BUS) {
                return match reply.kind {
                    Kind::Return => Ok(reply),
                    _ => Err(failure(&reply.error_name.unwrap_or_default())),
                };
            }
            if self.pending.len() >= MAX_PENDING {
                self.pending.pop_front();
            }
            self.pending.push_back(reply);
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "D-Bus no contesta"))
    }

    /// Una llamada al propio bus.
    pub(crate) fn bus(&mut self, member: &str, args: &[Value]) -> io::Result<Message> {
        self.call(&Message::call(BUS, BUS_PATH, BUS, member, args)?, BUS)
    }
}
