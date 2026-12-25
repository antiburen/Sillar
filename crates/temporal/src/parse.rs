//! Las cadenas de ISO 8601 con las anotaciones de RFC 9557, segun la gramatica de `Temporal`.
//! Todo se recorre una sola vez; las cadenas de mas de [`MAX_STRING`] bytes no se analizan.

use crate::iso::{Time, days_in_month};

/// Bytes de la cadena mas larga que se analiza.
pub const MAX_STRING: usize = 10_000;

/// Lo leido de una fecha, hora o fecha y hora con sus anotaciones.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed<'a> {
    /// `None` en `--MM-DD`.
    pub year: Option<i32>,
    pub month: u8,
    /// `None` en `YYYY-MM`.
    pub day: Option<u8>,
    /// `None` si no hay hora (principio del dia).
    pub time: Option<Time>,
    pub z: bool,
    pub offset: Option<Offset>,
    /// El identificador de zona de la anotacion.
    pub zone: Option<&'a str>,
    pub calendar: Option<&'a str>,
}

/// Un desplazamiento escrito: nanosegundos y si llevaba segundos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offset {
    pub nanos: i64,
    pub has_seconds: bool,
}

/// Un identificador de zona: desplazamiento en minutos o nombre IANA.
#[derive(Debug, PartialEq)]
pub enum ZoneId<'a> {
    Offset(i32),
    Name(&'a str),
}

