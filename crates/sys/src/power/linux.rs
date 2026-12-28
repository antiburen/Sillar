//! Peticion de energia por el portal `Inhibit` del escritorio: dura lo que su conexion al bus, asi que se suelta
//! tambien si el proceso muere. Se pide desde el hilo de la interfaz, asi que no espera al portal.

use super::Keep;
use sillar_dbus::{INHIBIT_IDLE, INHIBIT_SUSPEND};
use sillar_desktop::portal::Inhibition;
use sillar_sys_ffi::linux as libc;
use std::io;

#[derive(Debug)]
pub struct PowerRequest {
    _held: Inhibition,
}

impl PowerRequest {
    pub fn new(keep: Keep, reason: &str) -> io::Result<PowerRequest> {
        let flags = match keep {
            Keep::Display => INHIBIT_IDLE,
            Keep::System => INHIBIT_SUSPEND,
        };
        Ok(PowerRequest { _held: Inhibition::new(libc::geteuid(), flags, reason)? })
    }
}
