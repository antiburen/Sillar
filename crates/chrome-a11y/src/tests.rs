use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use sillar_a11y::{ActionSink, Changes, NodeRef};

use super::*;

/// Lo que habria hecho el sistema.
#[derive(Default)]
struct Calls {
    /// Nodos nuevos y cambiados de cada envio.
    updates: Vec<(usize, usize)>,
    announced: Vec<String>,
    invoked: Vec<NodeRef>,
    sink: Option<ActionSink>,
    /// Si hay quien pregunta, y lo que se pidio al dormir.
    heard: bool,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Calls>>);

impl Fake {
    fn calls(&self) -> std::sync::MutexGuard<'_, Calls> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Platform for Fake {
    fn update(&mut self, _: &TabTree, _: DocKey, changes: &Changes) {
        self.calls().updates.push((changes.added.len(), changes.updated.len()));
    }
    fn focus(&mut self, _: &TabTree, _: Option<NodeRef>) {}
    fn invoked(&mut self, node: NodeRef) {
        self.calls().invoked.push(node);
    }
    fn announce(&mut self, a: &Announcement) {
        self.calls().announced.push(a.text.to_string());
    }
    fn set_actions(&mut self, sink: ActionSink) {
        self.calls().sink = Some(sink);
    }
    fn close(&mut self) {}
    fn heard(&mut self) -> bool {
        self.calls().heard
    }
    fn sleep(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.calls().wake = Some(wake);
    }
}

fn open(role: Role, name: &str) -> Seen<u32> {
    Seen::Open { look: Look::new(role, name), target: None }
}

fn zone(rect: [f32; 4], target: u32, look: Look) -> Seen<u32> {
    Seen::Zone { rect, target: Some(target), look: Some(look) }
}

fn text(rect: [f32; 4], text: &str) -> Seen<u32> {
    Seen::Text { rect, text: text.into() }
}

fn tab(x: f32, target: u32, name: &str, order: u32) -> Seen<u32> {
    let mut look = Look::new(Role::Tab, name).id(u64::from(target));
    (look.holds, look.order) = (true, order);
    zone([x, 0.0, 100.0, 30.0], target, look)
}

/// Dos pestanas pintadas la segunda primero, un boton que no se puede usar y un dialogo con un
/// campo secreto.
fn window(second: &str) -> Vec<Seen<u32>> {
    vec![
        open(Role::TabList, "Tabs"),
        tab(100.0, 2, second, 1),
        zone([180.0, 5.0, 16.0, 16.0], 3, Look::new(Role::Button, "Close tab").id(3)),
        tab(0.0, 1, "One", 0),
        text([10.0, 5.0, 60.0, 20.0], "One, as painted"),
        Seen::Close,
        zone([0.0, 40.0, 30.0, 30.0], 4, Look::new(Role::Button, "Back").state(States::DISABLED)),
        open(Role::Dialog, ""),
        Seen::Zone { rect: [0.0, 80.0, 400.0, 400.0], target: Some(9), look: None },
        text([20.0, 90.0, 200.0, 20.0], "Sign in to example.test"),
        text([20.0, 130.0, 100.0, 20.0], "Password"),
        text([25.0, 160.0, 100.0, 20.0], "\u{2022}\u{2022}\u{2022}"),
        zone([20.0, 155.0, 200.0, 30.0], 5, Look { secret: Some(3), ..Look::new(Role::PasswordInput, "Password") }),
        text([30.0, 210.0, 60.0, 20.0], "Sign in"),
        zone([20.0, 200.0, 90.0, 34.0], 6, Look::new(Role::Button, "")),
        Seen::Close,
    ]
}

fn root() -> Look {
    Look { bounds: Some([0.0, 0.0, 800.0, 600.0]), ..Look::new(Role::Document, "Sillar") }
}

fn reader() -> (Reader<u32>, Fake, Arc<AtomicUsize>) {
    let fake = Fake::default();
    let woken = Arc::new(AtomicUsize::new(0));
    let count = woken.clone();
    let wake = Arc::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let mut r = Reader::with(Box::new(fake.clone()), Arc::default(), wake);
    r.force();
    (r, fake, woken)
}

