//! Calculo de `Date`: calendario gregoriano proleptico y los textos que entiende `Date.parse`.
//! Sin zona horaria: quien llama resta la suya cuando el texto daba una hora local. Leer un texto
//! no reserva memoria.

pub const MS_DAY: f64 = 86_400_000.0;
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
pub const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// Las zonas con nombre de RFC 2822 (las de Estados Unidos), en horas al este de UTC.
const ZONES: [(&[u8], f64); 8] =
    [(b"est", -5.0), (b"edt", -4.0), (b"cst", -6.0), (b"cdt", -5.0), (b"mst", -7.0), (b"mdt", -6.0), (b"pst", -8.0), (b"pdt", -7.0)];

/// Dias desde 1970-01-01 de una fecha civil (algoritmo de dias proleptico gregoriano).
pub fn days_from_civil(y: f64, m: f64, d: f64) -> f64 {
    let y = if m <= 2.0 { y - 1.0 } else { y };
    let era = (y / 400.0).floor();
    let yoe = y - era * 400.0;
    let doy = ((153.0 * (m + if m > 2.0 { -3.0 } else { 9.0 }) + 2.0) / 5.0).floor() + d - 1.0;
    let doe = yoe * 365.0 + (yoe / 4.0).floor() - (yoe / 100.0).floor() + doy;
    era * 146_097.0 + doe - 719_468.0
}
/// (anio, mes 0..11, dia 1..31) de un numero de dias desde la epoca.
fn civil_from_days(z: f64) -> (f64, u32, u32) {
    let z = z + 719_468.0;
    let era = (z / 146_097.0).floor();
    let doe = z - era * 146_097.0;
    let yoe = ((doe - (doe / 1460.0).floor() + (doe / 36_524.0).floor() - (doe / 146_096.0).floor()) / 365.0).floor();
    let y = yoe + era * 400.0;
    let doy = doe - (365.0 * yoe + (yoe / 4.0).floor() - (yoe / 100.0).floor());
    let mp = ((5.0 * doy + 2.0) / 153.0).floor();
    let d = doy - ((153.0 * mp + 2.0) / 5.0).floor() + 1.0;
    let m = if mp < 10.0 { mp + 3.0 } else { mp - 9.0 };
    (if m <= 2.0 { y + 1.0 } else { y }, m as u32 - 1, d as u32)
}
pub fn make_day(year: f64, month: f64, date: f64) -> f64 {
    if !year.is_finite() || !month.is_finite() || !date.is_finite() {
        return f64::NAN;
    }
    let (y, m, dt) = (year.trunc(), month.trunc(), date.trunc());
    let ym = y + (m / 12.0).floor();
    if ym.abs() > 400_000.0 {
        return f64::NAN;
    }
    let mn = m.rem_euclid(12.0);
    days_from_civil(ym, mn + 1.0, 1.0) + dt - 1.0
}
pub fn make_time(h: f64, m: f64, s: f64, ms: f64) -> f64 {
    if !h.is_finite() || !m.is_finite() || !s.is_finite() || !ms.is_finite() {
        return f64::NAN;
    }
    h.trunc() * 3_600_000.0 + m.trunc() * 60_000.0 + s.trunc() * 1000.0 + ms.trunc()
}
pub fn make_date(day: f64, time: f64) -> f64 {
    if !day.is_finite() || !time.is_finite() {
        return f64::NAN;
    }
    let t = day * MS_DAY + time;
    if t.is_finite() { t } else { f64::NAN }
}
pub fn time_clip(t: f64) -> f64 {
    if !t.is_finite() || t.abs() > 8.64e15 { f64::NAN } else { t.trunc() + 0.0 }
}

/// Campos de un instante: anio, mes, dia, hora, minuto, segundo, ms, dia de la semana.
pub fn fields(t: f64) -> [f64; 8] {
    let day = (t / MS_DAY).floor();
    let tod = t - day * MS_DAY;
    let (y, m, d) = civil_from_days(day);
    [
        y,
        m as f64,
        d as f64,
        (tod / 3_600_000.0).floor(),
        (tod / 60_000.0).floor() % 60.0,
        (tod / 1000.0).floor() % 60.0,
        tod % 1000.0,
        (day + 4.0).rem_euclid(7.0),
    ]
}

