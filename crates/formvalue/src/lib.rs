//! Los valores de los campos numericos y de fecha y hora como los define HTML: como se leen y se
//! escriben, sus limites (`min`, `max`, `step`) y como los dice cada idioma. Es el unico sitio
//! de estas reglas: las usan los formularios del motor y los de los scripts. Se comporta como
//! Chrome.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod autofill;
mod style;
pub use style::{Part, Piece, Style};

/// Año mayor que admite una fecha (el de ECMAScript).
pub const MAX_YEAR: u32 = 275_760;
const DAY_MS: f64 = 86_400_000.0;
/// El ultimo instante que puede guardar un `Date`, en milisegundos.
const MAX_MS: f64 = 8.64e15;
/// Lunes de la semana 1970-W01: desde el cuentan los pasos de un campo de semana.
const FIRST_WEEK_MS: f64 = -259_200_000.0;

/// Los campos de fecha y hora.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MomentType {
    Date,
    Month,
    Week,
    Time,
    DateTime,
}

impl MomentType {
    /// El del atributo `type`, ya en minusculas.
    pub fn of(ty: &str) -> Option<MomentType> {
        Some(match ty {
            "date" => MomentType::Date,
            "month" => MomentType::Month,
            "week" => MomentType::Week,
            "time" => MomentType::Time,
            "datetime-local" => MomentType::DateTime,
            _ => return None,
        })
    }
}

/// Los campos cuyo valor es un numero y admiten `min`, `max` y `step`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Number,
    Range,
    Moment(MomentType),
}

impl Kind {
    pub fn of(ty: &str) -> Option<Kind> {
        match ty {
            "number" => Some(Kind::Number),
            "range" => Some(Kind::Range),
            _ => MomentType::of(ty).map(Kind::Moment),
        }
    }
}

// --- Calendario ---

pub fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => 29,
        2 => 28,
        _ => 31,
    }
}

/// Semanas ISO que tiene un año: 53 si empieza en jueves, o en miercoles y es bisiesto.
pub fn weeks_in(year: u32) -> u32 {
    let start = |y: u64| (y + y / 4 - y / 100 + y / 400) % 7;
    let y = u64::from(year);
    if start(y) == 4 || start(y.saturating_sub(1)) == 3 { 53 } else { 52 }
}

/// Dias desde 1970-01-01 (calendario gregoriano).
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (i64::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// El año, mes y dia de `days` dias despues de 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// El lunes de la semana ISO, en dias desde 1970.
fn week_start(year: u32, week: u32) -> i64 {
    let jan4 = days_from_civil(i64::from(year), 1, 4);
    let weekday = (jan4 + 3).rem_euclid(7);
    jan4 - weekday + i64::from(week - 1) * 7
}

// --- Lectura ---

fn digits(s: &str, len: std::ops::RangeInclusive<usize>) -> Option<u32> {
    (len.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

fn year(s: &str) -> Option<u32> {
    let s = if s.len() >= 4 { s.trim_start_matches('0') } else { return None };
    digits(s, 1..=6).filter(|y| (1..=MAX_YEAR).contains(y))
}

/// `aaaa-mm-dd`, hasta el ultimo dia que admite un `Date` (275760-09-13).
pub fn read_date(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.split('-');
    let (y, m, d) = (year(it.next()?)?, it.next()?, it.next()?);
    let m = digits(m, 2..=2).filter(|m| (1..=12).contains(m))?;
    let d = digits(d, 2..=2).filter(|d| (1..=days_in_month(y, m)).contains(d))?;
    (it.next().is_none() && (y, m, d) <= (MAX_YEAR, 9, 13)).then_some((y, m, d))
}

pub fn read_month(s: &str) -> Option<(u32, u32)> {
    let (y, m) = s.split_once('-')?;
    let (y, m) = (year(y)?, digits(m, 2..=2).filter(|m| (1..=12).contains(m))?);
    ((y, m) <= (MAX_YEAR, 9)).then_some((y, m))
}

pub fn read_week(s: &str) -> Option<(u32, u32)> {
    let (y, w) = s.split_once("-W")?;
    let y = year(y)?;
    let w = digits(w, 2..=2).filter(|w| (1..=weeks_in(y)).contains(w))?;
    ((y, w) <= (MAX_YEAR, 37)).then_some((y, w))
}

/// Una hora leida: los segundos pueden faltar, y los milisegundos con ellos.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Time<'a> {
    pub hour: u32,
    pub minute: u32,
    pub second: Option<u32>,
    /// Las cifras de la fraccion de segundo, tal como venian.
    pub fraction: &'a str,
}

impl Time<'_> {
    fn ms(&self) -> f64 {
        let fraction = digits(self.fraction, 1..=3).map_or(0, |v| v * 10u32.pow(3 - self.fraction.len() as u32));
        f64::from((self.hour * 3600 + self.minute * 60 + self.second.unwrap_or(0)) * 1000 + fraction)
    }
}

/// `hh:mm`, `hh:mm:ss` o `hh:mm:ss.fff`.
pub fn read_time(s: &str) -> Option<Time<'_>> {
    let (h, rest) = s.split_once(':')?;
    let hour = digits(h, 2..=2).filter(|h| *h < 24)?;
    let (m, s) = match rest.split_once(':') {
        Some((m, s)) => (m, Some(s)),
        None => (rest, None),
    };
    let minute = digits(m, 2..=2).filter(|m| *m < 60)?;
    let (second, fraction) = match s {
        None => (None, ""),
        Some(s) => {
            let (s, fraction) = match s.split_once('.') {
                Some((s, f)) => {
                    digits(f, 1..=3)?;
                    (s, f)
                }
                None => (s, ""),
            };
            (Some(digits(s, 2..=2).filter(|s| *s < 60)?), fraction)
        }
    };
    Some(Time { hour, minute, second, fraction })
}

