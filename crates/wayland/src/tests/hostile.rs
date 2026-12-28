//! El compositor es dato ajeno: mensajes rotos, truncados, mutados y descriptores de mas. Ni panico, ni bucle,
//! ni memoria sin tope; como mucho, la conexion rota.

use super::{Memory, Rig, TestPlatform};
use crate::conn::{Connection, Role};
use crate::fake::Files;
use crate::proto::{Kind, display, registry, toplevel};
use crate::wire::{self, Arg, HEADER, MAX_MESSAGE, Reader};
use crate::{Attributes, Client, Error, HitTest, MAX_GLOBALS, MAX_KEYMAP, MAX_OUTPUT, MAX_QUEUED_FDS, Rect};
use std::cell::RefCell;
use std::rc::Rc;

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

fn memory() -> Memory {
    Rc::new(RefCell::new(Vec::new()))
}

fn rejected(bytes: &[u8]) {
    let mut client = Client::new(TestPlatform::default()).unwrap();
    assert!(matches!(client.receive(bytes, []), Err(Error::Protocol(_))), "{bytes:?}");
    assert!(client.broken());
    assert!(client.receive(&[], []).is_err());
}

/// `wl_registry.global` con el cuerpo dado.
fn global(body: &[u32]) -> Vec<u8> {
    let mut all = words(&[2, ((8 + 4 * body.len()) as u32) << 16]);
    all.extend(words(body));
    all
}

#[test]
fn broken_messages() {
    // Tamanos imposibles.
    rejected(&words(&[1, 0]));
    rejected(&words(&[1, 4 << 16]));
    rejected(&words(&[1, 10 << 16, 0]));
    // Objeto y codigo desconocidos.
    rejected(&words(&[999, 8 << 16]));
    rejected(&words(&[1, 8 << 16 | 7]));
    rejected(&words(&[2, 8 << 16 | 2]));
    // Cadenas: nula, mas larga que el mensaje, sin NUL, con un NUL dentro y sin ser UTF-8.
    rejected(&global(&[1, 0, 1]));
    rejected(&global(&[1, u32::MAX, 1]));
    rejected(&global(&[1, 9, 0, 1]));
    rejected(&global(&[1, 4, u32::from_ne_bytes(*b"abcd"), 1]));
    rejected(&global(&[1, 4, u32::from_ne_bytes(*b"a\0b\0"), 1]));
    rejected(&global(&[1, 4, u32::from_ne_bytes([0xFF, 0xFE, b'a', 0]), 1]));
    // Faltan y sobran argumentos.
    rejected(&global(&[1]));
    rejected(&global(&[1, 2, u32::from_ne_bytes(*b"a\0\0\0"), 1, 7]));
    // `delete_id` de lo que no hay, y de `wl_display`.
    rejected(&words(&[1, 12 << 16 | u32::from(display::DELETE_ID), 77]));
    rejected(&words(&[1, 12 << 16 | u32::from(display::DELETE_ID), 1]));
}

#[test]
fn half_a_message_waits_without_complaint() {
    let mut client = Client::new(TestPlatform::default()).unwrap();
    client.receive(&words(&[2, 0xFFFC << 16]), []).unwrap();
    client.receive(&[0; 1000], []).unwrap();
    assert!(!client.broken());
}

#[test]
fn too_many_globals_or_descriptors_close_the_connection() {
    let mut rig = Rig::new();
    for i in 0..MAX_GLOBALS as u32 {
        rig.fake.send(2, registry::GLOBAL, &[Arg::Uint(i + 100), Arg::Str("nada"), Arg::Uint(1)]);
    }
    assert!(matches!(rig.turn(), Err(Error::Protocol("demasiados globales"))));
    let mut client = Client::new(TestPlatform::default()).unwrap();
    client.receive(&[], (0..MAX_QUEUED_FDS).map(|_| memory())).unwrap();
    assert!(matches!(client.receive(&[], [memory()]), Err(Error::Protocol(_))));
}

#[test]
fn a_keymap_without_a_file_or_too_large_is_refused() {
    let feed = |size: u32, fds: usize| {
        let mut rig = Rig::new();
        // El teclado es el primer objeto pedido tras las capacidades; el compositor de mentira lo sabe.
        rig.fake.keymap(1, b"corto", size);
        let (bytes, mut given) = rig.fake.take_output();
        given.truncate(fds);
        rig.client.receive(&bytes, given)
    };
    assert!(matches!(feed(5, 0), Err(Error::Protocol(_))));
    assert!(matches!(feed(MAX_KEYMAP as u32 + 1, 1), Err(Error::Protocol(_))));
    assert!(matches!(feed(u32::MAX, 1), Err(Error::Protocol(_))));
    // Mas de lo que hay en el archivo.
    assert!(matches!(feed(MAX_KEYMAP as u32, 1), Err(Error::Io(_))));
    assert!(feed(5, 1).is_ok());
}

