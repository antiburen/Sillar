//! Escala y monitores, pantalla completa, `suspended`, el foco durante un arrastre, las ventanas emergentes, los
//! cursores y los archivos de Xcursor, incluidos los rotos.

use super::Rig;
use crate::fake::Request;
use crate::proto::toplevel::{STATE_ACTIVATED, STATE_FULLSCREEN, STATE_MAXIMIZED, STATE_RESIZING, STATE_SUSPENDED};
use crate::wire::Arg;
use crate::xcursor::{self, MAX_CURSOR_SIDE};
use crate::{Area, Error, Event, HitTest, Rect, Shape, State};
use std::collections::HashMap;

/// Un compositor con lo opcional.
fn rig(extra: &[&'static str]) -> Rig {
    let mut rig = Rig::cold();
    rig.fake.globals.extend(extra.iter().map(|&i| (i, 1)));
    rig.turn().unwrap();
    rig
}

const SCALING: [&str; 2] = ["wp_viewporter", "wp_fractional_scale_manager_v1"];

/// Una ventana ya puesta, con su tamano en pixeles.
fn shown(rig: &mut Rig, width: u32, height: u32) -> u32 {
    let window = rig.window(width, height);
    rig.events();
    paint(rig, window);
    window
}

fn paint(rig: &mut Rig, window: u32) {
    let (w, h) = rig.client.info(window).unwrap().size;
    rig.draw(window, (w, h), Rect::new(0, 0, w as i32, h as i32), 0x33);
    rig.events();
}

fn asked(rig: &Rig, wanted: impl Fn(&Request) -> bool) -> usize {
    rig.fake.requests.iter().filter(|r| wanted(r)).count()
}

#[test]
fn a_fractional_scale_grows_the_buffer_and_keeps_the_logical_size() {
    let mut rig = rig(&SCALING);
    let window = shown(&mut rig, 201, 100);
    assert_eq!(rig.fake.surfaces[0].destination, Some((201, 100)));
    rig.fake.preferred_scale(0, 150);
    let events = rig.events();
    // 251,25 -> 251 y 125.
    let resized = Event::Resized { window, width: 251, height: 125, state: State::Normal };
    assert_eq!(events, [Event::Scale { window, scale: 150 }, resized, Event::Redraw { window }]);
    assert_eq!((rig.client.info(window).unwrap().scale, rig.client.info(window).unwrap().floating), (150, (251, 125)));
    paint(&mut rig, window);
    assert_eq!((rig.fake.surfaces[0].size, rig.fake.surfaces[0].destination), ((251, 125), Some((201, 100))));
    rig.assert_screen(0, window);

    // La mitad, hacia fuera: 2 x 1,25 = 2,5.
    rig.client.set_size(window, (3, 3)).unwrap();
    assert_eq!(rig.client.info(window).unwrap().size, (3, 3));

    // Maximizada, el compositor exige el tamano logico.
    rig.fake.configure(0, 800, 600, &[STATE_MAXIMIZED]);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().size, (1000, 750));
    paint(&mut rig, window);
    assert_eq!((rig.fake.surfaces[0].size, rig.fake.surfaces[0].destination), ((1000, 750), Some((800, 600))));

    // El puntero llega en unidades logicas y sale en pixeles; la barra y los bordes, con ellos.
    rig.fake.configure(0, 800, 600, &[]);
    rig.events();
    paint(&mut rig, window);
    rig.client.set_hit_test(window, HitTest { caption_height: 40, regions: Vec::new() });
    rig.fake.pointer_enter(0, 100, 30);
    let motion = |area, x, y| Event::Motion { window, x, y, area };
    // 37,5: el pixel que lo contiene.
    assert_eq!(rig.events(), [motion(Area::Caption, 125, 37)]);
    rig.fake.motion(100, 33);
    assert_eq!(rig.events(), [motion(Area::Client, 125, 41)]);
    // 5 puntos de borde son 6 pixeles: el punto 4 (pixel 5) aun cae en el.
    rig.fake.motion(4, 300);
    assert_eq!(rig.events(), [motion(Area::Border(crate::edge::LEFT), 5, 375)]);
    rig.assert_clean();
}

#[test]
fn a_scale_out_of_range_breaks_the_connection() {
    for scale in [0, crate::MAX_SCALE + 1, u32::MAX] {
        let mut rig = rig(&SCALING);
        shown(&mut rig, 64, 48);
        rig.fake.preferred_scale(0, scale);
        assert!(matches!(rig.turn(), Err(Error::Protocol(_))), "{scale}");
    }
    let mut rig = rig(&SCALING);
    shown(&mut rig, 64, 48);
    rig.fake.preferred_scale(0, crate::MAX_SCALE);
    rig.turn().unwrap();
    for factor in [0, -1, 17] {
        let mut rig = Rig::new();
        shown(&mut rig, 64, 48);
        rig.fake.preferred_buffer_scale(0, factor);
        assert!(matches!(rig.turn(), Err(Error::Protocol(_))), "{factor}");
    }
}

