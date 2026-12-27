use super::Rig;
use crate::fake::Request;
use crate::proto::toplevel::{STATE_MAXIMIZED, STATE_RESIZING};
use crate::{Error, Event, Rect, State};

fn presents(rig: &Rig) -> Vec<(u32, u32, Vec<Rect>)> {
    let each = rig.fake.requests.iter().filter_map(|r| match r {
        Request::Present { width, height, damage } => Some((*width, *height, damage.clone())),
        _ => None,
    });
    each.collect()
}

fn count(rig: &Rig, wanted: impl Fn(&Request) -> bool) -> usize {
    rig.fake.requests.iter().filter(|r| wanted(r)).count()
}

const ALL: Rect = Rect::new(0, 0, 640, 480);

#[test]
fn the_handshake_binds_what_it_needs_at_the_versions_it_knows() {
    let rig = Rig::new();
    let bound: Vec<(&str, u32)> = rig.fake.requests.iter().filter_map(|r| if let Request::Bind(i, v) = r { Some((i.as_str(), *v)) } else { None }).collect();
    assert_eq!(bound, [("wl_compositor", 6), ("wl_shm", 1), ("xdg_wm_base", 6), ("wl_seat", 8), ("wl_output", 4)]);
    assert_eq!(rig.client.output_of(1).unwrap().size, (1920, 1080));
    rig.assert_clean();
}

#[test]
fn a_compositor_without_what_is_needed_is_refused_and_named() {
    let all = [("wl_compositor", 4), ("wl_shm", 1), ("xdg_wm_base", 2), ("wl_seat", 5)];
    for (i, &(interface, version)) in all.iter().enumerate() {
        // Ausente, o una version por debajo de la minima.
        for offered in [None, (version > 1).then_some(version - 1)] {
            let mut rig = Rig::cold();
            rig.fake.globals = all.to_vec();
            match offered {
                Some(v) => rig.fake.globals[i].1 = v,
                None => {
                    rig.fake.globals.remove(i);
                }
            }
            let Err(Error::Unsupported(what)) = rig.turn() else { panic!("sin {interface} deberia fallar") };
            assert!(what.contains(interface), "{what}");
        }
    }
    // Con lo minimo justo, y sin salidas, si arranca.
    let mut rig = Rig::cold();
    rig.fake.globals = all.to_vec();
    rig.turn().unwrap();
    assert!(rig.client.ready());
    let window = rig.window(300, 200);
    rig.turn().unwrap();
    assert!(rig.client.output_of(window).is_none());
    rig.draw(window, (300, 200), Rect::new(0, 0, 300, 200), 7);
    rig.assert_screen(0, window);
}

#[test]
fn a_window_is_announced_sized_acknowledged_and_shown() {
    let mut rig = Rig::new();
    let window = rig.window(640, 480);
    let events = rig.events();
    assert_eq!(events, [Event::Resized { window, width: 640, height: 480, state: State::Normal }, Event::Redraw { window }]);
    assert!(rig.fake.requests.contains(&Request::Title("prueba".into())));
    assert!(rig.fake.requests.contains(&Request::AppId("sillar".into())));
    assert!(rig.fake.requests.contains(&Request::MinSize(100, 80)));
    // Sin bufer que confirmar todavia.
    assert_eq!(count(&rig, |r| matches!(r, Request::Ack(_))), 0);
    rig.draw(window, (640, 480), ALL, 0x40);
    assert_eq!(count(&rig, |r| matches!(r, Request::Ack(_))), 1);
    assert_eq!(presents(&rig), [(640, 480, vec![ALL])]);
    rig.assert_screen(0, window);
}

#[test]
fn only_the_damaged_pixels_travel_and_no_memory_is_made_again() {
    let mut rig = Rig::new();
    let window = rig.window(640, 480);
    rig.turn().unwrap();
    rig.draw(window, (640, 480), ALL, 1);
    for i in 0..40 {
        let rect = Rect::new(i * 7, i * 5, 30, 20);
        rig.draw(window, (640, 480), rect, i as u8 + 2);
        assert_eq!(presents(&rig).last().unwrap().2, [rect]);
        rig.assert_screen(0, window);
    }
    // El compositor devuelve cada bufer: basta uno.
    assert_eq!(rig.client.platform.pools, 1);
    assert_eq!(rig.client.surface_bytes(window), 640 * 480 * 4 * 2);
}

