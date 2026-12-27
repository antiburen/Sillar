use super::Rig;
use crate::fake::Request;
use crate::proto::toplevel::STATE_MAXIMIZED;
use crate::proto::{pointer, registry};
use crate::wire::Arg;
use crate::{Area, Button, Event, HitTest, Rect, edge};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;

/// Una ventana de 800x600 con barra de 40 pixeles y sus tres botones, pintada y con el puntero dentro.
fn framed() -> (Rig, u32) {
    let mut rig = Rig::new();
    let window = rig.window(800, 600);
    rig.turn().unwrap();
    rig.draw(window, (800, 600), Rect::new(0, 0, 800, 600), 1);
    let button = |x, area| (Rect::new(x, 0, 40, 40), area);
    let regions = vec![button(680, Area::Minimize), button(720, Area::Maximize), button(760, Area::Close), (Rect::new(0, 8, 200, 32), Area::Client)];
    rig.client.set_hit_test(window, HitTest { caption_height: 40, regions });
    rig.fake.pointer_enter(0, 400, 300);
    rig.events();
    rig.fake.requests.clear();
    (rig, window)
}

#[test]
fn motion_says_what_is_under_the_pointer() {
    let (mut rig, window) = framed();
    let mut at = |x, y| {
        rig.fake.motion(x, y);
        let events = rig.events();
        let [Event::Motion { window: w, x: ex, y: ey, area }] = events[..] else { panic!("{events:?}") };
        assert_eq!((w, ex, ey), (window, x, y));
        area
    };
    assert_eq!(at(100, 20), Area::Client);
    assert_eq!(at(500, 20), Area::Caption);
    assert_eq!(at(770, 20), Area::Close);
    assert_eq!(at(2, 300), Area::Border(edge::LEFT));
    // Arrastrando fuera de la ventana llegan coordenadas negativas.
    assert_eq!(at(-30, -5), Area::Border(edge::LEFT | edge::TOP));
    rig.fake.pointer_leave(0);
    assert_eq!(rig.events(), [Event::Leave { window }]);
}

#[test]
fn dragging_the_bar_moves_only_after_the_pointer_has_moved() {
    let (mut rig, window) = framed();
    rig.fake.motion(500, 20);
    let serial = rig.fake.button(LEFT, true, 1000);
    let events = rig.events();
    assert!(events.contains(&Event::Button { window, button: Button::Left, pressed: true, x: 500, y: 20, area: Area::Caption, clicks: 1 }));
    rig.fake.motion(503, 22);
    rig.turn().unwrap();
    assert_eq!(rig.fake.requests, []);
    rig.fake.motion(520, 30);
    rig.fake.motion(540, 40);
    rig.turn().unwrap();
    assert_eq!(rig.fake.requests, [Request::Move { serial }]);
}

#[test]
fn two_clicks_on_the_bar_maximize_and_two_more_restore() {
    let (mut rig, _) = framed();
    rig.fake.motion(500, 20);
    let click = |rig: &mut Rig, time| {
        rig.fake.button(LEFT, true, time);
        rig.fake.button(LEFT, false, time + 10);
        rig.turn().unwrap();
    };
    click(&mut rig, 1000);
    assert_eq!(rig.fake.requests, []);
    click(&mut rig, 1200);
    assert_eq!(rig.fake.requests, [Request::Maximize]);
    rig.fake.configure(0, 800, 600, &[STATE_MAXIMIZED]);
    rig.events();
    rig.fake.requests.clear();
    click(&mut rig, 5000);
    click(&mut rig, 5100);
    assert!(rig.fake.requests.contains(&Request::Unmaximize), "{:?}", rig.fake.requests);
}

#[test]
fn clicks_add_up_only_close_in_time_and_place_and_with_the_same_button() {
    let (mut rig, window) = framed();
    let mut press = |x, button, time| {
        rig.fake.motion(x, 300);
        rig.fake.button(button, true, time);
        rig.fake.button(button, false, time);
        let events = rig.events();
        let clicks = events.iter().find_map(|e| if let Event::Button { pressed: true, clicks, .. } = e { Some(*clicks) } else { None });
        assert!(events.iter().any(|e| matches!(e, Event::Button { pressed: false, window: w, .. } if *w == window)));
        clicks.unwrap()
    };
    // El tiempo del compositor da la vuelta.
    assert_eq!(press(100, LEFT, u32::MAX - 100), 1);
    assert_eq!(press(100, LEFT, 100), 2);
    assert_eq!(press(102, LEFT, 500), 3);
    assert_eq!(press(102, LEFT, 901), 1);
    assert_eq!(press(130, LEFT, 950), 1);
    assert_eq!(press(130, RIGHT, 960), 1);
    assert_eq!(press(130, LEFT, 970), 1);
}

#[test]
fn borders_resize_and_the_right_button_on_the_bar_opens_the_menu() {
    let (mut rig, _) = framed();
    rig.fake.motion(799, 599);
    let resize = rig.fake.button(LEFT, true, 1);
    rig.fake.button(LEFT, false, 2);
    rig.fake.motion(500, 20);
    let menu = rig.fake.button(RIGHT, true, 3);
    rig.turn().unwrap();
    assert_eq!(rig.fake.requests, [Request::Resize { serial: resize, edges: edge::BOTTOM | edge::RIGHT }, Request::Menu { serial: menu, x: 500, y: 20 }]);
}