#[test]
fn without_a_viewport_only_whole_scales_are_used() {
    let mut rig = Rig::new();
    let window = shown(&mut rig, 200, 100);
    rig.fake.preferred_buffer_scale(0, 2);
    let resized = Event::Resized { window, width: 400, height: 200, state: State::Normal };
    assert_eq!(rig.events(), [Event::Scale { window, scale: 240 }, resized, Event::Redraw { window }]);
    paint(&mut rig, window);
    assert_eq!((rig.fake.surfaces[0].size, rig.fake.surfaces[0].buffer_scale), ((400, 200), 2));
    rig.assert_screen(0, window);
    // Un tamano que no es multiplo no se entrega: cortaria el compositor.
    let presents = asked(&rig, |r| matches!(r, Request::Present { .. }));
    rig.draw(window, (401, 200), Rect::new(0, 0, 401, 200), 1);
    assert_eq!(asked(&rig, |r| matches!(r, Request::Present { .. })), presents);
    rig.assert_clean();
}

#[test]
fn an_old_compositor_takes_the_scale_from_the_monitors_it_is_on() {
    let mut rig = Rig::cold();
    rig.fake.globals = vec![("wl_compositor", 4), ("wl_shm", 1), ("xdg_wm_base", 2), ("wl_seat", 5), ("wl_output", 4), ("wl_output", 4)];
    rig.turn().unwrap();
    let window = shown(&mut rig, 100, 100);
    // El segundo monitor, girado y a escala 2.
    rig.fake.output(1, 2, 1, (3840, 2160));
    rig.turn().unwrap();
    assert_eq!(rig.client.info(window).unwrap().scale, 120);
    rig.fake.surface_output(0, 0, true);
    rig.turn().unwrap();
    assert_eq!(rig.client.output_of(window).unwrap().size, (1920, 1080));
    rig.fake.surface_output(0, 1, true);
    rig.events();
    let on = rig.client.output_of(window).unwrap();
    assert_eq!((rig.client.info(window).unwrap().scale, on.size, on.scale, on.refresh_mhz), (240, (2160, 3840), 2, 75_000));
    // En los dos a la vez manda la mayor; el ultimo en entrar es el de la ventana.
    rig.fake.surface_output(0, 0, false);
    rig.fake.surface_output(0, 0, true);
    rig.turn().unwrap();
    assert_eq!((rig.client.info(window).unwrap().scale, rig.client.output_of(window).unwrap().size), (240, (1920, 1080)));
    // Se desenchufa el de escala 2.
    rig.fake.remove_global(6);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().scale, 120);
    rig.assert_clean();
}

#[test]
fn fullscreen_and_suspended_are_what_the_compositor_says() {
    let mut rig = Rig::new();
    let window = shown(&mut rig, 320, 200);
    rig.client.set_fullscreen(window, true).unwrap();
    rig.turn().unwrap();
    assert_eq!(rig.client.info(window).unwrap().state, State::Normal);
    rig.fake.configure(0, 1920, 1080, &[STATE_FULLSCREEN, STATE_MAXIMIZED]);
    rig.events();
    assert_eq!((rig.client.info(window).unwrap().state, rig.client.info(window).unwrap().floating), (State::Fullscreen, (320, 200)));
    paint(&mut rig, window);
    rig.client.set_fullscreen(window, false).unwrap();
    rig.fake.configure(0, 0, 0, &[]);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().size, (320, 200));
    assert_eq!(asked(&rig, |r| matches!(r, Request::Fullscreen | Request::Unfullscreen)), 2);
    paint(&mut rig, window);

    rig.fake.configure(0, 0, 0, &[STATE_SUSPENDED]);
    assert_eq!(rig.events(), [Event::Suspended { window, suspended: true }]);
    assert!(rig.client.info(window).unwrap().suspended);
    rig.fake.configure(0, 0, 0, &[STATE_SUSPENDED]);
    assert_eq!(rig.events(), []);
    rig.fake.configure(0, 0, 0, &[]);
    let events = rig.events();
    assert_eq!(events.first(), Some(&Event::Suspended { window, suspended: false }));
    rig.assert_clean();
}

