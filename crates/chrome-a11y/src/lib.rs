//! El arbol de accesibilidad de la interfaz del navegador. Quien pinta dice, en orden, lo que hay
//! (zonas pulsables, textos y grupos); aqui se monta el arbol, se mandan solo los nodos que cambian
//! y se guardan las peticiones del lector para que las atienda el bucle de la ventana.
//!
//! `T` es como llama el navegador a cada zona. Mientras nadie pregunte ([`Reader::listening`]) no
//! hay que darle nada; si deja de preguntarse, se vuelve a ese estado ([`Reader::tick`]).
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod build;
#[cfg(test)]
mod tests;
mod widgets;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use sillar_a11y::{ActionRequest, Announcement, Change, DocKey, DumpOptions, NodeData, NodeId, Platform, Politeness, TabTree};
use sillar_sys::window::{HitArea, KeyEvent, Modifiers, MouseButton, Window, WindowEvent, vk};

pub use sillar_a11y::{Action, NodeRef, Role, States};
pub use widgets::Control;

/// La interfaz es un solo documento.
const DOC: DocKey = DocKey(1);
/// Peticiones sin atender que se guardan; las demas se descartan.
const MAX_QUEUED: usize = 64;
/// Bytes que un lector puede escribir de una vez; lo mas largo se descarta.
pub const MAX_SET_VALUE: usize = 32 << 10;
/// Sin preguntas este rato, y sin nadie apuntado a los sucesos, se deja de escuchar.
pub const IDLE_MS: u64 = 3 * 60 * 1000;

/// Como se presenta una zona, un grupo o un campo.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub role: Role,
    /// Vacio: los textos que caigan dentro.
    pub name: String,
    pub value: Option<String>,
    /// Campo secreto: solo cuantos caracteres tiene. No hay donde poner lo que dice.
    pub secret: Option<u32>,
    pub states: States,
    pub shortcut: String,
    pub description: String,
    /// Lugar entre sus hermanos; los de igual numero, en el orden en que se pintan.
    pub order: u32,
    /// Las zonas pintadas despues dentro de su caja son sus hijas (una pestana).
    pub holds: bool,
    /// Identidad estable; cero, segun rol y nombre.
    pub id: u64,
    /// Grupos: al aparecer, se dice su texto.
    pub announce: bool,
    /// Grupos: su caja, y la que recorta las de dentro (lo que se desplaza se sale de ella).
    pub bounds: Option<[f32; 4]>,
}

impl Look {
    pub fn new(role: Role, name: impl Into<String>) -> Look {
        Look {
            role,
            name: name.into(),
            value: None,
            secret: None,
            states: States::default(),
            shortcut: String::new(),
            description: String::new(),
            order: 0,
            holds: false,
            id: 0,
            announce: false,
            bounds: None,
        }
    }

    #[must_use]
    pub fn state(mut self, s: States) -> Look {
        self.states |= s;
        self
    }

    /// `s` solo si `on`.
    #[must_use]
    pub fn when(self, on: bool, s: States) -> Look {
        if on { self.state(s) } else { self }
    }

    #[must_use]
    pub fn value(mut self, v: impl Into<String>) -> Look {
        self.value = Some(v.into());
        self
    }

    #[must_use]
    pub fn id(mut self, id: u64) -> Look {
        self.id = id;
        self
    }
}

/// Una cosa de las que se pintan, en orden. Cajas como `[x, y, ancho, alto]`.
#[derive(Clone, Debug, PartialEq)]
pub enum Seen<T> {
    Open {
        look: Look,
        target: Option<T>,
    },
    Close,
    /// Sin `look` es un fondo: no cuenta.
    Zone {
        rect: [f32; 4],
        target: Option<T>,
        look: Option<Look>,
    },
    Text {
        rect: [f32; 4],
        text: String,
    },
}

#[derive(Default)]
struct Inbox {
    asked: AtomicBool,
    queue: Mutex<Vec<ActionRequest>>,
}

impl Inbox {
    fn push(&self, r: ActionRequest) {
        if matches!(&r.action, Action::SetValue(v) if v.len() > MAX_SET_VALUE) {
            return;
        }
        let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if q.len() < MAX_QUEUED {
            q.push(r);
        }
    }
}

/// Lo que se le pasa a `Reader::show`: la ventana, lo pintado, el foco y la escala.
type Shown<T> = (Look, Vec<Seen<T>>, Option<T>, f32);

