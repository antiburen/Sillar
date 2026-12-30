//! `Window::awaits_answer`: mientras los scripts esperan algo que llegara solo, quien mira la pagina
//! (el modo sin ventana) no puede darla por acabada. Antes, los archivos del origen y una conexion
//! `WebSocket` abriendose no contaban, y con el equipo cargado la pagina se daba por acabada sin ellos.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::fsaccess::*;
use sillar_webapi::*;
use std::cell::Cell;
use std::rc::Rc;

/// Ventana segura con archivos del origen.
fn open() -> (Window, Rc<Shared>) {
    let shared = Rc::new(Shared { seed: Cell::new(1), ..Default::default() });
    shared.private_files.set(true);
    let html = "<!DOCTYPE html><body></body>";
    window_with_shared(html, WindowOptions { url: "https://example.test/".into(), ..Default::default() }, shared)
}

/// Corre lo pendiente y dice si la ventana espera algo.
fn awaits(w: &mut Window) -> bool {
    w.run_tasks(100);
    assert_eq!(w.awaits_answer(), w.expects_more(), "sin fotogramas ni ratos libres pedidos, es lo mismo");
    w.awaits_answer()
}

#[test]
fn a_request_to_the_origin_files_is_awaited_until_it_is_answered() {
    let (mut w, sh) = open();
    assert!(!awaits(&mut w));
    js(&mut w, "var out = ''; navigator.storage.getDirectory().then(d => d.getFileHandle('late', { create: true })).then(f => { out = f.name; }); ''");
    // Las dos idas y vueltas, una detras de otra: entre ellas tampoco queda un hueco.
    assert!(awaits(&mut w));
    assert_eq!(sh.fs_calls.borrow().last(), Some(&FsCall::Grant { root: 0 }));
    w.fs_answer(1, FsAnswer::Found);
    assert!(awaits(&mut w));
    assert_eq!(sh.fs_calls.borrow().len(), 2);
    let entry = FsEntry { id: 0, name: "late".into(), directory: false, size: 0, modified: 0 };
    w.fs_answer(2, FsAnswer::Picked(vec![entry]));
    assert!(!awaits(&mut w));
    assert_eq!(js(&mut w, "out"), "late");
    // Un fallo tambien es una respuesta.
    js(&mut w, "navigator.storage.getDirectory().catch(() => {}); ''");
    assert!(awaits(&mut w));
    w.fs_answer(3, FsAnswer::Failed(FsError::Security));
    assert!(!awaits(&mut w));
}

#[test]
fn a_connection_that_is_opening_is_awaited_and_an_open_one_is_not() {
    let (mut w, sh) = open();
    js(&mut w, "var a = new WebSocket('wss://a.test/'), b = new WebSocket('wss://b.test/'); ''");
    assert!(awaits(&mut w));
    let ids: Vec<WsId> = sh.ws.borrow().iter().filter_map(|l| l.strip_prefix("open:")?.split(':').next()?.parse().ok()).collect();
    w.ws_notice(ids[0], WsNotice::Opened { protocol: String::new(), extensions: String::new() });
    assert!(awaits(&mut w), "queda la otra");
    w.ws_notice(ids[1], WsNotice::Error);
    w.ws_notice(ids[1], WsNotice::Closed { code: 1006, reason: String::new(), clean: false });
    assert!(!awaits(&mut w));
    // La que se cierra antes de abrirse deja de esperarse cuando el navegador lo confirma.
    js(&mut w, "var c = new WebSocket('wss://c.test/'); c.close(); ''");
    let last: WsId = sh.ws.borrow().iter().rev().find_map(|l| l.strip_prefix("open:")?.split(':').next()?.parse().ok()).unwrap();
    w.ws_notice(last, WsNotice::Closed { code: 1006, reason: String::new(), clean: false });
    assert!(!awaits(&mut w));
}
