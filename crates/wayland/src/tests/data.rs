//! Portapapeles, seleccion primaria y archivos soltados. Lo que ofrece la otra aplicacion lo escribe el guion:
//! tipos raros, bytes de mas, nadie que conteste o que lea. El reloj se pasa a mano.

use super::Rig;
use crate::fake::Request;
use crate::formats::{self, MAX_IMAGE_SIDE, MAX_PATH, MAX_PATHS};
use crate::proto::data_device;
use crate::wire::Arg;
use crate::{Contents, Error, Event, Fetch, Flavor, MAX_MIME, MAX_MIME_TYPES, MAX_TEXT, MAX_TRANSFERS, Rect, Selection};
use std::io;
use std::time::{Duration, Instant};

const GLOBALS: [(&str, u32); 2] = [("wl_data_device_manager", 3), ("zwp_primary_selection_device_manager_v1", 1)];
const BOTH: [Selection; 2] = [Selection::Clipboard, Selection::Primary];

/// Una ventana puesta y con el teclado.
fn focused() -> (Rig, u32) {
    let mut rig = Rig::cold();
    rig.fake.globals.extend(GLOBALS);
    rig.turn().unwrap();
    let window = rig.window(320, 200);
    rig.turn().unwrap();
    rig.draw(window, (320, 200), Rect::new(0, 0, 320, 200), 1);
    rig.fake.key_enter(0);
    rig.events();
    rig.fake.requests.clear();
    (rig, window)
}

fn later() -> Instant {
    Instant::now() + Duration::from_secs(3600)
}

fn text(t: &str) -> Contents<'_> {
    Contents { text: Some(t), ..Contents::default() }
}

fn kind(e: Error) -> io::ErrorKind {
    io::Error::from(e).kind()
}

/// Cruza lo pendiente, mueve las tuberias y vuelve a cruzar.
fn pump(rig: &mut Rig, now: Instant) {
    rig.turn().unwrap();
    rig.client.pump(now).unwrap();
    rig.turn().unwrap();
}

/// Pide `mime` como otra aplicacion y devuelve lo que sale.
fn paste(rig: &mut Rig, primary: bool, mime: &str) -> Vec<u8> {
    let read = rig.fake.paste(primary, mime).expect("nada copiado");
    pump(rig, Instant::now());
    let bytes = read.borrow();
    bytes.to_vec()
}

/// Pide lo ajeno y contesta con `bytes`.
fn fetch(rig: &mut Rig, selection: Selection, flavor: Flavor, bytes: &[u8]) -> io::Result<String> {
    let Fetch::Pending(id) = rig.client.fetch(selection, flavor, later()).unwrap() else { panic!("no se pide nada") };
    assert_eq!(rig.client.fetched(id).map(|r| r.map_err(|e| e.kind())), None);
    rig.turn().unwrap();
    rig.fake.answer(bytes);
    // Lo grande llega en varias pasadas.
    for _ in 0..100 {
        pump(rig, Instant::now());
        if let Some(result) = rig.client.fetched(id) {
            assert!(rig.client.fetched(id).is_none(), "se entrega una vez");
            return result;
        }
    }
    panic!("sin terminar");
}

fn count(rig: &Rig, wanted: &Request) -> usize {
    rig.fake.requests.iter().filter(|r| *r == wanted).count()
}

