//! El metodo de entrada, el puntero encerrado y la exportacion de una ventana, contra el compositor de mentira.

use super::Rig;
use crate::fake::Request;
use crate::proto::text_input;
use crate::wire::Arg;
use crate::{Area, Button, Event, HitTest, Ime, MAX_HANDLE, Rect};

const LEFT: u32 = 0x110;
const EXTRAS: [&str; 6] = [
    "zwp_text_input_manager_v3",
    "zwp_pointer_constraints_v1",
    "zwp_relative_pointer_manager_v1",
    "zxdg_exporter_v2",
    "wp_viewporter",
    "wp_fractional_scale_manager_v1",
];

/// Una ventana pintada, con las extensiones y sin foco.
fn rig() -> (Rig, u32) {
    let mut rig = Rig::cold();
    rig.fake.globals.extend(EXTRAS.map(|name| (name, 1)));
    rig.turn().unwrap();
    let window = rig.window(200, 100);
    rig.turn().unwrap();
    rig.draw(window, (200, 100), Rect::new(0, 0, 200, 100), 1);
    rig.events();
    rig.fake.requests.clear();
    (rig, window)
}

fn sent(rig: &mut Rig) -> Vec<Request> {
    rig.turn().unwrap();
    std::mem::take(&mut rig.fake.requests)
}

fn ime(rig: &mut Rig) -> Vec<Ime> {
    let only = |e| if let Event::Ime { ime, .. } = e { Some(ime) } else { None };
    rig.events().into_iter().filter_map(only).collect()
}

fn preedit(text: &str, cursor: Option<usize>) -> Ime {
    Ime::Preedit { text: text.into(), cursor }
}

/// Con el foco del texto y el metodo de entrada admitido.
fn typing() -> (Rig, u32) {
    let (mut rig, window) = rig();
    rig.fake.text_focus(0, true);
    rig.client.set_ime_allowed(window, true).unwrap();
    rig.events();
    rig.fake.requests.clear();
    (rig, window)
}

#[test]
fn without_the_extensions_nothing_is_asked_and_nothing_is_locked() {
    let mut rig = Rig::new();
    let window = rig.window(200, 100);
    rig.turn().unwrap();
    rig.draw(window, (200, 100), Rect::new(0, 0, 200, 100), 1);
    rig.fake.pointer_enter(0, 5, 5);
    rig.fake.key_enter(0);
    rig.events();
    rig.fake.requests.clear();
    rig.client.set_ime_allowed(window, true).unwrap();
    rig.client.set_ime_cursor_area(window, Rect::new(1, 2, 3, 4)).unwrap();
    rig.client.cancel_ime(window).unwrap();
    assert!(!rig.client.lock_pointer(window, false).unwrap());
    assert!(!rig.client.export(window).unwrap());
    assert_eq!(rig.client.exported_handle(window), None);
    assert_eq!(sent(&mut rig), []);
    rig.fake.key(30, true);
    assert_eq!(rig.events(), [Event::Key { window, code: 30, pressed: true }]);
    rig.assert_clean();
}

#[test]
fn the_input_method_is_enabled_only_with_the_text_focus_and_where_it_is_allowed() {
    let (mut rig, window) = rig();
    rig.client.set_ime_cursor_area(window, Rect::new(30, 60, 2, 20)).unwrap();
    rig.client.set_ime_allowed(window, true).unwrap();
    assert_eq!(sent(&mut rig), [], "sin foco");
    rig.fake.text_focus(0, true);
    let on = [Request::ImeEnable, Request::ImeArea(30, 60, 2, 20), Request::ImeCommit];
    assert_eq!(sent(&mut rig), on);
    // Lo mismo otra vez no se repite; el sitio nuevo si, sin activar de nuevo.
    rig.client.set_ime_allowed(window, true).unwrap();
    assert_eq!(sent(&mut rig), []);
    rig.client.set_ime_cursor_area(window, Rect::new(31, 60, 2, 20)).unwrap();
    assert_eq!(sent(&mut rig), [Request::ImeArea(31, 60, 2, 20), Request::ImeCommit]);
    rig.client.set_ime_allowed(window, false).unwrap();
    assert_eq!(sent(&mut rig), [Request::ImeDisable, Request::ImeCommit]);
    rig.client.set_ime_allowed(window, true).unwrap();
    assert_eq!(sent(&mut rig)[0], Request::ImeEnable);
    // Al volver el foco hay que decirlo todo.
    rig.fake.text_focus(0, false);
    assert_eq!(sent(&mut rig), []);
    rig.fake.text_focus(0, true);
    assert_eq!(sent(&mut rig)[0], Request::ImeEnable);
    rig.assert_clean();
}

