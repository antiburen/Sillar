//! Zonas horarias: un desplazamiento fijo o una zona con su tabla de cambios, con la misma forma
//! que la tabla de `Date`: desde cada instante (ms desde 1970) rigen esos segundos al este de
//! UTC. Si la ultima entrada repite el desplazamiento de la anterior, la tabla esta calculada
//! hasta su instante y despues cada ano sigue las reglas del ultimo que tiene el mismo
//! calendario.

use crate::format;
use crate::iso::{DateTime, IsoDate, Time, check_instant, epoch_days, from_epoch_days};
use crate::units::NS_PER_DAY;
use crate::{Error, R};
use std::rc::Rc;

const MS_PER_DAY: i64 = 86_400_000;

/// Una zona con nombre.
#[derive(Clone, PartialEq, Debug)]
pub struct NamedZone {
    /// El identificador IANA, con sus mayusculas y sin unir alias.
    pub id: Rc<str>,
    /// El canonico, para comparar zonas.
    pub canonical: Rc<str>,
    pub changes: Rc<[(i64, i32)]>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum TimeZone {
    /// Minutos al este de UTC.
    Offset(i32),
    Named(NamedZone),
}

/// `disambiguation`.
#[derive(Clone, Copy, PartialEq)]
pub enum Disambiguation {
    Compatible,
    Earlier,
    Later,
    Reject,
}

/// Hasta donde esta calculada la tabla, si lo dice.
fn table_end(changes: &[(i64, i32)]) -> Option<i64> {
    match changes {
        [.., (_, before), (end, last)] if before == last => Some(*end),
        _ => None,
    }
}

fn year_of(ms: i64) -> i64 {
    from_epoch_days(ms.div_euclid(MS_PER_DAY)).0
}

fn january(year: i64) -> i64 {
    epoch_days(year, 1, 1)
}

/// El ultimo ano anterior al de `end` con el mismo calendario que `year` (empieza el mismo dia
/// de la semana y es igual de largo). 40 anos bastan siempre.
fn same_calendar(year: i64, end: i64) -> Option<i64> {
    let shape = |y: i64| (january(y).rem_euclid(7), january(y + 1) - january(y));
    let last = year_of(end);
    let wanted = shape(year);
    (1..=40).map(|back| last - back).find(|y| shape(*y) == wanted)
}

impl NamedZone {
    /// Segundos al este de UTC en el instante `ms`.
    pub fn offset_seconds(&self, ms: i64) -> i32 {
        let ms = match table_end(&self.changes) {
            Some(end) if ms > end => {
                let year = year_of(ms);
                same_calendar(year, end).map_or(ms, |y| ms - (january(year) - january(y)) * MS_PER_DAY)
            }
            _ => ms,
        };
        let i = self.changes.partition_point(|c| c.0 <= ms);
        self.changes.get(i.saturating_sub(1)).map_or(0, |c| c.1)
    }

    /// Los instantes (ms) de la tabla en que cambia el desplazamiento, entre dos.
    fn changes_between(&self, from: i64, to: i64) -> impl Iterator<Item = i64> + '_ {
        let start = self.changes.partition_point(|c| c.0 < from).max(1);
        (start..self.changes.len())
            .take_while(move |i| self.changes[*i].0 < to)
            .filter(|i| self.changes[*i].1 != self.changes[*i - 1].1)
            .map(|i| self.changes[i].0)
    }

    /// Los cambios que las reglas ponen en un ano posterior al final de la tabla.
    fn projected(&self, year: i64, end: i64) -> Vec<i64> {
        let Some(source) = same_calendar(year, end) else { return Vec::new() };
        let shift = (january(year) - january(source)) * MS_PER_DAY;
        self.changes_between(january(source) * MS_PER_DAY, january(source + 1) * MS_PER_DAY).map(|t| t + shift).filter(|t| *t > end).collect()
    }

    /// El primer cambio posterior a `ms`.
    fn next_change(&self, ms: i64) -> Option<i64> {
        let end = table_end(&self.changes);
        let limit = end.map_or(i64::MAX, |e| e + 1);
        if let Some(t) = self.changes_between(ms.saturating_add(1), limit).next() {
            return Some(t);
        }
        let end = end?;
        let first = year_of(ms.max(end));
        (first..first + 40).find_map(|y| self.projected(y, end).into_iter().find(|t| *t > ms))
    }