#[derive(Clone, Copy)]
struct Cursor<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Cursor<'a> {
    fn new(s: &'a str) -> Option<Cursor<'a>> {
        (s.len() <= MAX_STRING).then_some(Cursor { s, i: 0 })
    }
    fn peek(&self) -> Option<u8> {
        self.s.as_bytes().get(self.i).copied()
    }
    fn eat(&mut self, c: u8) -> bool {
        let hit = self.peek() == Some(c);
        self.i += usize::from(hit);
        hit
    }
    fn eat_any(&mut self, set: &[u8]) -> Option<u8> {
        let c = self.peek().filter(|c| set.contains(c))?;
        self.i += 1;
        Some(c)
    }
    fn end(&self) -> bool {
        self.i == self.s.len()
    }
    /// Exactamente `n` cifras.
    fn digits(&mut self, n: usize) -> Option<u32> {
        let part = self.s.as_bytes().get(self.i..self.i + n)?;
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        self.i += n;
        Some(part.iter().fold(0, |v, c| v * 10 + u32::from(c - b'0')))
    }
    /// Cifras seguidas, las que haya.
    fn run(&mut self) -> &'a str {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        &self.s[start..self.i]
    }
    /// Separador decimal y de 1 a 9 cifras, como nanosegundos. `Ok(None)` si no hay.
    fn fraction(&mut self) -> Option<Option<u32>> {
        if self.eat_any(b".,").is_none() {
            return Some(None);
        }
        let digits = self.run();
        if digits.is_empty() || digits.len() > 9 {
            return None;
        }
        Some(Some(digits.parse::<u32>().ok()? * 10u32.pow(9 - digits.len() as u32)))
    }

    fn year(&mut self) -> Option<i32> {
        match self.eat_any(b"+-") {
            Some(sign) => {
                let y = self.digits(6)? as i32;
                if sign == b'-' { (y != 0).then_some(-y) } else { Some(y) }
            }
            None => Some(self.digits(4)? as i32),
        }
    }
    fn month(&mut self) -> Option<u8> {
        self.digits(2).filter(|m| (1..=12).contains(m)).map(|m| m as u8)
    }
    fn day(&mut self) -> Option<u8> {
        self.digits(2).filter(|d| (1..=31).contains(d)).map(|d| d as u8)
    }

    /// `YYYY-MM-DD` o `YYYYMMDD` de un dia que exista.
    fn date(&mut self) -> Option<(i32, u8, u8)> {
        let y = self.year()?;
        let extended = self.eat(b'-');
        let m = self.month()?;
        if extended != self.eat(b'-') {
            return None;
        }
        let d = self.day()?;
        (d <= days_in_month(i64::from(y), i64::from(m))).then_some((y, m, d))
    }

    /// `HH`, `HH:MM`, `HH:MM:SS.f` o sus formas sin separadores.
    fn time(&mut self) -> Option<Time> {
        let hour = self.digits(2).filter(|h| *h < 24)? as u8;
        let mut t = Time { hour, ..Time::default() };
        let extended = self.eat(b':');
        let Some(minute) = self.digits(2) else {
            return (!extended).then_some(t);
        };
        t.minute = u8::try_from(minute).ok().filter(|m| *m < 60)?;
        if extended {
            if !self.eat(b':') {
                return Some(t);
            }
        } else if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
            return Some(t);
        }
        let second = self.digits(2).filter(|s| *s <= 60)?;
        // El segundo intercalar se lee como el 59.
        t.second = second.min(59) as u8;
        let f = self.fraction()?.unwrap_or(0);
        (t.ms, t.us, t.ns) = ((f / 1_000_000) as u16, (f / 1000 % 1000) as u16, (f % 1000) as u16);
        Some(t)
    }

    /// `+HH`, `+HH:MM`, `+HHMM`; con `seconds`, tambien segundos y fraccion.
    fn offset(&mut self, seconds: bool) -> Option<Offset> {
        let sign = if self.eat_any(b"+-")? == b'-' { -1 } else { 1 };
        let hour = i64::from(self.digits(2).filter(|h| *h < 24)?);
        let mut o = Offset { nanos: hour * 3_600_000_000_000, has_seconds: false };
        let extended = self.eat(b':');
        match self.digits(2) {
            None if extended => return None,
            None => {}
            Some(m) => {
                if m > 59 {
                    return None;
                }
                o.nanos += i64::from(m) * 60_000_000_000;
                let more = if extended { self.peek() == Some(b':') } else { self.peek().is_some_and(|c| c.is_ascii_digit()) };
                if more && seconds {
                    if extended {
                        self.i += 1;
                    }
                    let s = self.digits(2).filter(|s| *s < 60)?;
                    let f = self.fraction()?.unwrap_or(0);
                    o.nanos += i64::from(s) * 1_000_000_000 + i64::from(f);
                    o.has_seconds = true;
                }
            }
        }
        o.nanos *= sign;
        Some(o)
    }

    /// Las anotaciones entre corchetes hasta el final: la zona (la primera, sin `=`) y las de
    /// `clave=valor`.
    fn annotations(&mut self, p: &mut Parsed<'a>) -> Option<()> {
        let mut calendars = 0usize;
        let mut critical_calendar = false;
        let mut first = true;
        while self.eat(b'[') {
            let critical = self.eat(b'!');
            let start = self.i;
            let len = self.s.get(start..)?.find(']')?;
            let body = &self.s[start..start + len];
            self.i = start + len + 1;
            match body.split_once('=') {
                None => {
                    if !first {
                        return None;
                    }
                    zone_identifier(body)?;
                    p.zone = Some(body);
                }
                Some((key, value)) => {
                    if !annotation_key(key) || !annotation_value(value) {
                        return None;
                    }
                    if key == "u-ca" {
                        calendars += 1;
                        critical_calendar |= critical;
                        if calendars == 1 {
                            p.calendar = Some(value);
                        } else if critical_calendar {
                            return None;
                        }
                    } else if critical {
                        return None;
                    }
                }
            }
            first = false;
        }
        self.end().then_some(())
    }
}

fn annotation_key(k: &str) -> bool {
    let b = k.as_bytes();
    b.first().is_some_and(|c| c.is_ascii_lowercase() || *c == b'_')
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// AnnotationValue: trozos alfanumericos separados por guiones.
pub fn annotation_value(v: &str) -> bool {
    v.split('-').all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric()))
}

/// TimeZoneIdentifier: desplazamiento sin segundos o nombre IANA.
pub fn zone_identifier(s: &str) -> Option<ZoneId<'_>> {
    if s.starts_with(['+', '-']) {
        let mut c = Cursor::new(s)?;
        let o = c.offset(false)?;
        return c.end().then_some(ZoneId::Offset((o.nanos / 60_000_000_000) as i32));
    }
    if s.is_empty() || s.len() > MAX_STRING {
        return None;
    }
    s.split('/')
        .all(|part| {
            let b = part.as_bytes();
            b.first().is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'.' | b'_'))
                && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'+'))
                && part != "."
                && part != ".."
        })
        .then_some(ZoneId::Name(s))
}

/// Un desplazamiento solo (UTCOffset con segundos admitidos).
pub fn offset(s: &str) -> Option<Offset> {
    let mut c = Cursor::new(s)?;
    let o = c.offset(true)?;
    c.end().then_some(o)
}

