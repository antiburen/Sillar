//! El cuerpo del manifiesto: lineas `clave valor`. Una clave repetida, un numero mal escrito o un
//! campo que falta rechazan el manifiesto entero; una clave que no se conoce se salta (va firmada).
//! Un cambio incompatible sube el numero de la primera linea del sobre.

use std::collections::HashSet;

use crate::version::{Version, number};
use crate::{Error, MAX_SIGNED};

/// Lineas como mucho, y bytes de cada una.
pub(crate) const MAX_LINES: usize = 128;
pub(crate) const MAX_LINE: usize = 4096;
/// Mayor artefacto que se admite.
pub const MAX_ARTIFACT: u64 = 200 << 20;
/// Mayor vida de un manifiesto, de `emitido` a `caduca`: acota cuanto se puede repetir uno viejo.
pub const MAX_VALIDITY: u64 = 90 * 24 * 3600;
/// Mayor rampa: un mes.
pub const MAX_ROLLOUT_HOURS: u32 = 720;
const MAX_URL: usize = 2048;

/// Lo que se descarga para una plataforma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub platform: String,
    pub size: u64,
    pub sha256: [u8; 32],
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub product: String,
    pub channel: String,
    /// Sube en cada firma, tambien al renovar.
    pub serial: u64,
    /// Segundos Unix.
    pub issued: u64,
    pub expires: u64,
    pub version: Version,
    /// Cuando se publico la version: la rampa cuenta desde aqui, y renovar no la cambia.
    pub published: u64,
    pub windows_min: Version,
    pub rollout_hours: u32,
    pub urgent: bool,
    /// No se distribuye.
    pub stopped: bool,
    pub notes: String,
    pub artifacts: Vec<Artifact>,
}

impl Manifest {
    /// Lee un cuerpo; todas sus lineas acaban en `\n`.
    pub fn parse(body: &str) -> Result<Manifest, Error> {
        if body.len() > MAX_SIGNED {
            return Err(Error::TooLarge);
        }
        let mut seen = HashSet::new();
        let mut fields = Fields::default();
        let mut artifacts: Vec<Artifact> = Vec::new();
        for line in lines(body)? {
            let (key, value) = line.split_once(' ').ok_or(Error::Malformed("line without a value"))?;
            if !is_name(key) || value.is_empty() || value.starts_with(' ') || value.ends_with(' ') {
                return Err(Error::Malformed("line"));
            }
            if key == "artefacto" {
                let a = artifact(value).ok_or(Error::Malformed("artefacto"))?;
                if artifacts.iter().any(|b| b.platform == a.platform) {
                    return Err(Error::Malformed("repeated platform"));
                }
                artifacts.push(a);
                continue;
            }
            if !seen.insert(key) {
                return Err(Error::Malformed("repeated key"));
            }
            fields.set(key, value)?;
        }
        let m = fields.finish(artifacts)?;
        if m.expires <= m.issued || m.expires - m.issued > MAX_VALIDITY {
            return Err(Error::Malformed("validity"));
        }
        Ok(m)
    }

    /// El cuerpo con los campos en su orden.
    pub fn to_body(&self) -> String {
        let yes = |b| if b { "si" } else { "no" };
        let mut out = format!(
            "producto {}\ncanal {}\nserie {}\nemitido {}\ncaduca {}\nversion {}\npublicado {}\nwindows-min {}\nrampa-horas {}\nurgente {}\ndetenido {}\nnotas {}\n",
            self.product,
            self.channel,
            self.serial,
            self.issued,
            self.expires,
            self.version,
            self.published,
            self.windows_min,
            self.rollout_hours,
            yes(self.urgent),
            yes(self.stopped),
            self.notes,
        );
        for a in &self.artifacts {
            out.push_str(&format!("artefacto {} {} {} {}\n", a.platform, a.size, crate::signed::to_hex(&a.sha256), a.url));
        }
        out
    }
}

/// Las lineas de un texto que acaba en `\n`, sin caracteres de control.
pub(crate) fn lines(text: &str) -> Result<Vec<&str>, Error> {
    let body = text.strip_suffix('\n').ok_or(Error::Malformed("no final newline"))?;
    let mut out = Vec::new();
    for line in body.split('\n') {
        if out.len() >= MAX_LINES || line.len() > MAX_LINE {
            return Err(Error::Malformed("too long"));
        }
        if line.chars().any(char::is_control) {
            return Err(Error::Malformed("control character"));
        }
        out.push(line);
    }
    Ok(out)
}