#[test]
fn the_cursor_rectangle_goes_in_surface_units() {
    let (mut rig, window) = typing();
    rig.fake.preferred_scale(0, 240);
    rig.turn().unwrap();
    rig.fake.requests.clear();
    rig.client.set_ime_cursor_area(window, Rect::new(30, 60, 4, 40)).unwrap();
    assert_eq!(sent(&mut rig), [Request::ImeArea(15, 30, 2, 20), Request::ImeCommit]);
}

/// Que se escribe y si es sensible van al activar; si cambian, se activa de nuevo.
#[test]
fn what_is_typed_is_told_when_enabling_and_again_when_it_changes() {
    let (mut rig, window) = rig();
    rig.client.set_ime_cursor_area(window, Rect::new(30, 60, 2, 20)).unwrap();
    rig.client.set_ime_allowed(window, true).unwrap();
    rig.fake.text_focus(0, true);
    let area = Request::ImeArea(30, 60, 2, 20);
    assert_eq!(sent(&mut rig), [Request::ImeEnable, area.clone(), Request::ImeCommit]);
    rig.client.set_ime_content(window, 6, false).unwrap();
    assert_eq!(sent(&mut rig), [Request::ImeEnable, Request::ImeContent(0, 6), area.clone(), Request::ImeCommit]);
    rig.client.set_ime_content(window, 6, false).unwrap();
    assert_eq!(sent(&mut rig), []);
    rig.client.set_ime_content(window, 6, true).unwrap();
    assert_eq!(sent(&mut rig), [Request::ImeEnable, Request::ImeContent(0x80, 6), area.clone(), Request::ImeCommit]);
    // Sin nada de particular no hace falta decirlo: activar ya lo deja asi.
    rig.client.set_ime_content(window, 0, false).unwrap();
    assert_eq!(sent(&mut rig), [Request::ImeEnable, area, Request::ImeCommit]);
    rig.assert_clean();
}

#[test]
fn a_password_field_never_reaches_the_input_method() {
    let (mut rig, window) = rig();
    rig.client.set_ime_secret(window, true).unwrap();
    rig.client.set_ime_surrounding(window, Some(("clave", 5, 5))).unwrap();
    rig.client.set_ime_allowed(window, true).unwrap();
    rig.fake.text_focus(0, true);
    rig.client.set_ime_cursor_area(window, Rect::new(1, 2, 3, 4)).unwrap();
    // Solo se dice que es una contrasena (tapada, sensible), sin activar nada.
    let secret = [Request::ImeDisable, Request::ImeContent(0xC0, 8), Request::ImeCommit];
    assert_eq!(sent(&mut rig), secret);
    // Lo que el compositor mande de todos modos no se entrega.
    rig.fake.compose((0, 0), Some("x"), Some(("y", 1)));
    assert_eq!(ime(&mut rig), []);
    // Lo dado mientras era una contrasena no se ha guardado.
    rig.client.set_ime_secret(window, false).unwrap();
    assert_eq!(sent(&mut rig), [Request::ImeEnable, Request::ImeArea(1, 2, 3, 4), Request::ImeCommit]);
    // Y al pasar a serlo se desactiva y se olvida.
    rig.client.set_ime_surrounding(window, Some(("usuario", 7, 7))).unwrap();
    rig.fake.compose((0, 0), None, Some(("a", 1)));
    rig.events();
    rig.fake.requests.clear();
    rig.client.set_ime_secret(window, true).unwrap();
    assert_eq!(ime(&mut rig), [preedit("", None), Ime::End]);
    assert_eq!(sent(&mut rig), secret);
    rig.client.set_ime_secret(window, false).unwrap();
    assert!(!sent(&mut rig).iter().any(|r| matches!(r, Request::ImeSurrounding(..))));
    // Decir que no lo es de lo que ya no lo era no olvida nada.
    rig.client.set_ime_surrounding(window, Some(("usuario", 7, 7))).unwrap();
    rig.client.set_ime_secret(window, false).unwrap();
    rig.client.set_ime_allowed(window, false).unwrap();
    sent(&mut rig);
    rig.client.set_ime_allowed(window, true).unwrap();
    assert!(sent(&mut rig).contains(&Request::ImeSurrounding("usuario".into(), 7, 7)));
    rig.assert_clean();
}

