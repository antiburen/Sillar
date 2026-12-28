//! Peticion de energia por el portal `Inhibit` del escritorio: dura lo que su conexion al bus, asi que se suelta
//! tambien si el proceso muere.

use super::Keep;
use crate::display::bus;
use sillar_dbus::{INHIBIT_IDLE, INHIBIT_SUSPEND, Inhibitor};
use std::io;
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// Lo que puede tardar el escritorio en cada respuesta: se pide desde el hilo de la interfaz.
const PATIENCE: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct PowerRequest {
    _held: Inhibitor<UnixStream>,
}

impl PowerRequest {
    pub fn new(keep: Keep, reason: &str) -> io::Result<PowerRequest> {
        let (socket, uid) = bus::connect(PATIENCE)?;
        let flags = match keep {
            Keep::Display => INHIBIT_IDLE,
            Keep::System => INHIBIT_SUSPEND,
        };
        Ok(PowerRequest { _held: Inhibitor::new(socket, uid, flags, reason)? })
    }
}
