use super::*;
use sillar_formvalue::Kind;

fn text(m: &Moment, ty: MomentType, style: &Style, seconds: bool) -> String {
    style
        .pieces(ty, seconds)
        .into_iter()
        .map(|p| match p {
            Piece::Field(f) => m.text(ty, style, f),
            Piece::Fixed(s) => s.to_string(),
        })
        .collect()
}

fn shown(language: &str, ty: MomentType, value: &str, seconds: bool) -> String {
    let style = Style::of(language);
    let mut m = Moment::default();
    m.sync(ty, &style, value);
    text(&m, ty, &style, seconds)
}

#[test]
fn dates_and_times_are_written_as_each_language_does() {
    use MomentType::{Date, DateTime, Month, Time, Week};
    assert_eq!(shown("es-ES", Date, "", false), "dd/mm/aaaa");
    assert_eq!(shown("es-ES", Date, "2024-03-05", false), "05/03/2024");
    assert_eq!(shown("en-US", Date, "", false), "mm/dd/yyyy");
    assert_eq!(shown("en-US", Date, "2024-03-05", false), "03/05/2024");
    assert_eq!(shown("es-ES", Time, "", false), "--:--");
    assert_eq!(shown("en-US", Time, "", false), "--:-- --");
    assert_eq!(shown("es-ES", Time, "14:07", false), "14:07");
    assert_eq!(shown("en-US", Time, "14:07", false), "02:07 PM");
    assert_eq!(shown("es-ES", Time, "14:07:09", true), "14:07:09");
    assert_eq!(shown("es-ES", DateTime, "2024-03-05T14:07", false), "05/03/2024 14:07");
    assert_eq!(shown("en-US", DateTime, "2024-03-05T14:07", false), "03/05/2024 02:07 PM");
    assert_eq!(shown("es-ES", Month, "2024-03", false), "marzo de 2024");
    assert_eq!(shown("es-ES", Month, "", false), "---------- de ----");
    assert_eq!(shown("en-US", Month, "2024-03", false), "March 2024");
    assert_eq!(shown("es-ES", Week, "2024-W10", false), "Semana 10, 2024");
    assert_eq!(shown("en-US", Week, "", false), "Week --, ----");
    // Lo que no es un valor valido no deja nada escrito.
    assert_eq!(shown("es-ES", Date, "2023-02-29", false), "dd/mm/aaaa");
    assert_eq!(shown("es-ES", Week, "2023-W53", false), "Semana --, ----");
}

/// Teclea en un campo vacio y da su valor y lo que se ve.
fn typed(language: &str, ty: MomentType, keys: &str) -> (String, String) {
    let style = Style::of(language);
    let parts = Moment::parts(ty, &style, false);
    let mut m = Moment::default();
    m.sync(ty, &style, "");
    for c in keys.chars() {
        m.type_char(c, &style, &parts);
    }
    (m.value(ty, &style, false), text(&m, ty, &style, false))
}

#[test]
fn typing_fills_one_part_after_another() {
    use MomentType::{Date, Month, Time, Week};
    assert_eq!(typed("es-ES", Date, "05032024").0, "2024-03-05");
    // Una cifra que no admite otra detras salta sola; los separadores no hacen nada.
    assert_eq!(typed("es-ES", Date, "532024").0, "2024-03-05");
    assert_eq!(typed("es-ES", Date, "5/3/2024").0, "2024-03-05");
    assert_eq!(typed("es-ES", Date, "1/2").1, "12/mm/aaaa");
    assert_eq!(typed("en-US", Date, "03052024").0, "2024-03-05");
    assert_eq!(typed("es-ES", Date, "0503"), (String::new(), "05/03/aaaa".to_string()));
    // Lo que se pasa se queda en el mayor.
    assert_eq!(typed("es-ES", Date, "32").1, "31/mm/aaaa");
    assert_eq!(typed("es-ES", Time, "25").1, "23:--");
    assert_eq!(typed("es-ES", Time, "1461").0, "14:59");
    // Los ceros esperan a la cifra siguiente.
    assert_eq!(typed("es-ES", Date, "0").1, "00/mm/aaaa");
    assert_eq!(typed("es-ES", Date, "00").1, "01/mm/aaaa");
    assert_eq!(typed("en-US", Time, "00").1, "12:-- --");
    assert_eq!(typed("es-ES", Time, "0005").0, "00:05");
    // Una fecha que no existe no da valor.
    assert_eq!(typed("es-ES", Date, "31022024").0, "");
    assert_eq!(typed("es-ES", Time, "1407").0, "14:07");
    assert_eq!(typed("en-US", Time, "0207p").0, "14:07");
    assert_eq!(typed("en-US", Time, "1207a").0, "00:07");
    assert_eq!(typed("en-US", Time, "0207").0, "");
    assert_eq!(typed("es-ES", Month, "32024").0, "2024-03");
    assert_eq!(typed("es-ES", Week, "102024").0, "2024-W10");
}

