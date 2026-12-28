//! La descarga de una version nueva, sin red ni disco: que artefacto se quiere, que restos sobran,
//! lo que se apunta para reanudarla y lo que se admite de la respuesta.

use crate::check::offer;
use crate::manifest::Artifact;
use crate::signed::{Trust, hex, to_hex, verify};
use crate::state::State;
use crate::version::{Version, number};
use crate::{STABLE, WINDOWS_X64};

/// Descargas que acaban mal (tamano o resumen) que se admiten en un dia.
pub const BAD_PER_DAY: u32 = 2;
/// Mas largo no es un apunte nuestro.
pub const MAX_RECORD: usize = 1024;
/// El principio de la primera linea del apunte.
const HEADER: &str = "sillar-descarga 1";
const MAX_ETAG: usize = 256;

/// Lo que hay que tener descargado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub version: Version,
    pub artifact: Artifact,
}

/// El artefacto de la version que se ofrece, si el manifiesto firmado que se guardo sigue valiendo.
/// Se vuelve a verificar entero: nada de lo guardado se da por bueno.
pub fn wanted(signed: &[u8], trust: &Trust, state: &State, current: Version, os: Version, now: u64) -> Option<Wanted> {
    let version = offer(state, current, os, now)?.version;
    let m = verify(signed, trust, STABLE, WINDOWS_X64, &state.seen, now).ok()?.manifest;
    if m.stopped || m.version != version {
        return None;
    }
    let artifact = m.artifacts.into_iter().find(|a| a.platform == WINDOWS_X64)?;
    Some(Wanted { version, artifact })
}

/// Si lo descargado de `version` sigue sirviendo: es la ultima anunciada, sin retirar y mas nueva
/// que este programa. No depende de que el manifiesto no haya caducado.
pub fn keeps(state: &State, current: Version, version: Version) -> bool {
    state.latest.is_some_and(|l| l.version == version && !l.stopped && version > current)
}

/// Lo que ha de haber libre antes de empezar.
pub fn space_needed(size: u64) -> u64 {
    size.saturating_mul(3).saturating_add(200 << 20)
}

/// Si `etag` sirve para `If-Range`: fuerte, entre comillas y sin nada raro.
pub fn strong_etag(etag: &str) -> Option<&str> {
    let inner = etag.strip_prefix('"')?.strip_suffix('"')?;
    (etag.len() <= MAX_ETAG && inner.bytes().all(|b| b.is_ascii_graphic() && b != b'"')).then_some(etag)
}

/// Si el `Content-Range` de un 206 es justo lo que se pidio: de `offset` al final de `size`.
pub fn is_rest(content_range: &str, offset: u64, size: u64) -> bool {
    offset < size && content_range == format!("bytes {offset}-{}/{size}", size - 1)
}

/// Lo apuntado de la descarga en curso.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    /// El resumen del artefacto al que pertenece lo de abajo.
    pub sha256: [u8; 32],
    /// El validador de lo que hay a medias.
    pub etag: Option<String>,
    /// El dia (desde 1970) de los fallos apuntados.
    pub day: u64,
    pub bad: u32,
}

impl Record {
    /// El apunte de `sha256`: el de `data` si es suyo, o uno en blanco.
    pub fn of(data: &[u8], sha256: [u8; 32]) -> Record {
        Record::decode(data).filter(|r| r.sha256 == sha256).unwrap_or(Record { sha256, ..Record::default() })
    }

    /// Si hoy ya no se intenta mas.
    pub fn spent(&self, day: u64) -> bool {
        self.day == day && self.bad >= BAD_PER_DAY
    }

    /// Una descarga que ha acabado mal.
    pub fn failed(&mut self, day: u64) {
        if self.day != day {
            (self.day, self.bad) = (day, 0);
        }
        self.bad = self.bad.saturating_add(1);
        self.etag = None;
    }