#[test]
fn a_drag_the_window_asked_for_does_not_take_its_focus() {
    let mut rig = Rig::new();
    let window = shown(&mut rig, 640, 480);
    let other = shown(&mut rig, 640, 480);
    rig.client.set_hit_test(window, HitTest { caption_height: 40, regions: Vec::new() });
    rig.fake.configure(0, 0, 0, &[STATE_ACTIVATED]);
    rig.fake.key_enter(0);
    rig.fake.pointer_enter(0, 100, 10);
    rig.events();
    let focus = |window, focused| Event::Focus { window, focused };
    let grab = |rig: &mut Rig, time| {
        rig.fake.button(0x110, true, time);
        rig.fake.motion(150, 10);
        rig.fake.motion(100, 10);
        rig.events();
    };
    // El arrastre se lleva el teclado y lo devuelve: no ha pasado nada.
    grab(&mut rig, 1000);
    rig.fake.key_leave(0);
    rig.fake.configure(0, 700, 480, &[STATE_ACTIVATED, STATE_RESIZING]);
    let events = rig.events();
    assert!(events.contains(&Event::KeysReleased) && !events.iter().any(|e| matches!(e, Event::Focus { .. })), "{events:?}");
    rig.fake.key(30, true);
    assert_eq!(rig.events(), []);
    rig.fake.key_enter(0);
    assert_eq!(rig.events(), []);

    // Si deja de ser la activa, lo pierde.
    grab(&mut rig, 2000);
    rig.fake.key_leave(0);
    rig.events();
    rig.fake.configure(0, 0, 0, &[]);
    assert!(rig.events().contains(&focus(window, false)));
    rig.fake.key_enter(0);
    assert_eq!(rig.events(), [focus(window, true)]);

    // O si el teclado va a otra.
    rig.fake.configure(0, 0, 0, &[STATE_ACTIVATED]);
    grab(&mut rig, 3000);
    rig.fake.key_leave(0);
    rig.events();
    rig.fake.key_enter(1);
    assert_eq!(rig.events(), [focus(window, false), focus(other, true)]);

    // Sin arrastre pedido, se pierde en el acto.
    rig.fake.key_enter(0);
    rig.events();
    rig.fake.key_leave(0);
    assert_eq!(rig.events(), [focus(window, false)]);
    // Y con uno que no llego a empezar (hay teclas despues), tambien.
    rig.fake.key_enter(0);
    grab(&mut rig, 4000);
    rig.fake.key(30, true);
    rig.fake.key_leave(0);
    assert!(rig.events().contains(&focus(window, false)));
    rig.assert_clean();
}

#[test]
fn a_popup_hangs_from_its_window_and_a_tooltip_takes_no_input() {
    let mut rig = rig(&SCALING);
    let window = shown(&mut rig, 320, 200);
    let tip = rig.client.create_popup(window, Rect::new(10, 20, 60, 30), false).unwrap();
    rig.turn().unwrap();
    // Oculta hasta que se ensene.
    assert_eq!((rig.fake.surfaces.len(), rig.client.info(tip).unwrap().visible, rig.client.info(tip).unwrap().size), (1, false, (60, 30)));
    rig.draw(tip, (60, 30), Rect::new(0, 0, 60, 30), 0x77);
    rig.client.set_visible(tip, true).unwrap();
    rig.turn().unwrap();
    assert!(rig.fake.requests.contains(&Request::Popup { surface: 1, parent: 0, size: (60, 30), at: (10, 20) }));
    assert!(rig.fake.requests.contains(&Request::NoInput(1)));
    assert!(rig.fake.surfaces[1].mapped);
    rig.assert_screen(1, tip);
    assert_eq!(rig.events(), [Event::Redraw { window: tip }]);
    // Lo que no es de una ventana no se le pide.
    rig.client.set_title(tip, "x").unwrap();
    rig.client.set_maximized(tip, true).unwrap();
    rig.client.set_fullscreen(tip, true).unwrap();
    rig.turn().unwrap();
    assert_eq!(asked(&rig, |r| matches!(r, Request::Maximize | Request::Fullscreen)), 0);

    // Moverla la crea de nuevo, con lo que tenia pintado.
    rig.client.place_popup(tip, Rect::new(500, -100, 60, 30)).unwrap();
    rig.turn().unwrap();
    assert!(rig.fake.requests.contains(&Request::DestroyPopup(1)));
    // Fuera de la duena se queda tocandola.
    assert!(rig.fake.requests.contains(&Request::Popup { surface: 2, parent: 0, size: (60, 30), at: (320, -30) }));
    assert!(rig.fake.surfaces[2].mapped);
    rig.assert_screen(2, tip);

    rig.client.set_visible(tip, false).unwrap();
    rig.turn().unwrap();
    assert!(rig.fake.surfaces[2].gone);
    rig.client.set_visible(tip, true).unwrap();
    rig.turn().unwrap();
    assert!(rig.fake.surfaces[3].mapped);
    rig.assert_screen(3, tip);

    // El compositor la puede cerrar.
    rig.fake.popup_done(3);
    rig.turn().unwrap();
    assert!(!rig.client.info(tip).unwrap().visible && rig.fake.surfaces[3].gone);
    rig.client.destroy_window(tip).unwrap();
    rig.turn().unwrap();
    assert_eq!(rig.client.info(tip), None);
    rig.assert_clean();
}