#[test]
fn what_is_copied_is_offered_and_given_to_whoever_pastes() {
    let (mut rig, _) = focused();
    let changes = rig.client.clipboard_changes();
    let contents = Contents { text: Some("año"), html: Some("<b>año</b>"), png: Some(vec![1, 2, 3]), secret: false };
    rig.client.copy(Selection::Clipboard, contents).unwrap();
    rig.turn().unwrap();
    let offered: Vec<&str> = rig.fake.requests.iter().filter_map(|r| if let Request::Offer { mime, .. } = r { Some(mime.as_str()) } else { None }).collect();
    assert_eq!(offered, ["image/png", "text/html", "text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"]);
    assert!(matches!(rig.fake.requests.last(), Some(Request::SetSelection { primary: false, source: true, serial }) if *serial > 100));
    assert!(rig.client.owns(Selection::Clipboard) && !rig.client.owns(Selection::Primary));
    assert_ne!(rig.client.clipboard_changes(), changes);
    for mime in ["text/plain;charset=utf-8", "UTF8_STRING", "STRING"] {
        assert_eq!(paste(&mut rig, false, mime), "año".as_bytes(), "{mime}");
    }
    assert_eq!(paste(&mut rig, false, "text/html"), "<meta charset=\"utf-8\"><b>año</b>".as_bytes());
    assert_eq!(paste(&mut rig, false, "image/png"), [1, 2, 3]);
    // Lo que no se ofrece se cierra sin nada, y ya no queda tuberia abierta.
    assert_eq!(paste(&mut rig, false, "application/x-otra"), b"");
    assert_eq!(rig.client.pipes().count(), 0);
    // Lo propio se contesta de memoria, sin pedirlo a nadie, y el HTML tal como se dio.
    let changes = rig.client.clipboard_changes();
    assert_eq!(rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap(), Fetch::Ready("año".into()));
    assert_eq!(rig.client.fetch(Selection::Clipboard, Flavor::Html, later()).unwrap(), Fetch::Ready("<b>año</b>".into()));
    assert!(rig.client.offers_image(Selection::Clipboard).unwrap());
    assert!(!rig.fake.requests.iter().any(|r| matches!(r, Request::Receive { .. })));
    // El compositor nos devuelve nuestra propia oferta: no es un cambio.
    rig.fake.select(false, &["text/plain;charset=utf-8"]);
    rig.turn().unwrap();
    assert_eq!(rig.client.clipboard_changes(), changes);
    rig.assert_clean();
}

#[test]
fn a_password_is_marked_for_clipboard_managers_and_only_then() {
    let (mut rig, _) = focused();
    let mark = Request::Offer { primary: false, mime: "x-kde-passwordManagerHint".into() };
    rig.client.copy(Selection::Clipboard, text("normal")).unwrap();
    rig.turn().unwrap();
    assert_eq!(count(&rig, &mark), 0);
    rig.client.copy(Selection::Clipboard, Contents { secret: true, ..text("clave") }).unwrap();
    rig.turn().unwrap();
    assert_eq!(count(&rig, &mark), 1);
    assert_eq!(paste(&mut rig, false, "x-kde-passwordManagerHint"), b"secret");
    assert_eq!(paste(&mut rig, false, "text/plain"), b"clave");
    // La anterior se destruye despues de poner la nueva.
    let order: Vec<&Request> = rig.fake.requests.iter().filter(|r| matches!(r, Request::SetSelection { .. } | Request::DestroySource { .. })).collect();
    assert!(matches!(order[..], [Request::SetSelection { .. }, Request::SetSelection { .. }, Request::DestroySource { .. }]), "{order:?}");
    rig.assert_clean();
}

#[test]
fn clearing_destroys_the_source_before_setting_nothing_and_needs_the_keyboard() {
    let (mut rig, _) = focused();
    rig.client.copy(Selection::Clipboard, Contents { secret: true, ..text("clave") }).unwrap();
    rig.turn().unwrap();
    // Sin foco no hay manera: se dice.
    rig.fake.key_leave(0);
    rig.turn().unwrap();
    rig.fake.requests.clear();
    let changes = rig.client.clipboard_changes();
    assert_eq!(kind(rig.client.clear_selection(Selection::Clipboard).unwrap_err()), io::ErrorKind::WouldBlock);
    assert_eq!(kind(rig.client.copy(Selection::Clipboard, text("x")).unwrap_err()), io::ErrorKind::WouldBlock);
    rig.turn().unwrap();
    assert_eq!(rig.fake.requests, []);
    assert!(rig.client.owns(Selection::Clipboard));
    assert_eq!(rig.client.clipboard_changes(), changes);
    // Lo nuestro se sigue leyendo.
    assert_eq!(rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap(), Fetch::Ready("clave".into()));

    rig.fake.key_enter(0);
    rig.turn().unwrap();
    rig.client.clear_selection(Selection::Clipboard).unwrap();
    rig.turn().unwrap();
    assert!(
        matches!(rig.fake.requests[..], [Request::DestroySource { primary: false }, Request::SetSelection { source: false, .. }]),
        "{:?}",
        rig.fake.requests
    );
    assert!(!rig.client.owns(Selection::Clipboard));
    assert_ne!(rig.client.clipboard_changes(), changes);
    // Lo que otro habia copiado antes no reaparece al vaciar, aunque el compositor aun no haya dicho nada.
    rig.fake.select(false, &["text/plain"]);
    rig.turn().unwrap();
    rig.client.copy(Selection::Clipboard, text("nuestro")).unwrap();
    rig.client.clear_selection(Selection::Clipboard).unwrap();
    assert_eq!(rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap(), Fetch::Absent);
    // Copiar nada tambien vacia.
    rig.client.copy(Selection::Clipboard, Contents::default()).unwrap();
    rig.turn().unwrap();
    assert!(matches!(rig.fake.requests.last(), Some(Request::SetSelection { source: false, .. })));
    rig.assert_clean();
}

