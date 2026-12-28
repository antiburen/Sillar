//! Lo que se recuerda del cambio de version, en la carpeta del programa, y lo que se decide con ello.
//! Sin disco ni reloj.
//!
//! El formato es parte del contrato entre versiones: la anterior ha de leer lo que escribe la nueva
//! para poder volver. Solo se le anaden lineas (lo que no se conoce se salta); la primera no cambia.

use sillar_update::Version;

const HEADER: &str = "sillar-cambio 1";
/// Mas largo no es un estado nuestro.
pub(crate) const MAX_STATE: usize = 4096;
/// Versiones malas que se recuerdan.
const MAX_BAD: usize = 16;
/// Veces que se intenta una version que no pasa el ensayo, y lo que se espera entre una y otra.
pub const TRIALS: u32 = 3;
const DAY: u64 = 86_400;
/// Lo que se espera tras no poder cambiar (algo tenia abierto el programa).
const LATER: u64 = 3600;
/// Lo que se espera si el sistema no la dejo arrancar o no habia sitio: no es culpa suya, y puede
/// entrar cuando gane reputacion o haya sitio. Es tambien la mayor espera que hay.
const BLOCKED: u64 = 7 * DAY;

/// Por donde va el cambio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// La anterior ya esta copiada y la nueva va a ponerse en su sitio.
    Activating,
    /// La nueva esta puesta y se cuentan sus arranques.
    Trial,
    /// La anterior va a volver a su sitio.
    Returning,
}

const PHASES: [(Phase, &str); 4] = [(Phase::Idle, "nada"), (Phase::Activating, "activando"), (Phase::Trial, "probando"), (Phase::Returning, "volviendo")];

/// Un programa: su version y el SHA-256 del archivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Build {
    pub version: Version,
    pub sha256: [u8; 32],
}

/// Una version que no se pudo poner: cuantas veces fallo su ensayo y desde cuando se reintenta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failed {
    pub version: Version,
    pub times: u32,
    pub not_before: u64,
}

/// Lo que hay que contarle al usuario una vez.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Esta version no arrancaba bien y se ha vuelto a la anterior.
    Returned(Version),
    /// El sistema no dejo arrancar esta version.
    Blocked(Version),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub phase: Phase,
    pub new: Option<Build>,
    pub previous: Option<Build>,
    /// Cuando se puso la nueva o, volviendo, cuando se decidio volver.
    pub since: u64,
    /// Arranques seguidos sin llegar a estar bien.
    pub tries: u32,
    /// Arranques buenos desde que se puso.
    pub good: u32,
    /// Cuando se conto el ultimo arranque.
    pub counted: u64,
    /// Las que no se vuelven a poner.
    pub bad: Vec<Version>,
    pub failed: Option<Failed>,
    pub notice: Option<Notice>,
}

impl State {
    /// Si `version` se puede intentar poner ahora.
    pub fn may_try(&self, version: Version, now: u64) -> bool {
        !self.bad.contains(&version) && !self.postponed(version, now)
    }

    /// Si `version` ha de esperar.
    pub fn postponed(&self, version: Version, now: u64) -> bool {
        // Un reloj que se atrasa mucho no la deja fuera para siempre.
        self.failed.is_some_and(|f| f.version == version && now < f.not_before && f.not_before - now <= BLOCKED)
    }

    /// Murio, se colgo o el sistema no la dejo arrancar en el ensayo: a la tercera es mala.
    pub fn failed_trial(&mut self, version: Version, now: u64) {
        let times = self.failed.filter(|f| f.version == version).map_or(0, |f| f.times).saturating_add(1);
        self.failed = Some(Failed { version, times, not_before: now.saturating_add(DAY) });
        if times >= TRIALS {
            self.condemn(version);
        }
    }

    /// No se pudo cambiar; no es culpa de la version.
    pub fn postpone(&mut self, version: Version, now: u64) {
        let times = self.failed.filter(|f| f.version == version).map_or(0, |f| f.times);
        self.failed = Some(Failed { version, times, not_before: now.saturating_add(LATER) });
    }