/// Lo que un lector ve de una ventana. Vive en el hilo de la ventana.
pub struct Reader<T> {
    platform: Option<Box<dyn Platform>>,
    inbox: Arc<Inbox>,
    /// Lo que se llama cuando alguien pregunta.
    ask: Arc<dyn Fn() + Send + Sync>,
    /// Cuando se oyo preguntar por ultima vez (el reloj de [`Reader::tick`]).
    heard_at: Option<u64>,
    /// Ya se ha montado algo para quien escucha ahora.
    told: bool,
    /// El elemento con el foco la ultima vez (ver [`Reader::focus_moved`]).
    focus_key: Option<u64>,
    /// El nodo apuntado (modo de prueba).
    kept: Option<NodeRef>,
    forced: bool,
    tree: TabTree,
    state: build::State<T>,
    sent: HashMap<NodeId, NodeData>,
    said: HashSet<u64>,
    /// Lo ultimo que se dio, para no rehacer nada si no ha cambiado.
    last: Option<Shown<T>>,
    woken: bool,
    /// Lo ultimo dicho, para las pruebas.
    spoken: Vec<String>,
    builds: u64,
}

impl<T: Clone + PartialEq> Reader<T> {
    /// Sin ventana de ningun sistema (pruebas).
    pub fn detached() -> Reader<T> {
        Reader {
            platform: None,
            inbox: Arc::default(),
            ask: Arc::new(|| {}),
            heard_at: None,
            told: false,
            focus_key: None,
            kept: None,
            forced: false,
            tree: TabTree::new(),
            state: build::State::default(),
            sent: HashMap::new(),
            said: HashSet::new(),
            last: None,
            woken: false,
            spoken: Vec::new(),
            builds: 0,
        }
    }

    /// El de `window`. `wake` despierta al bucle: hay quien pregunta o hay peticiones. No se crea
    /// ningun objeto del sistema hasta que alguien pregunta.
    pub fn attach(window: &Window, wake: Arc<dyn Fn() + Send + Sync>) -> Reader<T> {
        #[cfg(windows)]
        {
            let inbox: Arc<Inbox> = Arc::default();
            let asked = Reader::<T>::asking(&inbox, &wake);
            let uia = sillar_sys_a11y::Uia::new(window, Box::new(move || asked()));
            Reader::with(Box::new(uia), inbox, wake)
        }
        #[cfg(not(windows))]
        {
            let _ = (window, wake);
            Reader::detached()
        }
    }

    #[cfg(any(windows, test))]
    fn with(mut platform: Box<dyn Platform>, inbox: Arc<Inbox>, wake: Arc<dyn Fn() + Send + Sync>) -> Reader<T> {
        let ask = Reader::<T>::asking(&inbox, &wake);
        let queue = inbox.clone();
        platform.set_actions(Box::new(move |request| {
            queue.push(request);
            wake();
        }));
        Reader { platform: Some(platform), inbox, ask, ..Reader::detached() }
    }

    #[cfg(any(windows, test))]
    fn asking(inbox: &Arc<Inbox>, wake: &Arc<dyn Fn() + Send + Sync>) -> Arc<dyn Fn() + Send + Sync> {
        let (inbox, wake) = (inbox.clone(), wake.clone());
        Arc::new(move || {
            inbox.asked.store(true, Ordering::Release);
            wake();
        })
    }

    /// Antes de pintar: si hace [`IDLE_MS`] que nadie pregunta, se suelta el arbol y se vuelve a
    /// no hacer nada hasta la siguiente pregunta. `now_ms` es un reloj que solo avanza.
    pub fn tick(&mut self, now_ms: u64) {
        if self.forced || !self.inbox.asked.load(Ordering::Acquire) {
            return;
        }
        let heard = self.platform.as_mut().is_some_and(|p| p.heard());
        match self.heard_at {
            Some(at) if !heard => {
                if now_ms.saturating_sub(at) >= IDLE_MS {
                    self.sleep();
                }
            }
            _ => self.heard_at = Some(now_ms),
        }
    }

    fn sleep(&mut self) {
        // Antes de avisar al sistema: una pregunta que llegue entre medias vuelve a ponerlo.
        self.inbox.asked.store(false, Ordering::Release);
        (self.woken, self.told, self.heard_at, self.focus_key, self.last) = (false, false, None, None, None);
        self.tree = TabTree::new();
        self.sent = HashMap::new();
        self.said = HashSet::new();
        self.spoken.clear();
        // Los ids ya dados no se repiten: un nodo de antes no puede ser otro despues.
        self.state.forget();
        if let Some(p) = &mut self.platform {
            p.sleep(self.ask.clone());
        }
    }

    /// Si el foco del teclado esta en otro elemento que la ultima vez: solo entonces se desplaza
    /// la vista hasta el. `key` dice que elemento es, no donde.
    pub fn focus_moved(&mut self, key: Option<u64>) -> bool {
        let moved = key.is_some() && key != self.focus_key;
        self.focus_key = key;
        moved
    }

    /// Si merece la pena decirle lo que se pinta.
    pub fn listening(&self) -> bool {
        self.forced || self.inbox.asked.load(Ordering::Acquire)
    }