#[test]
fn composing_starts_updates_commits_and_ends() {
    let (mut rig, window) = typing();
    rig.fake.compose((0, 0), None, Some(("n", 1)));
    assert_eq!(ime(&mut rig), [Ime::Start, preedit("n", Some(1))]);
    // Lo repetido no se dice dos veces.
    rig.fake.compose((0, 0), None, Some(("n", 1)));
    assert_eq!(ime(&mut rig), []);
    rig.fake.compose((0, 0), None, Some(("ni", 2)));
    assert_eq!(ime(&mut rig), [preedit("ni", Some(2))]);
    rig.fake.compose((0, 0), Some("\u{306b}"), None);
    assert_eq!(ime(&mut rig), [Ime::Commit("\u{306b}".into()), Ime::End]);
    // Sin composicion es texto escrito.
    rig.fake.compose((0, 0), Some("\u{e9}"), None);
    assert_eq!(ime(&mut rig), [Ime::Text("\u{e9}".into())]);
    // Se confirma una y empieza otra a la vez.
    rig.fake.compose((0, 0), None, Some(("a", 1)));
    ime(&mut rig);
    rig.fake.compose((0, 0), Some("A"), Some(("b", 0)));
    assert_eq!(ime(&mut rig), [Ime::Commit("A".into()), Ime::End, Ime::Start, preedit("b", Some(0))]);
    // Un `done` sin composicion la quita.
    rig.fake.compose((0, 0), None, None);
    assert_eq!(ime(&mut rig), [preedit("", None), Ime::End]);
    // Sin composicion no hay nada que cancelar ni que pedir.
    rig.fake.requests.clear();
    rig.client.cancel_ime(window).unwrap();
    assert_eq!(ime(&mut rig), []);
    assert_eq!(sent(&mut rig), []);
    rig.assert_clean();
}

#[test]
fn what_the_input_method_writes_is_cleaned() {
    let (mut rig, _) = typing();
    // Controles fuera; el cursor, sobre lo que queda; escondido o fuera, sin cursor.
    for (text, cursor, shown, at) in [("a\nb\u{7f}c", 3, "abc", Some(2)), ("ab", -1, "ab", None), ("\u{f1}x", 1, "\u{f1}x", None), ("yz", 3, "yz", None)] {
        rig.fake.compose((0, 0), None, Some((text, cursor)));
        let got = ime(&mut rig);
        assert_eq!(got.last(), Some(&preedit(shown, at)), "{text:?} {cursor}");
    }
    rig.fake.compose((0, 0), Some("\r\n\t"), None);
    assert_eq!(ime(&mut rig), [preedit("", None), Ime::End]);
    // Cadenas nulas.
    for opcode in [text_input::PREEDIT_STRING, text_input::COMMIT_STRING] {
        if opcode == text_input::PREEDIT_STRING {
            rig.fake.text_event(opcode, &[Arg::Uint(0), Arg::Int(0), Arg::Int(0)]);
        } else {
            rig.fake.text_event(opcode, &[Arg::Uint(0)]);
        }
    }
    rig.fake.text_event(text_input::DONE, &[Arg::Uint(999)]);
    assert_eq!(ime(&mut rig), []);
    rig.assert_clean();
}

