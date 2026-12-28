//! Los dos portales que se usan (`org.freedesktop.portal.Desktop`): los ajustes de aspecto y la inhibicion del
//! reposo. Solo se cree lo que venga de quien tiene ese nombre en el bus.

use crate::conn::{BUS, Conn, MAX_UNRELATED};
use crate::message::{Kind, Message};
use crate::wire::Value;
use std::io::{self, Read, Write};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const REQUEST: &str = "org.freedesktop.portal.Request";
const APPEARANCE: &str = "org.freedesktop.appearance";
/// De aqui solo `enable-animations`, para los escritorios que no dan `reduced-motion`.
const GNOME: &str = "org.gnome.desktop.interface";
/// El equipo no se suspende.
pub const INHIBIT_SUSPEND: u32 = 4;
/// La pantalla no se apaga por inactividad.
pub const INHIBIT_IDLE: u32 = 8;
/// Bytes del motivo de una inhibicion.
const MAX_REASON: usize = 256;

/// El nombre propio de quien atiende el portal, arrancandolo si hace falta.
fn owner<S: Read + Write>(conn: &mut Conn<S>) -> io::Result<String> {
    // Puede no haber como arrancarlo y estar ya: lo dira la pregunta siguiente.
    let _ = conn.bus("StartServiceByName", &[Value::Str(PORTAL.into()), Value::Uint32(0)]);
    let reply = conn.bus("GetNameOwner", &[Value::Str(PORTAL.into())])?;
    reply.first_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "GetNameOwner sin nombre"))
}

fn add_match<S: Read + Write>(conn: &mut Conn<S>, rule: String) -> io::Result<()> {
    conn.bus("AddMatch", &[Value::Str(rule)]).map(drop)
}

/// Lo que se usa de los ajustes del escritorio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Appearance {
    pub dark: bool,
    pub reduced_motion: bool,
}

/// Los ajustes de aspecto, seguidos.
pub struct Settings<S> {
    conn: Conn<S>,
    owner: Option<String>,
    color_scheme: Option<u32>,
    reduced_motion: Option<u32>,
    animations: Option<bool>,
}

impl<S: Read + Write> Settings<S> {
    /// Se apunta a los cambios y lee lo que hay. Sin portal no falla: se entera cuando aparezca.
    pub fn open(stream: S, uid: u32) -> io::Result<Settings<S>> {
        let mut conn = Conn::connect(stream, uid)?;
        add_match(&mut conn, format!("type='signal',sender='{PORTAL}',interface='{SETTINGS}',member='SettingChanged',path='{PATH}'"))?;
        add_match(&mut conn, format!("type='signal',sender='{BUS}',interface='{BUS}',member='NameOwnerChanged',arg0='{PORTAL}'"))?;
        let owner = owner(&mut conn).ok();
        let mut settings = Settings { conn, owner, color_scheme: None, reduced_motion: None, animations: None };
        settings.read_all();
        Ok(settings)
    }

    pub fn appearance(&self) -> Appearance {
        // `color-scheme`: 1 es oscuro. `reduced-motion`: 1 es reducir.
        let reduced_motion = self.reduced_motion.map_or(self.animations == Some(false), |v| v == 1);
        Appearance { dark: self.color_scheme == Some(1), reduced_motion }
    }

    pub fn conn_mut(&mut self) -> &mut Conn<S> {
        &mut self.conn
    }

    /// Espera a que cambie lo que se usa y lo devuelve. Un error: se ha acabado la conexion.
    pub fn changed(&mut self) -> io::Result<Appearance> {
        let before = self.appearance();
        loop {
            let message = self.conn.receive()?;
            self.apply(&message);
            if self.appearance() != before {
                return Ok(self.appearance());
            }
        }
    }

    fn apply(&mut self, m: &Message) {
        if m.kind != Kind::Signal {
            return;
        }
        let (sender, interface, member) = (m.sender.as_deref(), m.interface.as_deref(), m.member.as_deref());
        if sender == Some(BUS) && member == Some("NameOwnerChanged") {
            let args = m.args().unwrap_or_default();
            if let [name, _, new] = &args[..]
                && name.as_str() == Some(PORTAL)
            {
                self.owner = new.as_str().filter(|n| !n.is_empty()).map(str::to_owned);
                self.read_all();
            }
        } else if sender.is_some() && sender == self.owner.as_deref() && interface == Some(SETTINGS) && member == Some("SettingChanged") {
            let args = m.args().unwrap_or_default();
            if let [Value::Str(namespace), Value::Str(key), value] = &args[..] {
                self.set(namespace, key, value);
            }
        }
    }