#[test]
fn another_application_taking_the_clipboard_is_noticed_even_without_focus() {
    let (mut rig, _) = focused();
    rig.client.copy(Selection::Clipboard, text("mio")).unwrap();
    rig.turn().unwrap();
    rig.fake.key_leave(0);
    rig.turn().unwrap();
    let changes = rig.client.clipboard_changes();
    rig.fake.cancel(false);
    rig.turn().unwrap();
    assert!(!rig.client.owns(Selection::Clipboard));
    assert_ne!(rig.client.clipboard_changes(), changes);
    assert!(rig.fake.requests.contains(&Request::DestroySource { primary: false }));
    // Y sin foco lo ajeno no se puede leer.
    assert_eq!(kind(rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap_err()), io::ErrorKind::WouldBlock);
    assert_eq!(kind(rig.client.offers_image(Selection::Clipboard).unwrap_err()), io::ErrorKind::WouldBlock);
    rig.assert_clean();
}

#[test]
fn foreign_text_is_asked_for_in_the_best_type_and_decoded() {
    let (mut rig, _) = focused();
    for selection in BOTH {
        let primary = selection == Selection::Primary;
        assert_eq!(rig.client.fetch(selection, Flavor::Text, later()).unwrap(), Fetch::Absent);
        rig.fake.select(primary, &["STRING", "image/jpeg", "text/plain", "UTF8_STRING"]);
        rig.turn().unwrap();
        assert!(rig.client.offers_image(selection).unwrap());
        assert_eq!(rig.client.fetch(selection, Flavor::Html, later()).unwrap(), Fetch::Absent);
        assert_eq!(fetch(&mut rig, selection, Flavor::Text, "día\0".as_bytes()).unwrap(), "día");
        assert_eq!(count(&rig, &Request::Receive { primary, mime: "UTF8_STRING".into() }), 1);
        // `STRING` es Latin-1.
        rig.fake.select(primary, &["STRING"]);
        rig.turn().unwrap();
        assert_eq!(fetch(&mut rig, selection, Flavor::Text, &[0x61, 0xF1, 0x6F]).unwrap(), "año");
        // HTML en UTF-16, como lo dan algunos, y bytes que no son nada.
        rig.fake.select(primary, &["text/html"]);
        rig.turn().unwrap();
        assert_eq!(fetch(&mut rig, selection, Flavor::Html, &[0xFF, 0xFE, b'<', 0, b'p', 0, b'>', 0, 0]).unwrap(), "<p>");
        assert_eq!(fetch(&mut rig, selection, Flavor::Html, &[b'a', 0xFF, b'b']).unwrap(), "a\u{FFFD}b");
        // Retirada la seleccion, no hay nada.
        rig.fake.select(primary, &[]);
        rig.turn().unwrap();
        assert_eq!(rig.client.fetch(selection, Flavor::Html, later()).unwrap(), Fetch::Absent);
    }
    rig.assert_clean();
}