/// El instante de un texto de `Date.parse` y si era una hora local: entonces viene calculado como
/// si fuera UTC y falta restarle el desplazamiento. NaN si no se entiende.
pub fn parse(b: &[u8]) -> (f64, bool) {
    const BAD: (f64, bool) = (f64::NAN, false);
    if b.len() > 256 {
        return BAD;
    }
    if let Some(r) = parse_iso(b) {
        return r;
    }
    // Con forma AAAA-MM-DD solo valen el formato ISO y, tras un espacio y con mes y dia posibles,
    // la hora y la zona a la antigua ("2026-12-17 10:00:00 GMT+0100").
    let d = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    if [0, 1, 2, 3, 5, 6, 8, 9].into_iter().all(d) && b.get(4) == Some(&b'-') && b.get(7) == Some(&b'-') && !d(10) {
        let two = |i: usize| (b[i] - b'0') * 10 + (b[i + 1] - b'0');
        if b.get(10) != Some(&b' ') || !(1..=12).contains(&two(5)) || !(1..=31).contains(&two(8)) {
            return BAD;
        }
    } else if matches!(b.first(), Some(b'+' | b'-')) {
        return BAD;
    }
    parse_legacy(b).unwrap_or(BAD)
}

/// `n` cifras desde `*i`.
fn digits(s: &[u8], i: &mut usize, n: usize) -> Option<f64> {
    let part = s.get(*i..*i + n)?;
    let mut v = 0u32;
    for &c in part {
        if !c.is_ascii_digit() {
            return None;
        }
        v = v * 10 + u32::from(c - b'0');
    }
    *i += n;
    Some(f64::from(v))
}

/// Las tres primeras cifras de una fraccion de segundo, en milisegundos.
fn millis(frac: &[u8]) -> f64 {
    let d = |i: usize| u32::from(frac.get(i).map_or(0, |c| c - b'0'));
    f64::from(d(0) * 100 + d(1) * 10 + d(2))
}

/// Fin de la tira de cifras que empieza en `i`.
fn run(s: &[u8], mut i: usize) -> usize {
    while s.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    i
}

/// Formato ISO de la norma. Un dia que el mes no tiene (hasta el 31) pasa al mes siguiente.
fn parse_iso(s: &[u8]) -> Option<(f64, bool)> {
    let mut i = 0;
    let year = match s.first()? {
        b'+' | b'-' => {
            let neg = s[0] == b'-';
            i = 1;
            let y = digits(s, &mut i, 6)?;
            if neg && y == 0.0 {
                return None;
            }
            if neg { -y } else { y }
        }
        _ => digits(s, &mut i, 4)?,
    };
    let (mut month, mut day) = (1.0, 1.0);
    if s.get(i) == Some(&b'-') {
        i += 1;
        month = digits(s, &mut i, 2)?;
        if s.get(i) == Some(&b'-') {
            i += 1;
            day = digits(s, &mut i, 2)?;
        }
    }
    let (mut h, mut mi, mut sec, mut ms) = (0.0, 0.0, 0.0, 0.0);
    let mut local = false;
    if matches!(s.get(i), Some(b'T' | b't' | b' ')) {
        i += 1;
        h = digits(s, &mut i, 2)?;
        if s.get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        mi = digits(s, &mut i, 2)?;
        if s.get(i) == Some(&b':') {
            i += 1;
            sec = digits(s, &mut i, 2)?;
            if matches!(s.get(i), Some(b'.' | b',')) {
                let st = i + 1;
                i = run(s, st);
                if i == st {
                    return None;
                }
                ms = millis(&s[st..i]);
            }
        }
        local = true;
    }
    let mut offset = 0.0;
    match s.get(i) {
        Some(b'Z' | b'z') => {
            i += 1;
            local = false;
        }
        Some(&c @ (b'+' | b'-')) => {
            i += 1;
            let oh = digits(s, &mut i, 2)?;
            if s.get(i) == Some(&b':') {
                i += 1;
            }
            let om = digits(s, &mut i, 2)?;
            offset = (oh * 60.0 + om) * 60_000.0 * if c == b'-' { -1.0 } else { 1.0 };
            local = false;
        }
        _ => {}
    }
    if i != s.len() || !(1.0..=12.0).contains(&month) || !(1.0..=31.0).contains(&day) || h > 24.0 || mi > 59.0 || sec > 59.0 {
        return None;
    }
    if h == 24.0 && (mi != 0.0 || sec != 0.0 || ms != 0.0) {
        return None;
    }
    Some((make_date(make_day(year, month - 1.0, day), make_time(h, mi, sec, ms)) - offset, local))
}

