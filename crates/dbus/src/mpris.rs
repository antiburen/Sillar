//! MPRIS (`org.mpris.MediaPlayer2`): el panel de medios del escritorio. Aqui solo el protocolo: el nombre en el
//! bus, que se contesta a cada llamada y que se avisa al cambiar lo que suena. Cualquiera del bus puede llamar:
//! se miran los tipos, los margenes y si la orden se ofrece. Sin introspeccion ni lista de pistas.

use crate::conn::Conn;
use crate::message::{Kind, Message};
use crate::wire::Value;
use std::io::{self, Read, Write};
use std::time::Instant;

pub const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Las pistas no pueden nombrarse bajo `/org/mpris`.
const TRACK: &str = "/sillar/pista/";
/// `DBUS_NAME_FLAG_DO_NOT_QUEUE`, y la respuesta que dice que el nombre es nuestro.
const NO_QUEUE: u32 = 4;
const OWNED: u32 = 1;
/// Un salto de posicion que no explica el tiempo pasado se avisa (`Seeked`).
const JUMP_MS: u64 = 1000;

/// Lo que suena.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    /// Se ofrecen «siguiente», «anterior» y saltar.
    pub next: bool,
    pub previous: bool,
    pub seek: bool,
    /// Cero, sin duracion conocida.
    pub duration_ms: u64,
    pub position_ms: u64,
    /// La velocidad, en milesimas.
    pub rate_milli: u32,
}

/// Lo que pide el escritorio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    /// Saltar a esos milisegundos.
    SeekTo(u64),
}

/// Publica un reproductor como `org.mpris.MediaPlayer2.<name>`.
pub fn publish<S: Read + Write>(stream: S, uid: u32, name: &str) -> io::Result<Conn<S>> {
    let mut conn = Conn::connect(stream, uid)?;
    let args = [Value::Str(format!("{ROOT}.{name}")), Value::Uint32(NO_QUEUE)];
    match conn.bus("RequestName", &args)?.args()?.first() {
        Some(&Value::Uint32(OWNED)) => Ok(conn),
        _ => Err(io::Error::new(io::ErrorKind::AlreadyExists, "el nombre del reproductor es de otro")),
    }
}

fn text(value: &str) -> Value {
    Value::Str(value.replace('\0', " "))
}

fn dict(entries: Vec<(&str, Value)>) -> Value {
    let entry = |(key, value): (&str, Value)| Value::Entry(Box::new(Value::Str(key.into())), Box::new(Value::Variant(Box::new(value))));
    Value::Array("{sv}".into(), entries.into_iter().map(entry).collect())
}

fn texts(list: &[&str]) -> Value {
    Value::Array("s".into(), list.iter().map(|s| text(s)).collect())
}

fn micros(ms: u64) -> Value {
    Value::Int64(i64::try_from(ms.saturating_mul(1000)).unwrap_or(i64::MAX))
}

/// El reproductor publicado.
#[derive(Debug)]
pub struct Player {
    name: String,
    track: Track,
    /// Cambia con cada cosa que suena: la nombra en `SetPosition`.
    number: u64,
    /// Cuando valia `track.position_ms`.
    since: Instant,
}

impl Player {
    /// `name`: el que ve el usuario.
    pub fn new(name: &str) -> Player {
        Player { name: name.into(), track: Track::default(), number: 0, since: Instant::now() }
    }

    fn position(&self) -> u64 {
        let t = &self.track;
        let passed = if t.playing { (self.since.elapsed().as_millis() as u64).saturating_mul(u64::from(t.rate_milli)) / 1000 } else { 0 };
        let at = t.position_ms.saturating_add(passed);
        if t.duration_ms > 0 { at.min(t.duration_ms) } else { at }
    }

    fn metadata(&self) -> Value {
        let t = &self.track;
        let mut entries = vec![("mpris:trackid", Value::Path(format!("{TRACK}{}", self.number))), ("xesam:title", text(&t.title))];
        if !t.artist.is_empty() {
            entries.push(("xesam:artist", texts(&[&t.artist])));
        }
        if !t.album.is_empty() {
            entries.push(("xesam:album", text(&t.album)));
        }
        if t.duration_ms > 0 {
            entries.push(("mpris:length", micros(t.duration_ms)));
        }
        dict(entries)
    }