/// AnnotatedDateTime: fecha, hora opcional con `Z` o desplazamiento y anotaciones.
pub fn date_time(s: &str) -> Option<Parsed<'_>> {
    let mut c = Cursor::new(s)?;
    let (y, m, d) = c.date()?;
    let mut p = Parsed { year: Some(y), month: m, day: Some(d), ..Parsed::default() };
    if c.eat_any(b"Tt ").is_some() {
        p.time = Some(c.time()?);
        if c.eat_any(b"Zz").is_some() {
            p.z = true;
        } else if matches!(c.peek(), Some(b'+' | b'-')) {
            p.offset = Some(c.offset(true)?);
        }
    }
    c.annotations(&mut p)?;
    Some(p)
}

/// TemporalInstantString: fecha, hora y `Z` o desplazamiento.
pub fn instant(s: &str) -> Option<Parsed<'_>> {
    date_time(s).filter(|p| p.time.is_some() && (p.z || p.offset.is_some()))
}

/// DateSpecYearMonth: `YYYY-MM` o `YYYYMM`.
fn year_month_spec(c: &mut Cursor<'_>) -> Option<(i32, u8)> {
    let y = c.year()?;
    c.eat(b'-');
    Some((y, c.month()?))
}

/// DateSpecMonthDay: `MM-DD`, `MMDD` o con `--` delante, de un dia que exista en 1972.
fn month_day_spec(c: &mut Cursor<'_>) -> Option<(u8, u8)> {
    if c.peek() == Some(b'-') {
        (c.eat(b'-') && c.eat(b'-')).then_some(())?;
    }
    let m = c.month()?;
    c.eat(b'-');
    let d = c.day()?;
    (d <= days_in_month(1972, i64::from(m))).then_some((m, d))
}

/// Las formas cortas solo admiten el calendario ISO.
fn iso_only(p: &Parsed<'_>) -> bool {
    p.calendar.is_none_or(|c| c.eq_ignore_ascii_case("iso8601"))
}

/// TemporalYearMonthString.
pub fn year_month(s: &str) -> Option<Parsed<'_>> {
    if let Some(p) = date_time(s).filter(|p| !p.z) {
        return Some(p);
    }
    let mut c = Cursor::new(s)?;
    let (y, m) = year_month_spec(&mut c)?;
    let mut p = Parsed { year: Some(y), month: m, ..Parsed::default() };
    c.annotations(&mut p)?;
    iso_only(&p).then_some(p)
}

/// TemporalMonthDayString.
pub fn month_day(s: &str) -> Option<Parsed<'_>> {
    if let Some(p) = date_time(s).filter(|p| !p.z) {
        return Some(p);
    }
    let mut c = Cursor::new(s)?;
    let (m, d) = month_day_spec(&mut c)?;
    let mut p = Parsed { month: m, day: Some(d), ..Parsed::default() };
    c.annotations(&mut p)?;
    iso_only(&p).then_some(p)
}

/// TemporalTimeString: una hora sola o dentro de una fecha, sin `Z`.
pub fn time(s: &str) -> Option<Parsed<'_>> {
    bare_time(s).or_else(|| date_time(s).filter(|p| !p.z && p.time.is_some()))
}

fn bare_time(s: &str) -> Option<Parsed<'_>> {
    let mut c = Cursor::new(s)?;
    let designator = c.eat_any(b"Tt").is_some();
    let mut p = Parsed { time: Some(c.time()?), ..Parsed::default() };
    if matches!(c.peek(), Some(b'+' | b'-')) {
        p.offset = Some(c.offset(true)?);
    }
    let spec = &s[..c.i];
    c.annotations(&mut p)?;
    // Sin la `T`, lo que tambien se lee como mes y dia o como ano y mes es ambiguo.
    if !designator {
        let whole = |f: fn(&mut Cursor<'_>) -> bool| Cursor::new(spec).is_some_and(|mut c| f(&mut c) && c.end());
        if whole(|c| month_day_spec(c).is_some()) || whole(|c| year_month_spec(c).is_some()) {
            return None;
        }
    }
    Some(p)
}

/// Cualquiera de las formas de fecha u hora (las que miran el calendario o la zona).
pub fn any(s: &str) -> Option<Parsed<'_>> {
    date_time(s).filter(|p| !p.z || p.zone.is_some()).or_else(|| instant(s)).or_else(|| time(s)).or_else(|| month_day(s)).or_else(|| year_month(s))
}

