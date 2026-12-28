//! Las fechas que se ensenan; el calculo esta en `sillar_profile::dates`.

use crate::strings as s;
#[cfg(test)]
use sillar_profile::dates::local_offset;
pub use sillar_profile::dates::{civil, local_civil, local_day};

pub fn date_label(ts: i64) -> String {
    let today = local_day(crate::profile::now());
    let day = local_day(ts);
    let (y, m, d, _, _) = local_civil(ts);
    match today - day {
        0 => s::TODAY.into(),
        1 => s::YESTERDAY.into(),
        _ => format!("{d:02}/{m:02}/{y}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn civil_dates() {
        assert_eq!(super::civil(0), (1970, 1, 1, 0, 0));
        assert_eq!(super::civil(1_797_379_200 + 3600 * 13 + 60 * 5), (2026, 12, 16, 13, 5));
        assert_eq!(super::civil(951_782_400), (2000, 2, 29, 0, 0));
    }

    #[test]
    fn local_dates_follow_windows() {
        for ts in [0, 951_782_400, 1_797_379_200, 1_782_900_000] {
            let o = sillar_sys::time::offsets_at(ts * 1000).unwrap();
            let off = i64::from(o.total_minutes) * 60;
            assert_eq!(super::local_offset(ts), off);
            assert_eq!(super::local_civil(ts), super::civil(ts + off));
            assert_eq!(super::local_day(ts), (ts + off).div_euclid(86_400));
        }
    }
}
