//! Lo que hace falta del formato TZif (RFC 8536): los cambios de desplazamiento escritos y la
//! regla `TZ` de POSIX del final, que da los posteriores.

use super::super::{CivilTime, days_from_civil};

/// Una zona: el desplazamiento antes del primer cambio, los cambios escritos (segundos UTC y
/// segundos al este) y la regla para despues.
pub(super) struct Zone {
    pub(super) initial: i32,
    written: Vec<(i64, i32)>,
    rule: Option<Rule>,
    /// Si cada cambio escrito es a horario de verano.
    summer: Vec<bool>,
    /// Lo de antes del primer cambio: el primer tipo sin horario de verano.
    before: (i32, bool),
    /// El desplazamiento de una regla final sin horario de verano.
    fixed: Option<i32>,
    /// Sin archivo: solo la regla de `TZ`.
    posix: bool,
}

/// Horario de verano de cada ano: su desplazamiento, el estandar y cuando empieza y acaba.
struct Rule {
    standard: i32,
    daylight: i32,
    start: (Day, i64),
    end: (Day, i64),
}

/// Las tres formas de decir un dia en una regla `TZ`.
#[derive(Clone, Copy)]
enum Day {
    /// `Jn`: de 1 a 365, sin contar nunca el 29 de febrero.
    Julian(i64),
    /// `n`: de 0 a 365, contandolo.
    Ordinal(i64),
    /// `Mm.w.d`: el `w`-esimo dia `d` de la semana (0 domingo) del mes `m`; `w` 5 es el ultimo.
    Weekly(u8, i64, i64),
}

impl Zone {
    /// Los cambios en orden: los escritos y, hasta el ano `last_year`, los de la regla.
    pub(super) fn transitions(&self, last_year: i64) -> impl Iterator<Item = (i64, i32)> + '_ {
        let after = self.written.last().map_or(i64::MIN, |t| t.0);
        let first_year = self.written.last().map_or(1601, |t| CivilTime::from_ms(t.0.clamp(-11_000_000_000, 253_000_000_000) * 1000).year);
        let later = self.rule.iter().flat_map(move |r| {
            (first_year..=last_year).flat_map(move |year| {
                // El verano empieza en hora estandar y acaba en hora de verano.
                let start = (at(year, r.start) - i64::from(r.standard), r.daylight);
                let end = (at(year, r.end) - i64::from(r.daylight), r.standard);
                if start.0 < end.0 { [start, end] } else { [end, start] }
            })
        });
        self.written.iter().copied().chain(later.filter(move |t| t.0 > after))
    }

    /// Segundos al este de UTC en el instante `t` (segundos desde 1970) y si es horario de verano,
    /// como `localtime_r` de glibc: desde el ultimo cambio escrito manda la regla del final.
    pub(super) fn at(&self, t: i64) -> (i32, bool) {
        let last = self.written.last();
        if !self.posix && self.written.first().is_none_or(|first| t < first.0) {
            return self.before;
        }
        if last.is_none_or(|last| t >= last.0) {
            if let Some(rule) = &self.rule {
                return rule.at(t);
            }
            if let Some(offset) = self.fixed {
                return (offset, false);
            }
        }
        let i = self.written.partition_point(|w| w.0 <= t).saturating_sub(1);
        match (self.written.get(i), self.summer.get(i)) {
            (Some(w), Some(&summer)) => (w.1, summer),
            _ => self.before,
        }
    }
}

impl Rule {
    fn at(&self, t: i64) -> (i32, bool) {
        let year = CivilTime::from_ms(t.saturating_mul(1000)).year;
        // glibc cuenta los cambios de los anos anteriores a 1970 desde ese.
        let base = days_from_civil(year.max(1970), 1, 1) * 86_400;
        let change = |day: (Day, i64), offset: i32| base + at(year, day) - days_from_civil(year, 1, 1) * 86_400 - i64::from(offset);
        let (start, end) = (change(self.start, self.standard), change(self.end, self.daylight));
        let summer = if start > end { t < end || t >= start } else { t >= start && t < end };
        (if summer { self.daylight } else { self.standard }, summer)
    }
}