    /// Si acaba de preguntar alguien (una sola vez): hay que pintar para montar el arbol.
    pub fn just_asked(&mut self) -> bool {
        let now = !self.woken && self.listening();
        self.woken |= now;
        now
    }

    /// Como si alguien hubiera preguntado (modo de prueba).
    pub fn force(&mut self) {
        self.forced = true;
    }

    /// Cuantas veces se ha montado el arbol.
    pub fn builds(&self) -> u64 {
        self.builds
    }

    /// Lo que hay ahora en `window` (la raiz, con su caja): `scale` pasa las cajas a las unidades
    /// del sistema y `focus` es la zona con el foco del teclado.
    pub fn show(&mut self, window: Look, seen: Vec<Seen<T>>, focus: Option<&T>, scale: f32, now_ms: u64) {
        if self.last.as_ref().is_some_and(|l| l.0 == window && l.1 == seen && l.2.as_ref() == focus && l.3 == scale) {
            return;
        }
        self.last = Some((window.clone(), seen.clone(), focus.cloned(), scale));
        let first = !std::mem::replace(&mut self.told, true);
        self.builds += 1;
        let built = self.state.build(window, seen, focus, scale);
        let mut changes: Vec<Change> = Vec::new();
        for (id, data) in &built.nodes {
            if self.sent.get(id) != Some(data) {
                changes.push(Change::Node(*id, data.clone()));
            }
        }
        if built.focus != self.tree.document(DOC).and_then(|d| d.focus()) {
            changes.push(Change::Focus(built.focus));
        }
        if !changes.is_empty() {
            self.tree.add_document(DOC);
            self.tree.set_main(DOC);
            match self.tree.apply(DOC, changes, now_ms) {
                Ok(applied) => {
                    self.sent = built.nodes.into_iter().collect();
                    if let Some(p) = &mut self.platform {
                        p.update(&self.tree, DOC, &applied);
                    }
                }
                // No deberia pasar: se empieza de cero en el siguiente.
                Err(_) => {
                    self.tree = TabTree::new();
                    self.sent.clear();
                    self.last = None;
                }
            }
        }
        let now: HashSet<u64> = built.say.iter().map(|s| s.0).collect();
        for (key, text) in built.say {
            // Lo que ya estaba cuando empezo a preguntar no es una noticia.
            if !first && !self.said.contains(&key) {
                self.announce(&text);
            }
        }
        self.said = now;
    }

    fn announce(&mut self, text: &str) {
        let mut end = text.len().min(1024);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let text = &text[..end];
        if self.spoken.len() >= 16 {
            self.spoken.remove(0);
        }
        self.spoken.push(text.to_string());
        if let Some(p) = &mut self.platform {
            p.announce(&Announcement { text: text.into(), politeness: Politeness::Polite });
        }
    }

    /// Las peticiones pendientes; se resuelven con [`Reader::target`].
    pub fn take(&mut self) -> Vec<(NodeRef, Action)> {
        let queued = std::mem::take(&mut *self.inbox.queue.lock().unwrap_or_else(PoisonError::into_inner));
        queued.into_iter().map(|r| (r.target, r.action)).collect()
    }

    /// La zona de `node` tal como esta ahora, con su caja (la que se dio); `None` si ya no esta o no
    /// se puede usar.
    pub fn target(&self, node: NodeRef) -> Option<(T, [f32; 4])> {
        let data = self.sent.get(&node.node).filter(|_| node.doc == DOC)?;
        if data.states.contains(States::DISABLED) {
            return None;
        }
        self.state.target(node.node)
    }

    /// Dice `text` ahora.
    pub fn say(&mut self, text: &str) {
        self.announce(text);
    }

    /// Se ha hecho la pulsacion que pidio el lector.
    pub fn invoked(&mut self, node: NodeRef) {
        if let Some(p) = &mut self.platform {
            p.invoked(node);
        }
    }

    /// El arbol como texto, con lo anunciado al final (modo de prueba).
    pub fn dump(&self) -> String {
        let mut out = self.tree.main_root().map(|r| self.tree.dump(r, DumpOptions::default())).unwrap_or_default();
        for s in &self.spoken {
            out.push_str(&format!("announce {s:?}\n"));
        }
        out
    }

    /// `pulsar|foco <parte> [#n]`, `valor <parte> = <texto>`, `apuntar <parte>` y `apuntado` (pulsa el
    /// nodo apuntado, siga o no), por la misma cola que las peticiones de un lector (modo de
    /// prueba). Devuelve si habia a que pedirselo.
    pub fn ask_line(&mut self, what: &str) -> bool {
        let (verb, like) = what.split_once(' ').unwrap_or((what, ""));
        match (verb, like.split_once(" = ")) {
            ("valor", Some((like, value))) => self.ask(like, Action::SetValue(value.into())),
            ("foco", _) => self.ask(like, Action::Focus),
            ("apuntar", _) => {
                self.kept = self.find(like);
                self.kept.is_some()
            }
            ("apuntado", _) => {
                let Some(target) = self.kept else { return false };
                self.inbox.push(ActionRequest { target, action: Action::Press });
                true
            }
            _ => self.ask(like, Action::Press),
        }
    }