#[test]
fn a_popup_that_takes_input_reports_it_and_goes_before_its_window() {
    let mut rig = rig(&SCALING);
    let window = shown(&mut rig, 320, 200);
    let menu = rig.client.create_popup(window, Rect::new(10, 20, 100, 100), true).unwrap();
    rig.client.set_visible(menu, true).unwrap();
    rig.turn().unwrap();
    paint(&mut rig, menu);
    let nested = rig.client.create_popup(menu, Rect::new(1, 1, 20, 20), true).unwrap();
    rig.client.set_visible(nested, true).unwrap();
    paint(&mut rig, nested);
    assert!(rig.fake.surfaces[2].mapped && !rig.fake.requests.iter().any(|r| matches!(r, Request::NoInput(_))));
    // Sus bordes no redimensionan.
    rig.fake.pointer_enter(1, 0, 0);
    assert_eq!(rig.events(), [Event::Motion { window: menu, x: 0, y: 0, area: Area::Client }]);
    rig.fake.button(0x110, true, 1);
    assert!(matches!(rig.events()[..], [Event::Button { window: id, .. }] if id == menu));

    // Ocultar la duena quita primero la de mas arriba, y el puntero sale.
    rig.client.set_visible(window, false).unwrap();
    assert_eq!(rig.events(), [Event::Leave { window: menu }]);
    let gone: Vec<usize> = rig.fake.requests.iter().filter_map(|r| if let Request::DestroyPopup(i) = r { Some(*i) } else { None }).collect();
    assert_eq!(gone, [2, 1]);
    assert!(!rig.client.info(menu).unwrap().visible);
    // Sin la duena a la vista no se puede ensenar; con ella, si.
    rig.client.set_visible(menu, true).unwrap();
    rig.turn().unwrap();
    assert_eq!(rig.fake.surfaces.len(), 3);
    rig.client.set_visible(window, true).unwrap();
    rig.turn().unwrap();
    paint(&mut rig, window);
    assert_eq!(rig.fake.surfaces.len(), 4);
    assert!(rig.fake.surfaces[3].mapped);

    rig.client.destroy_window(window).unwrap();
    rig.turn().unwrap();
    assert!(rig.fake.surfaces.iter().all(|s| s.gone));
    // Las huerfanas ya no hacen nada.
    rig.client.set_visible(menu, false).unwrap();
    rig.client.set_visible(menu, true).unwrap();
    rig.client.destroy_window(nested).unwrap();
    rig.client.destroy_window(menu).unwrap();
    assert!(rig.client.create_popup(menu, Rect::new(0, 0, 1, 1), true).is_err());
    rig.turn().unwrap();
    rig.assert_clean();
}

#[test]
fn popups_are_not_stacked_without_end() {
    let mut rig = Rig::new();
    let mut top = shown(&mut rig, 100, 100);
    for _ in 0..8 {
        top = rig.client.create_popup(top, Rect::new(0, 0, 5, 5), true).unwrap();
    }
    assert!(rig.client.create_popup(top, Rect::new(0, 0, 5, 5), true).is_err());
}

fn cursors(rig: &Rig) -> Vec<Request> {
    rig.fake.requests.iter().filter(|r| matches!(r, Request::SetCursor { .. } | Request::SetShape { .. })).cloned().collect()
}

#[test]
fn the_cursor_shape_is_set_on_every_entry_and_over_the_borders() {
    let mut rig = rig(&["wp_cursor_shape_manager_v1"]);
    let window = shown(&mut rig, 320, 200);
    rig.client.set_cursor(window, Shape::Text).unwrap();
    rig.turn().unwrap();
    assert_eq!(cursors(&rig), []);
    rig.fake.pointer_enter(0, 100, 100);
    rig.events();
    rig.fake.motion(101, 100);
    rig.fake.motion(319, 199);
    rig.fake.motion(0, 100);
    rig.fake.motion(100, 100);
    rig.events();
    let shapes: Vec<u32> = cursors(&rig).iter().filter_map(|r| if let Request::SetShape { shape, .. } = r { Some(*shape) } else { None }).collect();
    assert_eq!(shapes, [9, 23, 25, 9]);
    rig.client.set_cursor(window, Shape::Hidden).unwrap();
    rig.turn().unwrap();
    assert!(matches!(cursors(&rig).last(), Some(Request::SetCursor { surface: None, .. })));
    // Al volver a entrar hay que ponerla otra vez, con la serie nueva.
    rig.client.set_cursor(window, Shape::Pointer).unwrap();
    rig.turn().unwrap();
    let before = cursors(&rig).len();
    rig.fake.pointer_leave(0);
    rig.fake.pointer_enter(0, 100, 100);
    rig.events();
    let after = cursors(&rig);
    assert_eq!(after.len(), before + 1);
    let serial = |r: &Request| if let Request::SetShape { serial, shape: 4 } = r { *serial } else { 0 };
    assert!(serial(&after[before]) > serial(&after[before - 1]), "{after:?}");
    rig.assert_clean();
}