    fn properties(&self, interface: &str) -> Option<Vec<(&'static str, Value)>> {
        let t = &self.track;
        let no = Value::Bool(false);
        let yes = Value::Bool(true);
        match interface {
            ROOT => Some(vec![
                ("CanQuit", no.clone()),
                ("CanRaise", no.clone()),
                ("HasTrackList", no),
                ("Identity", text(&self.name)),
                ("SupportedUriSchemes", texts(&[])),
                ("SupportedMimeTypes", texts(&[])),
            ]),
            PLAYER => Some(vec![
                ("PlaybackStatus", text(if t.playing { "Playing" } else { "Paused" })),
                ("Metadata", self.metadata()),
                ("Rate", Value::Double(f64::from(t.rate_milli) / 1000.0)),
                ("MinimumRate", Value::Double(1.0)),
                ("MaximumRate", Value::Double(1.0)),
                ("Volume", Value::Double(1.0)),
                ("Position", micros(self.position())),
                ("CanGoNext", Value::Bool(t.next)),
                ("CanGoPrevious", Value::Bool(t.previous)),
                ("CanSeek", Value::Bool(t.seek)),
                ("CanPlay", yes.clone()),
                ("CanPause", yes.clone()),
                ("CanControl", yes),
            ]),
            _ => None,
        }
    }

    /// Lo que suena ahora: los avisos que hay que mandar (ninguno si nada ha cambiado).
    pub fn update(&mut self, track: Track) -> Vec<Message> {
        if track == self.track {
            return Vec::new();
        }
        let old = self.track.clone();
        let expected = self.position();
        let new = (&old.title, &old.artist, &old.album) != (&track.title, &track.artist, &track.album) || self.number == 0;
        self.number += u64::from(new);
        // La posicion que ya habia no vuelve a contar desde ahora.
        if (old.position_ms, old.playing, old.rate_milli) != (track.position_ms, track.playing, track.rate_milli) {
            self.since = Instant::now();
        }
        self.track = track;
        let t = &self.track;
        let changed = [
            ("PlaybackStatus", old.playing != t.playing),
            ("Metadata", new || old.duration_ms != t.duration_ms),
            ("Rate", old.rate_milli != t.rate_milli),
            ("CanGoNext", old.next != t.next),
            ("CanGoPrevious", old.previous != t.previous),
            ("CanSeek", old.seek != t.seek),
        ];
        let values = self.properties(PLAYER).unwrap_or_default();
        let values: Vec<_> = values.into_iter().filter(|(name, _)| changed.iter().any(|c| c.0 == *name && c.1)).collect();
        let mut out = Vec::new();
        if !values.is_empty() {
            let args = [text(PLAYER), dict(values), texts(&[])];
            out.extend(Message::signal(PLAYER_PATH, PROPERTIES, "PropertiesChanged", &args).ok());
        }
        if !new && old.position_ms != t.position_ms && t.position_ms.abs_diff(expected) > JUMP_MS {
            out.extend(Message::signal(PLAYER_PATH, PLAYER, "Seeked", &[micros(t.position_ms)]).ok());
        }
        out
    }

