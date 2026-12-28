//! El bucle y las ventanas contra el compositor de mentira, en otro hilo y por un socket de verdad. Nada espera
//! un tiempo: el compositor contesta a lo que recibe y el manejador a lo que le llega.

use super::*;
use crate::ipc::{self, SharedMemory};
use crate::window::WindowEvent;
use sillar_wayland::fake::{Fake, Files, Request};
use sillar_wayland::proto::toplevel::{STATE_ACTIVATED, STATE_FULLSCREEN, STATE_SUSPENDED};
use sillar_xkb::Compose;
use std::fs::File;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::FileExt;

struct Memory;

impl Files for Memory {
    type Fd = OwnedFd;

    fn file(&mut self, bytes: &[u8]) -> OwnedFd {
        let memory = SharedMemory::create(bytes.len()).unwrap();
        memory.write(0, bytes).unwrap();
        memory.descriptor().unwrap()
    }

    fn read(&mut self, fd: &OwnedFd, offset: usize, len: usize) -> Vec<u8> {
        let mut bytes = vec![0; len];
        File::from(fd.try_clone().unwrap()).read_exact_at(&mut bytes, offset as u64).unwrap();
        bytes
    }
}

const KEYMAP: &[u8] = b"xkb_keymap {
xkb_keycodes \"k\" { minimum = 8; maximum = 255; <AC01> = 38; };
xkb_types \"t\" { type \"ONE_LEVEL\" { modifiers = none; level_name[Level1] = \"Any\"; }; };
xkb_compatibility \"c\" { };
xkb_symbols \"s\" { key <AC01> { [ a ] }; };
};\0";

/// Atiende al cliente hasta que cierre. `react` ve el compositor despues de cada lectura y devuelve `false`
/// para cortar el.
fn serve(
    socket: UnixStream,
    extra: &'static [&'static str],
    mut react: impl FnMut(&mut Fake<Memory>) -> bool + Send + 'static,
) -> std::thread::JoinHandle<Fake<Memory>> {
    std::thread::spawn(move || {
        let mut fake = Fake::new(Memory);
        fake.globals.extend(extra.iter().map(|&i| (i, 1)));
        let (idle, _keep) = UnixStream::pair().unwrap();
        loop {
            ipc::wait_stream(&socket, false, &idle, None).unwrap();
            let mut buf = [0; 4096];
            let mut fds = Vec::new();
            match ipc::receive_stream(&socket, &mut buf, &mut fds) {
                Ok(0) => break,
                Ok(n) => fake.feed(&buf[..n], fds),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(_) => break,
            }
            let go_on = react(&mut fake);
            let (bytes, fds) = fake.take_output();
            // Lo que se manda aqui es poco: cabe entero en el socket. Al final puede que ya no haya quien lea, y
            // aun quede por leer lo que el cliente mando antes de cerrar.
            let sent = if bytes.is_empty() { Ok(0) } else { ipc::send_stream(&socket, &bytes, &fds) };
            if !go_on || sent.is_ok_and(|n| n != bytes.len()) {
                break;
            }
        }
        fake
    })
}

type Server = std::thread::JoinHandle<Fake<Memory>>;

fn pair(react: impl FnMut(&mut Fake<Memory>) -> bool + Send + 'static) -> (EventLoop, Server) {
    pair_with(&[], react)
}

/// Con un compositor que ofrece ademas `extra`.
fn pair_with(extra: &'static [&'static str], react: impl FnMut(&mut Fake<Memory>) -> bool + Send + 'static) -> (EventLoop, Server) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let server = serve(theirs, extra, react);
    (EventLoop::over(|| Ok(ours)).unwrap(), server)
}

fn attrs() -> WindowAttributes {
    WindowAttributes { title: "prueba".into(), size: (320, 200), background: 0x20_40_60, ..WindowAttributes::default() }
}

fn presents(fake: &Fake<Memory>) -> usize {
    fake.requests.iter().filter(|r| matches!(r, Request::Present { .. })).count()
}

