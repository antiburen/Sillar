use super::*;

const DATE: Kind = Kind::Moment(MomentType::Date);
const TIME: Kind = Kind::Moment(MomentType::Time);

#[test]
fn values_and_numbers_go_both_ways() {
    use MomentType::{Date, DateTime, Month, Time, Week};
    for (ty, value, x) in [
        (Date, "2024-03-15", 1_710_460_800_000.0),
        (Month, "2024-03", 650.0),
        (Week, "2024-W10", 1_709_510_400_000.0),
        (Time, "10:00", 36_000_000.0),
        (DateTime, "2024-03-15T10:00", 1_710_496_800_000.0),
    ] {
        assert_eq!(number(Kind::Moment(ty), value), Some(x), "{value}");
        assert_eq!(format(ty, x).as_deref(), Some(value));
    }
    assert_eq!(number(DATE, "2023-02-29"), None);
    assert_eq!(number(DATE, "275760-09-14"), None);
    assert_eq!(number(Kind::Moment(Week), "2023-W53"), None);
    assert!(number(Kind::Moment(Week), "2020-W53").is_some());
    assert_eq!(format(Time, 90_061_001.0).as_deref(), Some("01:01:01.001"));
    assert_eq!(sanitize(DateTime, "2024-01-01 10:00:00.000").as_deref(), Some("2024-01-01T10:00"));
    assert_eq!(sanitize(DateTime, "2024-01-01T10:00:05.100").as_deref(), Some("2024-01-01T10:00:05.1"));
    assert_eq!(sanitize(Time, "10:00:00").as_deref(), Some("10:00:00"));
}

fn after(kind: Kind, attrs: [&str; 3], value: &str, n: f64, up: bool) -> String {
    let [min, max, step] = attrs.map(|a| (!a.is_empty()).then_some(a));
    let limits = Limits::new(kind, min, max, step, None);
    let Kind::Moment(ty) = kind else { unreachable!() };
    limits.stepped(number(kind, value), n, up).and_then(|x| format(ty, x)).unwrap_or_else(|| value.to_string())
}

#[test]
fn steps_align_first_and_stay_within_the_limits() {
    let week = Kind::Moment(MomentType::Week);
    assert_eq!(after(DATE, ["", "", ""], "", 1.0, true), "1970-01-02");
    assert_eq!(after(week, ["", "", ""], "", 1.0, true), "1970-W02");
    assert_eq!(after(week, ["", "", ""], "", 1.0, false), "1970-W01");
    assert_eq!(after(DATE, ["2024-03-01", "", "7"], "2024-03-16", 1.0, true), "2024-03-22");
    assert_eq!(after(DATE, ["2024-03-01", "", "7"], "2024-03-16", 1.0, false), "2024-03-15");
    assert_eq!(after(DATE, ["", "2024-03-15", ""], "2024-03-20", 1.0, true), "2024-03-20");
    assert_eq!(after(TIME, ["", "", ""], "23:59", 1.0, true), "23:59");
    assert_eq!(after(TIME, ["", "", "900"], "10:05", 1.0, true), "10:15");
    assert_eq!(after(TIME, ["", "", ""], "", 1.0, false), "00:00");
    assert_eq!(after(DATE, ["2024-03-10", "", ""], "", 1.0, false), "2024-03-10");
    let at_seven = Limits::new(Kind::Number, Some("7"), None, None, None);
    assert_eq!(at_seven.stepped(None, 1.0, false), Some(7.0));
    assert_eq!(at_seven.stepped(Some(3.0), 1.0, false), None);
    assert_eq!(after(TIME, ["22:00", "02:00", ""], "10:00", 1.0, true), "10:00");
}

#[test]
fn a_time_range_may_go_past_midnight() {
    let limits = Limits::new(TIME, Some("22:00"), Some("02:00"), None, None);
    let at = |v| number(TIME, v).unwrap();
    assert!(!limits.underflow(at("23:30")) && !limits.overflow(at("01:00")));
    assert!(limits.underflow(at("12:00")) && limits.overflow(at("12:00")));
}

#[test]
fn messages_name_the_limits_and_the_nearest_values() {
    let es = Style::of("es-ES");
    let say = |kind, min: &str, max: &str, step: &str, value: &str| {
        let [min, max, step] = [min, max, step].map(|a| (!a.is_empty()).then_some(a));
        range_message(&Limits::new(kind, min, max, step, None), number(kind, value).unwrap(), &es)
    };
    // Los textos van en el idioma de la interfaz; las fechas, en el del estilo.
    assert!(say(DATE, "2024-04-01", "", "", "2024-03-15").unwrap().contains("01/04/2024"));
    assert!(say(DATE, "2024-03-01", "2024-03-16", "7", "2024-03-16").unwrap().contains("15/03/2024"));
    assert!(say(DATE, "2024-03-01", "2024-03-16", "7", "2024-03-15").is_none());
    let two = say(Kind::Number, "", "", "", "5.5").unwrap();
    assert!(two.contains('5') && two.contains('6'), "{two}");
    assert_eq!(Limits::new(Kind::Number, None, None, Some("0.1"), None).stepped(Some(0.2), 1.0, true), Some(0.3));
}

#[test]
fn each_language_says_values_its_way() {
    let (es, en) = (Style::of("es-ES"), Style::of("en-US"));
    assert_eq!(es.describe(MomentType::Time, "09:00"), "9:00");
    assert_eq!(es.describe(MomentType::Time, "10:00:00.5"), "10:00:00,500");
    assert_eq!(en.describe(MomentType::Time, "00:00"), "12:00 AM");
    assert_eq!(es.describe(MomentType::DateTime, "2024-03-16T00:00"), "16/03/2024 0:00");
    assert_eq!(en.describe(MomentType::DateTime, "2024-03-16T13:05"), "03/16/2024 1:05 PM");
    assert_eq!(es.describe(MomentType::Month, "2024-04"), "abril de 2024");
    assert_eq!(en.describe(MomentType::Week, "2024-W09"), "Week 09, 2024");
}

#[test]
fn a_value_is_a_valid_floating_point_number_or_nothing() {
    // Comparado con Chrome, que solo se aparta en `1.e5`: la norma pide cifras tras el punto.
    for ok in [".5", "-.5", "1e+2", "1E5", "-0", "00012", "3.25e-2"] {
        assert!(valid_float(ok), "{ok}");
    }
    for bad in ["", "+5", "1.e5", "1.", " 5", "5 ", "Infinity", "NaN", "1e999", "0x10", "-", "e5", "1e", "1..5", "--1"] {
        assert!(!valid_float(bad), "{bad}");
    }
}
