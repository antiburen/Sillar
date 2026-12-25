//! `document.lastModified`: la fecha de la cabecera `Last-Modified` o, sin ella, la de ahora, en la
//! hora local y como `MM/DD/YYYY hh:mm:ss`.

use crate::cx::Cx;

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Una fecha `IMF-fixdate` de HTTP (`Sun, 06 Nov 1994 08:49:37 GMT`) en ms desde 1970. Las dos
/// formas en desuso no se entienden.
pub fn parse_http_date(s: &str) -> Option<i64> {
    let mut words = s.split_ascii_whitespace();
    words.next()?.strip_suffix(',')?;
    let day: i64 = words.next()?.parse().ok().filter(|d| (1..=31).contains(d))?;
    let name = words.next()?;
    let month = MONTHS.iter().position(|m| *m == name)? as i64 + 1;
    let year: i64 = words.next()?.parse().ok().filter(|y| (1601..=9999).contains(y))?;
    let mut time = words.next()?.split(':').map(|p| p.parse::<i64>().ok());
    let hour = time.next()??;
    let minute = time.next()??;
    let second = time.next()??;
    let in_range = (0..24).contains(&hour) && (0..60).contains(&minute) && (0..61).contains(&second);
    if !in_range || time.next().is_some() || words.next() != Some("GMT") || words.next().is_some() {
        return None;
    }
    Some((((days(year, month, day) * 24 + hour) * 60 + minute) * 60 + second) * 1000)
}

/// Dias desde 1970 de una fecha del calendario gregoriano.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// La fecha (ano, mes, dia) de ese numero de dias desde 1970.
fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, doy - (153 * mp + 2) / 5 + 1)
}

/// El instante `ms` (desde 1970) escrito en la zona de `changes` (desde cada instante, esos
/// segundos al este de UTC).
fn stamp(ms: i64, changes: &[(i64, i32)]) -> String {
    let offset = changes.iter().rev().find(|c| c.0 <= ms).or(changes.first()).map_or(0, |c| c.1);
    let s = ms.saturating_add(i64::from(offset) * 1000).div_euclid(1000);
    let (year, month, day) = date(s.div_euclid(86_400));
    let t = s.rem_euclid(86_400);
    format!("{month:02}/{day:02}/{year:04} {:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

/// Lo que da `document.lastModified`.
pub(crate) fn of(cx: &Cx) -> String {
    let ms = cx.page.borrow().last_modified;
    let ms = ms.unwrap_or_else(|| (cx.page.borrow().time_origin + cx.now()) as i64);
    // La zona la tiene la ventana de verdad: el documento en blanco de un marco es de la suya.
    let mut window = cx.self_rc();
    while let Some((up, _)) = crate::blank::up(&window) {
        window = up;
    }
    let changes = window.wk.time_zone.borrow();
    stamp(ms, &changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fecha_de_http_y_su_forma_local() {
        let ms = parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(ms, Some(784_111_777_000));
        assert_eq!(stamp(784_111_777_000, &[]), "11/06/1994 08:49:37");
        assert_eq!(stamp(784_111_777_000, &[(0, 3_600), (1_000_000_000_000, 7_200)]), "11/06/1994 09:49:37");
        // Cambia de dia, de mes y de ano.
        assert_eq!(stamp(parse_http_date("Fri, 31 Dec 1999 23:30:00 GMT").unwrap(), &[(0, 3_600)]), "01/01/2000 00:30:00");
        assert_eq!(stamp(parse_http_date("Thu, 29 Feb 2024 00:10:00 GMT").unwrap(), &[(0, -3_600)]), "02/28/2024 23:10:00");
        for bad in ["", "ayer", "Sun, 06 Nov 1994 08:49:37", "Sun, 32 Nov 1994 08:49:37 GMT", "Sun, 06 Nov 99999999999 08:49:37 GMT"] {
            assert_eq!(parse_http_date(bad), None, "{bad}");
        }
    }
}