/// TemporalDurationString. Los diez campos sin validar.
pub fn duration(s: &str) -> Option<[f64; 10]> {
    let mut c = Cursor::new(s)?;
    let sign = if c.eat_any(b"+-") == Some(b'-') { -1.0 } else { 1.0 };
    c.eat_any(b"Pp")?;
    let mut v = [0.0f64; 10];
    let mut any = false;
    let mut next = 0;
    while c.peek().is_some_and(|c| c.is_ascii_digit()) {
        let n: f64 = c.run().parse().ok()?;
        let unit = c.eat_any(b"YyMmWwDd")?.to_ascii_uppercase();
        let i = next + b"YMWD"[next..].iter().position(|u| *u == unit)?;
        v[i] = n;
        next = i + 1;
        any = true;
    }
    if c.eat_any(b"Tt").is_some() {
        let mut next = 0;
        let mut fraction = false;
        let mut any_time = false;
        while c.peek().is_some_and(|c| c.is_ascii_digit()) {
            // Solo la ultima unidad puede llevar decimales.
            if fraction {
                return None;
            }
            let n: f64 = c.run().parse().ok()?;
            let f = c.fraction()?;
            let unit = c.eat_any(b"HhMmSs")?.to_ascii_uppercase();
            let i = next + b"HMS"[next..].iter().position(|u| *u == unit)?;
            v[4 + i] = n;
            next = i + 1;
            any_time = true;
            if let Some(f) = f {
                fraction = true;
                // Nanosegundos exactos de la fraccion, repartidos en las unidades menores.
                let mut rest = u64::from(f) * [3600, 60, 1][i];
                let sizes = [60_000_000_000u64, 1_000_000_000, 1_000_000, 1_000, 1];
                for (k, size) in sizes.iter().enumerate().skip(i) {
                    v[5 + k] = (rest / size) as f64;
                    rest %= size;
                }
            }
        }
        if !any_time {
            return None;
        }
        any = true;
    }
    if !any || !c.end() {
        return None;
    }
    Some(v.map(|x| if x == 0.0 { 0.0 } else { x * sign }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_times_and_annotations() {
        let p = date_time("2024-03-05T06:07:08.5+01:30[Europe/Madrid][u-ca=gregory]").unwrap();
        assert_eq!((p.year, p.month, p.day), (Some(2024), 3, Some(5)));
        assert_eq!(p.time.unwrap().ms, 500);
        assert_eq!(p.offset.unwrap().nanos, 5_400_000_000_000);
        assert_eq!((p.zone, p.calendar), (Some("Europe/Madrid"), Some("gregory")));
        assert!(date_time("2024-02-30").is_none());
        assert!(date_time("-000000-01-01").is_none());
        assert!(date_time("2024-01-01[u-ca=iso8601][!u-ca=iso8601]").is_none());
        assert!(date_time("2024-01-01[!foo=bar]").is_none());
        assert!(date_time("2024-0101").is_none());
        assert_eq!(date_time("19761118T152330").unwrap().time.unwrap().second, 30);
    }

    #[test]
    fn ambiguous_times_need_the_designator() {
        assert!(time("1214").is_none());
        assert!(time("2021-12").is_none());
        assert!(time("T1214").is_some());
        assert!(time("1314").is_some());
        assert!(time("12:14").is_some());
    }

    #[test]
    fn durations() {
        assert_eq!(duration("-P1Y2M3W4DT5H6M7.008009001S").unwrap(), [-1.0, -2.0, -3.0, -4.0, -5.0, -6.0, -7.0, -8.0, -9.0, -1.0]);
        assert_eq!(duration("PT1.5H").unwrap()[5], 30.0);
        assert!(duration("P").is_none());
        assert!(duration("PT").is_none());
        assert!(duration("P1D2Y").is_none());
        assert!(duration("PT1.5H1M").is_none());
    }

    #[test]
    fn hostile_strings_are_bounded() {
        let long = format!("2024-01-01{}", "[a=b]".repeat(1_000_000));
        assert!(date_time(&long).is_none());
        let digits = format!("P{}Y", "9".repeat(MAX_STRING - 3));
        assert!(duration(&digits).unwrap()[0].is_infinite());
        assert!(date_time(&"[".repeat(MAX_STRING)).is_none());
    }
}
