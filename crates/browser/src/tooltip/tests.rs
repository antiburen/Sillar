use super::*;

const NEAR: (f32, f32) = (100.0, 100.0);
const FAR: (f32, f32) = (200.0, 100.0);

fn key(serial: u64) -> Option<Key<u8>> {
    Some((1, Source::Page { tab: 7, serial }))
}

fn ms(start: Instant, ms: u64) -> Instant {
    start + Duration::from_millis(ms)
}

/// Sale tras el reposo, no antes, y cada movimiento lo vuelve a empezar.
#[test]
fn it_shows_after_the_mouse_rests() {
    let (mut t, t0) = (Timing::default(), Instant::now());
    assert_eq!(t.update(t0, key(1), NEAR), Step::Keep);
    assert_eq!(t.update(ms(t0, 499), key(1), NEAR), Step::Keep);
    // Un temblor no es moverse; un paso, si.
    assert_eq!(t.update(ms(t0, 499), key(1), (101.0, 100.0)), Step::Keep);
    assert_eq!(t.update(ms(t0, 500), key(1), FAR), Step::Keep);
    assert_eq!(t.due(), Some(ms(t0, 1000)));
    assert_eq!(t.update(ms(t0, 999), key(1), FAR), Step::Keep);
    assert_eq!(t.update(ms(t0, 1000), key(1), FAR), Step::Show);
    assert_eq!(t.due(), None);
    // A la vista, el raton se mueve dentro del mismo elemento sin que pase nada.
    assert_eq!(t.update(ms(t0, 1100), key(1), NEAR), Step::Keep);
}

/// Otro elemento: se quita y sale la suya tras otro reposo. Sin mover, es la pagina cambiando el
/// texto: se cambia donde esta.
#[test]
fn another_element_waits_again_and_a_script_change_updates_in_place() {
    let (mut t, t0) = (Timing::default(), Instant::now());
    t.update(t0, key(1), NEAR);
    assert_eq!(t.update(ms(t0, 500), key(1), NEAR), Step::Show);
    assert_eq!(t.update(ms(t0, 600), key(2), NEAR), Step::Retext);
    assert_eq!(t.update(ms(t0, 700), key(3), FAR), Step::Hide);
    assert_eq!(t.update(ms(t0, 1199), key(3), FAR), Step::Keep);
    assert_eq!(t.update(ms(t0, 1200), key(3), FAR), Step::Show);
    // Nada que decir: fuera.
    assert_eq!(t.update(ms(t0, 1300), None, FAR), Step::Hide);
    assert_eq!(t.due(), None);
}

/// Tras un clic o una tecla no vuelve sobre lo mismo, se mueva o no; sobre otra cosa, si, en cuanto
/// el raton se mueve.
#[test]
fn a_dismissed_one_stays_away_until_something_else() {
    let (mut t, t0) = (Timing::default(), Instant::now());
    t.update(t0, key(1), NEAR);
    assert_eq!(t.update(ms(t0, 500), key(1), NEAR), Step::Show);
    assert_eq!(t.dismiss(), Step::Hide);
    assert_eq!(t.update(ms(t0, 600), key(1), FAR), Step::Keep);
    assert_eq!(t.update(ms(t0, 2000), key(1), FAR), Step::Keep);
    // Lo que trae un desplazamiento espera a que el raton se mueva.
    assert_eq!(t.dismiss(), Step::Keep);
    assert_eq!(t.update(ms(t0, 2100), key(2), FAR), Step::Keep);
    assert_eq!(t.update(ms(t0, 3000), key(2), FAR), Step::Keep);
    assert_eq!(t.update(ms(t0, 3100), key(2), NEAR), Step::Keep);
    assert_eq!(t.update(ms(t0, 3600), key(2), NEAR), Step::Show);
    // Irse y volver tambien la devuelve.
    t.dismiss();
    t.update(ms(t0, 3700), None, FAR);
    t.update(ms(t0, 3800), key(2), NEAR);
    assert_eq!(t.update(ms(t0, 4300), key(2), NEAR), Step::Show);
}

/// Cada caracter mide 10.
fn wide(s: &str) -> f32 {
    s.chars().count() as f32 * 10.0
}

fn text_of(lines: &[Vec<(f32, String)>]) -> Vec<String> {
    lines.iter().map(|l| l.iter().map(|r| r.1.as_str()).collect::<Vec<_>>().join("|")).collect()
}

#[test]
fn text_wraps_at_words_newlines_and_tabs_and_is_capped() {
    assert_eq!(text_of(&lines("uno dos tres\ncuatro", 80.0, 24, wide)), ["uno dos", "tres", "cuatro"]);
    assert_eq!(text_of(&lines("a\n\nb", 80.0, 24, wide)), ["a", "", "b"]);
    // Una palabra mas larga que la linea se corta.
    assert_eq!(text_of(&lines("ab cdefghijklm n", 50.0, 24, wide)), ["ab", "cdefg", "hijkl", "m n"]);
    // Tabuladores: a multiplos de ocho espacios (aqui, 80).
    let l = lines("a\tb\t\tc", 1000.0, 24, wide);
    assert_eq!(l[0].iter().map(|r| r.0).collect::<Vec<_>>(), [0.0, 80.0, 160.0, 240.0]);
    // El tope de lineas acaba en puntos suspensivos.
    assert_eq!(text_of(&lines("1\n2\n3\n4", 80.0, 2, wide)), ["1", "2\u{2026}"]);
    assert_eq!(lines(&"x".repeat(100_000), 80.0, 3, wide).len(), 3);
}

#[test]
fn it_goes_under_the_cursor_and_inside_its_bounds() {
    let page = SRect::new(0, 100, 800, 600);
    assert_eq!(place((100, 200), (200, 30), page, 1.0), SRect::new(100, 220, 200, 30));
    // Pegada a la derecha y abajo: se mete y pasa por encima del cursor.
    assert_eq!(place((790, 690), (200, 30), page, 1.0), SRect::new(600, 656, 200, 30));
    // Nunca por encima del area (las barras del navegador), aunque no quepa debajo ni encima.
    assert_eq!(place((10, 110), (200, 590), page, 1.0).y, page.y);
    assert_eq!(place((10, 110), (900, 700), page, 1.0), page);
    // A 150 % las distancias crecen.
    assert_eq!(place((100, 200), (200, 30), page, 1.5).y, 230);
    // Un segundo monitor a la izquierda, con coordenadas negativas.
    assert_eq!(place((-10, 200), (200, 30), SRect::new(-1920, 0, 1920, 1080), 1.0).x, -200);
}
