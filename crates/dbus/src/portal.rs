//! Los dos portales que se usan (`org.freedesktop.portal.Desktop`): los ajustes de aspecto y la inhibicion del
//! reposo. Solo se cree lo que venga de quien tiene ese nombre en el bus.

use crate::conn::{BUS, Conn, MAX_UNRELATED};
use crate::message::{Kind, Message};
use crate::wire::Value;
use std::io::{self, Read, Write};

pub(crate) const PORTAL: &str = "org.freedesktop.portal.Desktop";
pub(crate) const PATH: &str = "/org/freedesktop/portal/desktop";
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

/// El nombre de cada peticion: con el de la conexion, da su ruta antes de pedirla.
const TOKEN: &str = "sillar";

/// Un diccionario `a{sv}`.
pub(crate) fn options(entries: Vec<(&str, Value)>) -> Value {
    let entry = |(key, value): (&str, Value)| Value::Entry(Box::new(Value::Str(key.into())), Box::new(Value::Variant(Box::new(value))));
    Value::Array("{sv}".into(), entries.into_iter().map(entry).collect())
}

/// Una peticion del portal en marcha: su ruta y de quien se cree la respuesta.
#[derive(Debug)]
pub(crate) struct Pending {
    owner: String,
    handle: String,
}

fn rule(path: &str) -> String {
    format!("type='signal',sender='{PORTAL}',interface='{REQUEST}',member='Response',path='{path}'")
}

/// Pide `member` de `interface` con `args` y, al final, las opciones. Se apunta a la respuesta antes de
/// pedirla, para no perderla.
pub(crate) fn request<S: Read + Write>(
    conn: &mut Conn<S>,
    owner: &str,
    (interface, member): (&str, &str),
    mut args: Vec<Value>,
    mut entries: Vec<(&str, Value)>,
) -> io::Result<Pending> {
    let path = format!("{PATH}/request/{}/{TOKEN}", conn.name().trim_start_matches(':').replace('.', "_"));
    add_match(conn, rule(&path))?;
    entries.insert(0, ("handle_token", Value::Str(TOKEN.into())));
    args.push(options(entries));
    let call = Message::call(PORTAL, PATH, interface, member, &args)?;
    let handle = conn.call(&call, owner)?.first_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("{member} sin peticion")))?;
    if handle != path {
        // Un portal antiguo, con su propia ruta.
        add_match(conn, rule(&handle))?;
    }
    Ok(Pending { owner: owner.to_string(), handle })
}

/// Espera la respuesta: su codigo y sus resultados. Si el portal cambia de manos ya no va a llegar.
pub(crate) fn response<S: Read + Write>(conn: &mut Conn<S>, pending: &Pending) -> io::Result<(u32, Option<Value>)> {
    for _ in 0..MAX_UNRELATED {
        let m = conn.receive()?;
        if m.kind != Kind::Signal {
            continue;
        }
        if m.sender.as_deref() == Some(BUS) && m.member.as_deref() == Some("NameOwnerChanged") {
            let args = m.args()?;
            if matches!(&args[..], [name, old, _] if name.as_str() == Some(PORTAL) && old.as_str() == Some(&pending.owner)) {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "el portal se ha ido sin contestar"));
            }
            continue;
        }
        let ours = m.sender.as_deref() == Some(&pending.owner) && m.path.as_deref() == Some(&pending.handle);
        if ours && m.interface.as_deref() == Some(REQUEST) && m.member.as_deref() == Some("Response") {
            let mut args = m.args()?.into_iter();
            let Some(Value::Uint32(code)) = args.next() else { return Err(io::Error::new(io::ErrorKind::InvalidData, "Response sin codigo")) };
            return Ok((code, args.next()));
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "el portal no contesta"))
}

/// El nombre propio de quien atiende el portal, arrancandolo si hace falta.
pub(crate) fn owner<S: Read + Write>(conn: &mut Conn<S>) -> io::Result<String> {
    // Puede no haber como arrancarlo y estar ya: lo dira la pregunta siguiente.
    let _ = conn.bus("StartServiceByName", &[Value::Str(PORTAL.into()), Value::Uint32(0)]);
    let reply = conn.bus("GetNameOwner", &[Value::Str(PORTAL.into())])?;
    reply.first_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "GetNameOwner sin nombre"))
}

pub(crate) fn add_match<S: Read + Write>(conn: &mut Conn<S>, rule: String) -> io::Result<()> {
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
    /// Se conecta y mira si hay portal, o como arrancarlo, preguntando solo al bus: un portal que calle no lo
    /// para. Sin el, `Unsupported`.
    pub fn reach(stream: S, uid: u32) -> io::Result<Conn<S>> {
        let mut conn = Conn::connect(stream, uid)?;
        if conn.bus("GetNameOwner", &[Value::Str(PORTAL.into())]).is_err() {
            let names = conn.bus("ListActivatableNames", &[]).and_then(|reply| Ok(reply.args()?));
            let listed = names.is_ok_and(|n| matches!(n.first(), Some(Value::Array(_, n)) if n.iter().any(|v| v.as_str() == Some(PORTAL))));
            if !listed {
                return Err(io::Error::new(io::ErrorKind::Unsupported, "sin portal del escritorio"));
            }
        }
        Ok(conn)
    }

    /// Pide al escritorio que no haga `flags` ([`INHIBIT_IDLE`], [`INHIBIT_SUSPEND`]) y espera a que conteste.
    pub fn new(stream: S, uid: u32, flags: u32, reason: &str) -> io::Result<Inhibitor<S>> {
        Inhibitor::on(Conn::connect(stream, uid)?, flags, reason)
    }

    /// Como [`Self::new`], sobre una conexion ya hecha.
    pub fn on(mut conn: Conn<S>, flags: u32, reason: &str) -> io::Result<Inhibitor<S>> {
        let owner = owner(&mut conn).map_err(|e| io::Error::new(io::ErrorKind::Unsupported, format!("sin portal del escritorio: {e}")))?;
        let mut end = reason.len().min(MAX_REASON);
        while !reason.is_char_boundary(end) {
            end -= 1;
        }
        let args = vec![Value::Str(String::new()), Value::Uint32(flags)];
        let options = vec![("reason", Value::Str(reason[..end].replace('\0', " ")))];
        let pending = request(&mut conn, &owner, ("org.freedesktop.portal.Inhibit", "Inhibit"), args, options)?;
        match response(&mut conn, &pending)? {
            (0, _) => Ok(Inhibitor { _conn: conn }),
            _ => Err(io::Error::new(io::ErrorKind::PermissionDenied, "el escritorio no deja inhibir el reposo")),
        }
    }
}