#[test]
fn a_partly_written_field_is_bad_input() {
    let style = Style::of("es-ES");
    let ty = MomentType::Date;
    let parts = Moment::parts(ty, &style, false);
    let mut m = Moment::default();
    m.sync(ty, &style, "");
    assert!(!m.bad(ty, &style, false));
    m.type_char('0', &style, &parts);
    assert!(!m.bad(ty, &style, false));
    m.leave();
    assert!(m.bad(ty, &style, false));
    m.clear(&parts);
    assert!(!m.bad(ty, &style, false));
    // Una hora en la que faltan los segundos vale.
    let mut t = Moment::default();
    t.sync(MomentType::Time, &style, "");
    let with_seconds = Moment::parts(MomentType::Time, &style, true);
    for c in "1400".chars() {
        t.type_char(c, &style, &with_seconds);
    }
    assert_eq!(t.value(MomentType::Time, &style, true), "14:00");
}

fn arrows(ty: MomentType, min: Option<&str>, max: Option<&str>, step: Option<&str>) -> Arrows {
    Arrows { limits: Limits::new(Kind::Moment(ty), min, max, step, None), year: 2000 }
}

/// El valor tras pulsar las flechas de `keys` (`+` arriba, `-` abajo) en la parte `part`.
fn pressed(ty: MomentType, value: &str, part: usize, keys: &str, arrows: Arrows) -> String {
    let style = Style::of("es-ES");
    let parts = Moment::parts(ty, &style, false);
    let mut m = Moment::default();
    m.sync(ty, &style, value);
    m.choose(part, parts.len());
    for c in keys.chars() {
        m.step(c == '+', &style, &parts, &arrows);
    }
    text(&m, ty, &style, false)
}

#[test]
fn the_arrows_step_the_chosen_part_and_wrap_around() {
    use MomentType::{Date, Time};
    let free = arrows(Time, None, None, None);
    assert_eq!(pressed(Time, "23:00", 0, "+", free), "00:00");
    assert_eq!(pressed(Time, "23:00", 1, "-", free), "23:59");
    assert_eq!(pressed(Time, "", 0, "-", free), "23:--");
    assert_eq!(pressed(Time, "10:00", 1, "++", arrows(Time, None, None, Some("900"))), "10:30");
    assert_eq!(pressed(Time, "10:05", 1, "+", arrows(Time, None, None, Some("900"))), "10:15");
    assert_eq!(pressed(Time, "10:00", 0, "++", arrows(Time, None, None, Some("7200"))), "14:00");
    assert_eq!(pressed(Time, "11:00", 0, "++", arrows(Time, Some("10:00"), Some("12:00"), None)), "10:00");
    let march = arrows(Date, Some("2024-03-01"), Some("2024-03-16"), Some("7"));
    assert_eq!(pressed(Date, "2024-03-15", 0, "++", march), "01/03/2024");
    let years = arrows(Date, Some("2023-05-10"), Some("2025-02-20"), None);
    assert_eq!(pressed(Date, "2024-03-15", 2, "++", years), "15/03/2023");
    assert_eq!(pressed(Date, "", 2, "-", arrows(Date, None, None, None)), "dd/mm/2000");
    // Las fracciones de segundo del valor no se pierden al editar otra parte.
    let style = Style::of("es-ES");
    let mut m = Moment::default();
    m.sync(Time, &style, "10:20:30.5");
    m.step(true, &style, &Moment::parts(Time, &style, true), &free);
    assert_eq!(m.value(Time, &style, true), "11:20:30.5");
    m.clear(&Moment::parts(Time, &style, true));
    assert_eq!(m.value(Time, &style, true), "");
}