#[test]
fn what_is_painted_becomes_a_tree() {
    let (mut r, ..) = reader();
    r.show(root(), window("Two"), Some(&5), 1.0, 0);
    let dump = r.dump();
    let want = r#"document "Sillar"
  tablist "Tabs"
    tab "One" focusable
    tab "Two" focusable
      button "Close tab" focusable
  button "Back" disabled
  dialog "Sign in to example.test"
    text "Sign in to example.test"
    text "Password"
    html-input-password "Password" focusable secret(3) focused
    button "Sign in" focusable
"#;
    let lines: Vec<&str> = dump.lines().collect();
    let want: Vec<String> = want.replace("html-input-password", Role::PasswordInput.name()).lines().map(str::to_string).collect();
    assert_eq!(lines, want, "{dump}");
}

#[test]
fn only_what_changes_is_sent_and_nothing_is_rebuilt_for_the_same_painting() {
    let (mut r, fake, _) = reader();
    r.show(root(), window("Two"), None, 1.0, 0);
    let nodes = r.sent.len();
    assert_eq!(fake.calls().updates, [(nodes, 0)]);
    for _ in 0..100 {
        r.show(root(), window("Two"), None, 1.0, 16);
    }
    assert_eq!((r.builds(), fake.calls().updates.len()), (1, 1));
    r.show(root(), window("Renamed"), None, 1.0, 32);
    // El nombre cambia en la misma pestana: un nodo cambiado y ninguno nuevo.
    assert_eq!(fake.calls().updates.last(), Some(&(0, 1)));
}

#[test]
fn a_request_reaches_only_a_zone_that_is_still_there_and_usable() {
    let (mut r, fake, woken) = reader();
    r.show(root(), window("Two"), None, 1.0, 0);
    assert!(r.ask("button \"Close tab\"", Action::Press));
    assert!(r.ask("button \"Back\"", Action::Press));
    let asked = r.take();
    assert_eq!(asked.len(), 2);
    assert_eq!(r.target(asked[0].0), Some((3, [180.0, 5.0, 16.0, 16.0])));
    assert_eq!(r.target(asked[1].0), None, "disabled");
    r.invoked(asked[0].0);
    assert_eq!(fake.calls().invoked, [asked[0].0]);
    // Por el canal del sistema: se encola y despierta, con tope.
    {
        let calls = fake.calls();
        let sink = calls.sink.as_ref().expect("sink");
        for _ in 0..200 {
            sink(ActionRequest { target: asked[0].0, action: Action::Press });
        }
    }
    assert_eq!(woken.load(Ordering::Relaxed), 200);
    assert_eq!(r.take().len(), MAX_QUEUED);
    // La pestana se cierra: la peticion ya no tiene donde caer.
    r.show(root(), vec![open(Role::TabList, "Tabs"), tab(0.0, 1, "One", 0), Seen::Close], None, 1.0, 16);
    assert_eq!(r.target(asked[0].0), None);
}

#[test]
fn news_are_said_once_and_not_the_ones_from_before() {
    let (mut r, fake, _) = reader();
    let asks = |id: u64, what: &str| {
        let mut group = Look::new(Role::AlertDialog, "").id(id);
        group.announce = true;
        vec![
            Seen::Open { look: group, target: None::<u32> },
            text([0.0, 0.0, 9.0, 9.0], "example.test wants to"),
            text([0.0, 10.0, 9.0, 9.0], what),
            Seen::Close,
        ]
    };
    // Lo que ya estaba al empezar a preguntar no es una noticia.
    r.show(root(), asks(7, "Know your location"), None, 1.0, 0);
    r.show(root(), asks(7, "Know your location"), None, 1.0, 1);
    assert!(fake.calls().announced.is_empty());
    r.show(root(), asks(8, "Use your camera"), None, 1.0, 2);
    assert_eq!(fake.calls().announced, ["example.test wants to. Use your camera"]);
}

/// Dos filas con un boton igual, cada uno con la identidad de su fila.
fn rows(rows: &[u64]) -> Vec<Seen<u32>> {
    rows.iter().enumerate().map(|(i, &id)| zone([0.0, 40.0 * i as f32, 30.0, 30.0], i as u32, Look::new(Role::Button, "Remove").id(id))).collect()
}