#[test]
fn a_window_opens_paints_types_maximizes_and_closes() {
    let mut step = 0;
    let (el, server) = pair(move |fake| {
        if step == 0 && presents(fake) == 1 {
            step = 1;
            fake.keymap(1, KEYMAP, KEYMAP.len() as u32);
            fake.repeat_info(0, 0);
            fake.key_enter(0);
            fake.key(30, true);
            fake.key(30, false);
        }
        if step == 1 && fake.requests.contains(&Request::Maximize) {
            step = 2;
            fake.configure(0, 640, 480, &[1]);
        }
        if step == 2 && fake.requests.iter().any(|r| matches!(r, Request::Present { width: 640, height: 480, .. })) {
            step = 3;
            fake.pointer_enter(0, 630, 10);
            fake.button(0x110, true, 1000);
            fake.button(0x110, false, 1001);
        }
        true
    });
    assert_eq!(EventLoop::over(display::connect).err().map(|e| e.kind()), Some(io::ErrorKind::AlreadyExists));
    let window = Window::new(&el, &attrs()).unwrap();
    assert_eq!((window.inner_size(), window.state()), ((320, 200), SizeState::Normal));
    assert!(!window.has_surface(320, 200));
    assert_eq!(window.capture().unwrap().pixels[0], 0x20_40_60);
    window.set_hit_test(HitTestConfig { caption_height: 30, regions: vec![(Rect::new(600, 0, 40, 30), HitArea::Close)], ..Default::default() });

    let proxy = el.proxy();
    let (mut log, mut timer) = (Vec::new(), None);
    el.run(|event| match event {
        Event::Window { id, event } => {
            assert_eq!(id, window.id());
            match event {
                WindowEvent::RedrawRequested => {
                    let (w, h) = window.inner_size();
                    window.draw(w, h, &[Rect::new(0, 0, w as i32, h as i32)], |p| p.fill(0x11)).unwrap();
                    assert!(window.has_surface(w, h));
                }
                WindowEvent::Key(k) => log.push(format!("tecla {} {}", k.key, k.pressed)),
                WindowEvent::Text(text) => {
                    log.push(text);
                    // Dos despertares seguidos, desde otro hilo: un solo suceso.
                    let proxy = proxy.clone();
                    std::thread::spawn(move || (proxy.wake().unwrap(), proxy.wake().unwrap())).join().unwrap();
                }
                WindowEvent::Resized { width, state: SizeState::Maximized, .. } => log.push(format!("maximizada {width}")),
                WindowEvent::MouseDown { area, clicks, .. } => log.push(format!("pulsa {area:?} {clicks}")),
                WindowEvent::CloseRequested => {
                    log.push("cerrar".into());
                    el.exit();
                }
                _ => {}
            }
        }
        Event::Wake => {
            log.push("despierta".into());
            timer = Some(el.set_timer(Duration::from_millis(1)).unwrap());
        }
        Event::Timer(id) => {
            assert_eq!(Some(id), timer);
            el.kill_timer(id);
            log.push("temporizador".into());
            window.maximize();
        }
        Event::Message(_) => unreachable!(),
    })
    .unwrap();
    assert_eq!(log, ["tecla 65 true", "a", "tecla 65 false", "despierta", "temporizador", "maximizada 640", "pulsa Close 1", "cerrar"]);
    // La sombra y al menos una memoria compartida.
    let held = window.surface_bytes();
    assert!(held >= 2 * 640 * 480 * 4, "{held}");
    window.release_surface(false);
    assert!(window.surface_bytes() < held && !window.has_surface(640, 480));
    drop(window);
    drop(el);
    assert_eq!(proxy.wake().err().map(|e| e.kind()), Some(io::ErrorKind::NotConnected));
    let fake = server.join().unwrap();
    assert_eq!(fake.violations, Vec::<String>::new());
    assert!(fake.requests.contains(&Request::DestroyWindow));
}

#[test]
fn a_frame_is_copied_where_it_says_it_changed() {
    let (el, server) = pair(|_| true);
    let window = Window::new(&el, &attrs()).unwrap();
    let mut pixels = vec![0x00AA_0000_u32; 330 * 200];
    fn frame(pixels: &[u32]) -> Frame<'_> {
        Frame { width: 320, height: 200, stride: 330, pixels }
    }
    window.present(&frame(&pixels), &[]).unwrap();
    pixels.fill(0x0000_BB00);
    window.present(&frame(&pixels), &[Rect::new(10, 20, 2, 1), Rect::new(-5, -5, 3, 3)]).unwrap();
    let seen = window.capture().unwrap().pixels;
    assert_eq!(seen.iter().filter(|&&p| p == 0x0000_BB00).count(), 2);
    assert_eq!((seen[20 * 320 + 10], seen[20 * 320 + 11], seen[20 * 320 + 12]), (0x0000_BB00, 0x0000_BB00, 0x00AA_0000));
    let short = Frame { width: 320, height: 200, stride: 320, pixels: &pixels[..100] };
    assert_eq!(window.present(&short, &[]).err().map(|e| e.kind()), Some(io::ErrorKind::InvalidInput));
    el.pump();
    drop((window, el));
    assert_eq!(server.join().unwrap().violations, Vec::<String>::new());
}