#[test]
fn surrounding_text_is_given_and_deletions_are_bounded_by_it() {
    let (mut rig, window) = typing();
    // Sin haberlo dado no se borra nada.
    rig.fake.compose((3, 0), None, None);
    assert_eq!(ime(&mut rig), []);
    rig.client.set_ime_surrounding(window, Some(("a\u{f1}o\u{f1}", 4, 4))).unwrap();
    assert_eq!(sent(&mut rig)[0], Request::ImeSurrounding("a\u{f1}o\u{f1}".into(), 4, 4));
    // Partiendo un caracter o fuera del texto.
    for delete in [(2, 0), (0, 1), (5, 0), (0, 3), (u32::MAX, 0), (0, u32::MAX)] {
        rig.fake.compose(delete, None, None);
        assert_eq!(ime(&mut rig), [], "{delete:?}");
    }
    rig.fake.compose((3, 2), None, None);
    assert_eq!(ime(&mut rig), [Ime::Delete { before: 3, after: 2 }]);
    // Queda "a": una segunda vez ya no cabe.
    rig.fake.compose((3, 0), None, None);
    assert_eq!(ime(&mut rig), []);
    // Componiendo: se quita la composicion, se borra, se escribe y se sigue.
    rig.fake.compose((0, 0), None, Some(("x", 1)));
    ime(&mut rig);
    rig.fake.compose((1, 0), Some("b"), Some(("c", 1)));
    let expected = [preedit("", None), Ime::Delete { before: 1, after: 0 }, Ime::Commit("b".into()), Ime::End, Ime::Start, preedit("c", Some(1))];
    assert_eq!(ime(&mut rig), expected);
    // Dejar de darlo obliga a activar de nuevo.
    rig.fake.requests.clear();
    rig.client.set_ime_surrounding(window, None).unwrap();
    assert_eq!(sent(&mut rig)[0], Request::ImeEnable);
    assert_eq!(ime(&mut rig), [preedit("", None), Ime::End]);
}

#[test]
fn leaving_cancelling_and_closing_end_the_composition() {
    let (mut rig, window) = typing();
    let compose = |rig: &mut Rig| {
        rig.fake.compose((0, 0), None, Some(("z", 1)));
        assert_eq!(ime(rig).len(), 2);
        rig.fake.requests.clear();
    };
    let ended = [preedit("", None), Ime::End];
    compose(&mut rig);
    rig.fake.text_focus(0, false);
    assert_eq!(ime(&mut rig), ended);
    rig.fake.text_focus(0, true);
    compose(&mut rig);
    rig.client.set_ime_allowed(window, false).unwrap();
    assert_eq!(ime(&mut rig), ended);
    rig.client.set_ime_allowed(window, true).unwrap();
    compose(&mut rig);
    // Lo que ya venia de camino al cancelar no vuelve a empezarla.
    rig.fake.compose((0, 0), Some("viejo"), Some(("z", 1)));
    let (bytes, fds) = rig.fake.take_output();
    rig.client.cancel_ime(window).unwrap();
    rig.client.receive(&bytes, fds).unwrap();
    assert_eq!(ime(&mut rig), ended);
    let again = [Request::ImeDisable, Request::ImeCommit, Request::ImeEnable, Request::ImeArea(0, 0, 0, 0), Request::ImeCommit];
    assert_eq!(sent(&mut rig), again);
    rig.fake.compose((0, 0), None, Some(("n", 1)));
    assert_eq!(ime(&mut rig), [Ime::Start, preedit("n", Some(1))]);
    rig.fake.requests.clear();
    rig.client.destroy_window(window).unwrap();
    let requests = sent(&mut rig);
    assert!(requests.contains(&Request::ImeDisable), "{requests:?}");
    assert_eq!(ime(&mut rig), []);
    rig.assert_clean();
}

#[test]
fn the_text_object_goes_with_its_seat() {
    let (mut rig, window) = typing();
    // El asiento es el cuarto global.
    rig.fake.remove_global(4);
    assert!(sent(&mut rig).contains(&Request::ImeDestroy));
    rig.client.set_ime_allowed(window, false).unwrap();
    assert_eq!(sent(&mut rig), []);
    rig.assert_clean();
}