#[test]
fn without_the_shape_protocol_the_theme_gives_an_image() {
    let mut rig = rig(&SCALING);
    rig.client.platform.theme = true;
    let window = shown(&mut rig, 320, 200);
    rig.fake.pointer_enter(0, 100, 100);
    rig.events();
    assert_eq!(rig.client.platform.asked, [("default".to_string(), 120)]);
    let surface = rig.fake.surfaces.len() - 1;
    assert!(matches!(cursors(&rig)[..], [Request::SetCursor { surface: Some(s), hot: (12, 2), .. }] if s == surface));
    assert_eq!((rig.fake.surfaces[surface].size, rig.fake.surfaces[surface].buffer_scale), ((24, 24), 1));
    assert!(rig.fake.pixels(surface).iter().all(|&b| b == 0x7F));
    // A otra escala, otra imagen, que ocupa lo mismo: la entera de encima y sin `viewport`.
    rig.fake.preferred_scale(0, 180);
    rig.events();
    assert_eq!(rig.client.platform.asked.last(), Some(&("default".to_string(), 240)));
    assert_eq!((rig.fake.surfaces[surface].size, rig.fake.surfaces[surface].buffer_scale), ((48, 48), 2));
    assert_eq!(rig.fake.surfaces[surface].destination, None);
    assert!(matches!(cursors(&rig).last(), Some(Request::SetCursor { hot: (12, 1), .. })));
    // Si el tema no la tiene mas grande, se ensena a su tamano.
    rig.client.platform.small = true;
    rig.client.set_cursor(window, Shape::Help).unwrap();
    rig.turn().unwrap();
    assert_eq!((rig.fake.surfaces[surface].size, rig.fake.surfaces[surface].buffer_scale), ((24, 24), 1));
    // Cada imagen se sube una vez.
    let pools = rig.client.platform.pools;
    for shape in [Shape::Text, Shape::Default, Shape::Text] {
        rig.client.set_cursor(window, shape).unwrap();
        rig.turn().unwrap();
    }
    assert_eq!(rig.client.platform.pools, pools + 1);
    rig.assert_clean();
}

#[test]
fn without_a_theme_the_pointer_is_left_alone_and_asked_once() {
    let mut rig = Rig::new();
    let window = shown(&mut rig, 320, 200);
    rig.fake.pointer_enter(0, 100, 100);
    rig.events();
    for _ in 0..3 {
        rig.client.set_cursor(window, Shape::Text).unwrap();
        rig.client.set_cursor(window, Shape::Default).unwrap();
    }
    rig.turn().unwrap();
    assert_eq!((cursors(&rig), rig.client.platform.asked.len()), (vec![], 2));
    rig.assert_clean();
}

