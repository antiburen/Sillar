use super::*;

/// El 24 de diciembre de 2026 a las 09:30.
const NOW: f64 = 20_811.0 * DAY + 34_200_000.0;

fn model(ty: MomentType, language: &str, value: &str, attrs: [Option<&str>; 3]) -> Model {
    let [min, max, step] = attrs;
    let limits = Limits::new(Kind::Moment(ty), min, max, step, (!value.is_empty()).then_some(value));
    let seconds = crate::moment::wants_seconds(step, value);
    Model::new(ty, limits, Style::of(language), seconds, NOW, value)
}

fn date(value: &str) -> Model {
    model(MomentType::Date, "es", value, [None; 3])
}

/// El valor tras cada tecla; la que no mueve lo deja como estaba.
fn walk(mut m: Model, section: usize, keys: &[Move]) -> Vec<String> {
    keys.iter()
        .map(|k| {
            if let Some(v) = m.go(section, *k) {
                m.value = Some(v);
            }
            m.value.and_then(|v| m.string(v)).unwrap_or_default()
        })
        .collect()
}

#[test]
fn days_weeks_and_months_with_the_keys() {
    use Move::*;
    let got = walk(date("2024-03-15"), 0, &[Right, Down, Left, Up, PageDown, PageUp, Home, End, Home]);
    assert_eq!(got, ["2024-03-16", "2024-03-23", "2024-03-22", "2024-03-15", "2024-04-15", "2024-03-15", "2024-03-01", "2024-03-31", "2024-03-01"]);
    // El 31 de enero, un mes despues, es el ultimo de febrero.
    assert_eq!(walk(date("2024-01-31"), 0, &[PageDown]), ["2024-02-29"]);
    // Vacio, se parte de hoy.
    assert_eq!(walk(date(""), 0, &[Right]), ["2026-12-25"]);
    let week = model(MomentType::Week, "es", "2024-W10", [None; 3]);
    assert_eq!(walk(week, 0, &[Down, Up, Right, PageDown]), ["2024-W11", "2024-W10", "2024-W11", "2024-W15"]);
    let month = model(MomentType::Month, "es", "2024-03", [None; 3]);
    assert_eq!(walk(month, 0, &[Right, Down, PageDown, Home, End]), ["2024-04", "2024-08", "2025-08", "2025-01", "2025-12"]);
}

#[test]
fn min_max_and_step_bound_the_keys() {
    use Move::*;
    let bounded = model(MomentType::Date, "es", "2024-03-12", [Some("2024-03-10"), Some("2024-03-16"), None]);
    // Como en Chrome, lo que se pasa de un limite no mueve.
    assert_eq!(walk(bounded, 0, &[Down, PageDown, PageUp, Right]), ["2024-03-12", "2024-03-12", "2024-03-12", "2024-03-13"]);
    let outside = model(MomentType::Date, "es", "2024-05-12", [Some("2024-03-10"), Some("2024-03-16"), None]);
    assert_eq!(walk(outside, 0, &[Right]), ["2024-03-16"]);
    let weekly = model(MomentType::Date, "es", "2024-03-15", [Some("2024-03-01"), None, Some("7")]);
    assert_eq!(walk(weekly, 0, &[Right, Right, Up, Left]), ["2024-03-22", "2024-03-29", "2024-03-22", "2024-03-15"]);
}

#[test]
fn extreme_years_and_impossible_steps_end() {
    use Move::*;
    let first = date("0001-01-01");
    assert_eq!(walk(first, 0, &[Left, Up, PageUp, Home, Right]), ["0001-01-01", "0001-01-01", "0001-01-01", "0001-01-01", "0001-01-02"]);
    let last = date("275760-09-13");
    assert_eq!(walk(last, 0, &[Right, Down, PageDown, End, Left]), ["275760-09-13", "275760-09-13", "275760-09-13", "275760-09-13", "275760-09-12"]);
    // Los dias y meses que hay en las paginas de los extremos.
    let cells = first.days(Model::month_bounds().0);
    assert_eq!(cells.iter().flat_map(|w| &w.1).filter(|c| c.value.is_some() && !c.outside).count(), 31);
    let cells = last.days(Model::month_bounds().1);
    assert_eq!(cells.iter().flat_map(|w| &w.1).filter(|c| c.value.is_some() && !c.outside).count(), 13);
    let month = model(MomentType::Month, "es", "275760-09", [None; 3]);
    assert_eq!(month.months(Model::month_bounds().1).iter().filter(|c| c.value.is_some()).count(), 9);
    let week = model(MomentType::Week, "es", "275760-W37", [None; 3]);
    assert_eq!(walk(week, 0, &[Down]), ["275760-W37"]);
    // Un paso enorme desde un valor que no cabe en los limites: no vale ninguno.
    for (min, max) in [(None, Some("2024-01-05")), (Some("2024-01-05"), Some("2024-01-01")), (Some("0001-01-01"), Some("0001-01-01"))] {
        let none = model(MomentType::Date, "es", "2024-01-10", [min, max, Some("1000000")]);
        for k in [Left, Right, Up, Down, PageUp, PageDown, Home, End] {
            let _ = none.go(0, k);
        }
    }
    let none = model(MomentType::Date, "es", "2024-01-10", [None, Some("2024-01-05"), Some("1000000")]);
    assert_eq!(walk(none, 0, &[Left, Right]), ["2024-01-10", "2024-01-10"]);
    assert!(none.days(none.month()).iter().flat_map(|w| &w.1).all(|c| c.value.is_none()));
}