    /// El ultimo cambio anterior a `ms` (sin incluirlo).
    fn previous_change(&self, ms: i64) -> Option<i64> {
        let end = table_end(&self.changes);
        if let Some(end) = end
            && ms > end
        {
            let top = year_of(ms);
            let found = (year_of(end).max(top - 40)..=top).rev().find_map(|y| self.projected(y, end).into_iter().rev().find(|t| *t < ms));
            if found.is_some() {
                return found;
            }
        }
        let limit = end.map_or(ms, |e| ms.min(e + 1));
        let mut i = self.changes.partition_point(|c| c.0 < limit);
        while i > 1 {
            i -= 1;
            if self.changes[i].1 != self.changes[i - 1].1 {
                return Some(self.changes[i].0);
            }
        }
        None
    }
}

impl TimeZone {
    pub fn id(&self) -> String {
        match self {
            TimeZone::Offset(m) => format::offset_minutes(i64::from(*m)),
            TimeZone::Named(z) => z.id.to_string(),
        }
    }

    /// TimeZoneEquals.
    pub fn equals(&self, other: &TimeZone) -> bool {
        match (self, other) {
            (TimeZone::Offset(a), TimeZone::Offset(b)) => a == b,
            (TimeZone::Named(a), TimeZone::Named(b)) => a.canonical == b.canonical,
            _ => false,
        }
    }

    /// GetOffsetNanosecondsFor.
    pub fn offset_nanos(&self, ns: i128) -> i64 {
        match self {
            TimeZone::Offset(m) => i64::from(*m) * 60_000_000_000,
            TimeZone::Named(z) => i64::from(z.offset_seconds(ns.div_euclid(1_000_000) as i64)) * 1_000_000_000,
        }
    }

    /// GetISODateTimeFor.
    pub fn local(&self, ns: i128) -> R<DateTime> {
        DateTime::from_utc_nanos(ns + i128::from(self.offset_nanos(ns)))
    }

    /// GetPossibleEpochNanoseconds.
    pub fn possible(&self, dt: DateTime) -> R<Vec<i128>> {
        let local = dt.utc_nanos();
        let out = match self {
            TimeZone::Offset(m) => {
                let t = local - i128::from(*m) * 60_000_000_000;
                DateTime::from_utc_nanos(t)?.date.check_days_range()?;
                vec![t]
            }
            TimeZone::Named(_) => {
                dt.date.check_days_range()?;
                let mut out: Vec<i128> = Vec::with_capacity(2);
                for probe in [local - NS_PER_DAY, local, local + NS_PER_DAY] {
                    let offset = self.offset_nanos(probe);
                    let t = local - i128::from(offset);
                    if self.offset_nanos(t) == offset && !out.contains(&t) {
                        out.push(t);
                    }
                }
                out.sort_unstable();
                out
            }
        };
        for t in &out {
            check_instant(*t)?;
        }
        Ok(out)
    }

    /// DisambiguatePossibleEpochNanoseconds.
    pub fn disambiguate(&self, possible: &[i128], dt: DateTime, how: Disambiguation) -> R<i128> {
        let ambiguous = || Error::range("wall-clock time is ambiguous or does not exist in this time zone");
        if let Some((first, last)) = possible.first().zip(possible.last()) {
            return match how {
                _ if possible.len() == 1 => Ok(*first),
                Disambiguation::Earlier | Disambiguation::Compatible => Ok(*first),
                Disambiguation::Later => Ok(*last),
                Disambiguation::Reject => Err(ambiguous()),
            };
        }
        if how == Disambiguation::Reject {
            return Err(ambiguous());
        }
        // En el hueco de un cambio de hora: se corre lo que dura el hueco.
        let local = dt.utc_nanos();
        let before = self.offset_nanos(check_instant(local - NS_PER_DAY)?);
        let after = self.offset_nanos(check_instant(local + NS_PER_DAY)?);
        let gap = i128::from(after - before);
        let shift = if how == Disambiguation::Earlier { -gap } else { gap };
        let moved = dt.add_nanos(shift)?;
        let possible = self.possible(moved)?;
        let pick = if how == Disambiguation::Earlier { possible.first() } else { possible.last() };
        pick.copied().ok_or_else(ambiguous)
    }