#[test]
fn a_node_kept_for_a_row_that_is_gone_reaches_nothing() {
    let (mut r, ..) = reader();
    r.show(root(), rows(&[10, 11, 12]), None, 1.0, 0);
    assert!(r.ask_line("apuntar button \"Remove\" #2"));
    assert!(r.ask_line("apuntado"));
    let kept = r.take()[0].0;
    assert_eq!(r.target(kept).map(|t| t.0), Some(1));
    // Cambia de puesto: sigue siendo su fila.
    r.show(root(), rows(&[11, 12]), None, 1.0, 1);
    assert_eq!(r.target(kept).map(|t| t.0), Some(0));
    r.show(root(), rows(&[10, 12]), None, 1.0, 2);
    assert_eq!(r.target(kept), None);
    // Ni vuelve a ser otra al reaparecer.
    r.show(root(), rows(&[10, 11, 12]), None, 1.0, 3);
    assert_eq!(r.target(kept), None);
}

#[test]
fn listening_ends_when_nobody_asks_for_a_while() {
    let (mut r, fake, woken) = reader();
    r.forced = false;
    r.inbox.asked.store(true, Ordering::Release);
    assert!(r.listening() && r.just_asked());
    r.show(root(), rows(&[10, 11]), None, 1.0, 0);
    assert!(r.ask_line("apuntar button \"Remove\""));
    assert!(r.ask_line("apuntado"));
    let old = r.take()[0].0;
    // Mientras se pregunte, sigue.
    fake.calls().heard = true;
    r.tick(0);
    r.tick(10 * IDLE_MS);
    assert!(r.listening());
    fake.calls().heard = false;
    r.tick(11 * IDLE_MS - 1);
    assert!(r.listening());
    r.tick(11 * IDLE_MS);
    assert!(!r.listening());
    assert!(r.sent.is_empty() && r.tree.main_root().is_none() && r.target(old).is_none());
    // La siguiente pregunta despierta, y el arbol nuevo no reusa los nodos de antes.
    let before = woken.load(Ordering::Relaxed);
    let wake = fake.calls().wake.clone().expect("wake");
    wake();
    assert_eq!(woken.load(Ordering::Relaxed), before + 1);
    assert!(r.listening() && r.just_asked());
    r.show(root(), rows(&[10, 11]), None, 1.0, 11 * IDLE_MS + 1);
    assert_eq!(fake.calls().updates.last(), Some(&(3, 0)));
    assert_eq!(r.target(old), None);
}

#[test]
fn what_is_too_long_to_write_is_not_taken() {
    let (mut r, fake, _) = reader();
    r.show(root(), rows(&[10]), None, 1.0, 0);
    assert!(r.ask("button \"Remove\"", Action::Press));
    let target = r.take()[0].0;
    let calls = fake.calls();
    let sink = calls.sink.as_ref().expect("sink");
    for len in [MAX_SET_VALUE, MAX_SET_VALUE + 1] {
        sink(ActionRequest { target, action: Action::SetValue("a".repeat(len).into()) });
    }
    let taken = r.take();
    assert!(matches!(&taken[..], [(_, Action::SetValue(v))] if v.len() == MAX_SET_VALUE), "{}", taken.len());
}

#[test]
fn the_view_moves_only_to_show_what_can_be_shown() {
    let view = [0.0, 100.0, 400.0, 500.0];
    // Debajo y encima: a medio camino.
    assert_eq!(reveal(0.0, [10.0, 900.0, 80.0, 30.0], view), Some(550.0));
    assert_eq!(reveal(550.0, [10.0, -200.0, 80.0, 30.0], view), Some(0.0));
    assert_eq!(reveal(0.0, [10.0, 120.0, 80.0, 30.0], view), None);
    // Fuera a lo ancho: desplazar no lo trae, asi que no se vuelve a pintar sin fin.
    assert_eq!(reveal(200.0, [900.0, 300.0, 80.0, 30.0], view), None);
    // Mas alto que la vista, o sin poder subir mas.
    assert_eq!(reveal(300.0, [10.0, 0.0, 80.0, 900.0], view), None);
    assert_eq!(reveal(0.0, [10.0, 50.0, 80.0, 30.0], view), None);
}