/// Con el puntero y el teclado en la ventana.
fn focused() -> (Rig, u32) {
    let (mut rig, window) = rig();
    rig.fake.pointer_enter(0, 50, 50);
    rig.fake.key_enter(0);
    rig.events();
    rig.fake.requests.clear();
    (rig, window)
}

fn lock(rig: &mut Rig, window: u32, unadjusted: bool) -> bool {
    assert!(rig.client.lock_pointer(window, unadjusted).unwrap());
    let fence = rig.client.fence().unwrap();
    assert!(!rig.client.passed(fence));
    rig.turn().unwrap();
    assert!(rig.client.passed(fence));
    rig.client.pointer_locked(window)
}

fn hidden(requests: &[Request]) -> bool {
    requests.iter().any(|r| matches!(r, Request::SetCursor { surface: None, .. }))
}

fn motions(rig: &mut Rig) -> Vec<(i32, i32)> {
    let only = |e| if let Event::RelativeMotion { dx, dy, .. } = e { Some((dx, dy)) } else { None };
    rig.events().into_iter().filter_map(only).collect()
}

#[test]
fn locking_needs_the_pointer_and_the_keyboard() {
    let (mut rig, window) = rig();
    assert!(!rig.client.lock_pointer(window, false).unwrap());
    rig.fake.pointer_enter(0, 5, 5);
    rig.events();
    assert!(!rig.client.lock_pointer(window, false).unwrap());
    rig.fake.pointer_leave(0);
    rig.fake.key_enter(0);
    rig.events();
    assert!(!rig.client.lock_pointer(window, false).unwrap());
    assert!(!rig.client.lock_pointer(window + 1, false).unwrap());
    rig.assert_clean();
}

#[test]
fn a_locked_pointer_is_hidden_and_tells_how_far_it_moves() {
    let (mut rig, window) = focused();
    assert!(lock(&mut rig, window, false));
    let requests = rig.fake.requests.clone();
    assert!(requests.contains(&Request::Lock(0, 2)) && hidden(&requests), "{requests:?}");
    rig.fake.requests.clear();
    // Acelerado, con las fracciones guardadas.
    rig.fake.relative((3 * 256, -2 * 256), (100 * 256, 100 * 256));
    for _ in 0..4 {
        rig.fake.relative((96, -96), (0, 0));
    }
    assert_eq!(motions(&mut rig), [(3, -2), (1, -1)]);
    // Con otra forma pedida sigue escondido.
    rig.client.set_cursor(window, crate::Shape::Text).unwrap();
    assert_eq!(sent(&mut rig), []);
    // Otra vez, sin aceleracion: se suelta y se encierra de nuevo, a la escala que sea.
    rig.fake.preferred_scale(0, 240);
    assert!(lock(&mut rig, window, true));
    assert!(rig.fake.requests.contains(&Request::Unlock));
    rig.events();
    rig.fake.relative((256, 256), (5 * 256, 7 * 256));
    assert_eq!(motions(&mut rig), [(5, 7)]);
    assert!(lock(&mut rig, window, false));
    rig.events();
    rig.fake.relative((256, 256), (5 * 256, 7 * 256));
    assert_eq!(motions(&mut rig), [(2, 2)]);
    rig.client.unlock_pointer(window + 1).unwrap();
    assert!(rig.client.pointer_locked(window));
    rig.fake.requests.clear();
    rig.client.unlock_pointer(window).unwrap();
    let requests = sent(&mut rig);
    assert!(requests.contains(&Request::Unlock) && requests.contains(&Request::RelativeDone), "{requests:?}");
    assert!(!rig.client.pointer_locked(window) && !hidden(&requests));
    rig.assert_clean();
}

