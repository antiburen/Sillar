//! Las ventanas de Linux y lo del escritorio contra el compositor y el bus de mentira, en otros hilos y por sockets
//! de verdad. Cada prueba se relanza en un proceso propio, con su `WAYLAND_DISPLAY`, su bus de sesion y su tabla de
//! Compose. Nada espera un tiempo dado: cada lado contesta a lo que recibe.
#![cfg(target_os = "linux")]

use sillar_dbus::{Message, PLAYER_PATH, Value, fake as dbus};
use sillar_sys::power::{Keep, PowerRequest};
use sillar_sys::window::*;
use sillar_sys_ffi::linux as libc;
use sillar_wayland::fake::{Fake, Files, Request};
use sillar_wayland::proto::toplevel::{STATE_ACTIVATED, STATE_FULLSCREEN, STATE_SUSPENDED};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// Que prueba hace el hijo.
const CHILD: &str = "SILLAR_VENTANA_PRUEBA";

/// En el padre lanza la prueba `name` en un proceso propio, comprueba que ha pasado y devuelve `true`; en el hijo,
/// `false`.
#[allow(clippy::disallowed_methods)] // en pruebas no hay renderers en creacion
fn relaunched(name: &str) -> bool {
    if std::env::var_os(CHILD).is_some_and(|v| v == name) {
        return false;
    }
    let dir = std::env::temp_dir().join(format!("sillar-ventana-{}-{name:.24}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Una tabla propia: las pruebas no dependen de la que tenga el sistema.
    std::fs::write(dir.join("compose"), "<dead_acute> <a> : \"\u{e1}\"").unwrap();
    let done = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--test-threads=1"])
        .env(CHILD, name)
        .env("WAYLAND_DISPLAY", dir.join("s"))
        // Nunca el bus de quien lanza las pruebas; sin nada escuchando ahi, no hay ajustes.
        .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", dir.join("b").display()))
        .env("XCOMPOSEFILE", dir.join("compose"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&done.stdout);
    // Sin la segunda condicion, un nombre mal escrito pasaria sin probar nada.
    assert!(done.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&done.stderr));
    std::fs::remove_dir_all(&dir).unwrap();
    true
}

/// Los archivos del compositor: el mapa de teclado que manda y la memoria que recibe.
struct Memory {
    made: usize,
}

impl Files for Memory {
    type Fd = OwnedFd;

    fn file(&mut self, bytes: &[u8]) -> OwnedFd {
        self.made += 1;
        let path = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").unwrap()).with_extension(format!("{}", self.made));
        std::fs::write(&path, bytes).unwrap();
        File::open(path).unwrap().into()
    }

    fn read(&mut self, fd: &OwnedFd, offset: usize, len: usize) -> Vec<u8> {
        let mut bytes = vec![0; len];
        File::from(fd.try_clone().unwrap()).read_exact_at(&mut bytes, offset as u64).unwrap();
        bytes
    }

    fn pipe(&mut self) -> (OwnedFd, OwnedFd) {
        let (read, write) = io::pipe().unwrap();
        (read.into(), write.into())
    }

    fn write(&mut self, fd: OwnedFd, bytes: &[u8]) {
        File::from(fd).write_all(bytes).unwrap();
    }
}

/// Una lectura del socket con los descriptores que traiga; `None` al cerrar el otro lado.
fn receive(socket: &UnixStream, buf: &mut [u8]) -> Option<(usize, Vec<OwnedFd>)> {
    let mut control = [0u64; 66];
    let mut iov = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
    let mut msg = libc::msghdr { msg_iov: &mut iov, msg_iovlen: 1, ..libc::msghdr::default() };
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = size_of_val(&control);
    // SAFETY: `msg` apunta a `buf` y `control`, escribibles y vivos.
    let n = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) };
    let mut fds = Vec::new();
    if n > 0 && msg.msg_controllen >= 16 {
        for i in 0..(control[0] as usize - 16) / 4 {
            let raw = (control[2 + i / 2] >> (32 * (i % 2))) as u32 as i32;
            // SAFETY: recien instalado para este proceso.
            fds.push(unsafe { OwnedFd::from_raw_fd(raw) });
        }
    }
    (n > 0).then_some((n as usize, fds))
}