/// Segundos desde 1970 (en hora local) del dia `day` de `year` a la hora dada.
fn at(year: i64, (day, seconds): (Day, i64)) -> i64 {
    let january = days_from_civil(year, 1, 1);
    let days = match day {
        Day::Julian(n) => {
            let leap = days_from_civil(year, 3, 1) - days_from_civil(year, 2, 28) == 2;
            january + n - 1 + i64::from(leap && n > 59)
        }
        Day::Ordinal(n) => january + n,
        Day::Weekly(month, week, weekday) => {
            let first = days_from_civil(year, month, 1);
            let next = if month == 12 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, month + 1, 1) };
            let mut found = first + (weekday - (first + 4)).rem_euclid(7) + (week - 1) * 7;
            while found >= next {
                found -= 7;
            }
            found
        }
    };
    days * 86_400 + seconds
}

fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = data.split_at_checked(n)?;
    *data = tail;
    Some(head)
}

/// Las seis cuentas de una cabecera: `isut`, `isstd`, `leap`, `time`, `type` y `char`.
fn header(data: &mut &[u8]) -> Option<(u8, [usize; 6])> {
    let h = take(data, 44)?;
    if &h[..4] != b"TZif" {
        return None;
    }
    let mut counts = [0; 6];
    for (i, c) in counts.iter_mut().enumerate() {
        *c = u32::from_be_bytes(h[20 + i * 4..24 + i * 4].try_into().ok()?) as usize;
        // Ninguna cuenta pasa del tamano del archivo mas grande que se lee.
        if *c > 1 << 20 {
            return None;
        }
    }
    Some((h[4], counts))
}

/// `None` si no es un TZif de version 2 o posterior.
pub(super) fn parse(mut data: &[u8]) -> Option<Zone> {
    let (version, [isut, isstd, leap, time, types, chars]) = header(&mut data)?;
    if version < b'2' {
        return None;
    }
    // El primer bloque, con instantes de 32 bits, se salta.
    take(&mut data, time * 5 + types * 6 + chars + leap * 8 + isstd + isut)?;
    let (_, [isut, isstd, leap, time, types, chars]) = header(&mut data)?;
    let times = take(&mut data, time * 8)?;
    let which = take(&mut data, time)?;
    let records = take(&mut data, types * 6)?;
    take(&mut data, chars + leap * 12 + isstd + isut)?;
    let offset = |i: usize| records.get(i * 6..i * 6 + 4).and_then(|b| b.try_into().ok()).map(i32::from_be_bytes);
    let dst = |i: usize| records.get(i * 6 + 4).map(|&b| b != 0);
    let written = times.as_chunks::<8>().0.iter().zip(which).map(|(&t, &i)| Some((i64::from_be_bytes(t), offset(i.into())?))).collect::<Option<Vec<_>>>()?;
    let summer = which.iter().map(|&i| dst(i.into())).collect::<Option<Vec<_>>>()?;
    let standard = (0..types).find(|&i| dst(i) == Some(false)).unwrap_or(0);
    let footer = std::str::from_utf8(data).ok().and_then(|f| f.strip_prefix('\n')?.split('\n').next());
    let rule = footer.and_then(rule);
    let fixed = footer.filter(|_| rule.is_none()).and_then(standard_only);
    Some(Zone { initial: offset(0)?, written, rule, summer, before: (offset(standard)?, dst(standard)?), fixed, posix: false })
}

/// `std desp` sin horario de verano: su desplazamiento al este.
fn standard_only(tz: &str) -> Option<i32> {
    let (standard, rest) = clock(name(tz)?)?;
    name(rest).is_none().then(|| i32::try_from(-standard).ok())?
}

/// La zona que dice una variable `TZ` que no es un archivo. `Some(None)`: tiene horario de verano
/// y no dice cuando (glibc lo saca de `posixrules`, que aqui no se imita). `None`: no se entiende,
/// y glibc se queda en UTC.
pub(super) fn posix(tz: &str) -> Option<Option<Zone>> {
    let fixed = standard_only(tz);
    let rule = rule(tz);
    if fixed.is_none() && rule.is_none() {
        let (_, rest) = clock(name(tz)?)?;
        return name(rest).map(|_| None);
    }
    Some(Some(Zone { initial: fixed.unwrap_or(0), written: Vec::new(), rule, summer: Vec::new(), before: (0, false), fixed, posix: true }))
}

/// UTC.
pub(super) fn utc() -> Zone {
    Zone { initial: 0, written: Vec::new(), rule: None, summer: Vec::new(), before: (0, false), fixed: Some(0), posix: true }
}

