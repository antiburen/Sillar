//! Lo que el cliente recuerda entre arranques: un texto de lineas cuya primera dice el formato. Lo
//! escribe y lo lee quien tenga el disco; aqui solo se convierte.

use crate::signed::{Seen, hex, to_hex};
use crate::version::{Version, number};

/// El principio de la primera linea; detras va el numero de formato.
const HEADER: &str = "sillar-actualizaciones ";
const FORMAT: u64 = 1;
/// Mas largo no es un estado nuestro.
pub const MAX_STATE: usize = 4096;

/// La ultima version que anuncio un manifiesto verificado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Latest {
    pub version: Version,
    pub windows_min: Version,
    pub published: u64,
    pub rollout_hours: u32,
    pub urgent: bool,
    pub stopped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// Buscar solo. Encendido por omision; apagado, ninguna peticion salvo la del boton.
    pub enabled: bool,
    /// Ya se ha visto el aviso de la primera vez: antes no se busca solo.
    pub announced: bool,
    /// Desde cuando cuenta «sin noticias» si nunca se ha acertado.
    pub since: u64,
    /// El ultimo intento, haya ido como haya ido.
    pub tried: u64,
    /// Intentos fallidos seguidos.
    pub failures: u32,
    /// El ultimo manifiesto que valio.
    pub succeeded: u64,
    /// Lo del ultimo manifiesto bueno, para no volver atras.
    pub seen: Seen,
    pub latest: Option<Latest>,
    /// El numero sacado para la rampa de una version. No sale de este equipo.
    pub draw: Option<(Version, u8)>,
    /// La version que el usuario encontro con el boton: se ensena sin esperar a la rampa.
    pub requested: Option<Version>,
}

impl Default for State {
    fn default() -> State {
        State {
            enabled: true,
            announced: false,
            since: 0,
            tried: 0,
            failures: 0,
            succeeded: 0,
            seen: Seen::default(),
            latest: None,
            draw: None,
            requested: None,
        }
    }
}

/// Lo que habia guardado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stored {
    State(Box<State>),
    /// De un formato posterior: ni se usa ni se pisa.
    Newer,
    Damaged,
}

/// Si el principio de un archivo dice un formato posterior a este.
pub fn is_newer(head: &[u8]) -> bool {
    let Some(rest) = head.strip_prefix(HEADER.as_bytes()) else { return false };
    let end = rest.iter().position(|b| !b.is_ascii_digit()).unwrap_or(rest.len());
    std::str::from_utf8(&rest[..end]).ok().and_then(number).is_some_and(|n| n > FORMAT)
}

impl State {
    pub fn encode(&self) -> String {
        let yes = |b| if b { "si" } else { "no" };
        let mut out = format!(
            "{HEADER}{FORMAT}\nactivado {}\navisado {}\ndesde {}\nintento {}\nfallos {}\nacierto {}\n",
            yes(self.enabled),
            yes(self.announced),
            self.since,
            self.tried,
            self.failures,
            self.succeeded,
        );
        let s = &self.seen;
        if s.epoch > 0 {
            out.push_str(&format!("visto {} {} {} {} {}\n", s.epoch, s.serial, s.issued, to_hex(&s.body), to_hex(&s.root)));
        }
        if let Some(l) = &self.latest {
            out.push_str(&format!("ultima {} {} {} {} {} {}\n", l.version, l.windows_min, l.published, l.rollout_hours, yes(l.urgent), yes(l.stopped),));
        }
        if let Some((version, draw)) = self.draw {
            out.push_str(&format!("sorteo {version} {draw}\n"));
        }
        if let Some(version) = self.requested {
            out.push_str(&format!("pedida {version}\n"));
        }
        out
    }

    pub fn decode(data: &[u8]) -> Stored {
        if is_newer(data) {
            return Stored::Newer;
        }
        parse(data).map_or(Stored::Damaged, |s| Stored::State(Box::new(s)))
    }
}

fn parse(data: &[u8]) -> Option<State> {
    let text = std::str::from_utf8(data).ok().filter(|t| t.len() <= MAX_STATE)?;
    let mut lines = text.strip_suffix('\n')?.split('\n');
    if lines.next()?.strip_prefix(HEADER).and_then(number)? != FORMAT {
        return None;
    }
    let mut state = State::default();
    // Sin las seis primeras no esta entero: no se adivina si el usuario lo habia apagado.
    let mut needed = 0u32;
    for line in lines {
        let mut parts = line.split(' ');
        let key = parts.next()?;
        let mut next = || parts.next();
        let flag = |v: &str| match v {
            "si" => Some(true),
            "no" => Some(false),
            _ => None,
        };
        let bit = match key {
            "activado" => {
                state.enabled = flag(next()?)?;
                1
            }
            "avisado" => {
                state.announced = flag(next()?)?;
                2
            }
            "desde" => {
                state.since = number(next()?)?;
                4
            }
            "intento" => {
                state.tried = number(next()?)?;
                8
            }
            "fallos" => {
                state.failures = u32::try_from(number(next()?)?).ok()?;
                16
            }
            "acierto" => {
                state.succeeded = number(next()?)?;
                32
            }
            "visto" => {
                state.seen = Seen {
                    epoch: u32::try_from(number(next()?)?).ok()?,
                    serial: number(next()?)?,
                    issued: number(next()?)?,
                    body: hex(next()?)?,
                    root: hex(next()?)?,
                };
                0
            }
            "ultima" => {
                state.latest = Some(Latest {
                    version: Version::parse(next()?)?,
                    windows_min: Version::parse(next()?)?,
                    published: number(next()?)?,
                    rollout_hours: u32::try_from(number(next()?)?).ok()?,
                    urgent: flag(next()?)?,
                    stopped: flag(next()?)?,
                });
                0
            }
            "sorteo" => {
                let version = Version::parse(next()?)?;
                state.draw = Some((version, u8::try_from(number(next()?)?).ok().filter(|&d| d < 100)?));
                0
            }
            "pedida" => {
                state.requested = Some(Version::parse(next()?)?);
                0
            }
            _ => return None,
        };
        if parts.next().is_some() || needed & bit != 0 {
            return None;
        }
        needed |= bit;
    }
    (needed == 63).then_some(state)
}
