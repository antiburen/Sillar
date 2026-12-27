//! Las animaciones SMIL de la pagina: un reloj por cada `<svg>` exterior, que empieza cuando la
//! pagina termina de cargar (o al insertarse, si es despues). Sus valores van a
//! [`Hidden::animated`], que es de donde el dibujo, la punteria y la geometria los toman.
//!
//! Sin animaciones no se hace nada. Solo piden fotogramas los `<svg>` de la ultima lista pintada.

use sillar_css::{ComputedStyle, PropertyId, StyleEngine};
use sillar_dom::{Document, Namespace, NodeId};
use sillar_smil::{Change, Timeline, Wake};
use sillar_svg::Hidden;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// `<svg>` que repiten lo que anima otro; con mas, se rehacen todos.
const MAX_USERS: usize = 1024;

/// Si es un elemento que anima.
pub fn is_animator(doc: &Document, n: NodeId) -> bool {
    doc.element(n).is_some_and(|e| e.namespace == Namespace::Svg && sillar_smil::is_animator(&e.name.as_str()))
}

#[derive(Default)]
pub struct Smil {
    /// La pagina termino de cargar: los relojes andan.
    loaded: bool,
    /// Hay elementos que animan.
    any: bool,
    /// Hay que volver a leerlos aunque el documento no haya cambiado.
    stale: bool,
    clocks: HashMap<NodeId, Clock>,
    /// Lo que un `<use>` de otro `<svg>` repite, y los `<svg>` que lo hacen.
    used: HashMap<NodeId, Vec<NodeId>>,
    /// Los `<svg>` de la ultima lista pintada.
    painted: RefCell<HashSet<NodeId>>,
    /// Lo que cambia con los valores de cada `<svg>`, y lo que cambia para todos.
    generations: HashMap<NodeId, u64>,
    all: u64,
    samples: u64,
}

struct Clock {
    timeline: Timeline,
    start: Instant,
    /// Lo que tiene puesto.
    applied: Vec<Change>,
    wake: Wake,
    /// Los `<svg>` que repiten algo de lo que anima.
    others: Vec<NodeId>,
    /// Anima algo que cualquiera puede citar con `url(#id)`.
    shared: bool,
}

impl Smil {
    /// La pagina termino de cargar. Dice si hay algo que animar.
    pub fn load(&mut self) -> bool {
        self.stale |= self.any && !self.loaded;
        self.loaded = true;
        self.any
    }

    /// Hay elementos que animan.
    pub fn any(&self) -> bool {
        self.any
    }

    /// Muestras tomadas (para comprobar lo que cuesta).
    pub fn samples(&self) -> u64 {
        self.samples
    }

    /// Falta leer las animaciones.
    pub fn stale(&self) -> bool {
        self.stale
    }

    /// Pone al dia los relojes con las animaciones del documento. `tracked`: sus `<use>` y los
    /// elementos que animan.
    pub fn sync(&mut self, doc: &Document, styles: &StyleEngine, hidden: &mut Hidden, tracked: &[NodeId], now: Instant) {
        let animators: Vec<NodeId> = tracked.iter().copied().filter(|&n| is_animator(doc, n)).collect();
        self.any = !animators.is_empty();
        if !self.loaded {
            return;
        }
        self.stale = false;
        self.used = used_elsewhere(doc, tracked);
        let mut roots: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        let mut known: HashMap<NodeId, Option<NodeId>> = HashMap::new();
        for &n in &animators {
            let Some(parent) = doc.get(n).and_then(|x| x.parent()) else { continue };
            if let Some(root) = *known.entry(parent).or_insert_with(|| outer(doc, parent)) {
                roots.entry(root).or_default().push(n);
            }
        }
        let gone: Vec<NodeId> = self.clocks.keys().filter(|r| !roots.contains_key(r)).copied().collect();
        for root in gone {
            if let Some(clock) = self.clocks.remove(&root) {
                withdraw(hidden, &clock.applied);
                self.all += u64::from(!clock.applied.is_empty());
                self.generations.remove(&root);
            }
        }
        for (root, nodes) in roots {
            let clock = self.clocks.entry(root).or_insert_with(|| Clock {
                timeline: Timeline::default(),
                start: now,
                applied: Vec::new(),
                wake: Wake::Frame,
                others: Vec::new(),
                shared: false,
            });
            clock.timeline.sync(doc, &nodes, &|n, name| base_value(doc, styles, hidden, n, name));
        }
    }

    /// Lleva los relojes al instante `now` y pone los valores. Dice si cambio algo que se ve.
    pub fn sample(&mut self, doc: &Document, hidden: &mut Hidden, now: Instant) -> bool {
        let mut visible = false;
        for (&root, clock) in &mut self.clocks {
            self.samples += 1;
            clock.timeline.advance(now.saturating_duration_since(clock.start).as_secs_f64());
            let changes = clock.timeline.sample();
            clock.wake = clock.timeline.wake();
            if changes == clock.applied {
                continue;
            }
            // Quien mas lo dibuja: los `<use>` de fuera, o cualquiera si se cita con `url(#id)`.
            let mut shared = false;
            let mut others: Vec<NodeId> = Vec::new();
            for c in clock.applied.iter().chain(&changes) {
                shared |= reach(doc, &self.used, c.target, &mut others);
            }
            others.sort_unstable();
            others.dedup();
            let painted = self.painted.get_mut();
            if shared {
                self.all += 1;
                visible |= !painted.is_empty();
            }
            for r in std::iter::once(&root).chain(&others) {
                *self.generations.entry(*r).or_default() += 1;
                visible |= painted.contains(r);
            }
            (clock.others, clock.shared) = (others, shared);
            withdraw(hidden, &clock.applied);
            for c in &changes {
                hidden.animated.entry(c.target).or_default().push((c.attribute.clone(), c.value.clone()));
            }
            clock.applied = changes;
        }
        visible
    }