    /// Lo que pide `member` de reproductor, si se ofrece.
    fn order(&self, member: &str, args: &[Value]) -> Result<Option<Order>, &'static str> {
        const INVALID: &str = "org.freedesktop.DBus.Error.InvalidArgs";
        let t = &self.track;
        Ok(match (member, args) {
            ("Play", []) => Some(Order::Play),
            ("Pause", []) => Some(Order::Pause),
            ("PlayPause", []) => Some(if t.playing { Order::Pause } else { Order::Play }),
            ("Stop", []) => Some(Order::Stop),
            ("Next", []) => t.next.then_some(Order::Next),
            ("Previous", []) => t.previous.then_some(Order::Previous),
            // Cuanto moverse, en microsegundos. Pasado el final es como «siguiente».
            ("Seek", &[Value::Int64(offset)]) => {
                let to = self.position().saturating_add_signed(offset / 1000);
                match t.seek {
                    false => None,
                    true if t.duration_ms > 0 && to > t.duration_ms => t.next.then_some(Order::Next),
                    true => Some(Order::SeekTo(to)),
                }
            }
            // Solo en la pista que se nombra y dentro de ella; lo demas se ignora.
            ("SetPosition", [Value::Path(track), Value::Int64(at)]) => {
                let current = *track == format!("{TRACK}{}", self.number);
                let to = u64::try_from(*at).ok().map(|us| us / 1000).filter(|&ms| ms <= t.duration_ms);
                to.filter(|_| t.seek && current).map(Order::SeekTo)
            }
            ("OpenUri", _) => return Err("org.freedesktop.DBus.Error.NotSupported"),
            ("Play" | "Pause" | "PlayPause" | "Stop" | "Next" | "Previous" | "Seek" | "SetPosition", _) => return Err(INVALID),
            _ => return Err("org.freedesktop.DBus.Error.UnknownMethod"),
        })
    }

    fn answer(&self, call: &Message) -> Result<(Vec<Value>, Option<Order>), &'static str> {
        const INVALID: &str = "org.freedesktop.DBus.Error.InvalidArgs";
        if call.path.as_deref() != Some(PLAYER_PATH) {
            return Err("org.freedesktop.DBus.Error.UnknownObject");
        }
        let args = call.args().map_err(|_| INVALID)?;
        let member = call.member.as_deref().unwrap_or_default();
        match (call.interface.as_deref(), member) {
            (Some(PROPERTIES), "Get") => {
                let [Value::Str(interface), Value::Str(name)] = &args[..] else { return Err(INVALID) };
                let value = self.properties(interface).and_then(|all| all.into_iter().find(|p| p.0 == name));
                let (_, value) = value.ok_or("org.freedesktop.DBus.Error.UnknownProperty")?;
                Ok((vec![Value::Variant(Box::new(value))], None))
            }
            (Some(PROPERTIES), "GetAll") => {
                let [Value::Str(interface)] = &args[..] else { return Err(INVALID) };
                let all = self.properties(interface).ok_or("org.freedesktop.DBus.Error.UnknownInterface")?;
                Ok((vec![dict(all)], None))
            }
            (Some(PROPERTIES), "Set") => Err("org.freedesktop.DBus.Error.PropertyReadOnly"),
            // Ni se sale ni se trae delante desde fuera.
            (Some(ROOT), "Raise" | "Quit") => Ok((Vec::new(), None)),
            (Some("org.freedesktop.DBus.Peer"), "Ping") => Ok((Vec::new(), None)),
            (Some(PLAYER) | None, _) => self.order(member, &args).map(|order| (Vec::new(), order)),
            _ => Err("org.freedesktop.DBus.Error.UnknownMethod"),
        }
    }

    /// La respuesta a una llamada y lo que pide hacer. `None`: no es una llamada.
    pub fn handle(&self, call: &Message) -> Option<(Message, Option<Order>)> {
        if call.kind != Kind::Call {
            return None;
        }
        match self.answer(call) {
            Ok((values, order)) => Some((Message::reply(call, &values).ok()?, order)),
            Err(name) => Some((Message::error(call, name).ok()?, None)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        Track {
            title: "Uno\0".into(),
            artist: "A".into(),
            next: true,
            seek: true,
            duration_ms: 10_000,
            position_ms: 4000,
            rate_milli: 1000,
            ..Track::default()
        }
    }

    fn call(player: &Player, interface: &str, member: &str, args: &[Value]) -> (Message, Option<Order>) {
        let mut call = Message::call("x.y", PLAYER_PATH, interface, member, args).unwrap();
        call.sender = Some(":1.9".into());
        player.handle(&call).unwrap()
    }

    fn get(player: &Player, name: &str) -> Value {
        let (reply, order) = call(player, PROPERTIES, "Get", &[Value::Str(PLAYER.into()), Value::Str(name.into())]);
        assert_eq!((reply.kind, order), (Kind::Return, None), "{name}");
        reply.args().unwrap()[0].unwrapped().clone()
    }

    #[test]
    fn what_plays_is_told_and_only_its_changes_are_announced() {
        let mut player = Player::new("Sillar");
        let announced = player.update(track());
        assert_eq!(announced.iter().filter_map(|m| m.member.as_deref()).collect::<Vec<_>>(), ["PropertiesChanged"]);
        assert!(player.update(track()).is_empty());
        assert_eq!(get(&player, "PlaybackStatus"), Value::Str("Paused".into()));
        assert_eq!(get(&player, "Position"), Value::Int64(4_000_000));
        assert_eq!((get(&player, "CanGoNext"), get(&player, "CanGoPrevious")), (Value::Bool(true), Value::Bool(false)));
        let metadata = format!("{:?}", get(&player, "Metadata"));
        assert!(metadata.contains("\"Uno \"") && metadata.contains("/sillar/pista/1") && metadata.contains("10000000"), "{metadata}");
        // Saltar se avisa aparte; el artista vacio no se da.
        let jumped = player.update(Track { position_ms: 9000, ..track() });
        assert_eq!(jumped.iter().filter_map(|m| m.member.as_deref()).collect::<Vec<_>>(), ["Seeked"]);
        player.update(Track { title: "Dos".into(), artist: String::new(), ..track() });
        let metadata = format!("{:?}", get(&player, "Metadata"));
        assert!(metadata.contains("pista/2") && !metadata.contains("artist"), "{metadata}");
        for interface in [ROOT, PLAYER] {
            let (reply, _) = call(&player, PROPERTIES, "GetAll", &[Value::Str(interface.into())]);
            assert_eq!(reply.kind, Kind::Return);
        }
    }

    #[test]
    fn what_is_asked_from_outside_is_checked() {
        let mut player = Player::new("Sillar");
        player.update(track());
        let order = |player: &Player, member: &str, args: &[Value]| {
            let (reply, order) = call(player, PLAYER, member, args);
            assert_eq!(reply.kind, Kind::Return, "{member}");
            order
        };
        let (us, at) = (Value::Int64, |n: u64| Value::Path(format!("{TRACK}{n}")));
        assert_eq!(order(&player, "PlayPause", &[]), Some(Order::Play));
        assert_eq!(order(&player, "Next", &[]), Some(Order::Next));
        assert_eq!(order(&player, "Previous", &[]), None);
        assert_eq!(order(&player, "Seek", &[us(1_000_000)]), Some(Order::SeekTo(5000)));
        assert_eq!(order(&player, "Seek", &[us(i64::MIN)]), Some(Order::SeekTo(0)));
        assert_eq!(order(&player, "Seek", &[us(i64::MAX)]), Some(Order::Next));
        assert_eq!(order(&player, "SetPosition", &[at(1), us(2_000_000)]), Some(Order::SeekTo(2000)));
        for args in [[at(2), us(0)], [at(1), us(-1)], [at(1), us(10_001_000)]] {
            assert_eq!(order(&player, "SetPosition", &args), None);
        }
        player.update(Track { seek: false, next: false, ..track() });
        assert_eq!(order(&player, "Seek", &[us(1)]), None);
        assert_eq!(order(&player, "SetPosition", &[at(1), us(0)]), None);
        assert_eq!(order(&player, "Next", &[]), None);
        for (interface, member, args) in [
            (PLAYER, "Seek", vec![Value::Str("1".into())]),
            (PLAYER, "Play", vec![us(1)]),
            (PLAYER, "OpenUri", vec![Value::Str("file:///etc/passwd".into())]),
            (PLAYER, "Borrar", vec![]),
            (PROPERTIES, "Set", vec![Value::Str(PLAYER.into()), Value::Str("Volume".into()), Value::Variant(Box::new(Value::Double(0.0)))]),
            (PROPERTIES, "Get", vec![Value::Str(PLAYER.into()), Value::Str("Secreta".into())]),
            (PROPERTIES, "GetAll", vec![us(1)]),
            ("otra.cosa", "Play", vec![]),
        ] {
            let (reply, order) = call(&player, interface, member, &args);
            assert_eq!((reply.kind, order), (Kind::Error, None), "{interface} {member}");
        }
        let elsewhere = Message::call("x.y", "/otro", PLAYER, "Play", &[]).unwrap();
        assert_eq!(player.handle(&elsewhere).map(|r| (r.0.kind, r.1)), Some((Kind::Error, None)));
        assert!(player.handle(&Message::signal(PLAYER_PATH, PLAYER, "Play", &[]).unwrap()).is_none());
    }
}