#[test]
fn time_columns() {
    use Move::*;
    let time = |lang, value, attrs| model(MomentType::Time, lang, value, attrs);
    let t = time("es", "10:00", [None; 3]);
    assert_eq!(t.sections(), 2);
    assert_eq!(walk(t, 0, &[Down, Up, Up, End, Down]), ["11:00", "10:00", "09:00", "23:00", "00:00"]);
    // Cada columna da la vuelta sin tocar las otras.
    assert_eq!(walk(time("es", "10:00", [None; 3]), 1, &[Up, Down]), ["10:59", "10:00"]);
    // Con un reloj de 12 horas, la hora da la vuelta dentro de su mitad del dia.
    let t = time("en-US", "11:15", [None; 3]);
    assert_eq!(t.sections(), 3);
    assert_eq!(walk(t, 0, &[Down]), ["00:15"]);
    assert_eq!(walk(time("en-US", "11:15", [None; 3]), 2, &[Down, Down]), ["23:15", "11:15"]);
    // Con pasos, al siguiente que vale.
    assert_eq!(walk(time("es", "10:00", [None, None, Some("900")]), 1, &[Down, Down, Up]), ["10:15", "10:30", "10:15"]);
    assert_eq!(walk(time("es", "00:00", [None, None, Some("5400")]), 0, &[Down, Down, Down]), ["01:30", "03:00", "04:30"]);
    // Un rango que pasa por medianoche.
    let night = time("es", "23:00", [Some("22:00"), Some("02:00"), None]);
    assert_eq!(walk(night, 0, &[Down, Down, Down, Down]), ["00:00", "01:00", "02:00", "22:00"]);
    // Un paso que solo deja un valor.
    assert_eq!(walk(time("es", "10:00", [None, None, Some("1000000000")]), 0, &[Down, Up]), ["10:00", "10:00"]);
    assert_eq!(walk(time("es", "10:00", [Some("10:00"), Some("10:00"), None]), 1, &[Down, Up]), ["10:00", "10:00"]);
}

#[test]
fn date_and_time_together() {
    use Move::*;
    let m = model(MomentType::DateTime, "es", "2024-03-15T10:00", [None; 3]);
    assert_eq!(m.sections(), 3);
    assert_eq!(walk(m, 0, &[Right, Down, PageUp]), ["2024-03-16T10:00", "2024-03-23T10:00", "2024-02-23T10:00"]);
    assert_eq!(walk(m, 1, &[Down]), ["2024-03-15T11:00"]);
    // El dia del limite se puede elegir, a la primera hora que vale.
    let m = model(MomentType::DateTime, "es", "2024-03-15T10:00", [None, Some("2024-03-16T08:00"), None]);
    assert_eq!(walk(m, 0, &[Right, Right]), ["2024-03-16T00:00", "2024-03-16T00:00"]);
}

#[test]
fn the_grid_as_each_language_shows_it() {
    let es = date("2024-03-15");
    assert_eq!(es.title(es.month()), "marzo de 2024");
    assert_eq!(es.weekdays(), ["L", "M", "X", "J", "V", "S", "D"]);
    let days = es.days(es.month());
    assert_eq!((days[0].0, days[0].1[0].text.as_str(), days[0].1[0].outside), (9, "26", true));
    assert!(days[2].1[4].selected);
    let us = model(MomentType::Date, "en-US", "2024-03-15", [None; 3]);
    assert_eq!(us.title(us.month()), "March 2024");
    assert_eq!(us.weekdays(), ["S", "M", "T", "W", "T", "F", "S"]);
    let days = us.days(us.month());
    assert_eq!((days[0].1[0].text.as_str(), days[2].1[5].selected), ("25", true));
    // Las semanas de un campo de semana empiezan en lunes en cualquier idioma.
    let week = model(MomentType::Week, "en-US", "2024-W11", [None; 3]);
    assert_eq!(week.weekdays()[0], "M");
    let days = week.days(week.month());
    assert!(days.iter().any(|w| w.0 == 11 && w.1.iter().all(|c| c.selected)));
    assert_eq!(es.months(es.month())[2].text, "mar");
    // Hoy queda señalado.
    let today = date("");
    assert_eq!(today.days(today.month()).iter().flat_map(|w| &w.1).filter(|c| c.today).map(|c| c.text.clone()).collect::<Vec<_>>(), ["24"]);
}

