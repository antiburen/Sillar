//! `window::set_headless` en Linux. La prueba se relanza con `WAYLAND_DISPLAY`, bus de sesion y servidor de
//! sonido que escuchan: nada de ello debe oir nada, y todo lo de las ventanas ha de seguir funcionando.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use sillar_sys::power::{Keep, PowerRequest};
use sillar_sys::window::*;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::process::Command;
use std::time::{Duration, Instant};

const INSIDE: &str = "SILLAR_PRUEBA_SIN_PANTALLA";

#[test]
fn headless_windows_work_and_the_desktop_is_never_called() {
    if std::env::var_os(INSIDE).is_some() {
        return inside();
    }
    let dir = std::env::temp_dir().join(format!("sillar-sys-sin-pantalla-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let traps = ["wayland", "bus", "sonido"].map(|name| {
        let listener = UnixListener::bind(dir.join(name)).unwrap();
        listener.set_nonblocking(true).unwrap();
        (name, listener)
    });
    // Es la propia prueba, no un proceso aislado.
    #[allow(clippy::disallowed_methods)]
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "headless_windows_work_and_the_desktop_is_never_called", "--nocapture"])
        .env(INSIDE, "1")
        .env("XDG_RUNTIME_DIR", &dir)
        .env("WAYLAND_DISPLAY", dir.join("wayland"))
        .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", dir.join("bus").display()))
        .env("PULSE_SERVER", dir.join("sonido"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    for (name, listener) in traps {
        assert_eq!(listener.accept().map(drop).map_err(|e| e.kind()), Err(io::ErrorKind::WouldBlock), "alguien ha llamado a {name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Atiende el bucle hasta que `done` diga que si; el temporizador de guardia evita quedarse colgado.
fn until(el: &EventLoop, seen: &mut Vec<Event>, mut done: impl FnMut(&[Event]) -> bool) {
    let guard = el.set_timer(Duration::from_secs(60)).unwrap();
    el.run(|event| {
        assert_ne!(event, Event::Timer(guard), "no llega: {seen:?}");
        seen.push(event);
        if done(seen) {
            el.exit();
        }
    })
    .unwrap();
    el.kill_timer(guard);
}

fn of<'a>(seen: &'a [Event], window: &Window) -> Vec<&'a WindowEvent> {
    seen.iter()
        .filter_map(|e| match e {
            Event::Window { id, event } if *id == window.id() => Some(event),
            _ => None,
        })
        .collect()
}

fn inside() {
    set_headless(true);
    let el = EventLoop::new().unwrap();
    let size = (700, 500);
    let window = Window::new(&el, &WindowAttributes { size, background: 0x0012_3456, ..Default::default() }).unwrap();
    assert_eq!((window.inner_size(), window.dpi(), window.scale_factor()), (size, 96, 1.0));
    assert_eq!(window.monitor_rect(), Rect::new(0, 0, 1920, 1080));
    let shot = window.capture().unwrap();
    assert_eq!((shot.width, shot.height), size);
    assert!(shot.pixels.iter().all(|&p| p == 0x0012_3456));

    let mut seen = Vec::new();
    until(&el, &mut seen, |s| of(s, &window).contains(&&WindowEvent::Focused(true)));
    assert!(of(&seen, &window).contains(&&WindowEvent::RedrawRequested), "{seen:?}");

    // Lo pintado es lo que se captura, por `draw` y por `present`.
    window.draw(700, 500, &[], |canvas| canvas.as_chunks_mut::<4>().0.iter_mut().for_each(|p| *p = 0x00ff_0000u32.to_le_bytes())).unwrap();
    assert!(window.capture().unwrap().pixels.iter().all(|&p| p == 0x00ff_0000));
    let pixels = vec![0x0000_ff00; 700 * 500];
    window.present(&Frame { width: 700, height: 500, stride: 700, pixels: &pixels }, &[]).unwrap();
    assert_eq!(window.capture().unwrap().pixels, pixels);

    // Quien anima recibe un fotograma cada vez, sin girar en vacio: 6 fotogramas son al menos 5 plazos.
    let (mut frames, started) = (0, Instant::now());
    window.request_redraw();
    el.run(|event| {
        if event == (Event::Window { id: window.id(), event: WindowEvent::RedrawRequested }) {
            frames += 1;
            window.present(&Frame { width: 700, height: 500, stride: 700, pixels: &pixels }, &[]).unwrap();
            window.request_redraw();
            if frames == 6 {
                el.exit();
            }
        }
    })
    .unwrap();
    assert!(started.elapsed() >= Duration::from_millis(5 * 16), "{:?}", started.elapsed());

    // Tamano, maximizada y pantalla completa: se contesta como haria un compositor.
    window.set_outer_rect(Rect::new(0, 0, 640, 480));
    assert_eq!(window.inner_size(), (640, 480));
    for (ask, state) in [(true, SizeState::Fullscreen), (false, SizeState::Normal)] {
        seen.clear();
        window.set_fullscreen(ask);
        until(&el, &mut seen, |s| of(s, &window).contains(&&WindowEvent::Resized { width: 640, height: 480, state }));
    }
    window.maximize();
    assert!(window.is_maximized());
    window.restore();
    assert_eq!(window.state(), SizeState::Normal);

    // Una emergente, y una ventana que empieza oculta.
    let popup = Window::new_popup(&el, &window, Rect::new(10, 10, 100, 40), 0x00ab_cdef).unwrap();
    popup.show(false);
    assert_eq!(popup.outer_rect(), Rect::new(10, 10, 100, 40));
    assert!(popup.capture().unwrap().pixels.iter().all(|&p| p == 0x00ab_cdef));
    let hidden = Window::new(&el, &WindowAttributes { visible: false, size: (300, 200), ..Default::default() }).unwrap();
    assert!(!hidden.is_visible());
    hidden.show(true);
    assert!(hidden.is_visible());
    hidden.hide();
    drop((popup, hidden));

    // Temporizadores y avisos entre hilos.
    let timer = el.set_timer(Duration::from_millis(5)).unwrap();
    let proxy = el.proxy();
    let thread = std::thread::spawn(move || proxy.wake().unwrap());
    seen.clear();
    until(&el, &mut seen, |s| s.contains(&Event::Wake) && s.iter().filter(|e| **e == Event::Timer(timer)).count() >= 2);
    thread.join().unwrap();
    el.kill_timer(timer);

    desktop_is_absent(&window);
    clipboard_is_in_memory();

    drop(window);
    let proxy = el.proxy();
    drop(el);
    assert_eq!(proxy.wake().unwrap_err().kind(), io::ErrorKind::NotConnected);
}

fn desktop_is_absent(window: &Window) {
    assert!(!dialog::message("t", "x", dialog::Buttons::Ok));
    assert_eq!(dialog::open_files(Some(window), "t", &[], false).unwrap_err().kind(), io::ErrorKind::Unsupported);
    let owner = dialog::DialogOwner::of(window);
    assert_eq!(dialog::choose(owner, "t", &[], false, false, false).unwrap_err().kind(), io::ErrorKind::Unsupported);
    assert_eq!(window.set_media_panel(Some(&PanelState::default())).unwrap_err().kind(), io::ErrorKind::Unsupported);
    assert_eq!(PowerRequest::new(Keep::Display, "prueba").unwrap_err().kind(), io::ErrorKind::Unsupported);
    assert_eq!(sillar_sys::sound::server(), None);
    assert_eq!(sillar_sys::sound::connect().unwrap_err().kind(), io::ErrorKind::NotFound);
    assert!(!prefers_reduced_motion() && !window.is_dark() && !window.lock_pointer(false));
}

fn clipboard_is_in_memory() {
    let before = clipboard::sequence_number().unwrap();
    clipboard::set_text("hola").unwrap();
    assert_eq!(clipboard::get_text().unwrap().as_deref(), Some("hola"));
    assert_ne!(clipboard::sequence_number().unwrap(), before);
    clipboard::set_primary_text("rueda").unwrap();
    assert_eq!(clipboard::get_primary_text().unwrap().as_deref(), Some("rueda"));
    clipboard::set_html("<b>x</b>", Some("x")).unwrap();
    assert_eq!(clipboard::get_html().unwrap().as_deref(), Some("<b>x</b>"));
    let image = Image { width: 2, height: 1, pixels: vec![0xff00_0000, 0xffff_ffff] };
    clipboard::set_image(&image).unwrap();
    assert_eq!(clipboard::get_image().unwrap().map(|i| (i.width, i.pixels)), Some((2, image.pixels)));
    clipboard::clear().unwrap();
    assert_eq!((clipboard::get_text().unwrap(), clipboard::get_image().unwrap().is_some()), (None, false));
}