    /// Para la clave de lo que se guarda dibujado de un `<svg>`.
    pub fn generation(&self, root: NodeId) -> u64 {
        self.all + self.generations.get(&root).copied().unwrap_or(0)
    }

    /// Empieza otra lista.
    pub fn forget_painted(&self) {
        self.painted.borrow_mut().clear();
    }

    pub fn painted(&self, root: NodeId) {
        if self.any {
            self.painted.borrow_mut().insert(root);
        }
    }

    fn seen(&self, root: &NodeId, clock: &Clock) -> bool {
        let painted = self.painted.borrow();
        painted.contains(root) || clock.others.iter().any(|r| painted.contains(r)) || clock.shared && !painted.is_empty()
    }

    /// Algo que se ve cambia sin parar.
    pub fn running(&self) -> bool {
        self.clocks.iter().any(|(r, c)| c.wake == Wake::Frame && self.seen(r, c))
    }

    /// Cuando toca el siguiente cambio de algo que se ve, si no es en el siguiente fotograma.
    pub fn deadline(&self) -> Option<Instant> {
        self.clocks
            .iter()
            .filter(|(r, c)| self.seen(r, c))
            .filter_map(|(_, c)| match c.wake {
                // Un microsegundo despues: al convertir no se puede quedar antes del cambio.
                Wake::At(t) => Duration::try_from_secs_f64(t + 1e-6).ok().and_then(|d| c.start.checked_add(d)),
                _ => None,
            })
            .min()
    }
}

/// Quita lo que un reloj habia puesto.
fn withdraw(hidden: &mut Hidden, applied: &[Change]) {
    for c in applied {
        if let Some(list) = hidden.animated.get_mut(&c.target) {
            list.retain(|a| a.0 != c.attribute);
            if list.is_empty() {
                hidden.animated.remove(&c.target);
            }
        }
    }
}

/// El `<svg>` mas externo de los que contienen a `n`, contandolo.
fn outer(doc: &Document, n: NodeId) -> Option<NodeId> {
    let mut found = None;
    let mut cur = Some(n);
    while let Some(c) = cur {
        let Some(e) = doc.element(c).filter(|e| e.namespace == Namespace::Svg) else { break };
        if e.name == *"svg" {
            found = Some(c);
        }
        cur = doc.get(c).and_then(|x| x.parent());
    }
    found
}

/// Lo que los `<use>` toman de otro `<svg>`.
fn used_elsewhere(doc: &Document, tracked: &[NodeId]) -> HashMap<NodeId, Vec<NodeId>> {
    let mut out: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for &n in tracked {
        let Some(e) = doc.element(n).filter(|e| e.name == *"use") else { continue };
        let href = e.attributes.iter().find(|a| a.name == *"href");
        let Some(target) = href.and_then(|a| doc.element_by_id(a.value.trim().strip_prefix('#')?)) else { continue };
        let Some(root) = outer(doc, n).filter(|r| outer(doc, target) != Some(*r)) else { continue };
        out.entry(target).or_default().push(root);
    }
    out
}

/// Anade los `<svg>` que repiten `n` o algo que lo contiene, y dice si cualquiera puede citarlo.
fn reach(doc: &Document, used: &HashMap<NodeId, Vec<NodeId>>, n: NodeId, others: &mut Vec<NodeId>) -> bool {
    let mut shared = false;
    let mut cur = Some(n);
    while let Some(c) = cur {
        let Some(e) = doc.element(c).filter(|e| e.namespace == Namespace::Svg) else { break };
        others.extend(used.get(&c).into_iter().flatten().copied().take(MAX_USERS.saturating_sub(others.len())));
        shared |= matches!(&*e.name.as_str(), "clipPath" | "mask" | "marker" | "pattern" | "linearGradient" | "radialGradient" | "filter");
        cur = doc.get(c).and_then(|x| x.parent());
    }
    // Con muchos, todos.
    shared || others.len() >= MAX_USERS
}

/// El valor que hay debajo de las animaciones: el de la cascada si es una propiedad que la sigue,
/// y si no, el atributo.
fn base_value(doc: &Document, styles: &StyleEngine, hidden: &Hidden, n: NodeId, name: &str) -> Option<String> {
    if let Some(PropertyId::Longhand(id)) = PropertyId::parse(name)
        && (ComputedStyle::svg_bit(id) != 0 || matches!(name, "color" | "opacity" | "visibility"))
        && let Some(st) = styles.style(n).or_else(|| hidden.get(&n).cloned())
    {
        return Some(st.get(id).to_css());
    }
    doc.attr(n, name).map(str::to_string)
}
