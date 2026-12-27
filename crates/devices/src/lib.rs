//! El lado del navegador de los dispositivos del equipo: quien puede pedir, que esta en marcha y
//! para quien, y lo que se manda a cada renderer. Sin procesos ni E/S: el integrador (`sillar-host`)
//! dice que paginas se ven y manda lo que se deja para enviar.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod gamepad;
pub mod location;
pub mod sensors;
pub mod speech;

use std::sync::Arc;

/// De donde salen los dispositivos; sin proveedor, las paginas no tienen ninguno de ese tipo.
#[derive(Clone, Debug, Default)]
pub struct Providers {
    pub location: Option<Arc<dyn sillar_sys_devices::location::Provider>>,
    pub gamepads: Option<Arc<dyn sillar_sys_devices::gamepad::Pads>>,
    pub sensors: Option<Arc<dyn sillar_sys_devices::sensors::Sensors>>,
    pub speech: Option<Arc<dyn sillar_sys_devices::speech::Speech>>,
}

impl Providers {
    /// Hay algun dispositivo que ofrecer a las paginas.
    pub fn any(&self) -> bool {
        self.location.is_some() || self.gamepads.is_some() || self.sensors.is_some() || self.speech.is_some()
    }
}

/// Lo que dicen los hilos de los proveedores.
#[derive(Debug)]
pub enum Report {
    Location { generation: u64, result: Result<sillar_sys_devices::location::Fix, sillar_sys_devices::location::Failure> },
    Pads { generation: u64, snapshot: gamepad::Snapshot },
    Sensed { kind: u8, generation: u64, said: sensors::Said },
    Speech(speech::Said),
}

/// Lo que el navegador lleva de los dispositivos.
#[derive(Default)]
pub struct Devices {
    pub location: location::Location,
    pub gamepads: gamepad::Gamepads,
    pub sensing: sensors::Sensing,
    pub speaking: speech::Speaking,
}