/// El numero que vale `value` en un campo de este tipo (milisegundos para fechas y horas, meses
/// desde 1970 para un mes).
pub fn number(kind: Kind, value: &str) -> Option<f64> {
    let day = |y: u32, m: u32, d: u32| days_from_civil(i64::from(y), m, d) as f64 * DAY_MS;
    let date = |s: &str| read_date(s).map(|(y, m, d)| day(y, m, d));
    match kind {
        Kind::Number | Kind::Range => value.parse::<f64>().ok().filter(|x| x.is_finite()),
        Kind::Moment(MomentType::Date) => date(value),
        Kind::Moment(MomentType::Month) => read_month(value).map(|(y, m)| f64::from((y as i32 - 1970) * 12 + m as i32 - 1)),
        Kind::Moment(MomentType::Week) => read_week(value).map(|(y, w)| week_start(y, w) as f64 * DAY_MS),
        Kind::Moment(MomentType::Time) => read_time(value).map(|t| t.ms()),
        Kind::Moment(MomentType::DateTime) => {
            let (d, t) = value.split_once(['T', ' '])?;
            Some(date(d)? + read_time(t)?.ms()).filter(|ms| *ms <= MAX_MS)
        }
    }
}

/// Un «valid floating-point number» de HTML: lo unico que vale como `value` de un `number` o un
/// `range`. No admite `+5`, `1.`, `1.e5` (Chrome si), espacios ni infinitos.
pub fn valid_float(s: &str) -> bool {
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
    let rest = s.strip_prefix('-').unwrap_or(s);
    let (mantissa, exponent) = rest.split_once(['e', 'E']).map_or((rest, None), |(m, e)| (m, Some(e)));
    let mantissa_ok = match mantissa.split_once('.') {
        Some((whole, fraction)) => (whole.is_empty() || digits(whole)) && digits(fraction),
        None => digits(mantissa),
    };
    let exponent_ok = exponent.is_none_or(|e| digits(e.strip_prefix(['+', '-']).unwrap_or(e)));
    mantissa_ok && exponent_ok && s.parse::<f64>().is_ok_and(f64::is_finite)
}

// --- Escritura ---

/// La hora de `ms` milisegundos desde medianoche, sin los segundos que sobran.
fn clock(ms: i64) -> String {
    let mut out = format!("{:02}:{:02}", ms / 3_600_000, (ms / 60_000) % 60);
    let (s, fraction) = ((ms / 1000) % 60, ms % 1000);
    if fraction != 0 {
        out.push_str(&format!(":{s:02}.{fraction:03}"));
    } else if s != 0 {
        out.push_str(&format!(":{s:02}"));
    }
    out
}

/// El valor de un campo de fecha u hora que vale `x`; `None` si no cabe en el calendario. Las
/// horas dan la vuelta a medianoche.
pub fn format(ty: MomentType, x: f64) -> Option<String> {
    if !x.is_finite() || x.abs() > MAX_MS {
        return None;
    }
    let x = x.floor() as i64;
    let (days, rest) = (x.div_euclid(86_400_000), x.rem_euclid(86_400_000));
    let valid = |y: i64| (1..=i64::from(MAX_YEAR)).contains(&y);
    let date = |days: i64| {
        let (y, m, d) = civil_from_days(days);
        valid(y).then(|| format!("{y:04}-{m:02}-{d:02}"))
    };
    let out = match ty {
        MomentType::Time => clock(rest),
        MomentType::Date => date(days)?,
        MomentType::DateTime => format!("{}T{}", date(days)?, clock(rest)),
        MomentType::Month => {
            let y = 1970 + x.div_euclid(12);
            valid(y).then(|| format!("{y:04}-{:02}", x.rem_euclid(12) + 1))?
        }
        MomentType::Week => {
            let weekday = (days + 3).rem_euclid(7);
            let thursday = days - weekday + 3;
            let (y, _, _) = civil_from_days(thursday);
            let week = (thursday - days_from_civil(y, 1, 1)) / 7 + 1;
            valid(y).then(|| format!("{y:04}-W{week:02}"))?
        }
    };
    number(Kind::Moment(ty), &out).map(|_| out)
}

