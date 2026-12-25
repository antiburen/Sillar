//! Las cadenas que escriben `toString` y sus parientes.

use crate::calendar::Calendar;
use crate::duration::{Duration, add_time};
use crate::iso::{DateTime, IsoDate, Time};
use crate::num::{RoundingMode, round_to_increment};
use crate::units::Unit;
use std::fmt::Write;

/// Cifras de los segundos.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Precision {
    /// Las que hagan falta.
    Auto,
    Digits(u8),
    /// Sin segundos.
    Minute,
}

/// `calendarName`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShowCalendar {
    Auto,
    Always,
    Never,
    Critical,
}

pub fn year(y: i32) -> String {
    if (0..=9999).contains(&y) { format!("{y:04}") } else { format!("{}{:06}", if y < 0 { '-' } else { '+' }, y.unsigned_abs()) }
}

pub fn date(d: IsoDate) -> String {
    format!("{}-{:02}-{:02}", year(d.year), d.month, d.day)
}

/// FormatFractionalSeconds.
fn fraction(out: &mut String, nanos: u32, precision: Precision) {
    let digits = format!("{nanos:09}");
    let part = match precision {
        Precision::Auto => digits.trim_end_matches('0'),
        Precision::Digits(n) => &digits[..usize::from(n.min(9))],
        Precision::Minute => "",
    };
    if !part.is_empty() {
        out.push('.');
        out.push_str(part);
    }
}

pub fn time(t: Time, precision: Precision) -> String {
    let mut s = format!("{:02}:{:02}", t.hour, t.minute);
    if precision != Precision::Minute {
        let _ = write!(s, ":{:02}", t.second);
        fraction(&mut s, t.subsecond(), precision);
    }
    s
}

pub fn date_time(dt: DateTime, precision: Precision) -> String {
    format!("{}T{}", date(dt.date), time(dt.time, precision))
}

/// FormatCalendarAnnotation.
pub fn calendar(c: Calendar, show: ShowCalendar) -> String {
    match show {
        ShowCalendar::Never => String::new(),
        ShowCalendar::Auto if c == Calendar::Iso => String::new(),
        ShowCalendar::Critical => format!("[!u-ca={}]", c.id()),
        _ => format!("[u-ca={}]", c.id()),
    }
}

/// `+HH:MM` de unos minutos.
pub fn offset_minutes(min: i64) -> String {
    let m = min.unsigned_abs();
    format!("{}{:02}:{:02}", if min < 0 { '-' } else { '+' }, m / 60, m % 60)
}

/// El desplazamiento redondeado al minuto.
pub fn offset_rounded(nanos: i64) -> String {
    let minute = 60_000_000_000;
    offset_minutes((round_to_increment(i128::from(nanos), minute, RoundingMode::HalfExpand) / minute) as i64)
}

/// FormatUTCOffsetNanoseconds: con segundos solo si los hay.
pub fn offset_exact(nanos: i64) -> String {
    let abs = nanos.unsigned_abs();
    let (s, sub) = (abs / 1_000_000_000, (abs % 1_000_000_000) as u32);
    let mut out = format!("{}{:02}:{:02}", if nanos < 0 { '-' } else { '+' }, s / 3600, s / 60 % 60);
    if s % 60 != 0 || sub != 0 {
        let _ = write!(out, ":{:02}", s % 60);
        fraction(&mut out, sub, Precision::Auto);
    }
    out
}

/// TemporalDurationToString. Los valores ya estan validados.
pub fn duration(d: &Duration, precision: Precision) -> String {
    let sign = d.sign();
    let abs = d.abs();
    let mut date = String::new();
    for (i, suffix) in [(0, 'Y'), (1, 'M'), (2, 'W'), (3, 'D')] {
        if abs.0[i] != 0.0 {
            let _ = write!(date, "{}{suffix}", abs.int(i));
        }
    }
    let mut t = String::new();
    for (i, suffix) in [(4, 'H'), (5, 'M')] {
        if abs.0[i] != 0.0 {
            let _ = write!(t, "{}{suffix}", abs.int(i));
        }
    }
    let seconds = (6..10).fold(0i128, |sum, i| add_time(sum, abs.int(i) * Unit::ALL[i].nanos()).unwrap_or(sum));
    let seconds_on_top = d.largest_unit() >= Unit::Second;
    if seconds != 0 || seconds_on_top || precision != Precision::Auto {
        let _ = write!(t, "{}", seconds / 1_000_000_000);
        fraction(&mut t, (seconds % 1_000_000_000) as u32, precision);
        t.push('S');
    }
    let mut out = String::new();
    if sign < 0 {
        out.push('-');
    }
    out.push('P');
    out.push_str(&date);
    if !t.is_empty() {
        out.push('T');
        out.push_str(&t);
    }
    out
}