#[test]
fn new_events_of_broken_shapes_are_refused() {
    let cases: [(&str, u16, &[Arg<'_>]); 4] = [("fraction", 0, &[]), ("fraction", 1, &[Arg::Uint(1)]), ("popup", 3, &[]), ("popup", 0, &[Arg::Int(1)])];
    for (which, opcode, args) in cases {
        let mut rig = rig(&SCALING);
        let window = shown(&mut rig, 64, 48);
        let popup = rig.client.create_popup(window, Rect::new(0, 0, 8, 8), true).unwrap();
        rig.client.set_visible(popup, true).unwrap();
        rig.turn().unwrap();
        let object = if which == "popup" { rig.fake.popup_of(1) } else { rig.fake.fraction_of(0) };
        rig.fake.send(object, opcode, args);
        assert!(rig.turn().is_err(), "{which} {opcode}");
    }
}

#[test]
fn mutated_conversations_about_screens_and_popups_never_panic() {
    let mut state = 0x6A09_E667_F3BC_C908u64;
    let mut below = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n.max(1) as u64) as usize
    };
    let mut broken = 0;
    for _ in 0..3000 {
        let mut rig = rig(&["wp_viewporter", "wp_fractional_scale_manager_v1", "wp_cursor_shape_manager_v1"]);
        let window = shown(&mut rig, 64, 48);
        let popup = rig.client.create_popup(window, Rect::new(3, 3, 20, 10), true).unwrap();
        rig.client.set_visible(popup, true).unwrap();
        rig.turn().unwrap();
        rig.fake.preferred_scale(0, 180);
        rig.fake.preferred_buffer_scale(0, 2);
        rig.fake.surface_output(0, 0, true);
        rig.fake.output(0, 2, 1, (800, 600));
        rig.fake.configure(0, 90, 70, &[STATE_SUSPENDED, STATE_FULLSCREEN, STATE_ACTIVATED]);
        rig.fake.configure(1, 20, 10, &[]);
        rig.fake.pointer_enter(1, 2, 2);
        rig.fake.popup_done(1);
        let (mut bytes, fds) = rig.fake.take_output();
        for _ in 0..1 + below(3) {
            let at = below(bytes.len());
            match below(4) {
                0 => bytes[at] ^= 1 << below(8),
                1 => {
                    let word = [[0; 4], [0xFF; 4], [1, 0, 0, 0]][below(3)];
                    let at = (at & !3).min(bytes.len().saturating_sub(4));
                    bytes.iter_mut().skip(at).zip(word).for_each(|(b, w)| *b = w);
                }
                2 => drop(bytes.drain(at..(at + 4 + below(16)).min(bytes.len()))),
                _ => bytes.truncate(at + 1),
            }
        }
        if rig.client.receive(&bytes, fds).is_err() {
            broken += 1;
            continue;
        }
        while rig.client.poll_event().is_some() {}
        if let Some((w, h)) = rig.client.info(window).map(|i| i.size)
            && let Ok(canvas) = rig.client.take_canvas(window, w.min(200), h.min(200))
        {
            let _ = rig.client.commit_canvas(window, canvas, w.min(200), h.min(200), None);
        }
        let _ = rig.client.set_cursor(popup, Shape::Text);
        let _ = rig.client.destroy_window(window);
        assert!(rig.client.object_count() < 64);
    }
    assert!(broken > 200, "{broken}");
}

// ----- Xcursor -----

/// Un archivo con una imagen de cada tamano nominal, de lado `nominal` y el punto en (1, 2).
fn theme_file(sizes: &[u32]) -> Vec<u8> {
    let mut out = b"Xcur".to_vec();
    let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    [16, 0x1_0000, sizes.len() as u32].iter().for_each(|&v| word(&mut out, v));
    let mut at = 16 + 12 * sizes.len() as u32;
    for &size in sizes {
        [0xFFFD_0002, size, at].iter().for_each(|&v| word(&mut out, v));
        at += 36 + size * size * 4;
    }
    for &size in sizes {
        [36, 0xFFFD_0002, size, 1, size, size, 1, 2, 0].iter().for_each(|&v| word(&mut out, v));
        out.extend(std::iter::repeat_n(size as u8, (size * size * 4) as usize));
    }
    out
}

#[test]
fn a_cursor_file_gives_the_image_closest_to_the_size_asked() {
    let file = theme_file(&[24, 32, 48]);
    for (wanted, nominal) in [(1, 24), (27, 24), (29, 32), (40, 32), (41, 48), (500, 48)] {
        let image = xcursor::parse(&file, wanted).unwrap();
        assert_eq!((image.nominal, image.width, image.height, image.hot_x, image.hot_y), (nominal, nominal, nominal, 1, 2), "{wanted}");
        assert_eq!(image.pixels, vec![nominal as u8; (nominal * nominal * 4) as usize]);
    }
    assert!(xcursor::parse(&theme_file(&[MAX_CURSOR_SIDE]), 24).is_some());
    assert!(xcursor::parse(&theme_file(&[MAX_CURSOR_SIDE + 1]), 24).is_none());
}

#[test]
fn broken_cursor_files_give_nothing_and_never_panic() {
    let file = theme_file(&[4, 8]);
    for end in 0..file.len() {
        let _ = xcursor::parse(&file[..end], 8);
    }
    assert!(xcursor::parse(&file[..file.len() - 1], 8).is_none());
    assert!(xcursor::parse(&[], 8).is_none());
    let with = |at: usize, value: u32| {
        let mut broken = theme_file(&[8]);
        broken[at..at + 4].copy_from_slice(&value.to_le_bytes());
        xcursor::parse(&broken, 8)
    };
    // El punto puede estar en el borde, no mas alla.
    assert!(with(52, 8).is_some() && with(56, 8).is_some());
    // Un lado de mas no vale aunque sus pixeles esten.
    let mut tall = theme_file(&[8]);
    tall[48..52].copy_from_slice(&(MAX_CURSOR_SIDE + 1).to_le_bytes());
    tall.resize(tall.len() + 8 * MAX_CURSOR_SIDE as usize * 4, 0);
    assert!(xcursor::parse(&tall, 8).is_none());
    // Un tamano nominal de cero no vale.
    let mut unnamed = theme_file(&[8]);
    [20, 36].iter().for_each(|&at| unnamed[at..at + 4].fill(0));
    assert!(xcursor::parse(&unnamed, 8).is_none());
    // Magia, cabecera, numero de entradas, posicion, longitud, tipo, subtipo, lados y punto.
    for (at, value) in
        [(48, 0), (0, 0), (4, u32::MAX), (12, 0), (24, u32::MAX), (28, 8), (28, u32::MAX), (32, 1), (36, 9), (44, 0), (48, u32::MAX), (52, 9), (56, 9)]
    {
        assert_eq!(with(at, value), None, "{at} {value}");
    }
    // Un indice que dice tener mas de lo que hay.
    assert_eq!(with(12, u32::MAX), None);
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    for _ in 0..20_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let mut broken = file.clone();
        let at = (state % broken.len() as u64) as usize & !3;
        broken[at..at + 4].copy_from_slice(&((state >> 32) as u32 >> (state % 32)).to_le_bytes());
        if let Some(image) = xcursor::parse(&broken, 8) {
            assert_eq!(image.pixels.len(), (image.width * image.height * 4) as usize);
        }
    }
}