#[test]
fn the_end_of_the_connection_ends_the_loop_with_an_error() {
    // Un objeto que no existe.
    let (el, server) = pair(|fake| {
        if presents(fake) == 1 {
            fake.send(999, 0, &[]);
        }
        true
    });
    let window = Window::new(&el, &attrs()).unwrap();
    assert_eq!(el.run(|_| {}).err().map(|e| e.kind()), Some(io::ErrorKind::InvalidData));
    // Las llamadas sobre una conexion rota no hacen nada ni fallan de mala manera.
    window.set_title("otra");
    window.request_redraw();
    el.pump();
    assert!(el.run(|_| {}).is_err());
    drop((window, el));
    server.join().unwrap();

    // Y un compositor que se va.
    let (el, server) = pair(|fake| presents(fake) == 0);
    let window = Window::new(&el, &attrs()).unwrap();
    server.join().unwrap();
    assert!(el.run(|_| {}).is_err());
    drop((window, el));
}

#[test]
fn without_a_compositor_there_is_no_loop_and_the_rest_says_it_is_missing() {
    let kind = |e: io::Error| e.kind();
    let env = |name: &str| (name == "XDG_RUNTIME_DIR").then(|| "/no/existe".into());
    assert_eq!(display::connect_with(env).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(display::connect_with(|_| None).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(EventLoop::over(|| display::connect_with(env)).err().map(kind), Some(io::ErrorKind::Unsupported));
    // El fallo no deja el hilo marcado como si tuviera bucle.
    assert_eq!(EventLoop::over(|| display::connect_with(env)).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(clipboard::get_text().err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(dialog::open_files(None, "", &[], false).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert!(!dialog::message("", "", dialog::Buttons::Ok));
    assert!(!auth::available());
}

/// Con `dead_acute`, AltGr y el euro.
const COMPOSE_KEYMAP: &[u8] = b"xkb_keymap {
xkb_keycodes \"k\" { minimum = 8; maximum = 255; <AD03> = 26; <AC01> = 38; <AC11> = 48; <RALT> = 108; };
xkb_types \"t\" { virtual_modifiers LevelThree;
    type \"ONE_LEVEL\" { modifiers = none; level_name[Level1] = \"Any\"; };
    type \"THREE\" { modifiers = LevelThree; map[LevelThree] = 2; };
};
xkb_compatibility \"c\" { virtual_modifiers LevelThree;
    interpret ISO_Level3_Shift+AnyOf(all) { virtualModifier = LevelThree; useModMapMods = level1; action = SetMods(modifiers = LevelThree); };
};
xkb_symbols \"s\" {
    key <AD03> { type = \"THREE\", [ e, EuroSign ] };
    key <AC01> { [ a ] };
    key <AC11> { [ dead_acute ] };
    key <RALT> { type = \"ONE_LEVEL\", [ ISO_Level3_Shift ] };
    modifier_map Mod5 { <RALT> };
};
};\0";

#[test]
fn dead_keys_and_altgr_reach_the_events_as_on_windows() {
    let mut sent = false;
    let (el, server) = pair(move |fake| {
        if !sent && presents(fake) == 1 {
            sent = true;
            fake.keymap(1, COMPOSE_KEYMAP, COMPOSE_KEYMAP.len() as u32);
            fake.repeat_info(0, 0);
            fake.key_enter(0);
            for code in [40, 30] {
                fake.key(code, true);
                fake.key(code, false);
            }
            fake.key(100, true);
            fake.modifiers(0x80, 0, 0, 0);
            fake.key(18, true);
            fake.key(18, false);
            fake.key(100, false);
            fake.modifiers(0, 0, 0, 0);
            fake.close(0);
        }
        true
    });
    // Una tabla propia: la prueba no depende de la que tenga el sistema.
    let table = Compose::parse(b"<dead_acute> <a> : \"\xc3\xa1\"", None, &mut |_| None).unwrap();
    el.shared.keyboard.borrow_mut().set_compose(Some(table));
    el.shared.compose_wanted.set(false);
    let window = Window::new(&el, &attrs()).unwrap();
    let mut log = Vec::new();
    el.run(|event| match event {
        Event::Window { event: WindowEvent::Key(k), .. } => {
            let held = match (k.mods.ctrl, k.mods.alt) {
                (true, true) => " ctrl alt",
                (true, false) => " ctrl",
                (false, true) => " alt",
                (false, false) => "",
            };
            log.push(format!("{:#x} {}{held}", k.key, if k.pressed { "+" } else { "-" }));
        }
        Event::Window { event: WindowEvent::Text(text), .. } => log.push(text),
        Event::Window { event: WindowEvent::CloseRequested, .. } => el.exit(),
        _ => {}
    })
    .unwrap();
    // La tecla muerta no escribe; AltGr es su Ctrl y luego el Alt derecho, y al soltar, en el mismo orden.
    let dead = [log[0].clone(), log[1].clone()];
    assert!(dead[0].ends_with(" +") && dead[1].ends_with(" -"), "{log:?}");
    let rest = ["0x41 +", "\u{e1}", "0x41 -", "0x11 + ctrl", "0x12 + ctrl alt", "0x45 + ctrl alt", "\u{20ac}", "0x45 - ctrl alt", "0x11 - alt", "0x12 -"];
    assert_eq!(log[2..], rest, "{log:?}");
    drop((window, el));
    assert_eq!(server.join().unwrap().violations, Vec::<String>::new());
}

#[test]
fn scale_fullscreen_and_suspension_show_in_the_window() {
    let mut step = 0;
    let (el, server) = pair_with(&["wp_viewporter", "wp_fractional_scale_manager_v1"], move |fake| {
        let has = |fake: &Fake<Memory>, wanted: Request| fake.requests.contains(&wanted);
        if step == 0 && presents(fake) == 1 {
            step = 1;
            fake.preferred_scale(0, 150);
        }
        if step == 1 && has(fake, Request::Fullscreen) {
            step = 2;
            fake.configure(0, 800, 600, &[STATE_FULLSCREEN]);
        }
        if step == 2 && has(fake, Request::Unfullscreen) {
            step = 3;
            fake.configure(0, 320, 200, &[STATE_SUSPENDED]);
        }
        if step == 3 && has(fake, Request::Minimize) {
            step = 4;
            fake.configure(0, 320, 200, &[]);
        }
        true
    });
    let window = Window::new(&el, &attrs()).unwrap();
    assert_eq!((window.dpi(), window.scale_factor()), (96, 1.0));
    let paint = || {
        let (w, h) = window.inner_size();
        window.draw(w, h, &[Rect::new(0, 0, w as i32, h as i32)], |p| p.fill(0x11)).unwrap();
    };
    let mut log = Vec::new();
    let mut suspended = false;
    el.run(|event| {
        if let Event::Window { event, .. } = event {
            match event {
                WindowEvent::ScaleChanged { dpi } => {
                    log.push(format!("escala {dpi} {} {:?}", window.scale_factor(), window.inner_size()));
                    assert_eq!(window.dpi(), dpi);
                    paint();
                    window.set_fullscreen(true);
                }
                WindowEvent::Resized { width, height, state: SizeState::Fullscreen } => {
                    log.push(format!("completa {width}x{height} {}", window.is_fullscreen()));
                    paint();
                    window.set_fullscreen(false);
                }
                WindowEvent::Resized { state: SizeState::Minimized, .. } => {
                    log.push(format!("minimizada {} {}", window.is_minimized(), window.is_maximized()));
                    suspended = true;
                    // Sin verse no se puede restaurar: no se pide nada.
                    window.restore();
                    window.minimize();
                }
                WindowEvent::Resized { state: SizeState::Normal, width, .. } if suspended => {
                    log.push(format!("vuelve {width} {}", window.is_minimized()));
                    el.exit();
                }
                WindowEvent::RedrawRequested => paint(),
                _ => {}
            }
        }
    })
    .unwrap();
    assert_eq!(log, ["escala 120 1.25 (400, 250)", "completa 1000x750 true", "minimizada true false", "vuelve 400 false"]);
    drop((window, el));
    let fake = server.join().unwrap();
    assert_eq!(fake.violations, Vec::<String>::new());
    assert!(!fake.requests.contains(&Request::Unmaximize));
}

#[test]
fn popups_tooltips_and_cursors_go_through_the_window_interface() {
    let mut step = 0;
    let (el, server) = pair_with(&["wp_cursor_shape_manager_v1"], move |fake| {
        if step == 0 && presents(fake) == 1 {
            step = 1;
            fake.pointer_enter(0, 50, 100);
        }
        if step == 1 && fake.requests.iter().any(|r| matches!(r, Request::SetShape { shape: 4, .. })) {
            step = 2;
            fake.close(0);
        }
        true
    });
    let window = Window::new(&el, &attrs()).unwrap();
    let menu = Window::new_popup(&el, &window, Rect::new(10, 20, 60, 30), 0x00AA_BB00).unwrap();
    let tip = Window::new_tooltip(&el, &window, Rect::new(5, 6, 40, 12), 0x0000_CCDD).unwrap();
    assert!(!menu.is_visible() && !tip.is_visible());
    menu.show(false);
    tip.show(false);
    assert!(menu.is_visible() && tip.is_visible());
    assert_eq!(menu.capture().unwrap().pixels[0], 0x00AA_BB00);
    assert_eq!(tip.capture().unwrap().pixels[0], 0x0000_CCDD);
    assert_eq!((menu.outer_rect(), menu.client_to_screen(1, 2)), (Rect::new(10, 20, 60, 30), (11, 22)));
    assert_eq!((window.outer_rect(), window.client_to_screen(1, 2)), (Rect::new(0, 0, 320, 200), (1, 2)));
    menu.set_outer_rect(Rect::new(30, 40, 60, 30));
    assert_eq!(menu.outer_rect(), Rect::new(30, 40, 60, 30));
    menu.hide();
    assert!(!menu.is_visible());
    el.run(|event| match event {
        Event::Window { id, event: WindowEvent::MouseMove { .. } } if id == window.id() => window.set_cursor(Cursor::Hand),
        Event::Window { id, event: WindowEvent::CloseRequested } if id == window.id() => el.exit(),
        _ => {}
    })
    .unwrap();
    drop((tip, menu, window, el));
    let fake = server.join().unwrap();
    assert_eq!(fake.violations, Vec::<String>::new());
    let count = |wanted: fn(&Request) -> bool| fake.requests.iter().filter(|r| wanted(r)).count();
    // El menu se crea, se mueve (se crea otra vez) y la etiqueta: tres, y solo la ultima sin entrada.
    assert_eq!((count(|r| matches!(r, Request::Popup { .. })), count(|r| matches!(r, Request::NoInput(_)))), (3, 1));
}

#[test]
fn moving_a_window_does_not_drop_its_focus() {
    let mut step = 0;
    let (el, server) = pair(move |fake| {
        if step == 0 && presents(fake) == 1 {
            step = 1;
            fake.configure(0, 0, 0, &[STATE_ACTIVATED]);
            fake.key_enter(0);
            fake.pointer_enter(0, 100, 10);
            fake.button(0x110, true, 1);
            fake.motion(140, 10);
        }
        if step == 1 && fake.requests.iter().any(|r| matches!(r, Request::Move { .. })) {
            step = 2;
            fake.key_leave(0);
            fake.key_enter(0);
            fake.close(0);
        }
        true
    });
    let window = Window::new(&el, &attrs()).unwrap();
    window.set_hit_test(HitTestConfig { caption_height: 30, ..Default::default() });
    let mut focus = Vec::new();
    el.run(|event| match event {
        Event::Window { event: WindowEvent::Focused(on), .. } => focus.push(on),
        Event::Window { event: WindowEvent::CloseRequested, .. } => el.exit(),
        _ => {}
    })
    .unwrap();
    assert_eq!(focus, [true]);
    drop((window, el));
    assert_eq!(server.join().unwrap().violations, Vec::<String>::new());
}

#[test]
fn only_regular_files_of_a_bounded_size_are_read() {
    let dir = std::env::temp_dir().join(format!("sillar-sys-display-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("datos");
    std::fs::write(&file, b"12345").unwrap();
    let read = |path: &std::path::Path, max| display::read_data(path.to_str().unwrap(), max);
    assert_eq!(read(&file, 5), Some(b"12345".to_vec()));
    assert_eq!(read(&file, 4), None);
    // Una tuberia no se lee, ni siquiera con quien pueda escribir en ella.
    let (pipe, _writer) = std::io::pipe().unwrap();
    assert_eq!(read(std::path::Path::new(&format!("/proc/self/fd/{}", pipe.as_raw_fd())), 5), None);
    assert_eq!(read(&dir, 5), None);
    assert_eq!(read(std::path::Path::new("/dev/zero"), 5), None);
    assert_eq!(read(&dir.join("no"), 5), None);
    std::fs::remove_dir_all(&dir).unwrap();
}