#[test]
fn window_events_with_nonsense_are_refused() {
    for args in [[Arg::Int(-1), Arg::Int(5), Arg::Array(&[])], [Arg::Int(5), Arg::Int(5), Arg::Array(&[1, 2, 3])]] {
        let mut rig = Rig::new();
        rig.window(100, 100);
        rig.turn().unwrap();
        let top = rig.fake.toplevel_of(0);
        rig.fake.send(top, toplevel::CONFIGURE, &args);
        assert!(matches!(rig.turn(), Err(Error::Protocol(_))));
    }
}

#[test]
fn a_broken_connection_refuses_work_without_panicking() {
    let mut rig = Rig::new();
    let window = rig.window(100, 100);
    rig.turn().unwrap();
    rig.draw(window, (100, 100), Rect::new(0, 0, 100, 100), 1);
    assert!(rig.client.receive(&words(&[999, 8 << 16]), []).is_err());
    let attrs = Attributes { title: "", app_id: "sillar", size: (1, 1), min_size: (0, 0), visible: true };
    assert!(rig.client.create_window(&attrs).is_err());
    assert!(rig.client.set_title(window, "x").is_err());
    assert!(rig.client.set_maximized(window, true).is_err());
    assert!(rig.client.set_visible(window, false).is_err());
    rig.client.request_redraw(window);
    rig.client.set_hit_test(window, HitTest::default());
    let canvas = rig.client.take_canvas(window, 100, 100).unwrap();
    assert!(rig.client.commit_canvas(window, canvas, 100, 100, None).is_err());
    rig.client.release_surface(window).unwrap();
    rig.client.destroy_window(window).unwrap();
}

#[test]
fn windows_stop_at_the_object_limit() {
    let mut rig = Rig::new();
    let attrs = Attributes { title: "", app_id: "sillar", size: (1, 1), min_size: (0, 0), visible: true };
    let made = std::iter::from_fn(|| rig.client.create_window(&attrs).ok()).count();
    assert!(made > 1000 && made < crate::MAX_OBJECTS / 3 + 1, "{made}");
    assert!(rig.client.object_count() <= crate::MAX_OBJECTS);
}

#[test]
fn a_compositor_that_never_reads_does_not_grow_us() {
    let mut rig = Rig::new();
    let window = rig.window(100, 100);
    let title = "t".repeat(2000);
    let sent = std::iter::from_fn(|| rig.client.set_title(window, &title).ok()).take(10_000).count();
    assert!(sent < 10_000);
    assert!(rig.client.output().0.len() <= crate::MAX_OUTPUT + crate::wire::MAX_MESSAGE);
}

// ----- mutantes -----

/// Lo que hace el cliente antes de recibir cada trozo de la conversacion.
#[derive(Clone, Copy)]
enum Act {
    Nothing,
    Window,
    Draw,
    /// Admitir el metodo de entrada, pedir el identificador y encerrar el puntero.
    Extras,
}

struct Step {
    act: Act,
    bytes: Vec<u8>,
    fds: Vec<Memory>,
}

fn act(client: &mut Client<TestPlatform>, act: Act, window: &mut u32) {
    let attrs = Attributes { title: "m", app_id: "sillar", size: (64, 48), min_size: (0, 0), visible: true };
    match act {
        Act::Nothing => {}
        Act::Window => *window = client.create_window(&attrs).unwrap_or(0),
        Act::Draw => {
            if let Ok(canvas) = client.take_canvas(*window, 64, 48) {
                let _ = client.commit_canvas(*window, canvas, 64, 48, Some(&[Rect::new(1, 1, 8, 8)]));
            }
        }
        Act::Extras => {
            let _ = client.set_ime_surrounding(*window, Some(("un a\u{f1}o", 3, 6)));
            let _ = client.set_ime_cursor_area(*window, Rect::new(1, 1, 2, 9));
            let _ = client.set_ime_allowed(*window, true);
            let _ = client.export(*window);
            let _ = client.lock_pointer(*window, false);
            let _ = client.cancel_ime(*window);
        }
    }
}