#[test]
fn it_is_placed_inside_the_viewport() {
    use sillar_layout::Rect;
    let m = date("2024-03-15");
    let (w, h) = m.size();
    let at = |x, y| m.place(Rect::new(x, y, 120.0, 20.0), (800.0, 600.0)).map(|r| (r.x, r.y));
    // Debajo; sin sitio, encima; y si el campo se salio de la ventana, dentro de ella.
    assert_eq!(at(10.0, 10.0), Some((10.0, 30.0)));
    assert_eq!(at(750.0, 560.0), Some((800.0 - w, 560.0 - h)));
    assert_eq!(at(-50.0, -900.0), Some((0.0, 0.0)));
    assert_eq!(at(10.0, 900.0), Some((10.0, 600.0 - h)));
    assert_eq!(m.place(Rect::new(0.0, 0.0, 10.0, 10.0), (100.0, 50.0)), None);
    // Ninguna casilla se sale, en ningun tipo.
    for (ty, value) in [
        (MomentType::Date, "2024-03-15"),
        (MomentType::Week, "2024-W11"),
        (MomentType::Month, "2024-03"),
        (MomentType::Time, "10:00:30"),
        (MomentType::DateTime, "2024-03-15T10:00"),
    ] {
        for language in ["es", "en-US"] {
            let m = model(ty, language, value, [None; 3]);
            let (w, h) = m.size();
            let shown = m.show(Rect::new(0.0, 0.0, w, h), &State::default());
            let inside = |r: &Rect| r.x >= 0.0 && r.y >= 0.0 && r.right() <= w && r.bottom() <= h;
            assert!(shown.items.iter().all(|i| inside(&i.rect)) && shown.focus.iter().all(inside), "{ty:?} {language}");
        }
    }
}

/// Los sitios por los que pasa el tabulador desde el primero hasta volver a el.
fn round(m: &Model, back: bool) -> Vec<Stop> {
    let mut st = State::default();
    let mut out = Vec::new();
    loop {
        m.press(&mut st, Press::Tab { back });
        out.push(st.stop);
        if out.len() > 12 || st.stop == m.stop(&State::default()) {
            return out;
        }
    }
}

#[test]
fn tab_goes_round_as_in_chrome() {
    use Stop::{Clear, Column, Grid, Next, Prev, Title, Today};
    let day = date("2024-03-15");
    assert_eq!(round(&day, false), [Clear, Today, Title, Prev, Next, Grid]);
    assert_eq!(round(&day, true), [Next, Prev, Title, Today, Clear, Grid]);
    let week = model(MomentType::Week, "es", "2024-W11", [None; 3]);
    assert_eq!(round(&week, false), [Clear, Today, Title, Prev, Next, Grid]);
    let month = model(MomentType::Month, "es", "2024-03", [None; 3]);
    assert_eq!(round(&month, false), [Clear, Today, Prev, Next, Grid]);
    let time = model(MomentType::Time, "es", "10:00", [None; 3]);
    assert_eq!(round(&time, false), [Column(1), Column(0)]);
    let both = model(MomentType::DateTime, "es", "2024-03-15T10:00", [None; 3]);
    assert_eq!(round(&both, false), [Clear, Today, Column(0), Column(1), Title, Prev, Next, Grid]);
    // Lo desactivado se salta: hoy pasa de `max` y antes de marzo no hay nada.
    let tight = model(MomentType::Date, "es", "2024-03-15", [Some("2024-03-10"), Some("2024-04-30"), None]);
    assert_eq!(round(&tight, false), [Clear, Title, Next, Grid]);
}