/// El valor saneado (HTML): el que es valido para el tipo, o `None`. El de fecha y hora local se
/// deja en su forma mas corta.
pub fn sanitize(ty: MomentType, value: &str) -> Option<String> {
    number(Kind::Moment(ty), value)?;
    if ty != MomentType::DateTime {
        return Some(value.to_string());
    }
    let (date, time) = value.split_once(['T', ' '])?;
    let t = read_time(time)?;
    let mut out = format!("{date}T{:02}:{:02}", t.hour, t.minute);
    let fraction = t.fraction.trim_end_matches('0');
    if t.second.is_some_and(|s| s != 0) || !fraction.is_empty() {
        out.push_str(&format!(":{:02}", t.second.unwrap_or(0)));
        if !fraction.is_empty() {
            out.push('.');
            out.push_str(fraction);
        }
    }
    Some(out)
}

// --- Limites ---

/// `min`, `max` y `step` de un campo, en las unidades de [`number`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limits {
    pub kind: Kind,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// `None` con `step=any`.
    pub step: Option<f64>,
    /// Desde donde se cuentan los pasos: `min`, el atributo `value` o el origen del tipo.
    pub base: f64,
}

/// Lo que se perdona a un multiplo del paso por los decimales binarios.
fn aligned(k: f64) -> bool {
    (k - k.round()).abs() <= 1e-9 * k.abs().max(1.0)
}