/// Un nombre de zona: letras, o cualquier cosa entre `<` y `>`.
fn name(s: &str) -> Option<&str> {
    if let Some(quoted) = s.strip_prefix('<') {
        return quoted.split_once('>').map(|(_, rest)| rest);
    }
    let rest = s.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    (rest.len() < s.len()).then_some(rest)
}

/// `[+-]h[hh][:mm[:ss]]` en segundos, y lo que queda.
fn clock(s: &str) -> Option<(i64, &str)> {
    let (sign, s) = match s.as_bytes().first()? {
        b'-' => (-1, &s[1..]),
        b'+' => (1, &s[1..]),
        _ => (1, s),
    };
    let end = s.find(|c: char| !c.is_ascii_digit() && c != ':').unwrap_or(s.len());
    let mut total = 0;
    let mut unit = 3600;
    for part in s[..end].split(':') {
        total += part.parse::<i64>().ok().filter(|n| (0..=167).contains(n) && unit > 0)? * unit;
        unit /= 60;
    }
    Some((sign * total, &s[end..]))
}

fn day(s: &str) -> Option<(Day, i64)> {
    let (date, time) = match s.split_once('/') {
        Some((date, time)) => (date, clock(time).filter(|c| c.1.is_empty())?.0),
        None => (s, 7200),
    };
    let number = |s: &str, max: i64| s.parse::<i64>().ok().filter(|n| (0..=max).contains(n));
    let day = if let Some(n) = date.strip_prefix('J') {
        Day::Julian(number(n, 365)?)
    } else if let Some(m) = date.strip_prefix('M') {
        let mut p = m.split('.');
        let month = number(p.next()?, 12).filter(|&m| m > 0)?;
        let week = number(p.next()?, 5).filter(|&w| w > 0)?;
        Day::Weekly(month as u8, week, number(p.next()?, 6)?)
    } else {
        Day::Ordinal(number(date, 365)?)
    };
    Some((day, time))
}

/// La regla de `std desp[dst[desp],empieza,acaba]`; sin horario de verano no hace falta ninguna.
/// En `TZ` el desplazamiento es lo que falta hasta UTC: al reves que aqui.
fn rule(tz: &str) -> Option<Rule> {
    let (standard, rest) = clock(name(tz)?)?;
    let rest = name(rest)?;
    let (daylight, rest) = match clock(rest) {
        Some((d, rest)) => (-d, rest),
        None => (-standard + 3600, rest),
    };
    let (start, end) = rest.strip_prefix(',')?.split_once(',')?;
    Some(Rule { standard: i32::try_from(-standard).ok()?, daylight: i32::try_from(daylight).ok()?, start: day(start)?, end: day(end)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(tz: &str, year: i64) -> Vec<(i64, i32)> {
        let zone = Zone { rule: rule(tz), ..utc() };
        zone.transitions(year).filter(|t| CivilTime::from_ms(t.0 * 1000).year == year).collect()
    }

    #[test]
    fn posix_rules() {
        // Madrid en 2026: 29 de marzo y 25 de octubre a la 01:00 UTC.
        assert_eq!(changes("CET-1CEST,M3.5.0,M10.5.0/3", 2026), [(1_774_746_000, 7200), (1_792_890_000, 3600)]);
        // En el sur el verano acaba antes de empezar dentro del ano.
        let south = changes("AEST-10AEDT,M10.1.0,M4.1.0/3", 2026);
        assert_eq!(south.iter().map(|c| c.1).collect::<Vec<_>>(), [36_000, 39_600]);
        // Dias julianos (sin el 29 de febrero) y ordinales, con nombres entre angulos.
        assert_eq!(changes("<-03>3<-02>,J60/0,300/0", 2024).first(), Some(&(days_from_civil(2024, 3, 1) * 86_400 + 10_800, -7200)));
        for without in ["UTC0", "<+0530>-5:30", "IST-5:30", "", "CET-1CEST", "A,B", "CET-1CEST,M13.1.0,M1.1.0"] {
            assert!(rule(without).is_none(), "{without}");
        }
    }

    #[test]
    fn broken_files_are_refused() {
        assert!(parse(b"").is_none());
        assert!(parse(b"TZif2").is_none());
        let mut huge = b"TZif2".to_vec();
        huge.resize(44, 0xff);
        assert!(parse(&huge).is_none());
    }
}