    /// Encola `action` sobre el primer nodo cuya linea del volcado contiene `like`, como si viniera
    /// del lector (modo de prueba).
    pub fn ask(&self, like: &str, action: Action) -> bool {
        let Some(target) = self.find(like) else { return false };
        self.inbox.push(ActionRequest { target, action });
        true
    }

    /// El primer nodo cuya linea contiene `like`; con ` #n` detras, el que hace `n`.
    fn find(&self, like: &str) -> Option<NodeRef> {
        let (like, mut nth) = match like.rsplit_once(" #").map(|(l, n)| (l, n.parse::<usize>())) {
            Some((like, Ok(n))) => (like, n),
            _ => (like, 1),
        };
        let root = self.tree.main_root()?;
        let mut stack = vec![root];
        while let Some(r) = stack.pop() {
            let Some(node) = self.tree.node(r) else { continue };
            let data = node.data();
            let name = data.get_str(sillar_a11y::StrKey::Name).unwrap_or_default();
            if format!("{} {name:?}", data.role.name()).contains(like) {
                nth = nth.saturating_sub(1);
                if nth == 0 {
                    return Some(r);
                }
            }
            stack.extend(self.tree.children(r).rev());
        }
        None
    }
}

/// El foco del teclado tras repintar: sigue a lo suyo (su identidad `row`), no a su puesto `at`.
/// Entre iguales, el mas cercano. Si ya no esta, el que ocupa su sitio si `keep`, o ninguno.
pub fn follow(row: u64, at: usize, rows: impl Iterator<Item = u64>, keep: bool) -> Option<usize> {
    rows.enumerate().filter(|r| r.1 == row).map(|r| r.0).min_by_key(|i| i.abs_diff(at)).or(keep.then_some(at))
}

/// [`follow`] sobre lo pintado. Si en su puesto sigue lo mismo (`==`, y `same` si basta con eso),
/// no se calcula ninguna identidad: cada pintado pasa por aqui.
pub fn follow_item<T: PartialEq>(old: &T, at: usize, now: &[T], same: bool, row: impl Fn(&T) -> u64, keep: bool) -> Option<usize> {
    if same && now.get(at) == Some(old) {
        return Some(at);
    }
    follow(row(old), at, now.iter().map(&row), keep)
}

/// Cuanto hay que desplazar para ver `item` (caja `[x, y, ancho, alto]`) en `view`: lo deja en
/// medio. `None` si ya se ve a lo alto o no se puede mejorar. Lo ancho no cuenta: desplazar en
/// vertical no lo arregla, y volver a pedirlo no acabaria nunca.
pub fn reveal(scroll: f32, item: [f32; 4], view: [f32; 4]) -> Option<f32> {
    let [_, y, _, h] = item;
    let [_, top, _, height] = view;
    if (y + h).min(top + height) - y.max(top) >= h.min(height) - 1.0 {
        return None;
    }
    let next = (scroll + y - top - height / 2.0).max(0.0);
    ((next - scroll).abs() >= 1.0).then_some(next)
}

/// Un clic de verdad en (`x`, `y`), en pixeles de la ventana.
/// Despues el raton se va: ni resaltado ni etiqueta flotante.
pub fn click(x: i32, y: i32) -> [WindowEvent; 4] {
    let (button, area, mods) = (MouseButton::Left, HitArea::Client, Modifiers::default());
    [
        WindowEvent::MouseMove { x, y, area, mods },
        WindowEvent::MouseDown { button, x, y, area, clicks: 1, mods },
        WindowEvent::MouseUp { button, x, y, area, mods },
        WindowEvent::MouseLeave,
    ]
}

/// Las teclas que cambian por `value` lo que dice el campo con el foco: seleccionarlo todo y
/// escribir.
pub fn replace(value: &str) -> Vec<WindowEvent> {
    let key = |key: u16, ctrl: bool, pressed: bool| {
        let mods = Modifiers { ctrl, ..Modifiers::default() };
        WindowEvent::Key(KeyEvent { key, scancode: 0, extended: false, pressed, repeat: false, mods })
    };
    let mut out = vec![key(u16::from(b'A'), true, true), key(u16::from(b'A'), true, false)];
    match value.is_empty() {
        true => out.extend([key(vk::DELETE, false, true), key(vk::DELETE, false, false)]),
        false => out.push(WindowEvent::Text(value.to_string())),
    }
    out
}