#[test]
fn themes_are_searched_by_name_with_their_parents() {
    let files: HashMap<String, Vec<u8>> = [
        ("/casa/.icons/mio/index.theme", b"[Icon Theme]\nName=x\nInherits = base, otro\n".to_vec()),
        ("/usr/share/icons/base/index.theme", b"[Icon Theme]\nInherits=mio,../fuera\n".to_vec()),
        ("/usr/share/icons/base/cursors/xterm", theme_file(&[24, 48])),
        ("/usr/share/icons/otro/cursors/text", theme_file(&[64])),
        ("/usr/share/icons/default/cursors/left_ptr", theme_file(&[24])),
    ]
    .into_iter()
    .map(|(path, data)| (path.to_string(), data))
    .collect();
    let find = |env: &[(&str, &str)], names: &[&str], scale| {
        let env: HashMap<&str, &str> = env.iter().copied().collect();
        xcursor::load(names, scale, &|n| env.get(n).map(|v| v.to_string()), &mut |p| files.get(p).cloned()).map(|i| (i.nominal, i.base))
    };
    let mine = [("HOME", "/casa"), ("XCURSOR_THEME", "mio")];
    // El primero que lo tenga, en el orden de herencia; el ciclo no se sigue.
    assert_eq!(find(&mine, &["text", "xterm"], 120), Some((24, 24)));
    assert_eq!(find(&mine, &["text", "xterm"], 240), Some((48, 24)));
    assert_eq!(find(&mine, &["text"], 120), Some((64, 24)));
    assert_eq!(find(&mine, &["nada"], 120), None);
    assert_eq!(find(&[("XCURSOR_SIZE", "48")], &["default", "left_ptr"], 120), Some((24, 48)));
    assert_eq!(find(&[("XCURSOR_PATH", "relativa:/nada")], &["left_ptr"], 120), None);
    assert_eq!(find(&[("XCURSOR_THEME", "../base")], &["xterm"], 120), None);
    assert_eq!(find(&[], &["../../base/cursors/xterm"], 120), None);
}

#[test]
fn theme_and_cursor_names_cannot_leave_their_folder_and_parents_are_counted() {
    let long = "n".repeat(128);
    let longer = "n".repeat(129);
    let mut seen = Vec::new();
    let names = ["", ".x", "a/b", "a\0", &longer, &long];
    xcursor::load(&names, 120, &|_| None, &mut |p| {
        seen.push(p.to_string());
        None
    });
    let asked: Vec<&str> = seen.iter().filter_map(|p| p.split_once("/cursors/").map(|c| c.1)).collect();
    assert!(!asked.is_empty() && asked.iter().all(|&n| n == long), "{asked:?}");

    // Los temas que se miran, con `parents` diciendo de quien hereda cada uno.
    let themes = |parents: &dyn Fn(&str) -> String| {
        let mut looked = Vec::new();
        let env = |name: &str| match name {
            "XCURSOR_PATH" => Some("/p".to_string()),
            "XCURSOR_THEME" => Some("0".to_string()),
            _ => None,
        };
        xcursor::load(&["text"], 120, &env, &mut |p| {
            let (theme, file) = p.strip_prefix("/p/")?.split_once('/')?;
            if file == "index.theme" {
                return Some(format!("Inherits={}", parents(theme)).into_bytes());
            }
            looked.push(theme.to_string());
            None
        });
        looked
    };
    // Un ciclo: cada tema, una vez. Una cadena sin fin: dieciseis.
    assert_eq!(themes(&|_| "0,1".into()), ["0", "1"]);
    assert_eq!(themes(&|t| (t.parse::<u32>().unwrap() + 1).to_string()).len(), 16);
}

#[test]
fn a_new_compositor_leaves_the_scale_to_the_surface_and_bounds_outputs() {
    let mut rig = Rig::cold();
    rig.turn().unwrap();
    let window = shown(&mut rig, 100, 100);
    rig.fake.output(0, 2, 0, (3840, 2160));
    rig.fake.surface_output(0, 0, true);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().scale, 120);

    // En uno antiguo, la del monitor vale hasta 16; una mayor no se atiende.
    let mut rig = Rig::cold();
    rig.fake.globals[0] = ("wl_compositor", 4);
    rig.fake.globals.push(("wl_output", 4));
    rig.turn().unwrap();
    let window = shown(&mut rig, 10, 10);
    rig.fake.surface_output(0, 0, true);
    for (scale, seen) in [(16, 1920), (17, 1920), (1, 120)] {
        rig.fake.output(0, scale, 0, (1920, 1080));
        rig.events();
        assert_eq!(rig.client.info(window).unwrap().scale, seen, "{scale}");
    }
    // Y deja de valer al salir de el.
    rig.fake.output(0, 2, 0, (1920, 1080));
    rig.fake.surface_output(0, 1, true);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().scale, 240);
    rig.fake.surface_output(0, 0, false);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().scale, 120);
}

#[test]
fn a_tiny_popup_is_not_empty_and_one_that_does_not_move_stays() {
    let mut rig = rig(&SCALING);
    let window = shown(&mut rig, 320, 200);
    rig.fake.preferred_scale(0, 480);
    rig.events();
    paint(&mut rig, window);
    let dot = rig.client.create_popup(window, Rect::new(8, 8, 1, 1), true).unwrap();
    rig.client.set_visible(dot, true).unwrap();
    rig.turn().unwrap();
    assert!(rig.fake.requests.contains(&Request::Popup { surface: 1, parent: 0, size: (1, 1), at: (2, 2) }));
    rig.client.place_popup(dot, Rect::new(8, 8, 1, 1)).unwrap();
    rig.turn().unwrap();
    assert_eq!(asked(&rig, |r| matches!(r, Request::DestroyPopup(_))), 0);
    // Justo fuera de la duena por abajo y por la derecha: el ancla se queda dentro.
    rig.client.place_popup(dot, Rect::new(1280, 800, 4, 4)).unwrap();
    rig.turn().unwrap();
    rig.assert_clean();
}