#[test]
fn strange_type_names_are_skipped_and_their_number_is_capped() {
    let (mut rig, _) = focused();
    let long = "x".repeat(MAX_MIME + 1);
    let exact = "y".repeat(MAX_MIME);
    let strange: [&[u8]; 7] = [b"", b"\xff\xfe", b"a\0b", b"con\ncontrol", long.as_bytes(), exact.as_bytes(), b"UTF8_STRING"];
    rig.fake.introduce(false, &strange);
    rig.fake.select(false, &["text/plain"]);
    rig.turn().unwrap();
    // La presentada y no usada se ha destruido al presentar otra.
    assert_eq!(count(&rig, &Request::DestroyOffer), 1);
    let id = rig.fake.introduce(false, &strange);
    rig.fake.device_event(false, data_device::SELECTION, &[Arg::Uint(id)]);
    rig.turn().unwrap();
    assert!(matches!(fetch(&mut rig, Selection::Clipboard, Flavor::Text, b"bien"), Ok(t) if t == "bien"));
    assert_eq!(count(&rig, &Request::Receive { primary: false, mime: "UTF8_STRING".into() }), 1);
    // Solo se apuntan los primeros tipos: el bueno, detras de ellos, no se ve.
    let mut many: Vec<String> = (0..MAX_MIME_TYPES).map(|i| format!("tipo/{i}")).collect();
    many.push("UTF8_STRING".into());
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    rig.fake.select(false, &many);
    rig.turn().unwrap();
    assert_eq!(rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap(), Fetch::Absent);
    rig.fake.select(false, &many[1..]);
    rig.turn().unwrap();
    assert!(matches!(rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap(), Fetch::Pending(_)));
    // Que se ve de cada nombre por si solo.
    let image = |length: usize| format!("image/{}", "x".repeat(length - 6));
    for (mime, seen) in [("image/png".into(), true), (image(MAX_MIME), true), (image(MAX_MIME + 1), false), ("image/\n".into(), false)] {
        rig.fake.select(false, &[&mime]);
        rig.turn().unwrap();
        assert_eq!(rig.client.offers_image(Selection::Clipboard).unwrap(), seen, "{}", mime.len());
    }
}

#[test]
fn pipes_say_what_to_wait_for_and_a_source_may_be_told_about_drags() {
    let (mut rig, window) = focused();
    rig.client.copy(Selection::Clipboard, text("largo")).unwrap();
    rig.turn().unwrap();
    // `target` y `action`, que solo importan al arrastrar: se leen y ya.
    rig.fake.source_event(false, 0, &[Arg::Str("text/plain")]);
    rig.fake.source_event(false, 5, &[Arg::Uint(1)]);
    rig.turn().unwrap();
    rig.client.platform.room = Some(0);
    let read = rig.fake.paste(false, "text/plain").unwrap();
    rig.turn().unwrap();
    let writing: Vec<bool> = rig.client.pipes().map(|p| p.1).collect();
    assert_eq!(writing, [true]);
    drop(read);
    pump(&mut rig, Instant::now());
    assert_eq!(rig.client.pipes().count(), 0);

    rig.client.set_accepts_files(window, true);
    rig.fake.cancel(false);
    rig.fake.select(false, &["text/plain"]);
    rig.turn().unwrap();
    for _ in 0..MAX_TRANSFERS - 1 {
        rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap();
    }
    assert!(rig.client.pipes().all(|p| !p.1));
    // La ultima que cabe es la de lo soltado, que sigue esperando mientras no se cumpla su plazo.
    drag(&mut rig, &["text/uri-list"]);
    rig.fake.drag_drop();
    pump(&mut rig, Instant::now());
    assert_eq!(rig.client.pipes().count(), MAX_TRANSFERS);
    // Sin sitio, lo siguiente que se suelte no se pide.
    drag(&mut rig, &["text/uri-list"]);
    rig.fake.requests.clear();
    rig.fake.drag_drop();
    rig.turn().unwrap();
    assert_eq!(rig.fake.requests, [Request::DestroyOffer]);
    rig.assert_clean();
}

