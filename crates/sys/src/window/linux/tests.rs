//! El bucle y las ventanas contra el compositor de mentira, en otro hilo y por un socket de verdad. Nada espera
//! un tiempo: el compositor contesta a lo que recibe y el manejador a lo que le llega.

use super::*;
use crate::ipc::{self, SharedMemory};
use crate::window::WindowEvent;
use sillar_wayland::fake::{Fake, Files, Request};
use std::fs::File;
use std::os::fd::OwnedFd;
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
fn serve(socket: UnixStream, mut react: impl FnMut(&mut Fake<Memory>) -> bool + Send + 'static) -> std::thread::JoinHandle<Fake<Memory>> {
    std::thread::spawn(move || {
        let mut fake = Fake::new(Memory);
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
            // Lo que se manda aqui es poco: cabe entero en el socket. Al final puede que ya no haya quien lea.
            let sent = if bytes.is_empty() { Ok(0) } else { ipc::send_stream(&socket, &bytes, &fds) };
            if !go_on || sent.map_or(true, |n| n != bytes.len()) {
                break;
            }
        }
        fake
    })
}

fn pair(react: impl FnMut(&mut Fake<Memory>) -> bool + Send + 'static) -> (EventLoop, std::thread::JoinHandle<Fake<Memory>>) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let server = serve(theirs, react);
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
    window.set_hit_test(HitTestConfig { caption_height: 30, regions: vec![(Rect::new(600, 0, 40, 30), HitArea::Close)] });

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