#[test]
fn the_lock_waits_for_the_compositor() {
    let (mut rig, window) = focused();
    rig.fake.auto_lock = false;
    assert!(!lock(&mut rig, window, false));
    rig.fake.relative((256, 256), (256, 256));
    assert_eq!(motions(&mut rig), []);
    rig.fake.locked(true);
    rig.events();
    assert!(rig.client.pointer_locked(window));
    // Lo quita y lo vuelve a poner sin que se pierda el teclado.
    rig.fake.requests.clear();
    rig.fake.locked(false);
    assert!(rig.events().contains(&Event::PointerUnlocked { window }));
    assert!(!rig.client.pointer_locked(window) && !hidden(&rig.fake.requests));
    rig.fake.relative((256, 256), (256, 256));
    assert_eq!(motions(&mut rig), []);
    rig.fake.locked(true);
    rig.events();
    assert!(rig.client.pointer_locked(window) && hidden(&rig.fake.requests));
    rig.assert_clean();
}

#[test]
fn the_lock_is_dropped_on_losing_the_keyboard_and_on_hiding_or_closing() {
    let lose: [fn(&mut Rig, u32); 5] = [
        |rig, _| rig.fake.key_leave(0),
        // El puntero sale del asiento; el asiento entero.
        |rig, _| rig.fake.send(rig.fake.seat(), 0, &[Arg::Uint(2)]),
        |rig, _| rig.fake.remove_global(4),
        |rig, window| rig.client.set_visible(window, false).unwrap(),
        |rig, window| rig.client.destroy_window(window).unwrap(),
    ];
    for (i, lose) in lose.into_iter().enumerate() {
        let (mut rig, window) = focused();
        assert!(lock(&mut rig, window, false));
        rig.fake.requests.clear();
        lose(&mut rig, window);
        let requests = sent(&mut rig);
        assert!(requests.contains(&Request::Unlock), "{i}: {requests:?}");
        assert!(!rig.client.pointer_locked(window), "{i}");
        rig.assert_clean();
    }
}

#[test]
fn a_click_while_locked_belongs_to_the_content() {
    let (mut rig, window) = focused();
    rig.client.set_hit_test(window, HitTest { caption_height: 60, regions: Vec::new() });
    assert!(lock(&mut rig, window, false));
    rig.events();
    rig.fake.requests.clear();
    rig.fake.button(LEFT, true, 1);
    rig.fake.button(LEFT, false, 2);
    rig.fake.button(LEFT, true, 3);
    let events = rig.events();
    let pressed = Event::Button { window, button: Button::Left, pressed: true, x: 50, y: 50, area: Area::Client, clicks: 2 };
    assert!(events.contains(&pressed), "{events:?}");
    assert_eq!(rig.fake.requests, []);
}

#[test]
fn a_window_tells_its_identifier_to_others() {
    let (mut rig, window) = rig();
    assert!(rig.client.export(window).unwrap());
    assert_eq!(rig.client.exported_handle(window), None);
    assert!(rig.client.export(window).unwrap());
    assert_eq!(sent(&mut rig), [Request::Export(0)]);
    assert_eq!(rig.client.exported_handle(window), Some("0b1c2d3e-4f50"));
    // Oculta deja de valer.
    rig.client.set_visible(window, false).unwrap();
    assert!(sent(&mut rig).contains(&Request::Unexport));
    assert_eq!(rig.client.exported_handle(window), None);
    rig.client.set_visible(window, true).unwrap();
    rig.events();
    assert!(rig.client.export(window).unwrap());
    rig.fake.requests.clear();
    rig.turn().unwrap();
    rig.client.destroy_window(window).unwrap();
    assert!(sent(&mut rig).contains(&Request::Unexport));
    rig.assert_clean();
}

#[test]
fn a_strange_identifier_is_not_used() {
    let long: &'static str = "0123456789012345678901234567890123456789012345678901234567890123x";
    assert_eq!(long.len(), MAX_HANDLE + 1);
    for (handle, usable) in [(long, false), (&long[..MAX_HANDLE], true), ("a b", false), ("\u{f1}", false), ("", false)] {
        let (mut rig, window) = rig();
        rig.fake.handle = handle;
        rig.client.export(window).unwrap();
        rig.turn().unwrap();
        assert_eq!(rig.client.exported_handle(window).is_some(), usable, "{handle:?}");
    }
}