/// Una tira de cifras como numero.
fn number(s: &[u8]) -> Option<f64> {
    std::str::from_utf8(s).ok()?.parse().ok()
}

/// Los primeros valores de una lista y cuantos hubo.
#[derive(Default)]
struct Few {
    v: [f64; 4],
    n: usize,
}

impl Few {
    fn push(&mut self, x: f64) {
        if let Some(s) = self.v.get_mut(self.n) {
            *s = x;
        }
        self.n += 1;
    }
    fn get(&self, i: usize) -> Option<f64> {
        if i < self.n { self.v.get(i).copied() } else { None }
    }
}

/// Formatos heredados: "Tue Dec 15 2026 10:00:00 GMT+0100", "15 Dec 2026", "12/15/2026 10:00 PM"...
fn parse_legacy(s: &[u8]) -> Option<(f64, bool)> {
    let (mut year, mut month, mut day): (Option<f64>, Option<f64>, Option<f64>) = (None, None, None);
    let (mut time, mut nums) = (Few::default(), Few::default());
    let mut offset: Option<f64> = None;
    // El desplazamiento puesto viene de una zona con nombre: un `GMT` posterior lo anula.
    let mut named = false;
    let mut pm: Option<bool> = None;
    let mut i = 0;
    let mut depth = 0;
    while i < s.len() {
        let c = s[i];
        if c == b'(' {
            depth += 1;
            i += 1;
            continue;
        }
        if c == b')' {
            depth -= 1;
            i += 1;
            continue;
        }
        if depth > 0 || c == b' ' || c == b',' || c == b'\t' {
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() {
            let st = i;
            while i < s.len() && s[i].is_ascii_alphabetic() {
                i += 1;
            }
            let w = &s[st..i];
            let is = |x: &str| w.eq_ignore_ascii_case(x.as_bytes());
            let starts = |names: &[&str]| w.len() >= 3 && names.iter().any(|n| w[..3].eq_ignore_ascii_case(n.as_bytes()));
            if starts(&MONTHS) {
                month = MONTHS.iter().position(|m| w[..3].eq_ignore_ascii_case(m.as_bytes())).map(|m| m as f64);
            } else if is("am") || is("pm") {
                pm = Some(is("pm"));
            } else if is("gmt") || is("utc") || is("ut") || is("z") {
                offset = Some(if named { 0.0 } else { offset.unwrap_or(0.0) });
                named = false;
            } else if let Some(z) = ZONES.iter().find(|z| w.eq_ignore_ascii_case(z.0)) {
                offset = Some(z.1 * 3_600_000.0);
                named = true;
            } else if !starts(&DAYS) && (!is("t") || time.n != 0) {
                return None;
            }
            continue;
        }
        if (c == b'+' || c == b'-') && (time.n != 0 || offset.is_some()) {
            let sign = if c == b'-' { -1.0 } else { 1.0 };
            let st = i + 1;
            i = run(s, st);
            let d = &s[st..i];
            let v = number(d)?;
            let mut mins = if d.len() <= 2 { v * 60.0 } else { (v / 100.0).floor() * 60.0 + v % 100.0 };
            if s.get(i) == Some(&b':') {
                let st = i + 1;
                i = run(s, st);
                mins += number(&s[st..i])?;
            }
            offset = Some(sign * mins * 60_000.0);
            named = false;
            continue;
        }
        if c.is_ascii_digit() {
            let st = i;
            i = run(s, st);
            let v = number(&s[st..i])?;
            if s.get(i) == Some(&b':') || (time.n != 0 && time.n < 3 && s.get(st.wrapping_sub(1)) == Some(&b':')) {
                time.push(v);
                if s.get(i) == Some(&b':') {
                    i += 1;
                }
                if s.get(i) == Some(&b'.') && time.n == 3 {
                    let st = i + 1;
                    i = run(s, st);
                    time.push(millis(&s[st..i]));
                }
            } else {
                if i - st >= 3 && year.is_none() {
                    year = Some(v);
                } else {
                    nums.push(v);
                }
                if matches!(s.get(i), Some(b'/' | b'-' | b'.')) {
                    i += 1;
                }
            }
            continue;
        }
        if c == b'-' || c == b'/' || c == b'.' {
            i += 1;
            continue;
        }
        return None;
    }
    // Reparto de los numeros sueltos: mes/dia/anio o dia y anio si el mes va con nombre.
    let mut used = 0;
    let mut next = || {
        let x = nums.get(used);
        used += usize::from(x.is_some());
        x
    };
    if month.is_none() {
        month = Some(next()? - 1.0);
    }
    // Sin dia ("12/2026", "2026/12", "Dec 2026") vale el primero del mes, como en los demas
    // navegadores. Sin año escrito con cuatro cifras, el dia tiene que estar.
    if day.is_none() {
        day = Some(if year.is_some() { next().unwrap_or(1.0) } else { next()? });
    }
    if year.is_none() {
        let y = next()?;
        year = Some(if y < 50.0 {
            y + 2000.0
        } else if y < 100.0 {
            y + 1900.0
        } else {
            y
        });
    }
    if used != nums.n {
        return None;
    }
    let (y, m, d) = (year?, month?, day?);
    if !(0.0..12.0).contains(&m) || !(1.0..=31.0).contains(&d) {
        return None;
    }
    let mut h = time.get(0).unwrap_or(0.0);
    if let Some(p) = pm {
        if !(1.0..=12.0).contains(&h) {
            return None;
        }
        h = h % 12.0 + if p { 12.0 } else { 0.0 };
    }
    let mi = time.get(1).unwrap_or(0.0);
    let sec = time.get(2).unwrap_or(0.0);
    let ms = time.get(3).unwrap_or(0.0);
    if h > 24.0 || mi > 59.0 || sec > 59.0 {
        return None;
    }
    let t = make_date(make_day(y, m, d), make_time(h, mi, sec, ms));
    Some((t - offset.unwrap_or(0.0), offset.is_none()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        let utc = |s: &str| {
            let (t, local) = parse(s.as_bytes());
            assert!(!local, "{s}");
            t
        };
        assert_eq!(utc("2024-02-30"), utc("2024-03-01"));
        assert_eq!(utc("2024-04-31T00:00Z"), utc("2024-05-01"));
        assert_eq!(utc("2024-01-05T10:20:30.5009Z") % 1000.0, 500.0);
        // Las zonas de RFC 2822, y la ultima palabra o desplazamiento manda.
        assert_eq!(utc("Jan 5 2024 10:00 EST"), utc("2024-01-05T15:00Z"));
        assert_eq!(utc("Fri, 05 Jan 2024 10:00:00 pdt"), utc("2024-01-05T17:00Z"));
        assert_eq!(utc("Jan 5 2024 10:00 +0100 EST"), utc("2024-01-05T15:00Z"));
        assert_eq!(utc("Jan 5 2024 10:00 EST GMT"), utc("2024-01-05T10:00Z"));
        assert_eq!(utc("Jan 5 2024 10:00 EST -02:00"), utc("2024-01-05T12:00Z"));
        assert_eq!(utc("2024-02-30 10:00 GMT"), utc("2024-03-01T10:00Z"));
        for bad in ["2024-13-01", "2024-02-32", "2024-00-10", "Jan 5 2024 10:00 CET", "2024-01-05T10:00 EST", "1 2 3 4 5 Jan 2024", ""] {
            assert!(parse(bad.as_bytes()).0.is_nan(), "{bad}");
        }
        assert!(parse(b"Dec 15 2026 10:20").1 && parse(b"2026-12-15T10:20").1 && !parse(b"2026-12-15").1);
    }
}