    fn set(&mut self, namespace: &str, key: &str, value: &Value) {
        let value = value.unwrapped();
        let number = if let Value::Uint32(v) = value { Some(*v) } else { None };
        match (namespace, key) {
            (APPEARANCE, "color-scheme") => self.color_scheme = number,
            (APPEARANCE, "reduced-motion") => self.reduced_motion = number,
            (GNOME, "enable-animations") => self.animations = if let Value::Bool(v) = value { Some(*v) } else { None },
            _ => {}
        }
    }

    /// Todo lo que interesa, de una vez. Lo que no se pueda leer queda como estaba.
    fn read_all(&mut self) {
        let Some(owner) = self.owner.clone() else { return };
        let wanted = Value::Array("s".into(), vec![Value::Str(APPEARANCE.into()), Value::Str(GNOME.into())]);
        let Ok(call) = Message::call(PORTAL, PATH, SETTINGS, "ReadAll", &[wanted]) else { return };
        let Ok(args) = self.conn.call(&call, &owner).and_then(|reply| Ok(reply.args()?)) else { return };
        let Some(Value::Array(_, namespaces)) = args.first() else { return };
        for entry in namespaces {
            let Value::Entry(namespace, keys) = entry else { continue };
            let (Some(namespace), Value::Array(_, keys)) = (namespace.as_str(), &**keys) else { continue };
            for entry in keys {
                if let Value::Entry(key, value) = entry
                    && let Some(key) = key.as_str()
                {
                    self.set(namespace, key, value);
                }
            }
        }
    }
}

/// Una inhibicion en vigor: dura lo que su conexion.
#[derive(Debug)]
pub struct Inhibitor<S> {
    _conn: Conn<S>,
}

impl<S: Read + Write> Inhibitor<S> {
    /// Pide al escritorio que no haga `flags` ([`INHIBIT_IDLE`], [`INHIBIT_SUSPEND`]) y espera a que conteste.
    pub fn new(stream: S, uid: u32, flags: u32, reason: &str) -> io::Result<Inhibitor<S>> {
        let mut conn = Conn::connect(stream, uid)?;
        let owner = owner(&mut conn).map_err(|e| io::Error::new(io::ErrorKind::Unsupported, format!("sin portal del escritorio: {e}")))?;
        // La ruta de la peticion se sabe antes de pedirla, para no perder la respuesta.
        let token = "sillar";
        let path = format!("{PATH}/request/{}/{token}", conn.name().trim_start_matches(':').replace('.', "_"));
        let response = |path: &str| format!("type='signal',sender='{PORTAL}',interface='{REQUEST}',member='Response',path='{path}'");
        add_match(&mut conn, response(&path))?;
        let mut end = reason.len().min(MAX_REASON);
        while !reason.is_char_boundary(end) {
            end -= 1;
        }
        let option = |key: &str, value: &str| Value::Entry(Box::new(Value::Str(key.into())), Box::new(Value::Variant(Box::new(Value::Str(value.into())))));
        let options = Value::Array("{sv}".into(), vec![option("handle_token", token), option("reason", &reason[..end].replace('\0', " "))]);
        let args = [Value::Str(String::new()), Value::Uint32(flags), options];
        let call = Message::call(PORTAL, PATH, "org.freedesktop.portal.Inhibit", "Inhibit", &args)?;
        let handle = conn.call(&call, &owner)?.first_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Inhibit sin peticion"))?;
        if handle != path {
            // Un portal antiguo, con su propia ruta.
            add_match(&mut conn, response(&handle))?;
        }
        for _ in 0..MAX_UNRELATED {
            let m = conn.receive()?;
            let ours = m.kind == Kind::Signal && m.sender.as_deref() == Some(&owner) && m.path.as_deref() == Some(&handle);
            if ours && m.interface.as_deref() == Some(REQUEST) && m.member.as_deref() == Some("Response") {
                return match m.args()?.first() {
                    Some(Value::Uint32(0)) => Ok(Inhibitor { _conn: conn }),
                    _ => Err(io::Error::new(io::ErrorKind::PermissionDenied, "el escritorio no deja inhibir el reposo")),
                };
            }
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "el portal no contesta"))
    }
}