#[test]
fn the_keyboard_follows_its_row_not_its_place() {
    let at = |rows: &[u64], keep| follow(7, 3, rows.iter().copied(), keep);
    // Cambio de puesto.
    assert_eq!(at(&[7, 1, 2, 3], false), Some(0));
    // Dos iguales (la misma direccion dos veces): se queda en el suyo, sin saltar al primero.
    assert_eq!(at(&[1, 7, 2, 7], false), Some(3));
    assert_eq!(at(&[1, 2, 3, 4], false), None);
    assert_eq!(at(&[1, 2, 3, 4], true), Some(3));
}

#[test]
fn identities_are_only_worked_out_when_the_place_changed() {
    let asked = std::cell::Cell::new(0);
    let row = |r: &u64| {
        asked.set(asked.get() + 1);
        *r
    };
    assert_eq!(follow_item(&7, 1, &[5, 7, 9], true, row, false), Some(1));
    assert_eq!(asked.get(), 0);
    // Otra cosa en su puesto, o algo que con `==` no basta: se busca.
    assert_eq!(follow_item(&7, 1, &[5, 9, 7], true, row, false), Some(2));
    assert!(asked.get() > 0);
    asked.set(0);
    assert_eq!(follow_item(&7, 1, &[5, 7, 9], false, row, false), Some(1));
    assert!(asked.get() > 0);
}

#[test]
fn the_view_follows_the_focus_only_when_it_changes() {
    let mut r: Reader<u32> = Reader::detached();
    assert!(r.focus_moved(Some(1)));
    assert!(!r.focus_moved(Some(1)) && !r.focus_moved(Some(1)));
    assert!(r.focus_moved(Some(2)));
    assert!(!r.focus_moved(None));
    assert!(r.focus_moved(Some(2)));
}

#[test]
fn nothing_is_built_until_somebody_asks() {
    let mut r: Reader<u32> = Reader::detached();
    assert!(!r.listening() && !r.just_asked());
    r.inbox.asked.store(true, Ordering::Release);
    assert!(r.listening() && r.just_asked() && !r.just_asked());
    assert_eq!(r.builds(), 0);
}

#[test]
fn a_flood_of_zones_and_long_texts_stays_bounded() {
    let (mut r, ..) = reader();
    let long = "ñ".repeat(3000);
    let mut seen = vec![text([0.0, 0.0, 1.0, 1.0], &long)];
    seen.extend((0..20_000).map(|i| zone([i as f32, 0.0, 1.0, 1.0], i, Look::new(Role::Button, long.clone()))));
    r.show(root(), seen, None, f32::NAN.max(1.0), 0);
    assert!(r.sent.len() <= 6001, "{}", r.sent.len());
    assert!(r.tree.bytes() < 32 << 20, "{}", r.tree.bytes());
}

#[test]
fn what_scrolls_out_of_its_area_has_no_box_but_can_still_be_reached() {
    let (mut r, ..) = reader();
    let page = Look { bounds: Some([0.0, 100.0, 800.0, 500.0]), ..Look::new(Role::Main, "Settings") };
    let seen = vec![
        Seen::Open { look: page, target: None },
        zone([10.0, 120.0, 100.0, 30.0], 1, Look::new(Role::Button, "in")),
        zone([10.0, 3000.0, 100.0, 30.0], 2, Look::new(Role::Button, "below")),
        Seen::Close,
    ];
    r.show(root(), seen, None, 2.0, 0);
    let dump = r.tree.dump(r.tree.main_root().unwrap(), DumpOptions { ids: false, rects: true });
    assert!(dump.contains("document \"Sillar\" [0,0 1600x1200]"), "{dump}");
    assert!(dump.contains("main \"Settings\" [0,200 1600x1000]"), "{dump}");
    assert!(dump.contains("button \"in\" focusable [20,240 200x60]"), "{dump}");
    assert!(dump.contains("button \"below\" focusable [20,6000 0x0]"), "{dump}");
    assert!(r.ask("button \"below\"", Action::Press));
    let asked = r.take();
    assert_eq!(r.target(asked[0].0), Some((2, [10.0, 3000.0, 100.0, 30.0])));
}