    /// El sistema no la dejo arrancar o no habia sitio: no cuenta contra ella.
    pub fn blocked(&mut self, version: Version, now: u64) {
        let times = self.failed.filter(|f| f.version == version).map_or(0, |f| f.times);
        self.failed = Some(Failed { version, times, not_before: now.saturating_add(BLOCKED) });
    }

    /// El que activaba no llego a decir como acabo (murio, o se apago el equipo). No se sabe si es culpa
    /// de la version: espera como al no poder cambiar, pero cuenta, y a la tercera es mala.
    pub fn interrupted(&mut self, version: Version, now: u64) {
        let times = self.failed.filter(|f| f.version == version).map_or(0, |f| f.times).saturating_add(1);
        self.failed = Some(Failed { version, times, not_before: now.saturating_add(LATER) });
        if times >= TRIALS {
            self.condemn(version);
        }
    }

    /// No se vuelve a poner.
    pub fn condemn(&mut self, version: Version) {
        if !self.bad.contains(&version) {
            self.bad.push(version);
        }
        let extra = self.bad.len().saturating_sub(MAX_BAD);
        self.bad.drain(..extra);
    }

    /// La nueva esta en su sitio: empiezan a contar sus arranques.
    pub(crate) fn on_trial(&mut self, now: u64) {
        (self.phase, self.since, self.tries, self.good, self.counted, self.failed) = (Phase::Trial, now, 0, 0, 0, None);
        self.notice = None;
    }

    /// Nada en marcha: lo malo, lo fallido y lo que haya que contar se conservan.
    pub fn settle(&mut self) {
        *self = State { bad: std::mem::take(&mut self.bad), failed: self.failed, notice: self.notice, ..State::default() };
    }

    /// Como [`State::settle`], pero se sigue sabiendo cual es la anterior: si la que se queda puesta
    /// esta rota, la que venga despues ha de volver a esa y no a la rota.
    pub fn abandon(&mut self) {
        let previous = self.previous;
        self.settle();
        self.previous = previous;
    }

    pub fn encode(&self) -> String {
        let phase = PHASES.iter().find(|p| p.0 == self.phase).map_or("nada", |p| p.1);
        let mut out = format!("{HEADER}\nfase {phase}\ndesde {}\narranques {}\nbuenos {}\n", self.since, self.tries, self.good);
        for (name, build) in [("nueva", self.new), ("anterior", self.previous)] {
            if let Some(b) = build {
                let hex: String = b.sha256.iter().map(|x| format!("{x:02x}")).collect();
                out.push_str(&format!("{name} {} {hex}\n", b.version));
            }
        }
        for version in &self.bad {
            out.push_str(&format!("mala {version}\n"));
        }
        if self.counted != 0 {
            out.push_str(&format!("contado {}\n", self.counted));
        }
        if let Some(f) = self.failed {
            out.push_str(&format!("fallo {} {} {}\n", f.version, f.times, f.not_before));
        }
        match self.notice {
            Some(Notice::Returned(v)) => out.push_str(&format!("aviso vuelta {v}\n")),
            Some(Notice::Blocked(v)) => out.push_str(&format!("aviso bloqueada {v}\n")),
            None => {}
        }
        out
    }