#[test]
fn a_source_that_never_answers_or_never_ends_is_given_up_on() {
    let (mut rig, _) = focused();
    rig.fake.select(false, &["text/plain"]);
    rig.turn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    // No contesta: hasta el plazo sigue, en el plazo se deja.
    let Fetch::Pending(silent) = rig.client.fetch(Selection::Clipboard, Flavor::Text, deadline).unwrap() else { panic!() };
    rig.turn().unwrap();
    assert_eq!(rig.client.transfer_deadline(), Some(deadline));
    pump(&mut rig, deadline - Duration::from_millis(1));
    assert!(rig.client.fetched(silent).is_none());
    pump(&mut rig, deadline);
    assert_eq!(rig.client.fetched(silent).unwrap().unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert_eq!(rig.client.pipes().count(), 0);
    assert_eq!(rig.client.transfer_deadline(), None);
    // La tuberia esta cerrada: quien tarde escribe en el vacio.
    rig.fake.answer(b"tarde");
    // Da de mas: se corta al pasar el tope, con lo que llega en varias pasadas.
    assert_eq!(fetch(&mut rig, Selection::Clipboard, Flavor::Text, &vec![b'a'; MAX_TEXT]).unwrap().len(), MAX_TEXT);
    let Fetch::Pending(endless) = rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap() else { panic!() };
    rig.turn().unwrap();
    rig.fake.answer(&vec![b'a'; MAX_TEXT + 1]);
    for _ in 0..(MAX_TEXT / 0x40_0000 + 2) {
        pump(&mut rig, Instant::now());
    }
    assert_eq!(rig.client.fetched(endless).unwrap().unwrap_err().kind(), io::ErrorKind::FileTooLarge);
    // Y no se acumulan sin fin.
    for _ in 0..MAX_TRANSFERS {
        rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap();
    }
    assert_eq!(kind(rig.client.fetch(Selection::Clipboard, Flavor::Text, later()).unwrap_err()), io::ErrorKind::ResourceBusy);
    rig.assert_clean();
}

#[test]
fn whoever_pastes_and_does_not_read_is_dropped_without_blocking() {
    let (mut rig, _) = focused();
    rig.client.platform.room = Some(10);
    rig.client.copy(Selection::Clipboard, text(&"z".repeat(100))).unwrap();
    rig.turn().unwrap();
    let read = rig.fake.paste(false, "text/plain").unwrap();
    let start = Instant::now();
    pump(&mut rig, start);
    assert_eq!((read.borrow().len(), rig.client.pipes().count()), (10, 1));
    assert!(rig.client.pipes().all(|p| p.1), "es para escribir");
    // Lee un poco y sigue.
    read.borrow_mut().clear();
    pump(&mut rig, start + Duration::from_secs(1));
    assert_eq!(read.borrow().len(), 10);
    let deadline = rig.client.transfer_deadline().unwrap();
    assert_eq!(deadline, start + Duration::from_secs(30));
    pump(&mut rig, deadline);
    assert_eq!(rig.client.pipes().count(), 0);
    // Cierra antes de leerlo todo.
    let read = rig.fake.paste(false, "text/plain").unwrap();
    pump(&mut rig, start);
    drop(read);
    pump(&mut rig, start);
    assert_eq!(rig.client.pipes().count(), 0);
    // Demasiados a la vez: los que sobran se cierran vacios.
    let reads: Vec<_> = (0..MAX_TRANSFERS + 3).map(|_| rig.fake.paste(false, "text/plain").unwrap()).collect();
    pump(&mut rig, start);
    assert_eq!(rig.client.pipes().count(), MAX_TRANSFERS);
    assert_eq!(reads.iter().filter(|r| r.borrow().is_empty()).count(), 3);
    rig.assert_clean();
}

#[test]
fn offers_are_destroyed_as_they_are_replaced_and_their_ids_come_back() {
    let (mut rig, _) = focused();
    let objects = rig.client.object_count();
    for i in 0..6000 {
        rig.fake.select(i % 2 == 0, &["text/plain"]);
        rig.turn().unwrap();
    }
    assert!(rig.client.object_count() <= objects + 4, "{}", rig.client.object_count());
    assert_eq!(count(&rig, &Request::DestroyOffer), 6000 - 2);
    rig.assert_clean();
}

#[test]
fn an_offer_that_was_never_introduced_or_a_bad_id_closes_the_connection() {
    // Una seleccion de lo que no se ha presentado; un identificador de los nuestros; y uno vivo dos veces.
    let cases: [&[(u16, u32)]; 3] = [
        &[(data_device::SELECTION, 0xFF00_0007)],
        &[(data_device::DATA_OFFER, 5)],
        &[(data_device::DATA_OFFER, 0xFF00_0007), (data_device::SELECTION, 0xFF00_0007), (data_device::DATA_OFFER, 0xFF00_0007)],
    ];
    for events in cases {
        let (mut rig, _) = focused();
        for &(opcode, id) in events {
            rig.fake.device_event(false, opcode, &[Arg::Uint(id)]);
        }
        assert!(matches!(rig.turn(), Err(Error::Protocol(_))), "{events:?}");
    }
}

#[test]
fn a_compositor_without_these_protocols_says_so() {
    let mut rig = Rig::new();
    let window = rig.window(320, 200);
    rig.turn().unwrap();
    rig.draw(window, (320, 200), Rect::new(0, 0, 320, 200), 1);
    rig.fake.key_enter(0);
    rig.events();
    for selection in BOTH {
        assert_eq!(kind(rig.client.copy(selection, text("x")).unwrap_err()), io::ErrorKind::Unsupported);
        assert_eq!(kind(rig.client.clear_selection(selection).unwrap_err()), io::ErrorKind::Unsupported);
        assert_eq!(rig.client.fetch(selection, Flavor::Text, later()).unwrap(), Fetch::Absent);
    }
}

#[test]
fn losing_the_seat_forgets_the_devices_and_a_new_one_brings_them_back() {
    let (mut rig, _) = focused();
    rig.client.copy(Selection::Clipboard, text("antes")).unwrap();
    rig.fake.select(true, &["text/plain"]);
    rig.turn().unwrap();
    rig.fake.remove_global(4);
    rig.events();
    assert!(!rig.client.owns(Selection::Clipboard));
    assert!(rig.fake.requests.contains(&Request::DestroySource { primary: false }));
    assert!(rig.fake.requests.contains(&Request::DestroyOffer));
    rig.assert_clean();
}

/// Arrastra sobre la ventana con los tipos dados.
fn drag(rig: &mut Rig, types: &[&str]) {
    rig.fake.drag_enter(0, 10, 20, types);
    rig.turn().unwrap();
}

#[test]
fn dropped_files_arrive_with_their_paths_and_place() {
    let (mut rig, window) = focused();
    rig.client.set_accepts_files(window, true);
    drag(&mut rig, &["text/plain", "text/uri-list"]);
    assert_eq!(rig.fake.requests, [Request::Accept(Some("text/uri-list".into())), Request::Actions(1, 1)]);
    rig.fake.drag_action(1);
    rig.fake.drag_motion(30, 40);
    rig.fake.drag_drop();
    // El compositor puede mandar `leave` detras del `drop`: no quita nada.
    rig.fake.drag_leave();
    rig.turn().unwrap();
    assert_eq!(rig.fake.wanted(), 1);
    rig.fake.answer(b"# nota\r\nfile:///tmp/a%20b\r\nfile://localhost/c\r\nfile://otro/d\r\nhttps://x/e\r\n");
    pump(&mut rig, Instant::now());
    let events: Vec<Event> = std::iter::from_fn(|| rig.client.poll_event()).collect();
    assert_eq!(events, [Event::Drop { window, x: 30, y: 40, paths: vec![b"/tmp/a b".to_vec(), b"/c".to_vec()] }]);
    let after = &rig.fake.requests[2..];
    assert_eq!(after, [Request::Receive { primary: false, mime: "text/uri-list".into() }, Request::Finish, Request::DestroyOffer]);
    rig.assert_clean();
}

#[test]
fn nothing_is_taken_from_a_drag_that_is_not_wanted_or_does_not_answer() {
    let (mut rig, window) = focused();
    // La ventana no admite archivos; luego si, pero no los trae; y si los trae, se va sin soltar.
    for (accepts, types, leaves) in [(false, "text/uri-list", false), (true, "text/plain", false), (true, "text/uri-list", true)] {
        rig.client.set_accepts_files(window, accepts);
        rig.fake.requests.clear();
        drag(&mut rig, &[types]);
        assert_eq!(rig.fake.requests[0], Request::Accept((accepts && types == "text/uri-list").then(|| types.to_string())));
        if leaves {
            rig.fake.drag_leave();
        }
        rig.fake.drag_drop();
        rig.turn().unwrap();
        assert_eq!(rig.fake.wanted(), 0);
        if !leaves {
            assert_eq!(count(&rig, &Request::DestroyOffer), 1);
        }
    }
    // Suelta y no da la lista: se abandona sin decir que ha ido bien.
    rig.fake.requests.clear();
    drag(&mut rig, &["text/uri-list"]);
    rig.fake.drag_action(1);
    rig.fake.drag_drop();
    rig.turn().unwrap();
    let deadline = rig.client.transfer_deadline().unwrap();
    pump(&mut rig, deadline);
    assert_eq!(rig.events(), []);
    assert_eq!((count(&rig, &Request::Finish), count(&rig, &Request::DestroyOffer)), (0, 1));
    // Sin accion elegida no se termina, aunque la lista llegue.
    rig.fake.requests.clear();
    drag(&mut rig, &["text/uri-list"]);
    rig.fake.drag_drop();
    rig.turn().unwrap();
    rig.fake.answer(b"");
    rig.fake.answer(b"file:///a\r\n");
    pump(&mut rig, Instant::now());
    assert_eq!(count(&rig, &Request::Finish), 0);
    rig.assert_clean();
}

#[test]
fn a_window_that_closes_in_the_middle_of_a_drag_gets_nothing() {
    for dropped in [false, true] {
        let (mut rig, window) = focused();
        rig.client.set_accepts_files(window, true);
        drag(&mut rig, &["text/uri-list"]);
        rig.fake.drag_action(1);
        if dropped {
            rig.fake.drag_drop();
            rig.turn().unwrap();
        }
        rig.client.destroy_window(window).unwrap();
        rig.turn().unwrap();
        rig.fake.answer(b"file:///a\r\n");
        pump(&mut rig, Instant::now());
        assert_eq!(rig.events(), []);
        assert_eq!(count(&rig, &Request::DestroyOffer), 1);
        rig.assert_clean();
    }
}

#[test]
fn only_local_absolute_paths_come_out_of_a_uri_list() {
    let one = |line: &str| formats::paths(line.as_bytes()).pop().map(|p| String::from_utf8_lossy(&p).into_owned());
    for (line, path) in [
        ("file:///tmp/x", "/tmp/x"),
        ("FILE://LocalHost/tmp/x", "/tmp/x"),
        ("file:/tmp/x", "/tmp/x"),
        ("file:////servidor/x", "//servidor/x"),
        ("file:///a%C3%B1o%3F%23", "/año?#"),
        ("file:///con espacio", "/con espacio"),
        ("file:///x\r", "/x"),
    ] {
        assert_eq!(one(line).as_deref(), Some(path), "{line:?}");
    }
    for line in [
        "",
        "#file:///x",
        "file:",
        "file:x",
        "file://equipo/x",
        "file://localhost.example/x",
        "file://usuario@localhost/x",
        "file://localhost:80/x",
        "file://localhost",
        "http:///x",
        "/tmp/x",
        "file:///a%00b",
        "file:///a%2Fb",
        "file:///a%",
        "file:///a%2",
        "file:///a%zz",
        "file:///a?b",
        "file:///a#b",
        "file:///a\tb",
        "file:///a\0b",
        "ñññ",
        "filñ:///x",
    ] {
        assert_eq!(one(line), None, "{line:?}");
    }
    // Los bytes que no son UTF-8 son un nombre de archivo como otro.
    assert_eq!(formats::paths(b"file:///%FF\xfe"), [b"/\xff\xfe".to_vec()]);
    // Topes: largo de la ruta y numero de rutas.
    let long = |n: usize| format!("file:///{}", "a".repeat(n));
    assert_eq!(formats::paths(long(MAX_PATH - 1).as_bytes()).len(), 1);
    assert_eq!(formats::paths(long(MAX_PATH).as_bytes()).len(), 0);
    assert_eq!(formats::paths("file:///x\n".repeat(MAX_PATHS + 5).as_bytes()).len(), MAX_PATHS);
}

#[test]
fn an_own_image_is_written_as_a_png() {
    // Vectores conocidos de las dos sumas, a traves del archivo de un solo pixel.
    let png = formats::png(1, 1, &[0x8011_2233]).unwrap();
    let mut expected = b"\x89PNG\r\n\x1a\n".to_vec();
    expected.extend([0, 0, 0, 13]);
    expected.extend(b"IHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89");
    expected.extend([0, 0, 0, 16]);
    expected.extend(b"IDAT\x78\x01\x01\x05\0\xfa\xff\0\x11\x22\x33\x80\x01\x95\0\xe7");
    assert_eq!(&png[..expected.len()], expected);
    assert!(png.ends_with(b"\0\0\0\0IEND\xae\x42\x60\x82"));
    // Mas de un bloque guardado: el ultimo, y solo el, marcado.
    let (width, height) = (300, 100);
    let big = formats::png(width, height, &vec![0xFF00_00FF; (width * height) as usize]).unwrap();
    let raw = (width as usize * 4 + 1) * height as usize;
    assert_eq!(big.len(), 8 + 25 + 12 + (2 + raw + raw.div_ceil(65_535) * 5 + 4) + 12);
    let data = &big[8 + 25 + 8 + 2..];
    assert_eq!((data[0], data[1], data[2], data[5 + 65_535]), (0, 0xFF, 0xFF, 1));
    for (width, height, pixels) in [(0, 1, 0), (1, 0, 0), (2, 2, 3), (MAX_IMAGE_SIDE + 1, 1, MAX_IMAGE_SIDE as usize + 1), (MAX_IMAGE_SIDE, MAX_IMAGE_SIDE, 0)]
    {
        assert!(formats::png(width, height, &vec![0; pixels]).is_none(), "{width}x{height}");
    }
    // Las medidas y los pixeles cuadran, pero pasa del tope de bytes.
    let (width, height) = (MAX_IMAGE_SIDE / 2 + 1, MAX_IMAGE_SIDE / 2);
    assert!(formats::png(width, height, &vec![0; (width * height) as usize]).is_none());
}

/// Un xorshift con semilla: los mutantes son siempre los mismos.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

#[test]
fn mutated_conversations_about_transfers_never_panic() {
    let mut random = Random(0x5EED_0005);
    let (mut broken, mut whole) = (0, 0);
    for round in 0..4000 {
        let (mut rig, window) = focused();
        rig.client.set_accepts_files(window, true);
        rig.client.copy(Selection::Clipboard, text("algo")).unwrap();
        rig.turn().unwrap();
        let victim = random.below(7);
        let mut ok = true;
        for step in 0..7 {
            match step {
                0 => rig.fake.select(round % 2 == 0, &["text/plain", "text/html"]),
                1 => {
                    let _ = rig.fake.paste(false, "text/plain");
                }
                2 => {
                    rig.fake.drag_enter(0, 5, 5, &["text/uri-list"]);
                }
                3 => rig.fake.drag_action(1),
                4 => rig.fake.drag_drop(),
                5 => rig.fake.select(false, &["UTF8_STRING"]),
                _ => rig.fake.cancel(false),
            }
            let (mut bytes, fds) = rig.fake.take_output();
            if step == victim && !bytes.is_empty() {
                for _ in 0..1 + round % 3 {
                    let at = random.below(bytes.len());
                    match random.below(3) {
                        0 => bytes[at] ^= 1 << random.below(8),
                        1 => bytes[at] = [0, 1, 4, 8, 0x7F, 0x80, 0xFF][random.below(7)],
                        _ => bytes.truncate(at.max(1)),
                    }
                }
            }
            if rig.client.receive(&bytes, fds).is_err() {
                ok = false;
                break;
            }
            let _ = rig.client.fetch(Selection::Clipboard, Flavor::Text, later());
            rig.client.pump(Instant::now()).unwrap();
            while rig.client.poll_event().is_some() {}
            assert!(rig.client.object_count() < 64 && rig.client.pipes().count() <= 2 * MAX_TRANSFERS);
            let (bytes, fds) = rig.client.output();
            let (bytes, fds) = (bytes.len(), fds.len());
            rig.client.sent(bytes, fds);
        }
        if ok { whole += 1 } else { broken += 1 }
    }
    assert!(broken > 200 && whole > 500, "rotas {broken}, enteras {whole}");
}