/// Manda `data` con los descriptores `fds` adjuntos. `false`: ha salido a medias (si no hay quien lea, da igual).
fn send(socket: &UnixStream, data: &[u8], fds: &[OwnedFd]) -> bool {
    let mut control = [0u64; 66];
    assert!(fds.len() <= 128);
    control[0] = (16 + 4 * fds.len()) as u64;
    control[1] = libc::SOL_SOCKET as u64 | (libc::SCM_RIGHTS as u64) << 32;
    for (i, fd) in fds.iter().enumerate() {
        control[2 + i / 2] |= u64::from(fd.as_raw_fd() as u32) << (32 * (i % 2));
    }
    let mut iov = libc::iovec { iov_base: data.as_ptr().cast_mut().cast(), iov_len: data.len() };
    let mut msg = libc::msghdr { msg_iov: &mut iov, msg_iovlen: 1, ..libc::msghdr::default() };
    if !fds.is_empty() {
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = 16 + (4 * fds.len()).next_multiple_of(8);
    }
    // SAFETY: `msg` apunta a datos y control que viven durante la llamada.
    let n = unsafe { libc::sendmsg(socket.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) };
    n < 0 || n == data.len() as isize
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
    listener: UnixListener,
    extra: &'static [&'static str],
    mut react: impl FnMut(&mut Fake<Memory>) -> bool + Send + 'static,
) -> std::thread::JoinHandle<Fake<Memory>> {
    std::thread::spawn(move || {
        let socket = listener.accept().unwrap().0;
        let mut fake = Fake::new(Memory { made: 0 });
        // El arrastre y sus acciones son de la version 3.
        fake.globals.extend(extra.iter().map(|&i| (i, if i == "wl_data_device_manager" { 3 } else { 1 })));
        let mut buf = [0; 4096];
        while let Some((n, fds)) = receive(&socket, &mut buf) {
            fake.feed(&buf[..n], fds);
            let go_on = react(&mut fake);
            let (bytes, fds) = fake.take_output();
            // Lo que se manda aqui es poco: cabe entero en el socket. Al final puede que ya no haya quien lea, y
            // aun quede por leer lo que el cliente mando antes de cerrar.
            let whole = bytes.is_empty() || send(&socket, &bytes, &fds);
            if !go_on || !whole {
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
    let path = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").unwrap());
    let _ = std::fs::remove_file(&path);
    let server = serve(UnixListener::bind(path).unwrap(), extra, react);
    (EventLoop::new().unwrap(), server)
}

fn attrs() -> WindowAttributes {
    WindowAttributes { title: "prueba".into(), size: (320, 200), background: 0x20_40_60, ..WindowAttributes::default() }
}

fn presents(fake: &Fake<Memory>) -> usize {
    fake.requests.iter().filter(|r| matches!(r, Request::Present { .. })).count()
}

#[test]
fn a_window_opens_paints_types_maximizes_and_closes() {
    if relaunched("a_window_opens_paints_types_maximizes_and_closes") {
        return;
    }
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
    assert_eq!(EventLoop::new().err().map(|e| e.kind()), Some(io::ErrorKind::AlreadyExists));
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
    if relaunched("a_frame_is_copied_where_it_says_it_changed") {
        return;
    }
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
    if relaunched("the_end_of_the_connection_ends_the_loop_with_an_error") {
        return;
    }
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
    if relaunched("dead_keys_and_altgr_reach_the_events_as_on_windows") {
        return;
    }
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
    if relaunched("scale_fullscreen_and_suspension_show_in_the_window") {
        return;
    }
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
    if relaunched("popups_tooltips_and_cursors_go_through_the_window_interface") {
        return;
    }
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
    if relaunched("moving_a_window_does_not_drop_its_focus") {
        return;
    }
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
fn the_clipboard_and_dropped_files_go_through_the_window_interface() {
    if relaunched("the_clipboard_and_dropped_files_go_through_the_window_interface") {
        return;
    }
    const DEVICES: &[&str] = &["wl_data_device_manager", "zwp_primary_selection_device_manager_v1"];
    let (mut step, pasted) = (0, std::sync::mpsc::channel());
    let give = pasted.0;
    let (el, server) = pair_with(DEVICES, move |fake| {
        if step == 0 && presents(fake) == 1 {
            step = 1;
            // Lo de otra aplicacion llega antes que el foco.
            fake.select(false, &["text/plain;charset=utf-8", "image/png"]);
            fake.key_enter(0);
        }
        if step == 1 && fake.wanted() == 1 {
            step = 2;
            fake.answer(b"ajeno");
        }
        if step == 2 && fake.requests.iter().any(|r| matches!(r, Request::SetSelection { primary: true, source: true, .. })) {
            step = 3;
            give.send(fake.paste(true, "text/plain").unwrap()).unwrap();
            fake.drag_enter(0, 10, 20, &["text/uri-list"]);
            fake.drag_action(1);
            fake.drag_drop();
        }
        if step == 3 && fake.wanted() == 1 {
            step = 4;
            fake.answer(b"file:///tmp/a%20b\r\nfile://otro/c\r\n");
        }
        true
    });
    let window = Window::new(&el, &WindowAttributes { accept_files: true, ..attrs() }).unwrap();
    el.run(|event| {
        if let Event::Window { event: WindowEvent::Focused(true), .. } = event {
            el.exit();
        }
    })
    .unwrap();
    assert_eq!(clipboard::get_text().unwrap().as_deref(), Some("ajeno"));
    assert_eq!(clipboard::get_image().err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
    assert_eq!(clipboard::get_html().unwrap(), None);

    let before = clipboard::sequence_number().unwrap();
    let image = Image { width: 2, height: 1, pixels: vec![0xFF00_0000, 0x80FF_FFFF] };
    let contents = clipboard::Contents { text: Some("t".into()), html: Some("<b>t</b>".into()), image: Some(image.clone()) };
    clipboard::set_contents(&contents).unwrap();
    assert_eq!(clipboard::get_contents(true).unwrap(), contents);
    assert!(clipboard::sequence_number().unwrap() > before);
    let bad = Image { width: 2, height: 2, pixels: vec![0] };
    assert_eq!(clipboard::set_image(&bad).err().map(|e| e.kind()), Some(io::ErrorKind::InvalidInput));
    // Lo que se escribe despues deja atras la imagen.
    let secret = clipboard::set_secret_text("clave").unwrap();
    assert_eq!((clipboard::sequence_number().unwrap(), clipboard::get_image().unwrap()), (secret, None));
    clipboard::clear().unwrap();
    assert_eq!(clipboard::get_text().unwrap(), None);

    clipboard::set_primary_text("elegido").unwrap();
    assert_eq!(clipboard::get_primary_text().unwrap().as_deref(), Some("elegido"));
    let mut dropped = Vec::new();
    el.run(|event| {
        if let Event::Window { event: WindowEvent::DroppedFiles { paths, x, y }, .. } = event {
            dropped.push((paths, x, y));
            el.exit();
        }
    })
    .unwrap();
    assert_eq!(dropped, [(vec![PathBuf::from("/tmp/a b")], 10, 20)]);
    let mut said = String::new();
    File::from(pasted.1.recv().unwrap()).read_to_string(&mut said).unwrap();
    assert_eq!(said, "elegido");
    drop((window, el));
    assert_eq!(server.join().unwrap().violations, Vec::<String>::new());
}

fn bus_listener() -> UnixListener {
    let path = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").unwrap()).with_file_name("b");
    let _ = std::fs::remove_file(&path);
    UnixListener::bind(path).unwrap()
}

/// Atiende una conexion hasta contestar a `until`.
fn serve_bus(listener: &UnixListener, mut bus: dbus::Bus, until: &'static str) -> std::thread::JoinHandle<(UnixStream, dbus::Bus)> {
    let listener = listener.try_clone().unwrap();
    std::thread::spawn(move || {
        let mut socket = listener.accept().unwrap().0;
        dbus::serve(&mut socket, &mut bus, until).unwrap();
        (socket, bus)
    })
}

#[test]
fn the_theme_of_the_desktop_reaches_the_window_interface() {
    if relaunched("the_theme_of_the_desktop_reaches_the_window_interface") {
        return;
    }
    const APPEARANCE: &str = "org.freedesktop.appearance";
    let mut bus = dbus::Bus::default();
    let setting = |key: &str, value| (APPEARANCE.to_string(), key.to_string(), Value::Uint32(value));
    bus.settings = vec![setting("color-scheme", 1), setting("reduced-motion", 1)];
    let server = serve_bus(&bus_listener(), bus, "ReadAll");
    let (el, compositor) = pair(|_| true);
    let (mut socket, mut bus) = server.join().unwrap();
    let window = Window::new(&el, &attrs()).unwrap();
    // Los primeros ajustes suelen estar ya; con la maquina cargada, llegan despues.
    let timer = el.set_timer(Duration::from_millis(1)).unwrap();
    el.run(|event| {
        if event == Event::Timer(timer) && sillar_sys::system::prefers_dark_theme() {
            el.exit();
        }
    })
    .unwrap();
    el.kill_timer(timer);
    assert!(window.is_dark() && prefers_reduced_motion());
    let frame = |dark| FrameOptions { dark, ..FrameOptions::default() };
    window.set_frame_options(frame(Some(true)));

    bus.change(APPEARANCE, "color-scheme", Value::Uint32(2), ":1.7");
    io::copy(&mut bus, &mut socket).unwrap();
    let mut told = Vec::new();
    el.run(|event| {
        // El aviso del arranque puede haber quedado en la cola: se espera al del cambio.
        if let Event::Window { event: WindowEvent::ThemeChanged { dark }, .. } = event {
            told.push(dark);
            if !dark {
                el.exit();
            }
        }
    })
    .unwrap();
    assert_eq!(told.last(), Some(&false));
    // La ventana que pide su tema lo conserva.
    assert!(window.is_dark() && !sillar_sys::system::prefers_dark_theme());
    window.set_frame_options(frame(None));
    assert!(!window.is_dark());
    // Soltar el bucle corta la conexion y espera a su hilo.
    drop((window, el));
    io::copy(&mut socket, &mut io::sink()).unwrap();
    assert_eq!(compositor.join().unwrap().violations, Vec::<String>::new());
}

#[test]
fn a_power_request_is_held_while_it_lives() {
    if relaunched("a_power_request_is_held_while_it_lives") {
        return;
    }
    let kind = |r: io::Result<PowerRequest>| r.err().map(|e| e.kind());
    // Sin bus de sesion.
    assert_eq!(kind(PowerRequest::new(Keep::System, "sillar-sys: prueba")), Some(io::ErrorKind::Unsupported));
    let listener = bus_listener();
    let server = serve_bus(&listener, dbus::Bus::default(), "Inhibit");
    let request = PowerRequest::new(Keep::Display, "sillar-sys: prueba").unwrap();
    let (mut socket, bus) = server.join().unwrap();
    let asked = bus.calls.last().unwrap().args().unwrap();
    assert_eq!(asked[1], Value::Uint32(8));
    // Mientras vive, su conexion sigue abierta: nada que leer y sin fin de archivo.
    socket.set_nonblocking(true).unwrap();
    assert_eq!(socket.read(&mut [0; 16]).err().map(|e| e.kind()), Some(io::ErrorKind::WouldBlock));
    drop(request);
    socket.set_nonblocking(false).unwrap();
    assert_eq!(socket.read(&mut [0; 16]).unwrap(), 0);

    // Que el escritorio se niegue llega despues: la peticion no espera, y soltarla sigue valiendo.
    let mut refusing = dbus::Bus::default();
    refusing.response = Some(2);
    let server = serve_bus(&listener, refusing, "Inhibit");
    let request = PowerRequest::new(Keep::System, "sillar-sys: prueba").unwrap();
    server.join().unwrap();
    drop(request);

    // Con el portal callado tampoco espera (con la respuesta esperada, esto no acabaria): soltarla corta.
    let mut silent = dbus::Bus::default();
    silent.response = None;
    let server = serve_bus(&listener, silent, "Inhibit");
    let request = PowerRequest::new(Keep::System, "sillar-sys: prueba").unwrap();
    let mut socket = server.join().unwrap().0;
    drop(request);
    assert_eq!(socket.read(&mut [0; 16]).unwrap(), 0);

    // Sin portal que contestar ni que arrancar, se sabe al momento.
    let mut gone = dbus::Bus::default();
    gone.owner = String::new();
    let server = serve_bus(&listener, gone, "ListActivatableNames");
    assert_eq!(kind(PowerRequest::new(Keep::System, "sillar-sys: prueba")), Some(io::ErrorKind::Unsupported));
    server.join().unwrap();
}

/// Las extensiones que el compositor de mentira no ofrece si no se le piden.
const DESKTOP: &[&str] = &["zwp_text_input_manager_v3", "zwp_pointer_constraints_v1", "zwp_relative_pointer_manager_v1", "zxdg_exporter_v2"];

/// El portal de un dialogo: contesta `code` con `chosen` a la llamada `method`.
fn answering(listener: &UnixListener, code: u32, chosen: &[&str], method: &'static str) -> std::thread::JoinHandle<(UnixStream, dbus::Bus)> {
    let chosen = chosen.iter().map(|s| s.to_string()).collect();
    let mut bus = dbus::Bus::default();
    (bus.response, bus.chosen) = (Some(code), chosen);
    serve_bus(listener, bus, method)
}

#[test]
fn file_dialogs_go_through_the_portal() {
    if relaunched("file_dialogs_go_through_the_portal") {
        return;
    }
    let (el, compositor) = pair_with(DESKTOP, |_| true);
    let window = Window::new(&el, &attrs()).unwrap();
    let owner = Some(&window);
    let filters = [dialog::FileFilter { name: "Fotos".into(), patterns: "*.png".into() }];
    let kind = |e: io::Error| e.kind();
    // Sin bus de sesion.
    assert_eq!(dialog::open_files(owner, "Abrir", &filters, true).err().map(kind), Some(io::ErrorKind::Unsupported));

    // El bus se pone despues del bucle: el que mira los ajustes no lo ha encontrado.
    let listener = bus_listener();
    let portal = answering(&listener, 0, &["file:///tmp/a%20b", "file://localhost/tmp/c"], "OpenFile");
    assert_eq!(dialog::open_files(owner, "Abrir", &filters, true).unwrap(), [PathBuf::from("/tmp/a b"), "/tmp/c".into()]);
    let asked = portal.join().unwrap().1.calls.last().unwrap().args().unwrap();
    assert_eq!(asked[..2], [Value::Str("wayland:0b1c2d3e-4f50".into()), Value::Str("Abrir".into())]);

    let portal = answering(&listener, 0, &["file:///tmp/g.png"], "SaveFile");
    let saved = dialog::save_file_in(owner, "Guardar", &filters, "a/b.png", Some(std::path::Path::new("/tmp")));
    assert_eq!(saved.unwrap(), Some("/tmp/g.png".into()));
    portal.join().unwrap();

    // Sin duena vale el bucle del hilo.
    let portal = answering(&listener, 0, &["file:///tmp"], "OpenFile");
    assert_eq!(dialog::pick_folder(None, "Carpeta", None).unwrap(), Some("/tmp".into()));
    assert_eq!(portal.join().unwrap().1.calls.last().unwrap().args().unwrap()[0], Value::Str(String::new()));

    // Desde otro hilo, con la duena de antes.
    let held = dialog::DialogOwner::of(&window);
    let portal = answering(&listener, 0, &["file:///tmp/x"], "OpenFile");
    let chosen = std::thread::spawn(move || dialog::choose(held, "Elegir", &[], false, false, true));
    assert_eq!(chosen.join().unwrap().unwrap(), [PathBuf::from("/tmp/x")]);
    assert_eq!(portal.join().unwrap().1.calls.last().unwrap().args().unwrap()[0], Value::Str("wayland:0b1c2d3e-4f50".into()));
    let portal = answering(&listener, 1, &[], "SaveFile");
    let chosen = std::thread::spawn(move || dialog::choose_save(held, "Guardar", &[], "n", false));
    assert_eq!(chosen.join().unwrap().unwrap(), Vec::<PathBuf>::new());
    portal.join().unwrap();

    // Cancelar, un archivo de otro equipo y un escritorio sin portal.
    let portal = answering(&listener, 1, &[], "SaveFile");
    assert_eq!(dialog::save_file(owner, "Guardar", &[], "n").unwrap(), None);
    portal.join().unwrap();
    let portal = answering(&listener, 0, &["file:///tmp/a", "file://otro/x"], "OpenFile");
    assert_eq!(dialog::open_files(owner, "Abrir", &[], true).err().map(kind), Some(io::ErrorKind::InvalidData));
    portal.join().unwrap();
    let mut gone = dbus::Bus::default();
    gone.owner = String::new();
    // Hasta que cuelgue.
    let portal = serve_bus(&listener, gone, "nunca");
    assert_eq!(dialog::open_files(owner, "Abrir", &[], false).err().map(kind), Some(io::ErrorKind::Unsupported));
    portal.join().unwrap();

    drop((window, el));
    assert_eq!(compositor.join().unwrap().violations, Vec::<String>::new());
}

#[test]
fn asking_to_close_the_owner_cancels_its_dialog_and_input_is_set_aside() {
    if relaunched("asking_to_close_the_owner_cancels_its_dialog_and_input_is_set_aside") {
        return;
    }
    let (open, opened) = std::sync::mpsc::channel();
    let (el, compositor) = pair_with(DESKTOP, move |fake| {
        if fake.requests.contains(&Request::Title("abre".into())) {
            fake.requests.clear();
            // Con el dialogo ya pedido y sin respuesta.
            opened.recv().unwrap();
            fake.pointer_enter(0, 10, 10);
            fake.button(0x110, true, 1);
            fake.button(0x110, false, 2);
            fake.close(0);
        }
        true
    });
    let window = Window::new(&el, &attrs()).unwrap();
    let listener = bus_listener();
    let mut silent = dbus::Bus::default();
    silent.response = None;
    let portal = serve_bus(&listener, silent, "OpenFile");
    let portal = std::thread::spawn(move || {
        let (socket, _) = portal.join().unwrap();
        open.send(()).unwrap();
        socket
    });
    // La duena se exporta antes: el titulo es lo ultimo que sale hacia el compositor.
    dialog::DialogOwner::of(&window);
    window.set_title("abre");
    assert_eq!(dialog::open_files(Some(&window), "Abrir", &[], false).unwrap(), Vec::<PathBuf>::new());
    // Su conexion se corta: el portal cierra el dialogo.
    assert_eq!(portal.join().unwrap().read(&mut [0; 16]).unwrap(), 0);
    let mut seen = Vec::new();
    el.run(|event| match event {
        Event::Window { event: WindowEvent::CloseRequested, .. } => el.exit(),
        Event::Window { event: event @ (WindowEvent::MouseDown { .. } | WindowEvent::MouseUp { .. } | WindowEvent::MouseMove { .. }), .. } => seen.push(event),
        _ => {}
    })
    .unwrap();
    assert_eq!(seen, []);
    drop((window, el));
    assert_eq!(compositor.join().unwrap().violations, Vec::<String>::new());
}

#[test]
fn the_input_method_composes_and_stays_out_of_passwords() {
    if relaunched("the_input_method_composes_and_stays_out_of_passwords") {
        return;
    }
    let mut step = 0;
    let (el, compositor) = pair_with(DESKTOP, move |fake| {
        let titled = |fake: &Fake<Memory>, title: &str| fake.requests.contains(&Request::Title(title.into()));
        if step == 0 && presents(fake) == 1 {
            step = 1;
            fake.key_enter(0);
            fake.text_focus(0, true);
        }
        if step == 1 && fake.requests.contains(&Request::ImeEnable) {
            step = 2;
            fake.compose((0, 0), None, Some(("ni", 2)));
        }
        if step == 2 && titled(fake, "confirma") {
            step = 3;
            fake.compose((0, 0), Some("\u{f1}"), None);
        }
        if step == 3 && titled(fake, "borra") {
            step = 4;
            fake.compose((1, 0), None, None);
        }
        if step == 4 && titled(fake, "secreto") {
            step = 5;
            assert_eq!(fake.requests.iter().rev().find(|r| matches!(r, Request::ImeEnable | Request::ImeDisable)), Some(&Request::ImeDisable));
            // Lo que mandara sin estar activado no cuenta.
            fake.compose((0, 0), Some("x"), None);
            fake.close(0);
        }
        true
    });
    let window = Window::new(&el, &attrs()).unwrap();
    window.set_ime_allowed(true);
    window.set_ime_cursor_area(Rect::new(10, 20, 2, 16));
    window.set_ime_surrounding(Some(("ab", 2, 2)));
    let mut seen = Vec::new();
    el.run(|event| {
        let Event::Window { event, .. } = event else { return };
        match &event {
            WindowEvent::ImePreedit { text, .. } if text == "ni" => window.set_title("confirma"),
            WindowEvent::ImeEnd => window.set_title("borra"),
            WindowEvent::ImeDelete { .. } => {
                window.set_ime_password(true);
                window.set_title("secreto");
            }
            WindowEvent::CloseRequested => el.exit(),
            _ => {}
        }
        if matches!(
            event,
            WindowEvent::ImeStart
                | WindowEvent::ImePreedit { .. }
                | WindowEvent::ImeCommit(_)
                | WindowEvent::ImeEnd
                | WindowEvent::ImeDelete { .. }
                | WindowEvent::Text(_)
        ) {
            seen.push(event);
        }
    })
    .unwrap();
    let preedit = WindowEvent::ImePreedit { text: "ni".into(), cursor: Some(2) };
    let delete = WindowEvent::ImeDelete { before: 1, after: 0 };
    assert_eq!(seen, [WindowEvent::ImeStart, preedit, WindowEvent::ImeCommit("\u{f1}".into()), WindowEvent::ImeEnd, delete]);
    drop((window, el));
    let fake = compositor.join().unwrap();
    assert_eq!(fake.violations, Vec::<String>::new());
    assert!(fake.requests.contains(&Request::ImeSurrounding("ab".into(), 2, 2)));
}

#[test]
fn the_locked_pointer_gives_relative_motion_and_is_let_go() {
    if relaunched("the_locked_pointer_gives_relative_motion_and_is_let_go") {
        return;
    }
    let (mut entered, mut moved) = (false, false);
    let (el, compositor) = pair_with(DESKTOP, move |fake| {
        if !entered && presents(fake) == 1 {
            entered = true;
            fake.pointer_enter(0, 10, 10);
            fake.key_enter(0);
        }
        if !moved && fake.requests.iter().any(|r| matches!(r, Request::Lock(..))) {
            moved = true;
            // El siguiente encierro ya no lo pone.
            fake.auto_lock = false;
            // En 256avos: acelerado (2, -1) y sin acelerar (3, 3).
            fake.relative((512, -256), (768, 768));
        }
        true
    });
    let window = Window::new(&el, &attrs()).unwrap();
    // Sin el puntero ni el teclado en la ventana no se puede.
    assert!(!window.lock_pointer(false));
    el.run(|event| {
        if matches!(event, Event::Window { event: WindowEvent::Focused(true), .. }) {
            el.exit();
        }
    })
    .unwrap();
    assert!(window.lock_pointer(false));
    el.run(|event| {
        if let Event::Window { event: WindowEvent::MouseMotion { dx, dy, .. }, .. } = event {
            assert_eq!((dx, dy), (2, -1));
            el.exit();
        }
    })
    .unwrap();
    window.unlock_pointer();
    // El compositor que no lo pone: se deja estar.
    assert!(!window.lock_pointer(true));
    drop((window, el));
    let fake = compositor.join().unwrap();
    assert_eq!(fake.violations, Vec::<String>::new());
    let held = |r: &&Request| matches!(r, Request::Lock(..) | Request::Unlock);
    let lock = Request::Lock(0, 2);
    assert_eq!(fake.requests.iter().filter(held).collect::<Vec<_>>(), [&lock, &Request::Unlock, &lock, &Request::Unlock]);
}

#[test]
fn the_media_panel_is_published_and_its_buttons_wake_the_loop() {
    if relaunched("the_media_panel_is_published_and_its_buttons_wake_the_loop") {
        return;
    }
    let (el, compositor) = pair(|_| true);
    let window = Window::new(&el, &attrs()).unwrap();
    let other = Window::new(&el, &attrs()).unwrap();
    let state = PanelState { title: "Uno".into(), rate_milli: 1000, ..PanelState::default() };
    // Sin bus de sesion; mientras siga habiendo que ensenar no se vuelve a probar.
    assert_eq!(window.set_media_panel(Some(&state)).err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
    window.set_media_panel(Some(&state)).unwrap();
    window.set_media_panel(None).unwrap();

    let listener = bus_listener();
    let server = serve_bus(&listener, dbus::Bus::default(), "RequestName");
    window.set_media_panel(Some(&state)).unwrap();
    let mut socket = server.join().unwrap().0;
    // La ventana que no lo lleva no lo quita.
    other.set_media_panel(None).unwrap();
    let call = Message::call("x.y", PLAYER_PATH, "org.mpris.MediaPlayer2.Player", "Play", &[]).unwrap();
    socket.write_all(&call.encode(7).unwrap()).unwrap();
    let mut pressed = Vec::new();
    el.run(|event| {
        if event == Event::Wake {
            assert!(other.take_media_buttons().is_empty());
            pressed = window.take_media_buttons();
            el.exit();
        }
    })
    .unwrap();
    assert_eq!(pressed, [PanelButton::Play]);
    // Sin nada que ensenar se corta la conexion.
    window.set_media_panel(None).unwrap();
    io::copy(&mut socket, &mut io::sink()).unwrap();
    drop((window, other, el));
    assert_eq!(compositor.join().unwrap().violations, Vec::<String>::new());
}