#[test]
fn a_buffer_the_compositor_holds_is_never_written_and_nothing_waits() {
    let mut rig = Rig::new();
    rig.fake.auto_release = false;
    let window = rig.window(640, 480);
    rig.turn().unwrap();
    rig.draw(window, (640, 480), ALL, 1);
    rig.draw(window, (640, 480), Rect::new(0, 0, 10, 10), 2);
    assert_eq!(presents(&rig).len(), 2);
    // Los dos ocupados: se pinta en la sombra y no sale nada.
    rig.draw(window, (640, 480), Rect::new(100, 100, 10, 10), 3);
    rig.draw(window, (640, 480), Rect::new(200, 200, 10, 10), 4);
    assert_eq!(presents(&rig).len(), 2);
    rig.fake.release();
    rig.turn().unwrap();
    assert_eq!(presents(&rig).len(), 3);
    // Lleva lo de las dos pinturas que esperaban.
    assert_eq!(presents(&rig)[2].2, [Rect::new(100, 100, 10, 10), Rect::new(200, 200, 10, 10)]);
    rig.assert_screen(0, window);
    rig.fake.release();
    rig.fake.release();
    rig.turn().unwrap();
    assert_eq!(rig.client.platform.pools, 2);
    rig.assert_clean();
}

#[test]
fn a_redraw_waits_for_the_frame_of_what_was_last_shown() {
    let mut rig = Rig::new();
    let window = rig.window(640, 480);
    rig.events();
    // Sin nada pendiente, en el acto y una sola vez.
    rig.client.request_redraw(window);
    rig.client.request_redraw(window);
    assert_eq!(rig.events(), [Event::Redraw { window }]);
    rig.draw(window, (640, 480), ALL, 1);
    rig.client.request_redraw(window);
    assert_eq!(rig.events(), []);
    rig.fake.frame(0);
    assert_eq!(rig.events(), [Event::Redraw { window }]);
    rig.fake.frame(0);
    assert_eq!(rig.events(), []);
    rig.assert_clean();
}

#[test]
fn an_interactive_resize_reuses_memory() {
    let mut rig = Rig::new();
    let window = rig.window(640, 480);
    rig.turn().unwrap();
    rig.draw(window, (640, 480), ALL, 1);
    for i in 1..=60 {
        let (w, h) = (640 + i * 8, 480 + i * 4);
        rig.fake.configure(0, w, h, &[STATE_RESIZING]);
        let events = rig.events();
        assert!(events.contains(&Event::Resized { window, width: w, height: h, state: State::Normal }), "{events:?}");
        rig.draw(window, (w, h), Rect::new(0, 0, w as i32, h as i32), i as u8);
        rig.assert_screen(0, window);
    }
    // De 1,2 a 3,2 MB en 60 pasos: con la holgura, unas pocas memorias y no una por paso.
    assert!(rig.client.platform.pools <= 6, "{} memorias", rig.client.platform.pools);
    // Acabado el arrastre y con una ventana mucho menor, se devuelve lo que sobra.
    rig.fake.configure(0, 320, 200, &[]);
    rig.events();
    rig.draw(window, (320, 200), Rect::new(0, 0, 320, 200), 9);
    rig.assert_screen(0, window);
    assert_eq!(rig.client.surface_bytes(window), 320 * 200 * 4 + (320 * 200 * 4usize).next_multiple_of(4096));
}

#[test]
fn maximized_waits_for_the_exact_size() {
    let mut rig = Rig::new();
    let window = rig.window(640, 480);
    rig.turn().unwrap();
    rig.draw(window, (640, 480), ALL, 1);
    rig.fake.configure(0, 1920, 1048, &[STATE_MAXIMIZED]);
    let events = rig.events();
    assert!(events.contains(&Event::Resized { window, width: 1920, height: 1048, state: State::Maximized }));
    // Un fotograma que venia con el tamano viejo no se ensena.
    let before = presents(&rig).len();
    rig.draw(window, (640, 480), Rect::new(0, 0, 5, 5), 2);
    assert_eq!(presents(&rig).len(), before);
    rig.draw(window, (1920, 1048), Rect::new(0, 0, 1920, 1048), 3);
    rig.assert_screen(0, window);
    // Al restaurar, el compositor deja el tamano a la ventana: el de antes.
    rig.fake.configure(0, 0, 0, &[]);
    assert!(rig.events().contains(&Event::Resized { window, width: 640, height: 480, state: State::Normal }));
    rig.draw(window, (640, 480), ALL, 4);
    rig.assert_screen(0, window);
}

#[test]
fn a_change_of_state_alone_is_acknowledged_without_painting() {
    let mut rig = Rig::new();
    let window = rig.window(640, 480);
    rig.events();
    rig.draw(window, (640, 480), ALL, 1);
    let serial = rig.fake.configure(0, 640, 480, &[4]);
    assert_eq!(rig.events(), []);
    assert!(rig.fake.requests.contains(&Request::Ack(serial)));
    rig.assert_screen(0, window);
}

#[test]
fn the_suggested_area_limits_a_new_window() {
    let mut rig = Rig::new();
    rig.fake.auto_configure = false;
    let window = rig.window(3000, 2000);
    rig.turn().unwrap();
    rig.fake.bounds(0, 1920, 1048);
    rig.fake.configure(0, 0, 0, &[]);
    assert!(rig.events().contains(&Event::Resized { window, width: 1920, height: 1048, state: State::Normal }));
}