#[test]
fn today_only_when_today_is_allowed() {
    // Hoy es jueves 24 de diciembre de 2026.
    for (attrs, on) in [
        ([None, None, None], true),
        ([Some("2026-12-25"), None, None], false),
        ([None, Some("2026-12-23"), None], false),
        ([Some("2026-12-24"), Some("2026-12-24"), None], true),
        ([Some("2026-12-01"), None, Some("7")], false),
        ([Some("2026-12-03"), None, Some("7")], true),
    ] {
        let m = model(MomentType::Date, "es", "2026-12-10", attrs);
        let mut st = State::default();
        let out = m.act(&mut st, Act::Today);
        assert_eq!(out.set.as_deref(), on.then_some("2026-12-24"), "{attrs:?}");
        assert_eq!(out.end, on.then_some(End::Commit), "{attrs:?}");
        let (w, h) = m.size();
        let shown = m.show(sillar_layout::Rect::new(0.0, 0.0, w, h), &st);
        let button = shown.items.iter().find(|i| i.text == "Hoy").unwrap();
        assert_eq!((button.act.is_some(), button.muted), (on, !on), "{attrs:?}");
    }
    // En fecha y hora se queda la hora, y el selector sigue abierto.
    let m = model(MomentType::DateTime, "es", "2024-03-15T10:00", [None; 3]);
    let out = m.act(&mut State::default(), Act::Today);
    assert_eq!((out.set.as_deref(), out.end), (Some("2026-12-24T10:00"), None));
}

#[test]
fn the_buttons_of_the_header_move_the_value_by_a_month() {
    let turn = |mut m: Model, by: i64| {
        let mut st = State::default();
        let out = m.act(&mut st, Act::Page(by));
        m.value = out.set.as_deref().and_then(|v| sillar_formvalue::number(Kind::Moment(m.ty), v)).or(m.value);
        (out.set.unwrap_or_default(), m.title(m.shown_month(&st)))
    };
    assert_eq!(turn(date("2024-03-16"), -1), ("2024-02-16".into(), "febrero de 2024".into()));
    assert_eq!(turn(date("2024-01-31"), 1), ("2024-02-29".into(), "febrero de 2024".into()));
    assert_eq!(turn(date(""), -1).0, "2026-11-24");
    let week = model(MomentType::Week, "es", "2024-W12", [None; 3]);
    assert_eq!((turn(week, -1).0, turn(week, 1).0), ("2024-W08".into(), "2024-W16".into()));
    // Sin salirse de `min`; y una rejilla de meses solo pasa de año.
    let m = model(MomentType::Date, "es", "2024-03-15", [Some("2024-02-20"), None, None]);
    assert_eq!(turn(m, -1).0, "2024-02-20");
    let month = model(MomentType::Month, "es", "2024-03", [None; 3]);
    assert_eq!(turn(month, -12), (String::new(), "2023".into()));
}

#[test]
fn the_list_of_months_shows_one_year() {
    use Move::*;
    let m = date("2024-03-15");
    let mut st = State { stop: Stop::Title, ..State::default() };
    assert_eq!(m.press(&mut st, Press::Enter), Outcome::default());
    let (w, h) = m.size();
    let rect = sillar_layout::Rect::new(0.0, 0.0, w, h);
    let shown = m.show(rect, &st);
    // El año, las dos flechas y sus doce meses, haya los que haya.
    assert_eq!(shown.items.len(), 15);
    assert_eq!(shown.items[0].text, "2024");
    assert_eq!(shown.items.iter().filter(|i| i.selected).map(|i| i.text.as_str()).collect::<Vec<_>>(), ["mar"]);
    // Las flechas recorren la lista sin tocar el valor, e Intro elige.
    for k in [Down, Right, PageDown] {
        assert_eq!(m.press(&mut st, Press::Move(k)), Outcome::default());
    }
    assert_eq!(m.show(rect, &st).items[0].text, "2025");
    assert_eq!(m.press(&mut st, Press::Enter).set.as_deref(), Some("2025-08-15"));
    assert_eq!((st.list, st.stop), (None, Stop::Grid));
    // Escape y Espacio la cierran sin elegir.
    for (close, stop) in [(Press::Escape, Stop::Grid), (Press::Space, Stop::Title)] {
        m.act(&mut st, Act::Title);
        assert_eq!(m.press(&mut st, close), Outcome::default());
        assert_eq!((st.list, st.stop), (None, stop));
    }
    // En los extremos no se sale, y los meses que no admiten nada quedan apagados.
    let last = date("275760-09-13");
    let mut st = State::default();
    last.act(&mut st, Act::Title);
    last.press(&mut st, Press::Move(PageDown));
    assert_eq!(st.list, Some(Model::month_bounds().1));
    assert_eq!(last.show(rect, &st).items.iter().filter(|i| i.act.is_some()).count(), 1 + 1 + 9);
}

#[test]
fn space_leaves_the_grid_alone_and_clear_empties() {
    let m = date("2024-03-15");
    let mut st = State::default();
    assert_eq!(m.press(&mut st, Press::Space), Outcome::default());
    assert_eq!(m.press(&mut st, Press::Enter), Outcome { set: None, end: Some(End::Commit) });
    m.press(&mut st, Press::Tab { back: false });
    assert_eq!(m.press(&mut st, Press::Space), Outcome { set: Some(String::new()), end: Some(End::Commit) });
}