#[test]
fn the_window_buttons_act_on_release_over_the_same_one() {
    let (mut rig, window) = framed();
    let mut press = |from, to| {
        rig.fake.motion(from, 20);
        rig.fake.button(LEFT, true, 1);
        rig.fake.motion(to, 20);
        rig.fake.button(LEFT, false, 2);
        let close = rig.events().contains(&Event::Close { window });
        (close, std::mem::take(&mut rig.fake.requests))
    };
    assert_eq!(press(700, 700), (false, vec![Request::Minimize]));
    assert_eq!(press(740, 740), (false, vec![Request::Maximize]));
    assert_eq!(press(780, 780), (true, vec![]));
    assert_eq!(press(780, 500), (false, vec![]));
    // Desde la barra es un arrastre, no un clic del boton de destino.
    let (close, asked) = press(500, 780);
    assert!(!close && matches!(asked[..], [Request::Move { .. }]), "{asked:?}");
}

#[test]
fn the_wheel_comes_in_notches_with_up_positive() {
    let (mut rig, window) = framed();
    let mut spin = |events: &[(u16, &[Arg<'_>])]| {
        for (opcode, args) in events {
            rig.fake.pointer_event(*opcode, args);
        }
        rig.fake.pointer_frame();
        rig.events()
    };
    let wheel = |dx, dy, precise| vec![Event::Wheel { window, x: 400, y: 300, dx, dy, precise }];
    let value = |axis, v: i32| [Arg::Uint(0), Arg::Uint(axis), Arg::Int(v * 256)];
    let steps = |axis, v| [Arg::Uint(axis), Arg::Int(v)];
    assert_eq!(spin(&[(pointer::AXIS_VALUE120, &steps(0, 120)), (pointer::AXIS, &value(0, 15))]), wheel(0.0, -1.0, false));
    assert_eq!(spin(&[(pointer::AXIS_VALUE120, &steps(0, -30)), (pointer::AXIS, &value(0, -4))]), wheel(0.0, 0.25, true));
    assert_eq!(spin(&[(pointer::AXIS_DISCRETE, &steps(1, 2)), (pointer::AXIS, &value(1, 30))]), wheel(2.0, 0.0, false));
    assert_eq!(spin(&[(pointer::AXIS, &value(0, 50)), (pointer::AXIS, &value(1, -50))]), wheel(-0.5, -0.5, true));
    assert_eq!(spin(&[(pointer::AXIS_STOP, &[Arg::Uint(0), Arg::Uint(0)])]), []);
}

#[test]
fn keys_reach_the_focused_window_with_the_map_and_the_modifiers() {
    let (mut rig, window) = framed();
    rig.fake.keymap(1, b"xkb_keymap {};\0", 15);
    rig.fake.repeat_info(33, 500);
    rig.fake.key(30, true);
    assert_eq!(rig.events(), [Event::Keymap(b"xkb_keymap {};\0".to_vec()), Event::RepeatInfo { rate: 33, delay: 500 }]);
    rig.fake.key_enter(0);
    rig.fake.modifiers(1, 0, 2, 1);
    rig.fake.key(30, true);
    rig.fake.key(30, false);
    rig.fake.key_leave(0);
    let expected = [
        Event::Focus { window, focused: true },
        Event::Modifiers { depressed: 1, latched: 0, locked: 2, group: 1 },
        Event::Key { window, code: 30, pressed: true },
        Event::Key { window, code: 30, pressed: false },
        Event::Focus { window, focused: false },
    ];
    assert_eq!(rig.events(), expected);
    // Un formato que no se entiende se deja pasar, recogiendo su descriptor.
    rig.fake.keymap(0, b"", 0);
    rig.fake.keymap(1, b"ok\0", 3);
    assert_eq!(rig.events(), [Event::Keymap(b"ok\0".to_vec())]);
    rig.assert_clean();
}

#[test]
fn losing_the_devices_or_the_whole_seat_lets_go_of_them() {
    let (mut rig, window) = framed();
    rig.fake.key_enter(0);
    rig.events();
    let base = rig.client.object_count();
    let seat = rig.fake.seat();
    rig.fake.send(seat, 0, &[Arg::Uint(0)]);
    assert_eq!(rig.events(), [Event::Leave { window }, Event::Focus { window, focused: false }]);
    assert_eq!(rig.client.object_count(), base - 2);
    rig.fake.send(seat, 0, &[Arg::Uint(3)]);
    rig.turn().unwrap();
    assert_eq!(rig.client.object_count(), base);
    rig.fake.send(2, registry::GLOBAL_REMOVE, &[Arg::Uint(4)]);
    rig.fake.send(2, registry::GLOBAL_REMOVE, &[Arg::Uint(5)]);
    rig.turn().unwrap();
    assert!(rig.client.output_of(window).is_none());
    // Vuelve a enchufarse.
    rig.fake.globals.push(("wl_output", 4));
    rig.fake.send(2, registry::GLOBAL, &[Arg::Uint(6), Arg::Str("wl_output"), Arg::Uint(4)]);
    rig.turn().unwrap();
    assert_eq!(rig.client.output_of(window).unwrap().size, (1920, 1080));
    rig.assert_clean();
}