    /// `None` si no es un estado nuestro o esta a medias.
    pub fn decode(data: &[u8]) -> Option<State> {
        let text = std::str::from_utf8(data).ok().filter(|t| t.len() <= MAX_STATE)?;
        let mut lines = text.strip_suffix('\n')?.split('\n');
        if lines.next()? != HEADER {
            return None;
        }
        let mut state = State::default();
        for line in lines {
            let parts: Vec<&str> = line.split(' ').collect();
            match parts[..] {
                ["fase", p] => state.phase = PHASES.iter().find(|x| x.1 == p)?.0,
                ["desde", n] => state.since = n.parse().ok()?,
                ["arranques", n] => state.tries = n.parse().ok()?,
                ["buenos", n] => state.good = n.parse().ok()?,
                ["contado", n] => state.counted = n.parse().ok()?,
                ["nueva", v, h] => state.new = Some(build(v, h)?),
                ["anterior", v, h] => state.previous = Some(build(v, h)?),
                ["mala", v] => state.condemn(Version::parse(v)?),
                ["aviso", "vuelta", v] => state.notice = Some(Notice::Returned(Version::parse(v)?)),
                ["aviso", "bloqueada", v] => state.notice = Some(Notice::Blocked(Version::parse(v)?)),
                ["fallo", v, times, when] => {
                    state.failed = Some(Failed { version: Version::parse(v)?, times: times.parse().ok()?, not_before: when.parse().ok()? });
                }
                _ => {}
            }
        }
        Some(state)
    }
}

fn build(version: &str, hex: &str) -> Option<Build> {
    let mut sha256 = [0; 32];
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (i, byte) in sha256.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(Build { version: Version::parse(version)?, sha256 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn ida_y_vuelta_y_lo_desconocido_se_salta() {
        let state = State {
            phase: Phase::Trial,
            new: Some(Build { version: v("0.2.0"), sha256: [0xab; 32] }),
            previous: Some(Build { version: v("0.1.0"), sha256: [1; 32] }),
            since: 7,
            tries: 2,
            good: 1,
            counted: 8,
            bad: vec![v("0.1.5")],
            failed: Some(Failed { version: v("0.3.0"), times: 2, not_before: 99 }),
            notice: Some(Notice::Returned(v("0.2.5"))),
        };
        let text = state.encode();
        assert_eq!(State::decode(text.as_bytes()), Some(state.clone()));
        let later = format!("{text}de-una-version-posterior 1 2 3\n");
        assert_eq!(State::decode(later.as_bytes()), Some(state));
        for broken in ["", "sillar-cambio 2\n", "sillar-cambio 1\nfase otra\n", &text[..text.len() - 1], "sillar-cambio 1\nnueva 0.2.0 ab\n"] {
            assert_eq!(State::decode(broken.as_bytes()), None, "{broken:?}");
        }
    }

    #[test]
    fn a_la_tercera_es_mala_y_no_poder_cambiar_no_cuenta() {
        let (mut state, version) = (State::default(), v("0.2.0"));
        state.postpone(version, 1000);
        assert!(!state.may_try(version, 1000) && state.may_try(version, 1000 + LATER) && state.may_try(v("0.3.0"), 1000));
        for n in 0..TRIALS {
            let now = 10 * DAY * u64::from(n + 1);
            assert!(state.may_try(version, now), "{n}");
            state.failed_trial(version, now);
            assert!(!state.may_try(version, now + 1));
        }
        assert!(!state.may_try(version, 1000 * DAY));
        assert_eq!(state.bad, [version]);
    }

    #[test]
    fn bloqueada_o_sin_sitio_espera_siete_dias_y_nunca_es_mala() {
        let (mut state, version) = (State::default(), v("0.2.0"));
        for n in 0..2 * u64::from(TRIALS) {
            let now = 10 * DAY * (n + 1);
            assert!(state.may_try(version, now), "{n}");
            state.blocked(version, now);
            assert!(!state.may_try(version, now + 7 * DAY - 1) && state.may_try(version, now + 7 * DAY));
        }
        assert!(state.bad.is_empty());
    }

    #[test]
    fn un_reloj_atrasado_no_la_deja_fuera_y_las_malas_tienen_tope() {
        let mut state = State::default();
        state.postpone(v("0.2.0"), 100 * DAY);
        assert!(state.may_try(v("0.2.0"), DAY));
        for n in 0..40 {
            state.condemn(Version { major: 1, minor: n, patch: 0 });
        }
        assert_eq!(state.bad.len(), MAX_BAD);
        assert!(!state.may_try(v("1.39.0"), 0));
        assert!(state.encode().len() < MAX_STATE);
    }
}