impl Limits {
    /// Con los atributos del elemento.
    pub fn new(kind: Kind, min: Option<&str>, max: Option<&str>, step: Option<&str>, value: Option<&str>) -> Limits {
        let read = |s: &str| number(kind, s.trim_matches(|c: char| c.is_ascii_whitespace()));
        let (min, max) = (min.and_then(read), max.and_then(read));
        let (default, scale) = match kind {
            Kind::Number | Kind::Range | Kind::Moment(MomentType::Month) => (1.0, 1.0),
            Kind::Moment(MomentType::Date) => (1.0, DAY_MS),
            Kind::Moment(MomentType::Week) => (1.0, 7.0 * DAY_MS),
            Kind::Moment(MomentType::Time | MomentType::DateTime) => (60.0, 1000.0),
        };
        let any = step.is_some_and(|s| s.eq_ignore_ascii_case("any"));
        let step = (!any).then(|| {
            let mut s = step.and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| *s > 0.0 && s.is_finite()).unwrap_or(default);
            // Dias, semanas y meses van enteros.
            if matches!(kind, Kind::Moment(MomentType::Date | MomentType::Week | MomentType::Month)) {
                s = s.round().max(1.0);
            }
            s * scale
        });
        let origin = if kind == Kind::Moment(MomentType::Week) { FIRST_WEEK_MS } else { 0.0 };
        let base = min.or_else(|| value.and_then(read)).unwrap_or(origin);
        Limits { kind, min, max, step, base }
    }

    /// Un campo de hora con `min` despues de `max`: vale lo que pasa por medianoche.
    pub fn reversed(&self) -> bool {
        self.kind == Kind::Moment(MomentType::Time) && self.min.zip(self.max).is_some_and(|(a, b)| a > b)
    }

    /// `x` cae fuera de un rango que da la vuelta.
    fn between(&self, x: f64) -> bool {
        self.min.zip(self.max).is_some_and(|(min, max)| x > max && x < min)
    }

    pub fn underflow(&self, x: f64) -> bool {
        if self.reversed() { self.between(x) } else { self.min.is_some_and(|m| x < m) }
    }

    pub fn overflow(&self, x: f64) -> bool {
        if self.reversed() { self.between(x) } else { self.max.is_some_and(|m| x > m) }
    }

    pub fn step_mismatch(&self, x: f64) -> bool {
        self.step.is_some_and(|s| !aligned((x - self.base) / s))
    }

    /// Los valores validos mas cercanos a `x`, por debajo y por encima.
    pub fn nearest(&self, x: f64) -> (Option<f64>, Option<f64>) {
        let Some(s) = self.step else { return (None, None) };
        let below = self.base + ((x - self.base) / s).floor() * s;
        let inside = |v: &f64| !self.underflow(*v) && !self.overflow(*v);
        (Some(below).filter(inside), Some(below + s).filter(inside))
    }

    /// Los decimales binarios no asoman: `v` con las cifras del paso, la base o el valor.
    fn rounded(&self, v: f64, value: f64) -> f64 {
        let decimals = |x: f64| x.to_string().split_once('.').map_or(0, |(_, d)| d.len());
        let places = self.step.map_or(0, decimals).max(decimals(self.base)).max(decimals(value));
        let scale = 10f64.powi(places.min(15) as i32);
        let out = (v * scale).round() / scale;
        if out.is_finite() { out } else { v }
    }

    /// El valor tras `stepUp(n)` (`up`) o `stepDown(n)` desde `current`; `None` si no cambia.
    /// Sin valor se parte de cero. Requiere que haya paso.
    pub fn stepped(&self, current: Option<f64>, n: f64, up: bool) -> Option<f64> {
        let s = self.step?;
        let time = self.kind == Kind::Moment(MomentType::Time);
        let min = self.min.or(time.then_some(0.0));
        let max = self.max.or(time.then_some(DAY_MS - 1.0));
        if n == 0.0 || min.zip(max).is_some_and(|(a, b)| a > b) {
            return None;
        }
        let at = |k: f64| self.base + k * s;
        let steps = |v: f64| (v - self.base) / s;
        let before = current.unwrap_or(0.0);
        let k = steps(before);
        let mut v = if aligned(k) {
            before + if up { n * s } else { -n * s }
        } else if up {
            at(k.ceil())
        } else {
            at(k.floor())
        };
        let down_to = |m: f64| {
            let k = steps(m);
            at(if aligned(k) { k.round() } else { k.floor() })
        };
        let up_to = |m: f64| {
            let k = steps(m);
            at(if aligned(k) { k.round() } else { k.ceil() })
        };
        if let Some(m) = min.filter(|m| v < *m) {
            v = up_to(m);
        }
        if let Some(m) = max.filter(|m| v > *m) {
            v = down_to(m);
        }
        if matches!(self.kind, Kind::Number | Kind::Range) {
            v = self.rounded(v, before);
        }
        let out = max.is_some_and(|m| v > m) || min.is_some_and(|m| v < m);
        // Con un valor escrito no se va en sentido contrario; sin el, si (un `min` positivo).
        let backwards = current.is_some() && if up { v < before } else { v > before };
        (!out && !backwards).then_some(v)
    }
}

/// Un numero como se dice en una frase.
fn said(x: f64, style: &Style) -> String {
    let s = if x == 0.0 { "0".to_string() } else { x.to_string() };
    if style.spanish { s.replace('.', ",") } else { s }
}

/// Por que un valor que vale `x` se sale de los limites de su campo, con las palabras de Chrome;
/// `None` si no se sale.
pub fn range_message(limits: &Limits, x: f64, style: &Style) -> Option<String> {
    let say = |v: f64| match limits.kind {
        Kind::Moment(ty) => format(ty, v).map_or_else(String::new, |v| style.describe(ty, &v)),
        Kind::Number | Kind::Range => said(v, style),
    };
    let numeric = !matches!(limits.kind, Kind::Moment(_));
    let (under, over) = (limits.underflow(x), limits.overflow(x));
    if (under || over) && numeric {
        return Some(match (under, limits.min, limits.max) {
            (true, Some(min), _) => sillar_strings::form_under_min(&say(min)),
            (_, _, max) => sillar_strings::form_over_max(&say(max?)),
        });
    }
    if under || over {
        let both = limits.min.zip(limits.max);
        return Some(match both {
            Some((min, max)) if limits.reversed() => sillar_strings::form_time_between(&say(min), &say(max)),
            Some((min, max)) if min > max => sillar_strings::form_date_order(&say(min), &say(max)),
            _ if under => sillar_strings::form_date_under(&say(limits.min?)),
            _ => sillar_strings::form_date_over(&say(limits.max?)),
        });
    }
    if !limits.step_mismatch(x) {
        return None;
    }
    Some(match limits.nearest(x) {
        (Some(a), Some(b)) => sillar_strings::form_two_nearest(&say(a), &say(b)),
        (Some(a), None) | (None, Some(a)) => sillar_strings::form_nearest(&say(a)),
        (None, None) => sillar_strings::FORM_INVALID.into(),
    })
}

#[cfg(test)]
mod tests;