/// Una conversacion entera y buena, apuntada para repetirla estropeada.
fn session() -> Vec<Step> {
    let mut rig = Rig::cold();
    let mut steps = Vec::new();
    let mut window = 0;
    let mut play = |rig: &mut Rig, what: Act, say: &dyn Fn(&mut Rig)| {
        act(&mut rig.client, what, &mut window);
        let mut what = what;
        loop {
            let (bytes, fds) = rig.client.output();
            let (bytes, fds) = (bytes.to_vec(), fds.to_vec());
            rig.client.sent(bytes.len(), fds.len());
            rig.fake.feed(&bytes, fds);
            let (answer, fds) = rig.fake.take_output();
            if answer.is_empty() {
                break;
            }
            rig.client.receive(&answer, fds.iter().cloned()).unwrap();
            steps.push(Step { act: what, bytes: answer, fds });
            what = Act::Nothing;
        }
        say(rig);
    };
    let none = |_: &mut Rig| {};
    play(&mut rig, Act::Nothing, &none);
    play(&mut rig, Act::Window, &|r| r.fake.bounds(0, 800, 600));
    play(&mut rig, Act::Draw, &|r| {
        r.fake.configure(0, 64, 48, &[1, 4]);
        r.fake.keymap(1, b"xkb_keymap {};\0", 15);
        r.fake.repeat_info(33, 500);
        r.fake.pointer_enter(0, 3, 3);
        r.fake.motion(10, 10);
        r.fake.button(0x110, true, 5);
        r.fake.motion(30, 10);
        r.fake.button(0x110, false, 6);
        r.fake.pointer_event(crate::proto::pointer::AXIS_VALUE120, &[Arg::Uint(0), Arg::Int(120)]);
        r.fake.pointer_frame();
        r.fake.key_enter(0);
        r.fake.modifiers(1, 0, 0, 0);
        r.fake.key(30, true);
        r.fake.ping();
        r.fake.frame(0);
    });
    play(&mut rig, Act::Draw, &|r| {
        r.fake.key_leave(0);
        r.fake.pointer_leave(0);
        r.fake.close(0);
    });
    play(&mut rig, Act::Nothing, &none);
    rig.assert_clean();
    steps
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        // xorshift64: la misma serie en cada ejecucion.
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn mutate(bytes: &mut Vec<u8>, random: &mut Random) {
    if bytes.is_empty() {
        return;
    }
    let at = random.below(bytes.len());
    match random.below(6) {
        0 => bytes[at] ^= 1 << random.below(8),
        1 => bytes[at] = [0, 1, 4, 8, 0x7F, 0x80, 0xFF][random.below(7)],
        // Una palabra entera: identificadores, longitudes y tamanos.
        2 => {
            let at = at & !3;
            let value = [0, 1, 2, 3, 8, 0x0008_0000, 0xFFFC_0000, u32::MAX, random.below(64) as u32][random.below(9)];
            let end = (at + 4).min(bytes.len());
            bytes[at..end].copy_from_slice(&value.to_ne_bytes()[..end - at]);
        }
        3 => bytes.truncate(at),
        4 => {
            let piece = bytes[at..(at + 1 + random.below(40)).min(bytes.len())].to_vec();
            bytes.splice(at..at, piece);
        }
        _ => {
            bytes.drain(at..(at + 4 * (1 + random.below(5))).min(bytes.len()));
        }
    }
}

#[test]
fn mutated_conversations_never_panic_loop_or_grow() {
    let steps = session();
    assert!(steps.len() >= 5);
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let (mut broken, mut whole) = (0, 0);
    for round in 0..6000 {
        let mut client = Client::new(TestPlatform::default()).unwrap();
        let mut window = 0;
        let victim = random.below(steps.len());
        let mut ok = true;
        for (i, step) in steps.iter().enumerate() {
            act(&mut client, step.act, &mut window);
            let mut bytes = step.bytes.clone();
            let mut fds = step.fds.clone();
            if i == victim {
                for _ in 0..1 + round % 3 {
                    mutate(&mut bytes, &mut random);
                }
                if round % 50 == 0 {
                    fds.clear();
                }
                if round % 51 == 0 {
                    fds.push(super::TestFiles.file(b"x"));
                }
            }
            if client.receive(&bytes, fds).is_err() {
                ok = false;
                break;
            }
            let events = std::iter::from_fn(|| client.poll_event()).count();
            assert!(events <= bytes.len(), "mas sucesos que bytes");
            assert!(client.object_count() < 64);
            client.sent(usize::MAX, usize::MAX);
        }
        if ok { whole += 1 } else { broken += 1 }
    }
    // Las dos salidas ocurren: los mutantes llegan hasta el fondo y tambien rompen.
    assert!(broken > 1000 && whole > 300, "rotas {broken}, enteras {whole}");
}

/// Como [`session`], con el metodo de entrada, el puntero encerrado y la exportacion.
fn extras_session() -> Vec<Step> {
    let mut rig = Rig::cold();
    let names = ["zwp_text_input_manager_v3", "zwp_pointer_constraints_v1", "zwp_relative_pointer_manager_v1", "zxdg_exporter_v2"];
    rig.fake.globals.extend(names.map(|name| (name, 1)));
    let mut steps = Vec::new();
    let mut window = 0;
    let mut play = |rig: &mut Rig, what: Act, say: &dyn Fn(&mut Rig)| {
        act(&mut rig.client, what, &mut window);
        let mut what = what;
        loop {
            let (bytes, fds) = rig.client.output();
            let (bytes, fds) = (bytes.to_vec(), fds.to_vec());
            rig.client.sent(bytes.len(), fds.len());
            rig.fake.feed(&bytes, fds);
            let (answer, fds) = rig.fake.take_output();
            if answer.is_empty() {
                break;
            }
            rig.client.receive(&answer, fds.iter().cloned()).unwrap();
            steps.push(Step { act: what, bytes: answer, fds });
            what = Act::Nothing;
        }
        say(rig);
    };
    let none = |_: &mut Rig| {};
    play(&mut rig, Act::Nothing, &none);
    play(&mut rig, Act::Window, &none);
    play(&mut rig, Act::Draw, &|r| {
        r.fake.pointer_enter(0, 3, 3);
        r.fake.key_enter(0);
        r.fake.text_focus(0, true);
    });
    play(&mut rig, Act::Nothing, &none);
    play(&mut rig, Act::Extras, &|r| {
        r.fake.compose((0, 0), None, Some(("a\u{f1}", 1)));
        r.fake.compose((1, 2), Some("\u{f1}"), Some(("b", 1)));
        r.fake.relative((300, -300), (512, 512));
        r.fake.locked(false);
        r.fake.locked(true);
        r.fake.compose((0, 0), Some("c"), None);
        r.fake.text_focus(0, false);
    });
    play(&mut rig, Act::Nothing, &none);
    rig.assert_clean();
    steps
}

#[test]
fn mutated_input_method_and_lock_messages_never_panic_loop_or_grow() {
    let steps = extras_session();
    // Lo que se muta es lo que interesa: lo ultimo que manda el compositor.
    let last = steps.len() - 1;
    assert!(steps[last].bytes.len() > 150, "{}", steps[last].bytes.len());
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let (mut broken, mut whole) = (0, 0);
    for round in 0..6000 {
        let mut client = Client::new(TestPlatform::default()).unwrap();
        let mut window = 0;
        let victim = if round % 2 == 0 { last } else { random.below(steps.len()) };
        let mut ok = true;
        for (i, step) in steps.iter().enumerate() {
            act(&mut client, step.act, &mut window);
            let mut bytes = step.bytes.clone();
            if i == victim {
                for _ in 0..1 + round % 3 {
                    mutate(&mut bytes, &mut random);
                }
            }
            if client.receive(&bytes, step.fds.clone()).is_err() {
                ok = false;
                break;
            }
            let events = std::iter::from_fn(|| client.poll_event()).count();
            assert!(events <= bytes.len(), "mas sucesos que bytes");
            assert!(client.object_count() < 64);
            client.sent(usize::MAX, usize::MAX);
        }
        if ok { whole += 1 } else { broken += 1 }
    }
    assert!(broken > 1000 && whole > 300, "rotas {broken}, enteras {whole}");
}

#[test]
fn padding_and_the_longest_message_are_measured_exactly() {
    // Cinco bytes sin su relleno.
    let mut short = 5u32.to_ne_bytes().to_vec();
    short.extend_from_slice(b"abcde");
    assert!(Reader::new(&short).array().is_err());

    let mut out = Vec::new();
    let longest = vec![0; MAX_MESSAGE - HEADER - 4];
    wire::write(&mut out, 1, 0, &[Arg::Array(&longest)]).unwrap();
    assert_eq!(out.len(), MAX_MESSAGE);
    assert!(wire::write(&mut out, 1, 0, &[Arg::Array(&longest), Arg::Uint(0)]).is_err());
    assert_eq!(out.len(), MAX_MESSAGE);
}

#[test]
fn a_retired_object_is_marked_and_the_output_stops_at_its_cap() {
    let mut conn: Connection<()> = Connection::new();
    let id = conn.create(Kind::Buffer, 1, Role::None).unwrap();
    conn.retire(id);
    assert!(conn.object(id).unwrap().dead);
    // Hasta el tope justo, y ni un mensaje mas.
    let piece = vec![0; 4096 - HEADER - 4];
    for _ in 0..MAX_OUTPUT / 4096 {
        conn.request(id, 0, &[Arg::Array(&piece)]).unwrap();
    }
    assert_eq!(conn.output().0.len(), MAX_OUTPUT);
    assert!(conn.request(id, 0, &[]).is_err());
}
