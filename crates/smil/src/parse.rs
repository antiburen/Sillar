//! Lectura de los atributos de una animacion. Lo que no se entiende se descarta: nunca hay numeros
//! infinitos ni `NaN` en lo leido.

use crate::limits::{MAX_INSTANCES, MAX_SECONDS, MAX_VALUE_LEN, MAX_VALUES};
use crate::{CalcMode, Restart};

/// Un numero finito sin signo ni unidad.
fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    if !s.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Un valor de reloj en segundos: `hh:mm:ss`, `mm:ss` o un numero con `h`, `min`, `s` o `ms`.
pub(crate) fn clock(s: &str) -> Option<f64> {
    let s = s.trim();
    let seconds = if s.contains(':') {
        let parts: Vec<&str> = s.splitn(4, ':').collect();
        let (hours, m, sec) = match parts[..] {
            [h, m, sec] => (number(h)?, number(m)?, number(sec)?),
            [m, sec] => (0.0, number(m)?, number(sec)?),
            _ => return None,
        };
        if m >= 60.0 || sec >= 60.0 {
            return None;
        }
        hours * 3600.0 + m * 60.0 + sec
    } else {
        let (digits, scale) = [("min", 60.0), ("ms", 0.001), ("h", 3600.0), ("s", 1.0)]
            .iter()
            .find_map(|(unit, scale)| s.strip_suffix(unit).map(|d| (d, *scale)))
            .unwrap_or((s, 1.0));
        number(digits)? * scale
    };
    Some(seconds.min(MAX_SECONDS))
}

/// Un desplazamiento: un valor de reloj con signo opcional.
fn offset(s: &str) -> Option<f64> {
    let s = s.trim();
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'+') => (1.0, &s[1..]),
        Some(b'-') => (-1.0, &s[1..]),
        _ => (1.0, s),
    };
    clock(rest).map(|v| sign * v)
}

/// Un elemento de `begin` o `end`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Trigger {
    At(f64),
    /// El principio o el final (`end`) de la animacion con este `id`.
    Sync {
        id: String,
        end: bool,
        offset: f64,
    },
}

/// Las listas `begin` y `end`. Los eventos, las teclas, `repeat()` e `indefinite` no dan instantes.
pub(crate) fn triggers(s: &str) -> Vec<Trigger> {
    if s.len() > MAX_VALUE_LEN {
        return Vec::new();
    }
    s.split(';').take(MAX_INSTANCES).filter_map(trigger).collect()
}

fn trigger(s: &str) -> Option<Trigger> {
    let s = s.trim();
    if s.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | ':')) {
        return offset(s).map(Trigger::At);
    }
    // `id.begin` o `id.end`, con desplazamiento; el `id` puede llevar puntos y guiones.
    [(".begin", false), (".end", true)].iter().find_map(|&(word, end)| {
        let at = s.rfind(word)?;
        let (id, rest) = (&s[..at], s[at + word.len()..].trim());
        let offset = match rest.as_bytes().first() {
            None => 0.0,
            Some(b'+' | b'-') => offset(&rest.replace(char::is_whitespace, ""))?,
            Some(_) => return None,
        };
        (!id.is_empty()).then(|| Trigger::Sync { id: id.replace('\\', ""), end, offset })
    })
}

/// `dur`: segundos, o nada si no acaba (`indefinite`, `media` o algo que no vale).
pub(crate) fn duration(s: &str) -> Option<f64> {
    clock(s).filter(|&v| v > 0.0)
}

/// `repeatCount`: veces (infinitas con `indefinite`).
pub(crate) fn repeat_count(s: &str) -> Option<f64> {
    if s.trim() == "indefinite" {
        return Some(f64::INFINITY);
    }
    number(s).filter(|&v| v > 0.0).map(|v| v.min(1e12))
}

/// `repeatDur`: segundos (sin fin con `indefinite`).
pub(crate) fn repeat_dur(s: &str) -> Option<f64> {
    if s.trim() == "indefinite" {
        return Some(f64::INFINITY);
    }
    clock(s).filter(|&v| v > 0.0)
}

pub(crate) fn restart(s: &str) -> Restart {
    match s.trim() {
        "never" => Restart::Never,
        "whenNotActive" => Restart::WhenNotActive,
        _ => Restart::Always,
    }
}

pub(crate) fn calc_mode(s: &str) -> CalcMode {
    match s.trim() {
        "discrete" => CalcMode::Discrete,
        "paced" => CalcMode::Paced,
        "spline" => CalcMode::Spline,
        _ => CalcMode::Linear,
    }
}

/// Un valor suelto, con tope de longitud.
pub(crate) fn value(s: &str) -> Option<String> {
    (s.len() <= MAX_VALUE_LEN).then(|| s.trim().to_string())
}

/// `values`: separados por `;`; uno vacio al final no cuenta.
pub(crate) fn values(s: &str) -> Option<Vec<String>> {
    if s.len() > MAX_VALUE_LEN {
        return None;
    }
    let mut out: Vec<String> = s.split(';').take(MAX_VALUES + 2).map(|v| v.trim().to_string()).collect();
    if out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    (!out.is_empty() && out.len() <= MAX_VALUES).then_some(out)
}

/// `keyTimes`: de 0 en adelante, sin bajar, hasta 1 como mucho.
pub(crate) fn key_times(s: &str) -> Option<Vec<f64>> {
    let list = s.split(';').map(str::trim).filter(|v| !v.is_empty());
    let out: Vec<f64> = list.take(MAX_VALUES + 1).map(number).collect::<Option<_>>()?;
    let ordered = out.windows(2).all(|w| w[0] <= w[1]);
    (out.first() == Some(&0.0) && ordered && out.iter().all(|&v| v <= 1.0) && out.len() <= MAX_VALUES).then_some(out)
}

/// `keySplines`: cuatro numeros entre 0 y 1 por tramo.
pub(crate) fn key_splines(s: &str) -> Option<Vec<[f64; 4]>> {
    let list = s.split(';').map(str::trim).filter(|v| !v.is_empty());
    list.take(MAX_VALUES)
        .map(|one| {
            let parts = one.split([' ', ',', '\t', '\n', '\r']).filter(|v| !v.is_empty()).take(5);
            let four: [f64; 4] = parts.map(number).collect::<Option<Vec<f64>>>()?.try_into().ok()?;
            four.iter().all(|&v| v <= 1.0).then_some(four)
        })
        .collect()
}
