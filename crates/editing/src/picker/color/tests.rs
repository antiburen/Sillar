use super::*;

fn open(html: &str, value: &str) -> Palette {
    let doc = sillar_html::parse_document(html, sillar_html::ParserOptions::default());
    let n = doc.element_by_id("c").unwrap();
    Palette::new(&doc, n, value)
}

const FIELD: Rect = Rect { x: 10.0, y: 10.0, w: 44.0, h: 23.0 };

fn set(out: Outcome) -> String {
    out.set.unwrap_or_default()
}

#[test]
fn hue_saturation_and_value_go_and_come_back() {
    for c in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.2, 0.4, 0.6], [1.0, 1.0, 1.0], [0.0, 0.0, 0.0], [0.9, 0.1, 0.5]] {
        let [h, s, v] = hsv(c);
        let back = rgb(h, s, v);
        assert!(back.iter().zip(c).all(|(a, b)| (a - b).abs() < 1e-5), "{c:?} {back:?}");
    }
}

#[test]
fn the_keys_move_what_has_them() {
    let mut p = open("<input type=color id=c>", "#ff0000");
    // En rojo puro, bajar el brillo oscurece y la saturacion lo aclara.
    assert_eq!(set(p.press(Press::Move(Move::PageDown))), "#e60000");
    assert_eq!(set(p.press(Press::Move(Move::Home))), "#e6e6e6");
    assert_eq!(set(p.press(Press::Move(Move::End))), "#e60000");
    // El tono se conserva aunque el color sea gris.
    p.press(Press::Move(Move::Home));
    p.press(Press::Tab { back: false });
    assert_eq!(p.zone, Zone::Hue);
    assert_eq!(set(p.press(Press::Move(Move::Right))), "#e6e6e6");
    p.press(Press::Tab { back: false });
    assert_eq!(p.zone, Zone::Square);
    assert_eq!(set(p.press(Press::Move(Move::End))), "#e60400");
    assert_eq!(p.press(Press::Enter).end, Some(End::Commit));
    assert_eq!(p.press(Press::Escape), Outcome { set: None, end: Some(End::Restore) });
}

#[test]
fn a_click_and_a_drag_set_the_color() {
    let mut p = open("<input type=color id=c>", "#ff0000");
    let rect = p.show(FIELD, (800.0, 600.0)).unwrap().rect;
    // Arriba a la derecha del cuadro, el color puro; abajo, negro.
    assert_eq!(set(p.press_at(Zone::Square, rect, rect.x + PAD + WIDE, rect.y + PAD)), "#ff0000");
    assert_eq!(set(p.drag_to(rect, rect.x + PAD, rect.y + PAD)), "#ffffff");
    assert_eq!(set(p.drag_to(rect, -50.0, 900.0)), "#000000");
    p.drag = None;
    assert_eq!(p.drag_to(rect, 0.0, 0.0), Outcome::default());
    // El tono, a un tercio: verde.
    p.press_at(Zone::Square, rect, rect.x + PAD + WIDE, rect.y + PAD);
    let hue = p.zone_rect(rect, Zone::Hue);
    assert_eq!(set(p.press_at(Zone::Hue, rect, hue.x + hue.w / 3.0, hue.y)), "#00ff00");
}

#[test]
fn alpha_and_display_p3_are_written_as_the_standard_says() {
    let mut p = open("<input type=color id=c alpha>", "color(srgb 0 0 1)");
    let rect = p.show(FIELD, (800.0, 600.0)).unwrap().rect;
    let bar = p.zone_rect(rect, Zone::Alpha);
    assert_eq!(set(p.press_at(Zone::Alpha, rect, bar.x + bar.w / 2.0, bar.y)), "color(srgb 0 0 1 / 0.501961)");
    let mut p = open("<input type=color id=c colorspace=display-p3>", "color(display-p3 0 0 0)");
    let rect = p.show(FIELD, (800.0, 600.0)).unwrap().rect;
    assert_eq!(set(p.press_at(Zone::Square, rect, rect.x + PAD + WIDE, rect.y + PAD)), "color(display-p3 1 0 0)");
}

#[test]
fn the_swatches_of_its_datalist() {
    let html = "<input type=color id=c list=l><datalist id=l><option value=red><option value=no><option value='#00f'><option value=#010203></datalist>";
    let mut p = open(html, "#000000");
    let shown = p.show(FIELD, (800.0, 600.0)).unwrap();
    let swatches: Vec<Act> = shown.items.iter().filter_map(|i| i.act).filter(|a| matches!(a, Act::Color(Zone::Swatch(_)))).collect();
    assert_eq!(swatches.len(), 3);
    assert!(shown.items.iter().all(|i| shown.rect.contains(i.rect.x, i.rect.y) && i.rect.bottom() <= shown.rect.bottom()));
    let at = p.zone_rect(shown.rect, Zone::Swatch(1));
    assert_eq!(set(p.press_at(Zone::Swatch(1), shown.rect, at.x, at.y)), "#0000ff");
    // Las muestras son una parada del tabulador; dentro, las flechas.
    p.press(Press::Move(Move::Right));
    assert_eq!(p.zone, Zone::Swatch(2));
    assert_eq!(set(p.press(Press::Space)), "#010203");
    p.press(Press::Tab { back: false });
    assert_eq!(p.zone, Zone::Square);
}

#[test]
fn it_only_shows_where_it_fits_whole() {
    let p = open("<input type=color id=c>", "#000000");
    assert!(p.show(FIELD, (200.0, 600.0)).is_none());
    let rect = p.show(Rect::new(780.0, 560.0, 44.0, 23.0), (800.0, 600.0)).unwrap().rect;
    assert!(rect.right() <= 800.0 && rect.bottom() <= 560.0);
}

/// Lo que se pinta no depende del valor para su numero de ordenes mas que en lo que hay.
#[test]
fn it_draws_every_part() {
    let p = open("<input type=color id=c alpha list=l><datalist id=l><option value=red></datalist>", "#00ff00");
    let rect = p.show(FIELD, (800.0, 600.0)).unwrap().rect;
    let ops = p.draw(rect, Look::Dark);
    let shades = ops.iter().filter(|o| matches!(o, Op::Shade(..))).count();
    let texts: Vec<&str> = ops.iter().filter_map(|o| if let Op::Text(_, _, t, _) = o { Some(t.as_str()) } else { None }).collect();
    assert_eq!((shades, texts), (6, vec!["#00ff00"]));
}