#[test]
fn the_size_to_go_back_to_and_empty_bounds() {
    let mut rig = Rig::new();
    let window = shown(&mut rig, 320, 200);
    for (width, height) in [(0, 0), (500, 0), (0, 500)] {
        rig.fake.bounds(0, width, height);
        rig.fake.configure(0, 0, 0, &[]);
        rig.events();
        assert_eq!(rig.client.info(window).unwrap().bounds, None, "{width} {height}");
    }
    rig.fake.configure(0, 500, 400, &[]);
    rig.fake.configure(0, 800, 600, &[STATE_MAXIMIZED]);
    rig.fake.configure(0, 0, 0, &[]);
    rig.events();
    assert_eq!(rig.client.info(window).unwrap().size, (500, 400));
}

#[test]
fn the_window_menu_is_asked_for_in_surface_units_at_any_scale() {
    for (factor, x, y) in [(120, 90, 30), (150, 72, 24), (180, 60, 20), (240, 45, 15)] {
        let mut rig = rig(&SCALING);
        let window = shown(&mut rig, 320, 200);
        rig.fake.preferred_scale(0, factor);
        rig.turn().unwrap();
        paint(&mut rig, window);
        rig.client.set_hit_test(window, HitTest { caption_height: 100, regions: Vec::new() });
        // El puntero llega en unidades de la superficie y la ventana lo cuenta en pixeles.
        rig.fake.pointer_enter(0, x, y);
        let serial = rig.fake.button(0x111, true, 1);
        rig.turn().unwrap();
        assert!(rig.fake.requests.contains(&Request::Menu { serial, x, y }), "escala {factor}: {:?}", rig.fake.requests.last());
    }
}

#[test]
fn whoever_uses_a_popup_learns_that_the_compositor_has_closed_it() {
    let mut rig = rig(&SCALING);
    let window = shown(&mut rig, 320, 200);
    let menu = rig.client.create_popup(window, Rect::new(10, 20, 100, 100), true).unwrap();
    rig.client.set_visible(menu, true).unwrap();
    rig.turn().unwrap();
    paint(&mut rig, menu);
    let nested = rig.client.create_popup(menu, Rect::new(1, 1, 20, 20), true).unwrap();
    rig.client.set_visible(nested, true).unwrap();
    paint(&mut rig, nested);
    // Una tercera sin ensenar: de esa no hay nada que contar.
    let quiet = rig.client.create_popup(menu, Rect::new(2, 2, 20, 20), true).unwrap();
    rig.events();

    // Cierra la de abajo: se van ella y la de encima, y se avisa de las dos, la de arriba primero.
    rig.fake.popup_done(1);
    let done: Vec<Event> = rig.events().into_iter().filter(|e| matches!(e, Event::PopupDone { .. })).collect();
    assert_eq!(done, [Event::PopupDone { window: nested }, Event::PopupDone { window: menu }]);
    for id in [menu, nested, quiet] {
        assert!(!rig.client.info(id).unwrap().visible, "{id}");
    }
    // Ocultarla quien la usa no es cerrarla el compositor.
    rig.client.set_visible(menu, true).unwrap();
    rig.turn().unwrap();
    rig.client.set_visible(menu, false).unwrap();
    assert!(!rig.events().iter().any(|e| matches!(e, Event::PopupDone { .. })));
    rig.assert_clean();
}

#[test]
fn showing_a_hidden_window_again_repeats_what_unmapping_forgot() {
    let mut rig = rig(&SCALING);
    let window = shown(&mut rig, 320, 200);
    rig.client.set_title(window, "antes").unwrap();
    rig.client.set_min_size(window, (30, 40)).unwrap();
    rig.client.set_visible(window, false).unwrap();
    rig.turn().unwrap();
    // Lo cambiado mientras esta oculta es lo que se repite.
    rig.client.set_title(window, "despues").unwrap();
    rig.turn().unwrap();
    rig.fake.requests.clear();
    rig.client.set_visible(window, true).unwrap();
    rig.turn().unwrap();
    let said: Vec<&Request> = rig.fake.requests.iter().filter(|r| matches!(r, Request::Title(_) | Request::AppId(_) | Request::MinSize(..))).collect();
    assert_eq!(said, [&Request::Title("despues".into()), &Request::AppId("sillar".into()), &Request::MinSize(30, 40)]);
    // Antes de confirmar el primer `configure`.
    let at = |wanted: fn(&Request) -> bool| rig.fake.requests.iter().position(wanted).unwrap();
    assert!(at(|r| matches!(r, Request::MinSize(..))) < at(|r| matches!(r, Request::Ack(_))));
    rig.assert_screen(0, window);
}