/// Nombres de campos, plataformas y algoritmos.
pub(crate) fn is_name(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Una direccion HTTPS con servidor y sin usuario, en ASCII visible.
fn is_https(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = authority.split_once(':').map_or((authority, None), |(h, p)| (h, Some(p)));
    url.len() <= MAX_URL
        && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        && !host.is_empty()
        && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        && port.is_none_or(|p| number(p).is_some_and(|n| n > 0 && n <= u64::from(u16::MAX)))
}

fn artifact(value: &str) -> Option<Artifact> {
    let mut parts = value.split(' ');
    let (platform, size, sha256, url) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let size = number(size).filter(|&n| n > 0 && n <= MAX_ARTIFACT)?;
    let sha256 = crate::signed::hex(sha256)?;
    (parts.next().is_none() && is_name(platform) && is_https(url)).then(|| Artifact { platform: platform.into(), size, sha256, url: url.into() })
}

#[derive(Default)]
struct Fields {
    product: Option<String>,
    channel: Option<String>,
    serial: Option<u64>,
    issued: Option<u64>,
    expires: Option<u64>,
    version: Option<Version>,
    published: Option<u64>,
    windows_min: Option<Version>,
    rollout_hours: Option<u32>,
    urgent: Option<bool>,
    stopped: Option<bool>,
    notes: Option<String>,
}

impl Fields {
    fn set(&mut self, key: &str, value: &str) -> Result<(), Error> {
        let bad = |what| Error::Malformed(what);
        let name = |what| if is_name(value) { Ok(value.to_string()) } else { Err(bad(what)) };
        let num = |what| number(value).ok_or(bad(what));
        let version = |what| Version::parse(value).ok_or(bad(what));
        let flag = |what| match value {
            "si" => Ok(true),
            "no" => Ok(false),
            _ => Err(bad(what)),
        };
        match key {
            "producto" => self.product = Some(name("producto")?),
            "canal" => self.channel = Some(name("canal")?),
            "serie" => self.serial = Some(num("serie")?),
            "emitido" => self.issued = Some(num("emitido")?),
            "caduca" => self.expires = Some(num("caduca")?),
            "version" => self.version = Some(version("version")?),
            "publicado" => self.published = Some(num("publicado")?),
            "windows-min" => self.windows_min = Some(version("windows-min")?),
            "rampa-horas" => {
                let hours = u32::try_from(num("rampa-horas")?).ok().filter(|&h| h <= MAX_ROLLOUT_HOURS);
                self.rollout_hours = Some(hours.ok_or(bad("rampa-horas"))?);
            }
            "urgente" => self.urgent = Some(flag("urgente")?),
            "detenido" => self.stopped = Some(flag("detenido")?),
            "notas" if !is_https(value) => return Err(bad("notas")),
            "notas" => self.notes = Some(value.to_string()),
            _ => {}
        }
        Ok(())
    }

    fn finish(self, artifacts: Vec<Artifact>) -> Result<Manifest, Error> {
        fn need<T>(value: Option<T>, what: &'static str) -> Result<T, Error> {
            value.ok_or(Error::Malformed(what))
        }
        if artifacts.is_empty() {
            return Err(Error::Malformed("missing artefacto"));
        }
        Ok(Manifest {
            product: need(self.product, "missing producto")?,
            channel: need(self.channel, "missing canal")?,
            serial: need(self.serial, "missing serie")?,
            issued: need(self.issued, "missing emitido")?,
            expires: need(self.expires, "missing caduca")?,
            version: need(self.version, "missing version")?,
            published: need(self.published, "missing publicado")?,
            windows_min: need(self.windows_min, "missing windows-min")?,
            rollout_hours: need(self.rollout_hours, "missing rampa-horas")?,
            urgent: need(self.urgent, "missing urgente")?,
            stopped: need(self.stopped, "missing detenido")?,
            notes: need(self.notes, "missing notas")?,
            artifacts,
        })
    }
}