    /// GetEpochNanosecondsFor.
    pub fn epoch_nanos(&self, dt: DateTime, how: Disambiguation) -> R<i128> {
        let possible = self.possible(dt)?;
        self.disambiguate(&possible, dt, how)
    }

    /// GetStartOfDay.
    pub fn start_of_day(&self, date: IsoDate) -> R<i128> {
        let dt = DateTime::new(date, Time::default());
        if let Some(t) = self.possible(dt)?.first() {
            return Ok(*t);
        }
        // La medianoche cae en un hueco: el dia empieza en el cambio.
        let local = dt.utc_nanos();
        let mut t = self.next_transition(local - NS_PER_DAY);
        for _ in 0..8 {
            match t {
                Some(x) if x + i128::from(self.offset_nanos(x)) <= local => t = self.next_transition(x),
                _ => break,
            }
        }
        check_instant(t.ok_or_else(|| Error::range("no start of day in this time zone"))?)
    }

    pub fn next_transition(&self, ns: i128) -> Option<i128> {
        let TimeZone::Named(z) = self else { return None };
        let t = i128::from(z.next_change(ns.div_euclid(1_000_000) as i64)?) * 1_000_000;
        check_instant(t).ok()
    }

    pub fn previous_transition(&self, ns: i128) -> Option<i128> {
        let TimeZone::Named(z) = self else { return None };
        // El primer ms que ya no es anterior.
        let ms = ns.div_euclid(1_000_000) + i128::from(ns.rem_euclid(1_000_000) != 0);
        let t = i128::from(z.previous_change(ms as i64)?) * 1_000_000;
        check_instant(t).ok()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Europa central de 2023 a 2026, calculada hasta el final de 2026.
    pub(crate) fn madrid() -> TimeZone {
        let at = |y, m, d| (epoch_days(y, m, d) * 86_400 + 3600) * 1000;
        let mut changes = vec![(at(2022, 10, 30), 3600)];
        for (y, spring, autumn) in [(2023, 26, 29), (2024, 31, 27), (2025, 30, 26), (2026, 29, 25)] {
            changes.push((at(y, 3, spring), 7200));
            changes.push((at(y, 10, autumn), 3600));
        }
        changes.push((at(2026, 12, 31), 3600));
        TimeZone::Named(NamedZone { id: "Europe/Madrid".into(), canonical: "Europe/Madrid".into(), changes: changes.into() })
    }

    fn at(y: i32, m: u8, d: u8, h: u8, min: u8) -> DateTime {
        DateTime::new(IsoDate { year: y, month: m, day: d }, Time { hour: h, minute: min, ..Time::default() })
    }

    #[test]
    fn gaps_and_repeated_hours() {
        let z = madrid();
        let gap = at(2024, 3, 31, 2, 30);
        assert!(z.possible(gap).unwrap().is_empty());
        let later = z.epoch_nanos(gap, Disambiguation::Compatible).unwrap();
        assert_eq!(z.local(later).unwrap(), at(2024, 3, 31, 3, 30));
        let earlier = z.epoch_nanos(gap, Disambiguation::Earlier).unwrap();
        assert_eq!(z.local(earlier).unwrap(), at(2024, 3, 31, 1, 30));
        assert_eq!(z.possible(at(2024, 10, 27, 2, 30)).unwrap().len(), 2);
        assert!(z.epoch_nanos(gap, Disambiguation::Reject).is_err());
    }

    #[test]
    fn transitions_follow_the_rules_past_the_table() {
        let z = madrid();
        // 2031 empieza en miercoles, como 2025: hereda sus cambios.
        let start = at(2031, 1, 1, 0, 0).utc_nanos();
        let next = z.next_transition(start).unwrap();
        assert_eq!(z.local(next).unwrap(), at(2031, 3, 30, 3, 0));
        assert_eq!(z.previous_transition(next + 1), Some(next));
        assert!(z.previous_transition(next).unwrap() < start);
        assert_eq!(z.previous_transition(at(2022, 1, 1, 0, 0).utc_nanos()), None);
    }
}