    pub fn encode(&self) -> String {
        let mut out = format!("{HEADER}\nresumen {}\ndia {} {}\n", to_hex(&self.sha256), self.day, self.bad);
        if let Some(etag) = &self.etag {
            out.push_str(&format!("etag {etag}\n"));
        }
        out
    }

    fn decode(data: &[u8]) -> Option<Record> {
        let text = std::str::from_utf8(data).ok().filter(|t| t.len() <= MAX_RECORD)?;
        let mut lines = text.strip_suffix('\n')?.split('\n');
        if lines.next()? != HEADER {
            return None;
        }
        let sha256 = hex(lines.next()?.strip_prefix("resumen ")?)?;
        let (day, bad) = lines.next()?.strip_prefix("dia ")?.split_once(' ')?;
        let mut record = Record { sha256, etag: None, day: number(day)?, bad: u32::try_from(number(bad)?).ok()? };
        if let Some(line) = lines.next() {
            record.etag = Some(strong_etag(line.strip_prefix("etag ")?)?.to_string());
        }
        lines.next().is_none().then_some(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Latest;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn el_apunte_va_y_vuelve_y_lo_raro_no_cuenta() {
        let mut r = Record { sha256: [3; 32], etag: Some("\"0x8D\"".into()), day: 20_000, bad: 1 };
        assert_eq!(Record::of(r.encode().as_bytes(), [3; 32]), r);
        // De otro artefacto, cortado o con lineas de mas: en blanco.
        let blank = Record { sha256: [4; 32], ..Record::default() };
        assert_eq!(Record::of(r.encode().as_bytes(), [4; 32]), blank);
        for data in [&r.encode()[..30], &format!("{}mas 1\n", r.encode()), "", &"x\n".repeat(2000)] {
            assert_eq!(Record::of(data.as_bytes(), [4; 32]), blank, "{data:?}");
        }
        assert!(!r.spent(20_000));
        r.failed(20_000);
        assert_eq!((r.spent(20_000), r.spent(20_001), r.etag.as_deref()), (true, false, None));
        r.failed(20_001);
        assert_eq!((r.bad, r.spent(20_001)), (1, false));
    }

    #[test]
    fn lo_que_se_admite_de_la_respuesta() {
        assert_eq!(strong_etag("\"abc\""), Some("\"abc\""));
        for weak in ["W/\"abc\"", "abc", "\"a b\"", "\"a\"b\"", "\"a\r\n\"", "\"", &format!("\"{}\"", "a".repeat(300))] {
            assert_eq!(strong_etag(weak), None, "{weak:?}");
        }
        assert!(is_rest("bytes 10-99/100", 10, 100));
        for wrong in ["bytes 0-99/100", "bytes 10-98/100", "bytes 10-99/101", "bytes 10-99/*", "bytes=10-99/100", "bytes 10-99/100 "] {
            assert!(!is_rest(wrong, 10, 100), "{wrong}");
        }
        assert!(!is_rest("bytes 100-99/100", 100, 100));
        assert_eq!(space_needed(10 << 20), (30 + 200) << 20);
        assert_eq!(space_needed(u64::MAX), u64::MAX);
    }

    #[test]
    fn solo_se_guarda_lo_de_la_ultima_anunciada() {
        let latest = Latest { version: v("2.0.0"), windows_min: v("10.0.0"), published: 0, rollout_hours: 0, urgent: false, stopped: false };
        let state = State { latest: Some(latest), ..State::default() };
        assert!(keeps(&state, v("1.0.0"), v("2.0.0")));
        assert!(!keeps(&state, v("1.0.0"), v("1.5.0")));
        assert!(!keeps(&state, v("2.0.0"), v("2.0.0")));
        assert!(!keeps(&State::default(), v("1.0.0"), v("2.0.0")));
        let stopped = State { latest: Some(Latest { stopped: true, ..latest }), ..State::default() };
        assert!(!keeps(&stopped, v("1.0.0"), v("2.0.0")));
    }
}