#[test]
fn hiding_takes_the_buffer_away_and_showing_brings_the_same_pixels() {
    let mut rig = Rig::new();
    let window = rig.window(640, 480);
    rig.turn().unwrap();
    rig.draw(window, (640, 480), ALL, 5);
    rig.client.set_visible(window, false).unwrap();
    rig.turn().unwrap();
    assert!(!rig.fake.surfaces[0].mapped);
    assert!(!rig.client.info(window).unwrap().visible);
    // Oculta se sigue pintando en la sombra.
    rig.draw(window, (640, 480), Rect::new(1, 1, 2, 2), 6);
    rig.client.set_visible(window, true).unwrap();
    rig.turn().unwrap();
    assert!(rig.fake.surfaces[0].mapped);
    rig.assert_screen(0, window);
}

#[test]
fn a_window_born_hidden_shows_nothing_until_told() {
    let mut rig = Rig::new();
    let attrs = crate::Attributes { title: "", app_id: "sillar", size: (640, 480), min_size: (0, 0), visible: false };
    let window = rig.client.create_window(&attrs).unwrap();
    rig.turn().unwrap();
    rig.draw(window, (640, 480), ALL, 5);
    assert_eq!(presents(&rig), []);
    rig.client.set_visible(window, true).unwrap();
    rig.turn().unwrap();
    rig.assert_screen(0, window);
}

#[test]
fn a_released_surface_frees_its_memory_and_comes_back_whole() {
    let mut rig = Rig::new();
    rig.fake.auto_release = false;
    let window = rig.window(640, 480);
    rig.turn().unwrap();
    rig.draw(window, (640, 480), ALL, 5);
    assert!(rig.client.canvas(window).is_some());
    rig.client.release_surface(window).unwrap();
    rig.turn().unwrap();
    assert!(rig.client.canvas(window).is_none());
    // El que aun tiene el compositor se suelta al devolverlo.
    assert!(rig.client.surface_bytes(window) > 0);
    rig.fake.release();
    rig.turn().unwrap();
    assert_eq!(rig.client.surface_bytes(window), 0);
    rig.draw(window, (640, 480), Rect::new(0, 0, 4, 4), 7);
    rig.assert_screen(0, window);
}

#[test]
fn closing_windows_frees_every_object_and_reuses_the_ids() {
    let mut rig = Rig::new();
    rig.fake.auto_release = false;
    let base = rig.client.object_count();
    for _ in 0..50 {
        let window = rig.window(640, 480);
        rig.turn().unwrap();
        let surface = rig.fake.surfaces.len() - 1;
        rig.draw(window, (640, 480), ALL, 1);
        rig.fake.close(surface);
        assert!(rig.events().contains(&Event::Close { window }));
        rig.client.destroy_window(window).unwrap();
        assert_eq!(rig.events(), []);
        assert_eq!(rig.client.object_count(), base);
    }
    assert!(rig.client.info(1).is_none());
    rig.assert_clean();
}

#[test]
fn sizes_out_of_bounds_are_refused() {
    let mut rig = Rig::new();
    let window = rig.window(640, 480);
    rig.turn().unwrap();
    for (w, h) in [(0, 1), (1, 0), (crate::MAX_SIDE + 1, 1), (crate::MAX_SIDE, crate::MAX_SIDE)] {
        assert!(rig.client.take_canvas(window, w, h).is_err(), "{w}x{h}");
    }
    assert!(rig.client.commit_canvas(window, vec![0; 4], 2, 2, None).is_err());
    // Un tamano gigante del compositor no reserva mas del tope.
    rig.fake.configure(0, 1 << 30, 1 << 30, &[]);
    let events = rig.events();
    let Some(Event::Resized { width, height, .. }) = events.first() else { panic!("{events:?}") };
    assert!(*width as usize * *height as usize * 4 <= crate::MAX_BUFFER_BYTES);
}

#[test]
fn a_ping_is_answered() {
    let mut rig = Rig::new();
    let serial = rig.fake.ping();
    rig.turn().unwrap();
    assert!(rig.fake.requests.contains(&Request::Pong(serial)));
}

#[test]
fn a_size_chosen_by_the_window_survives_a_late_configure_with_the_old_one() {
    let mut rig = Rig::new();
    let window = rig.window(800, 600);
    rig.events();
    rig.draw(window, (800, 600), Rect::new(0, 0, 800, 600), 1);
    rig.client.set_size(window, (1000, 700)).unwrap();
    // El compositor avisa del foco antes de haber visto el tamano nuevo.
    let activated = [4];
    rig.fake.configure(0, 800, 600, &activated);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().size, (1000, 700));
    rig.draw(window, (1000, 700), Rect::new(0, 0, 1000, 700), 2);
    rig.assert_screen(0, window);
    // Uno distinto ya es cosa suya, aunque luego vuelva al de antes.
    rig.fake.configure(0, 640, 480, &activated);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().size, (640, 480));
    rig.fake.configure(0, 800, 600, &activated);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().size, (800, 600));
    rig.assert_clean();
}
