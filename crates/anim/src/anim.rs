//! Transiciones y animaciones CSS.
//!
//! Tras cada cambio de estilos se comparan los de los elementos con `transition-*` con los
//! anteriores y se revisa la lista de `animation-name`. En cada fotograma se calculan los
//! valores intermedios y se imponen con `StyleEngine::set_animated`.
//!
//! Las preferencias de movimiento reducido llegan a la pagina por `@media
//! (prefers-reduced-motion)`, como en los demas navegadores; el motor solo las aplica a su
//! propio desplazamiento suave.
//!
//! Las animaciones de `Element.animate()` llegan ya resueltas desde los scripts, que llevan su
//! reloj: aqui solo se muestrean, por encima de las de CSS.
//!
//! Las propiedades personalizadas registradas se interpolan segun su sintaxis; las demas
//! cambian de golpe a la mitad.
//!
//! Para `getAnimations()`, cada una tiene un numero con el que un script la para, la mueve o
//! la cancela ([`Animations::css_control`]).
//!
//! Con `animation-composition` (o `composite`) `add` y `accumulate`, cada fotograma clave se
//! compone sobre lo que haya debajo: el estilo base, las animaciones anteriores y las
//! transiciones. Los extremos que faltan toman ese mismo valor. Las propiedades personalizadas
//! siempre sustituyen.

use crate::limits::MAX_ANIMATIONS;
pub use crate::timeline::{Attachment, LinkSource, Measured, NamedRanges, Query, TimelineState};
use crate::timeline::{Link, unlink, whole};
use sillar_css::values::{
    AnimationComposition, AnimationDirection, AnimationFillMode, AnimationName, AnimationPlayState, AnimationTimeline, Display, Easing, InterpolateSize,
    IterationCount, RangeBound, TimelineRangeName, TransitionBehavior, TransitionProperty, allow_keyword_sizes,
};
use sillar_css::{
    AnimatedCustom, ComputedStyle, DeclId, DeclarationBlock, ElementState, Keyframe, KeyframesRule, LonghandId, ParseOptions, PropertyId, PropertyValue,
    PseudoElement, Registry, StyleEngine, interpolate,
};
use sillar_dom::{Document, NodeId};
use sillar_webapi_host::host::{CssAnimation, CssControl, ScriptAnimation};
pub use sillar_webapi_host::timeline::{LinkClock, ScriptLink, TimelinePosition, TimelineRange, TimelineRef, TimelineSample};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Reloj de una transicion o animacion: su tiempo actual avanza desde `offset` a `rate` veces
/// el del documento.
#[derive(Clone, Copy)]
pub(crate) struct Clock {
    pub(crate) start: Instant,
    pub(crate) offset: f32,
    pub(crate) rate: f32,
    /// Instante en el que se detuvo.
    pub(crate) paused: Option<Instant>,
}

impl Clock {
    fn new(now: Instant) -> Clock {
        Clock { start: now, offset: 0.0, rate: 1.0, paused: None }
    }

    pub(crate) fn time(&self, now: Instant) -> f32 {
        self.offset + self.paused.unwrap_or(now).saturating_duration_since(self.start).as_secs_f32() * self.rate
    }

    /// Detiene o reanuda; `true` si no lo estaba ya.
    fn set_paused(&mut self, paused: bool, now: Instant) -> bool {
        match (paused, self.paused) {
            (true, None) => self.paused = Some(now),
            (false, Some(p)) => {
                self.start += now.saturating_duration_since(p);
                self.paused = None;
            }
            _ => return false,
        }
        true
    }

    fn shift(&mut self, by: Duration) {
        if self.paused.is_none() {
            self.start += by;
        }
    }
}

/// Por lo que un script conoce una transicion o animacion de CSS.
#[derive(Clone, Copy, Default)]
pub(crate) struct Handle {
    pub(crate) id: u64,
    /// Cambia cada vez que lo hace su reloj.
    rev: u32,
}

struct Transition<V = PropertyValue> {
    from: V,
    to: V,
    clock: Clock,
    handle: Handle,
    /// Pasada de estilos en la que empezo, para su orden entre las del elemento.
    generation: u32,
    delay: f32,
    duration: f32,
    easing: Easing,
    /// Ya paso el retraso (se avisó con `transitionstart`).
    started: bool,
    /// Valor de partida para detectar que se invierte, y cuanto se acorta al invertirla
    /// (CSS Transitions, "reversing-adjusted start value" y "reversing shortening factor").
    reverse_from: V,
    shortening: f32,
    /// `interpolate-size: allow-keywords`: un tamano de palabra clave se interpola.
    keywords: bool,
}

/// Valor de una propiedad personalizada; `None` es invalido.
type Custom = Option<Rc<str>>;

/// Fotograma clave con sus valores ya calculados para el elemento.
#[derive(Clone)]
struct Frame {
    at: f32,
    /// En un tramo con nombre y cuanto de el: `at` sale de donde caiga el tramo.
    range: Option<(TimelineRangeName, f32)>,
    easing: Option<Easing>,
    values: Vec<PropertyValue>,
    custom: Vec<AnimatedCustom>,
    /// El `animation-composition` del fotograma, si lo dice.
    composite: Option<AnimationComposition>,
    /// Las de `values` y de `custom` que el fotograma no declara: valen lo que haya debajo.
    implicit: Vec<LonghandId>,
    implicit_custom: Vec<Rc<str>>,
}

/// Los tiempos que un script ha cambiado en una animacion de CSS.
#[derive(Clone, Default)]
struct OwnTiming {
    /// `rangeStart` y `rangeEnd`.
    range: Option<Attachment>,
    delay: Option<f32>,
    duration: Option<f32>,
    count: Option<f32>,
    direction: Option<AnimationDirection>,
    fill: Option<AnimationFillMode>,
}

pub(crate) struct Animation {
    pub(crate) name: Rc<str>,
    pub(crate) clock: Clock,
    pub(crate) handle: Handle,
    /// Un script la detuvo o la puso en marcha: `animation-play-state` ya no manda.
    own_play: bool,
    /// Un script le puso tiempos (`updateTiming`): las propiedades CSS ya no los cambian.
    own_timing: OwnTiming,
    /// Un script la cancelo. Sigue aqui para que su nombre no la vuelva a empezar.
    pub(crate) cancelled: bool,
    pub(crate) duration: f32,
    pub(crate) delay: f32,
    pub(crate) count: f32,
    /// En que punto de la primera vuelta empieza (`iterationStart`, solo las de guion).
    iteration_start: f32,
    direction: AnimationDirection,
    fill: AnimationFillMode,
    easing: Easing,
    composite: AnimationComposition,
    frames: Vec<Frame>,
    /// Los declarados, si alguno va en un tramo con nombre: `frames` se rehace de ellos.
    ranged: Option<Rc<[Frame]>>,
    pub(crate) over: bool,
    /// Ya empezo su fase activa (se aviso con `animationstart`) y vuelta en la que va.
    started: bool,
    pub(crate) turn: f32,
    /// La linea de desplazamiento que sigue en lugar del reloj (las de CSS).
    pub(crate) link: Option<Box<Link>>,
    /// Curva del progreso de cada vuelta (la `easing` de `Element.animate()`).
    progress_easing: Option<Easing>,
    /// Regla `@keyframes` y estilo del elemento con que se resolvieron `frames` (las de CSS):
    /// mientras no cambien, se reutilizan. Resolverlas cuesta una cascada por fotograma clave y
    /// se repetia en cada pasada de estilos que tocaba el elemento.
    source: Option<(Rc<KeyframesRule>, Rc<ComputedStyle>)>,
}

pub(crate) struct Scripted {
    pub(crate) node: NodeId,
    pub(crate) pseudo: Option<PseudoElement>,
    id: u64,
    pub(crate) anim: Animation,
}

/// Lo que se anima: un elemento o uno de sus pseudoelementos.
pub type Key = (NodeId, Option<PseudoElement>);

struct Before {
    style: Rc<ComputedStyle>,
    pseudos: Vec<(PseudoElement, Rc<ComputedStyle>)>,
}

#[derive(Default)]
pub(crate) struct Target {
    transitions: HashMap<LonghandId, Transition>,
    custom_transitions: HashMap<Rc<str>, Transition<Custom>>,
    pub(crate) animations: Vec<Animation>,
}

/// Los valores de un elemento en un instante.
#[derive(Default)]
struct Sample {
    values: HashMap<LonghandId, PropertyValue>,
    custom: HashMap<Rc<str>, Custom>,
    /// El elemento tiene `interpolate-size: allow-keywords`.
    keywords: bool,
}

/// Aviso para los scripts: `transition*` con la propiedad o `animation*` con el nombre de la
/// animacion, y el tiempo transcurrido de la fase activa en segundos.
#[derive(Debug, Clone, PartialEq)]
#[doc(hidden)] // interno de sillar-engine
pub struct Event {
    pub node: NodeId,
    /// El pseudoelemento de `node` al que pasa, si no es a el.
    pub pseudo: Option<PseudoElement>,
    pub kind: &'static str,
    pub name: Rc<str>,
    pub elapsed: f32,
    /// El de la transicion o animacion: el que [`Animations::css_info`] conoce.
    pub id: u64,
    /// Cuanto hace que le tocaba; infinito si lo trae un cambio de estilo o un script, que van
    /// antes que los del reloj.
    pub(crate) late: f32,
    /// La pasada de estilos que empezo la transicion.
    pub(crate) generation: u32,
}

/// Puesto de cada nodo de `wanted` en el orden del arbol con sus sombras (las de un elemento antes
/// que sus hijos). Un solo recorrido, que para al encontrarlos todos; lo quitado no sale.
fn tree_places(doc: &Document, mut wanted: HashSet<NodeId>) -> HashMap<NodeId, usize> {
    let mut places = HashMap::new();
    for (i, n) in doc.shadow_including_inclusive_descendants(doc.root()).enumerate() {
        if wanted.remove(&n) {
            places.insert(n, i);
            if wanted.is_empty() {
                break;
            }
        }
    }
    places
}

/// La que se cancela, como hay que recordarla.
fn as_cancelled(mut info: CssAnimation) -> CssAnimation {
    info.removed = true;
    info
}

/// Recuerda como quedo una que ya no esta, para el script que pregunte por ella (al acabar o
/// desde `event.animation`). Acotado: si no caben, se olvidan las anteriores.
fn remember(done: &mut HashMap<u64, CssAnimation>, info: CssAnimation) {
    if done.len() >= MAX_ANIMATIONS {
        done.clear();
    }
    done.insert(info.id, info);
}

/// Fotograma clave de una transicion o animacion de CSS, con sus valores calculados.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)] // interno de sillar-engine
pub struct CssFrame {
    /// El `animation-composition` del fotograma, si lo dice.
    pub composite: Option<AnimationComposition>,
    pub offset: f32,
    /// El tramo con nombre en el que se declaro, y cuanto de el.
    pub range: Option<(TimelineRangeName, f32)>,
    pub easing: Easing,
    pub values: Vec<PropertyValue>,
    pub custom: Vec<AnimatedCustom>,
}

/// El `@keyframes` que ve con ese nombre el elemento o pseudoelemento `key`.
fn keyframes_of(doc: &Document, styles: &StyleEngine, (node, pseudo): Key, name: &str) -> Option<Rc<KeyframesRule>> {
    let style = match pseudo {
        None => styles.base_style(node),
        Some(p) => styles.base_pseudo_style(node, p),
    }?;
    styles.keyframes_for(doc, node, &style, name)
}

#[derive(Default)]
#[doc(hidden)] // interno de sillar-engine
pub struct Animations {
    pub(crate) targets: HashMap<Key, Target>,
    /// Los que tienen alguna animacion que sigue una linea de desplazamiento.
    pub(crate) linked: HashSet<Key>,
    /// Hay una ligada nueva, o un script movio una: toca medir aunque nada se haya desplazado.
    pub(crate) unmeasured: bool,
    /// Alguna ligada llego al final o salio de el desde que se pregunto.
    pub(crate) crossed: bool,
    /// Estilo anterior de cada elemento con estilo (el "before-change style" de CSS Transitions)
    /// y el de sus pseudoelementos.
    before: HashMap<NodeId, Before>,
    /// Elementos a los que se impusieron valores en la ultima pasada.
    applied: HashSet<NodeId>,
    applied_custom: HashSet<NodeId>,
    applied_pseudo: HashSet<(NodeId, PseudoElement)>,
    /// Los que tienen transiciones o animaciones declaradas en su estilo.
    animated: HashSet<Key>,
    /// Nombres de `animation-name` sin `@keyframes`: empiezan cuando lleguen.
    waiting: HashMap<Key, Vec<Rc<str>>>,
    /// El elemento que se esta mirando se recalculo porque cambiaron sus hermanos.
    recounted: bool,
    /// Elementos que miro la ultima deteccion (para las pruebas).
    pub checked: usize,
    /// Veces que se resolvieron los fotogramas clave de una animacion de CSS (para las pruebas).
    pub resolved: usize,
    pub events: Vec<Event>,
    /// Animaciones de scripts, en orden de creacion.
    pub(crate) scripted: Vec<Scripted>,
    /// Cuantas de ellas siguen una linea de desplazamiento.
    pub(crate) scripted_linked: usize,
    /// Identificador de la ultima transicion o animacion de CSS y pasadas de deteccion.
    last_id: u64,
    pass: u32,
    /// Transiciones terminadas que un script conocia y aun no ha preguntado por ellas.
    done: HashMap<u64, CssAnimation>,
}

impl Animations {
    /// Hay algo que avanza con el tiempo.
    pub fn running(&self) -> bool {
        self.targets.values().any(|t| {
            t.transitions.values().any(|x| x.clock.paused.is_none())
                || t.custom_transitions.values().any(|x| x.clock.paused.is_none())
                || t.animations.iter().any(Animation::moving)
        }) || self.scripted.iter().any(|s| s.anim.moving())
    }

    /// Alguna en marcha va a acabar: quien no se pinta la sigue muestreando hasta entonces.
    pub fn ending(&self) -> bool {
        let ends = |a: &Animation| a.moving() && a.count.is_finite();
        self.targets.values().any(|t| {
            t.transitions.values().any(|x| x.clock.paused.is_none())
                || t.custom_transitions.values().any(|x| x.clock.paused.is_none())
                || t.animations.iter().any(ends)
        }) || self.scripted.iter().any(|s| ends(&s.anim))
    }

    /// Quita las que un guion puso en una transicion de vista que acabo: sus pseudoelementos ya no
    /// existen, y sus numeros serian de otros nombres en la siguiente.
    pub fn end_view_transition(&mut self) {
        self.scripted.retain(|s| !s.pseudo.is_some_and(PseudoElement::of_transition));
    }

    /// Queda alguna animacion sin acabar (en marcha o en pausa) en un pseudoelemento de una
    /// transicion de vista: mientras, la transicion sigue.
    pub fn view_transition_pending(&self) -> bool {
        let of = |p: Option<PseudoElement>| p.is_some_and(PseudoElement::of_transition);
        self.targets.iter().any(|((_, p), t)| of(*p) && t.animations.iter().any(|a| !a.over && !a.cancelled))
            || self.scripted.iter().any(|s| of(s.pseudo) && !s.anim.over && !s.anim.cancelled)
    }

    /// Los estilos son los verdaderos, recien calculados: inicia y retira lo que proceda.
    #[cfg(test)]
    pub fn detect(&mut self, doc: &Document, styles: &mut StyleEngine, state: &dyn ElementState, now: Instant) {
        self.detect_in(doc, styles, state, now, None);
    }

    /// Como [`Self::detect`], mirando solo `changed` (los elementos que pudo cambiar la pasada de
    /// estilos) si se sabe cuales: los demas conservan su estilo, su estado anterior y sus
    /// animaciones. En YouTube recorrer el documento entero tras cada pasada se notaba.
    pub fn detect_in(&mut self, doc: &Document, styles: &mut StyleEngine, state: &dyn ElementState, now: Instant, changed: Option<Vec<NodeId>>) {
        let (nodes, mut old) = match changed {
            Some(mut v) => {
                // Un cambio de `@keyframes` no recalcula a quien las usa: se miran los que tienen
                // una regla que ya no es la suya o esperaban una que ha llegado.
                let replaced =
                    |k: Key, a: &Animation| a.source.as_ref().is_some_and(|(r, _)| !keyframes_of(doc, styles, k, &a.name).is_some_and(|n| Rc::ptr_eq(&n, r)));
                v.extend(self.targets.iter().filter(|(k, t)| t.animations.iter().any(|a| replaced(**k, a))).map(|(k, _)| k.0));
                let arrived = |k: Key, names: &[Rc<str>]| names.iter().any(|x| keyframes_of(doc, styles, k, x).is_some());
                v.extend(self.waiting.iter().filter(|(k, names)| arrived(**k, names)).map(|(k, _)| k.0));
                v.sort_unstable();
                v.dedup();
                (v, None)
            }
            None => {
                self.animated.clear();
                self.waiting.clear();
                // Con los de los arboles de sombra: los que no se miren pierden sus animaciones.
                (doc.shadow_including_inclusive_descendants(doc.root()).collect::<Vec<_>>(), Some(std::mem::take(&mut self.before)))
            }
        };
        self.checked = nodes.len();
        self.pass = self.pass.wrapping_add(1);
        // La primera regla que mueve un pseudoelemento puede llegar con el cambio que ha de
        // transicionar: el estilo de antes lo guardo entonces el motor de estilos.
        let prior = styles.take_prior_pseudos();
        // Sin reglas que las muevan, los pseudoelementos no se miran: la mayoria de las paginas
        // no paga nada por ellos.
        let track = styles.animates_pseudos();
        for n in nodes {
            let prev = match &mut old {
                Some(m) => m.remove(&n),
                None => self.before.remove(&n),
            };
            let (prev, prev_pseudos) = prev.map_or((None, Vec::new()), |b| (Some(b.style), b.pseudos));
            // Como en Blink, empezar y cambiar animaciones y transiciones se decide con el estilo
            // sin sus valores animados.
            let style = styles.base_style(n);
            let pseudos: Vec<(PseudoElement, Rc<ComputedStyle>)> = match &style {
                Some(_) if track => styles.pseudos(n).filter_map(|p| Some((p, styles.base_pseudo_style(n, p)?))).collect(),
                _ => Vec::new(),
            };
            let keys = [None].into_iter().chain(prev_pseudos.iter().chain(&pseudos).map(|p| Some(p.0)));
            if !self.animated.is_empty() {
                keys.clone().for_each(|p| _ = self.animated.remove(&(n, p)));
            }
            if !self.waiting.is_empty() {
                keys.for_each(|p| _ = self.waiting.remove(&(n, p)));
            }
            let Some(st) = style else { continue };
            // Cambiaron sus hermanos: los fotogramas que usan su posicion se resuelven otra vez.
            self.recounted = styles.take_recounted(n);
            let element_shown = st.layout.display != Display::None;
            // Los de un elemento que no se mostraba no tenian estilo del que partir.
            let was_shown = prev.as_ref().is_some_and(|p| p.layout.display != Display::None);
            self.consider(doc, styles, state, ((n, None), &st), (prev, true), now);
            for (p, st) in &pseudos {
                let prev = prev_pseudos.iter().find(|x| x.0 == *p).map(|x| x.1.clone()).or_else(|| prior.as_ref()?.get(&(n, *p)).cloned());
                let prev = prev.filter(|_| was_shown);
                self.consider(doc, styles, state, ((n, Some(*p)), st), (prev, element_shown), now);
            }
            // El estilo anterior se guarda de todos: una transicion puede declararse en el
            // mismo cambio que la provoca (`.abierto{height:300px;transition:height .3s}`).
            self.before.insert(n, Before { style: st, pseudos });
        }
        let (events, animated, done) = (&mut self.events, &self.animated, &mut self.done);
        self.targets.retain(|&(node, pseudo), t| {
            if !animated.contains(&(node, pseudo)) {
                for (id, x) in &t.transitions {
                    events.push(Event {
                        node,
                        pseudo,
                        kind: "transitioncancel",
                        name: id.name().into(),
                        elapsed: x.active(now),
                        id: x.handle.id,
                        late: f32::INFINITY,
                        generation: x.generation,
                    });
                    remember(done, as_cancelled(x.info((node, pseudo), id.name().into(), now)));
                }
                for (name, x) in &t.custom_transitions {
                    events.push(Event {
                        node,
                        pseudo,
                        kind: "transitioncancel",
                        name: name.clone(),
                        elapsed: x.active(now),
                        id: x.handle.id,
                        late: f32::INFINITY,
                        generation: x.generation,
                    });
                    remember(done, as_cancelled(x.info((node, pseudo), name.clone(), now)));
                }
                for a in t.animations.iter().filter(|a| a.cancels()) {
                    events.push(Event {
                        node,
                        pseudo,
                        kind: "animationcancel",
                        name: a.name.clone(),
                        elapsed: a.active(now),
                        id: a.handle.id,
                        late: f32::INFINITY,
                        generation: 0,
                    });
                    remember(done, as_cancelled(a.info((node, pseudo), 0, now)));
                }
                return false;
            }
            !t.transitions.is_empty() || !t.custom_transitions.is_empty() || !t.animations.is_empty()
        });
    }

    /// Inicia y cambia lo que pida el estilo `st` de `key`, que antes era `prev`. `within` dice
    /// si lo que lo contiene se muestra.
    fn consider(
        &mut self,
        doc: &Document,
        styles: &mut StyleEngine,
        state: &dyn ElementState,
        (key, st): (Key, &Rc<ComputedStyle>),
        (prev, within): (Option<Rc<ComputedStyle>>, bool),
        now: Instant,
    ) {
        if Rc::ptr_eq(&st.animation, &ComputedStyle::initial().animation) {
            return;
        }
        let shown = |s: &Rc<ComputedStyle>| s.layout.display != Display::None;
        let visible = within && shown(st);
        let a = &st.animation;
        // Lo que deja de mostrarse no transiciona (y cancela lo que tuviera), salvo que sea
        // el propio `display` el que transicione hacia `none`.
        if a.transition_duration.iter().zip(0..).any(|(d, i)| d.0 + a.transition_delay.cycle(i).map_or(0.0, |t| t.0) > 0.0)
            && (visible || self.leaving(key, within && prev.as_ref().filter(|p| shown(p)).is_some(), a))
        {
            // Un elemento nuevo o que no se mostraba no tiene estilo anterior: parte, si lo
            // hay, del de `@starting-style`.
            let old = match prev.filter(shown) {
                Some(old) => Some(old),
                None if visible && styles.has_starting_styles() => match key.1 {
                    None => styles.starting_style(doc, state, key.0),
                    Some(p) => styles.starting_pseudo_style(doc, state, key.0, p),
                }
                .filter(shown),
                None => None,
            };
            if let Some(old) = old
                && !Rc::ptr_eq(&old, st)
            {
                self.transition(key, old.clone(), st, now);
                self.transition_custom(key, &old, st, &styles.registry(), now);
            }
            self.animated.insert(key);
        }
        // Sin nombres tambien se pasa si tenia alguna: se queda el elemento (por sus
        // transiciones) pero no sus animaciones. Lo que no se muestra no tiene ninguna.
        let named = visible && a.animation_name.iter().any(|x| *x != AnimationName::None);
        if named || self.targets.get(&key).is_some_and(|t| !t.animations.is_empty()) {
            self.animate(doc, styles, state, (key, st, named), now);
            if named {
                self.animated.insert(key);
            }
        }
    }

    /// Elementos animados que ya no estan en el documento. Quitarlos puede no recalcular ningun
    /// estilo: hay que pasarlos a [`Self::detect_in`] para que sus animaciones se cancelen.
    pub fn disconnected(&mut self, doc: &Document, styles: &StyleEngine) -> Vec<NodeId> {
        // Con `@starting-style`, lo que sale del documento vuelve sin estilo anterior.
        if styles.has_starting_styles() {
            self.before.retain(|n, _| doc.is_connected(*n));
        }
        let mut gone: Vec<NodeId> = self.targets.keys().map(|k| k.0).filter(|n| !doc.is_connected(*n)).collect();
        gone.sort_unstable();
        gone.dedup();
        // Los de sus pseudoelementos, que ya no se sabra cuales eran.
        if !gone.is_empty() {
            self.animated.retain(|k| k.1.is_none() || gone.binary_search(&k.0).is_err());
        }
        gone
    }

    fn total(&self) -> usize {
        self.targets.values().map(|t| t.transitions.len() + t.custom_transitions.len() + t.animations.len()).sum::<usize>() + self.scripted.len()
    }

    /// Crea, cambia (`Some`) o retira (`None`) la animacion `id` de un script sobre `n`.
    /// Los estilos de `n` han de estar al dia.
    pub fn set_scripted(
        &mut self,
        doc: &Document,
        styles: &mut StyleEngine,
        state: &dyn ElementState,
        (n, id): (NodeId, u64),
        spec: Option<&ScriptAnimation>,
        now: Instant,
    ) {
        let pos = self.scripted.iter().position(|s| s.node == n && s.id == id);
        let Some(spec) = spec else {
            if let Some(i) = pos {
                self.scripted_linked -= usize::from(self.scripted.remove(i).anim.link.is_some());
            }
            return;
        };
        if pos.is_none() && self.total() >= MAX_ANIMATIONS {
            return;
        }
        // Los fotogramas se resuelven sin los valores animados que tenga ahora.
        let base = match spec.pseudo {
            None => styles.base_style(n),
            Some(p) => styles.base_pseudo_style(n, p),
        };
        let Some(base) = base else { return };
        let opts = ParseOptions::default();
        let block = |css: &str| Rc::new(DeclarationBlock::parse(css, &opts));
        let rule = KeyframesRule {
            name: "".into(),
            frames: spec
                .keyframes
                .iter()
                .take(256)
                .map(|(offset, easing, css)| {
                    let css = match easing {
                        Some(e) => format!("{css};animation-timing-function:{e}"),
                        None => css.clone(),
                    };
                    let mut offset = *offset;
                    if offset.range.is_none() {
                        offset.at = offset.at.clamp(0.0, 1.0);
                    }
                    Keyframe { offsets: vec![offset], block: block(&css) }
                })
                .collect(),
        };
        let mut declared = frames(doc, styles, state, (n, spec.pseudo), &rule);
        // Sin curva propia, cada tramo es lineal (en CSS seria la de la animacion).
        let linear = Easing::Linear;
        for f in &mut declared {
            f.easing.get_or_insert_with(|| linear.clone());
        }
        // Con tramos con nombre los fotogramas se vuelven a situar cuando la linea cambia.
        let ranged: Option<Rc<[Frame]>> = declared.iter().any(|f| f.range.is_some()).then(|| declared.as_slice().into());
        let source = ranged.as_ref().map(|_| (Rc::new(rule), base.clone()));
        let frames = place(declared, None, 0.0, &base);
        let progress_easing = styles
            .computed_style(doc, state, n, Some(&block(&format!("animation-timing-function:{}", spec.easing))))
            .and_then(|st| st.animation.animation_timing_function.first().cloned())
            .filter(|e| *e != Easing::Linear);
        // La misma linea y el mismo tramo conservan lo medido.
        let old = pos.and_then(|i| self.scripted[i].anim.link.take());
        self.scripted_linked -= usize::from(old.is_some());
        let link = spec.link.as_deref().and_then(|l| {
            let range = Attachment { start: l.range[0].clone(), end: l.range[1].clone() };
            let mut link = Link::new(LinkSource::Own(l.timeline.clone()), range, old)?;
            (link.clock, link.span) = (l.clock, Some(1.0));
            Some(link)
        });
        self.scripted_linked += usize::from(link.is_some());
        self.unmeasured |= link.is_some();
        let mut anim = Animation {
            name: "".into(),
            clock: Clock { start: now, offset: spec.current_time, rate: spec.rate, paused: spec.paused.then_some(now) },
            handle: Handle::default(),
            own_play: false,
            own_timing: OwnTiming::default(),
            cancelled: false,
            duration: spec.duration.max(0.0),
            delay: spec.delay,
            count: spec.iterations.max(0.0),
            iteration_start: spec.iteration_start,
            direction: spec.direction,
            fill: spec.fill,
            easing: linear,
            composite: AnimationComposition::Replace,
            frames,
            ranged,
            over: false,
            started: false,
            turn: 0.0,
            link,
            progress_easing,
            source,
        };
        // Con lo que la linea de antes ya tuviera medido.
        anim.place_frames();
        match pos {
            Some(i) => {
                self.scripted[i].anim = anim;
                self.scripted[i].pseudo = spec.pseudo;
            }
            None => self.scripted.push(Scripted { node: n, pseudo: spec.pseudo, id, anim }),
        }
    }

    /// Si `n`, que pasa a `display: none`, sigue mostrandose mientras dura la transicion de
    /// `display` (con `allow-discrete`): la que ya corre, o la que empieza si se mostraba.
    fn leaving(&self, key: Key, was_shown: bool, a: &sillar_css::Animation) -> bool {
        if self.targets.get(&key).is_some_and(|t| t.transitions.contains_key(&LonghandId::display)) {
            return true;
        }
        let index = a.transition_property.iter().enumerate().rev().find(|(_, p)| match p {
            TransitionProperty::All => true,
            TransitionProperty::None => false,
            TransitionProperty::Named(name) => PropertyId::parse(&name.0).is_some_and(|p| p.longhands().contains(&LonghandId::display)),
        });
        was_shown && index.is_some_and(|(i, _)| a.transition_behavior.cycle(i) == Some(&TransitionBehavior::AllowDiscrete))
    }

    fn transition(&mut self, key: Key, old: Rc<ComputedStyle>, new: &Rc<ComputedStyle>, now: Instant) {
        let (node, pseudo) = key;
        let a = &new.animation;
        let room = MAX_ANIMATIONS.saturating_sub(self.total());
        let changed = old.diff(new);
        let t = self.targets.entry(key).or_default();
        // Lo que ya no cambia de destino sigue su curso; lo demas se cancela desde donde iba.
        let mut cancelled: HashMap<LonghandId, Transition> = HashMap::new();
        let listed = |id: LonghandId| {
            a.transition_property.iter().enumerate().rev().find(|(_, p)| match p {
                TransitionProperty::All => true,
                TransitionProperty::None => false,
                TransitionProperty::Named(name) => {
                    PropertyId::parse(&name.0).is_some_and(|p| p.longhands().iter().any(|l| l.physical(new.text.writing_mode, new.text.direction) == id))
                }
            })
        };
        for (id, x) in std::mem::take(&mut t.transitions) {
            if new.get(id) == x.to && listed(id).is_some() {
                t.transitions.insert(id, x);
            } else {
                self.events.push(Event {
                    node,
                    pseudo,
                    kind: "transitioncancel",
                    name: id.name().into(),
                    elapsed: x.active(now),
                    id: x.handle.id,
                    late: f32::INFINITY,
                    generation: x.generation,
                });
                remember(&mut self.done, as_cancelled(x.info((node, pseudo), id.name().into(), now)));
                cancelled.insert(id, x);
            }
        }
        for id in changed.into_iter().take(room) {
            if (LonghandId::transition_property.index()..=LonghandId::timeline_scope.index()).contains(&id.index()) || id == LonghandId::interpolate_size {
                continue;
            }
            let Some((i, _)) = listed(id) else { continue };
            let duration = a.transition_duration.cycle(i).map_or(0.0, |d| d.0).max(0.0);
            let delay = a.transition_delay.cycle(i).map_or(0.0, |d| d.0);
            let to = new.get(id);
            if t.transitions.get(&id).is_some_and(|x| x.to == to) {
                continue;
            }
            // Una transicion interrumpida sigue desde el valor que mostraba, no desde el final.
            let running = cancelled.remove(&id);
            let from = running.as_ref().map_or_else(|| old.get(id), |x| x.value(now));
            let keywords = new.rare.interpolate_size == InterpolateSize::AllowKeywords;
            let (mut a_end, mut b_end) = (from.clone(), to.clone());
            if keywords {
                allow_keyword_sizes(&mut a_end, &mut b_end);
            }
            let discrete = a_end.lerp(&b_end, 0.5).is_none() && !matches!(from, PropertyValue::visibility(_));
            let allowed = a.transition_behavior.cycle(i) == Some(&TransitionBehavior::AllowDiscrete);
            if duration + delay <= 0.0 || from == to || (discrete && !allowed) {
                continue;
            }
            let easing = a.transition_timing_function.cycle(i).cloned().unwrap_or(Easing::EASE);
            self.last_id += 1;
            let mut x = Transition {
                reverse_from: from.clone(),
                from,
                to,
                clock: Clock::new(now),
                handle: Handle { id: self.last_id, ..Handle::default() },
                generation: self.pass,
                delay,
                duration,
                easing,
                started: false,
                shortening: 1.0,
                keywords,
            };
            x.reverse(running, now);
            self.events.push(Event {
                node,
                pseudo,
                kind: "transitionrun",
                name: id.name().into(),
                elapsed: (-x.delay).clamp(0.0, x.duration),
                id: x.handle.id,
                late: f32::INFINITY,
                generation: x.generation,
            });
            t.transitions.insert(id, x);
        }
    }

    /// Las de propiedades personalizadas: las nombradas en `transition-property` y, con `all`,
    /// las registradas.
    fn transition_custom(&mut self, key: Key, old: &ComputedStyle, new: &ComputedStyle, registry: &Registry, now: Instant) {
        let (node, pseudo) = key;
        let a = &new.animation;
        let t = self.targets.entry(key).or_default();
        // Que entrada de `transition-property` manda en cada una: la ultima que la nombra.
        let mut listed: HashMap<Rc<str>, usize> = HashMap::new();
        if !Rc::ptr_eq(&old.custom, &new.custom) || !t.custom_transitions.is_empty() {
            for (i, p) in a.transition_property.iter().enumerate() {
                match p {
                    TransitionProperty::All => listed.extend(registry.names().map(|name| (name.clone(), i))),
                    TransitionProperty::None => {}
                    TransitionProperty::Named(name) if name.0.starts_with("--") => {
                        listed.insert(name.0.clone(), i);
                    }
                    TransitionProperty::Named(_) => {}
                }
            }
        }
        let mut cancelled: HashMap<Rc<str>, Transition<Custom>> = HashMap::new();
        for (name, x) in std::mem::take(&mut t.custom_transitions) {
            if listed.contains_key(&name) && new.custom.get(&name) == x.to.as_ref() {
                t.custom_transitions.insert(name, x);
            } else {
                self.events.push(Event {
                    node,
                    pseudo,
                    kind: "transitioncancel",
                    name: name.clone(),
                    elapsed: x.active(now),
                    id: x.handle.id,
                    late: f32::INFINITY,
                    generation: x.generation,
                });
                remember(&mut self.done, as_cancelled(x.info((node, pseudo), name.clone(), now)));
                cancelled.insert(name, x);
            }
        }
        let mut names: Vec<(Rc<str>, usize)> = listed.into_iter().collect();
        names.sort_unstable();
        for (name, i) in names {
            let to = new.custom.get(&name).cloned();
            if old.custom.get(&name) == to.as_ref() || t.custom_transitions.contains_key(&name) || t.custom_transitions.len() >= MAX_ANIMATIONS {
                continue;
            }
            let duration = a.transition_duration.cycle(i).map_or(0.0, |d| d.0).max(0.0);
            let delay = a.transition_delay.cycle(i).map_or(0.0, |d| d.0);
            let running = cancelled.remove(&name);
            let from = running.as_ref().map_or_else(|| old.custom.get(&name).cloned(), |x| x.custom_value(registry, &name, now));
            let discrete = !registry.mix(&name, &from, &to, 0.5).1;
            let allowed = a.transition_behavior.cycle(i) == Some(&TransitionBehavior::AllowDiscrete);
            if duration + delay <= 0.0 || from == to || (discrete && !allowed) {
                continue;
            }
            let easing = a.transition_timing_function.cycle(i).cloned().unwrap_or(Easing::EASE);
            self.last_id += 1;
            let mut x = Transition {
                reverse_from: from.clone(),
                from,
                to,
                clock: Clock::new(now),
                handle: Handle { id: self.last_id, ..Handle::default() },
                generation: self.pass,
                delay,
                duration,
                easing,
                started: false,
                shortening: 1.0,
                keywords: false,
            };
            x.reverse(running, now);
            self.events.push(Event {
                node,
                pseudo,
                kind: "transitionrun",
                name: name.clone(),
                elapsed: (-x.delay).clamp(0.0, x.duration),
                id: x.handle.id,
                late: f32::INFINITY,
                generation: x.generation,
            });
            t.custom_transitions.insert(name, x);
        }
    }

    fn animate(&mut self, doc: &Document, styles: &mut StyleEngine, state: &dyn ElementState, (key, st, named): (Key, &Rc<ComputedStyle>, bool), now: Instant) {
        let (node, pseudo) = key;
        let a = st.animation.clone();
        let room = MAX_ANIMATIONS.saturating_sub(self.total());
        let mut old = std::mem::take(&mut self.targets.entry(key).or_default().animations);
        let mut list = Vec::new();
        for (i, name) in a.animation_name.iter().enumerate().take(if named { room.min(64) } else { 0 }).rev() {
            let AnimationName::Name(name) = name else { continue };
            let Some(rule) = styles.keyframes_for(doc, node, st, &name.0) else {
                if self.waiting.len() < MAX_ANIMATIONS || self.waiting.contains_key(&key) {
                    self.waiting.entry(key).or_default().push(name.0.clone());
                }
                continue;
            };
            let mut kept = old.iter().rposition(|o| o.name == name.0).map(|k| old.remove(k));
            let same = |o: &Animation| !self.recounted && o.source.as_ref().is_some_and(|(r, b)| Rc::ptr_eq(r, &rule) && (Rc::ptr_eq(b, st) || **b == **st));
            let reuse = kept.as_mut().filter(|o| same(o)).map(|o| (std::mem::take(&mut o.frames), o.ranged.take()));
            let stop = a.animation_play_state.cycle(i) == Some(&AnimationPlayState::Paused);
            let old_link = kept.as_mut().and_then(|o| o.link.take());
            let mut run = match &kept {
                Some(o) => (o.clock, o.handle, o.own_play, o.own_timing.clone(), o.cancelled, o.over, o.started, o.turn),
                None => {
                    self.last_id += 1;
                    (Clock::new(now), Handle { id: self.last_id, ..Handle::default() }, false, OwnTiming::default(), false, false, false, 0.0)
                }
            };
            if !run.2 && run.0.set_paused(stop, now) && kept.is_some() {
                run.1.rev = run.1.rev.wrapping_add(1);
            }
            let (mut clock, handle, own_play, own_timing, cancelled, over, started, turn) = run;
            // Lo que dio un script con `updateTiming` manda sobre el estilo.
            let timeline = a.animation_timeline.cycle(i).cloned().unwrap_or(AnimationTimeline::Auto);
            let given = own_timing.duration.or_else(|| a.animation_duration.cycle(i).and_then(|d| d.0).map(|d| d.0.max(0.0)));
            let delay = own_timing.delay.unwrap_or_else(|| a.animation_delay.cycle(i).map_or(0.0, |d| d.0));
            let count = own_timing.count.unwrap_or_else(|| match a.animation_iteration_count.cycle(i) {
                Some(IterationCount::Infinite) => f32::INFINITY,
                Some(IterationCount::Number(v)) => v.max(0.0),
                None => 1.0,
            });
            // Con `auto`, una ligada reparte la linea entre sus vueltas y los retrasos en segundos
            // no cuentan.
            let (duration, delay) = match given {
                // Repartir la linea entre vueltas sin fin deja cada una en cero.
                Some(_) if timeline != AnimationTimeline::Auto && !count.is_finite() => (0.0, 0.0),
                Some(d) => (d, delay),
                None if timeline != AnimationTimeline::Auto => (if count > 0.0 { count.recip() } else { 0.0 }, 0.0),
                None => (0.0, delay),
            };
            let unlinked = old_link.as_ref().filter(|_| timeline == AnimationTimeline::Auto);
            if let Some(old) = unlinked {
                unlink(&mut clock, old, whole(delay, duration, count), now);
            }
            let range = own_timing.range.clone().unwrap_or_else(|| Attachment {
                start: a.animation_range_start.cycle(i).map_or(RangeBound::NORMAL, |r| r.0.clone()),
                end: a.animation_range_end.cycle(i).map_or(RangeBound::NORMAL, |r| r.0.clone()),
            });
            let mut link = Link::new(LinkSource::Css(timeline), range, old_link);
            if let Some(link) = &mut link {
                link.shared_out = given.is_none();
                self.linked.insert(key);
                self.unmeasured |= link.state == TimelineState::Inactive;
            }
            let direction = own_timing.direction.or_else(|| a.animation_direction.cycle(i).copied()).unwrap_or(AnimationDirection::Normal);
            let fill = own_timing.fill.or_else(|| a.animation_fill_mode.cycle(i).copied()).unwrap_or(AnimationFillMode::None);
            let (frames, ranged) = match reuse {
                Some(f) => f,
                None => {
                    self.resolved += 1;
                    let declared = frames(doc, styles, state, key, &rule);
                    if declared.iter().any(|f| f.range.is_some()) { (Vec::new(), Some(declared.into())) } else { (place(declared, None, 0.0, st), None) }
                }
            };
            list.push(Animation {
                name: name.0.clone(),
                clock,
                handle,
                own_play,
                own_timing,
                cancelled,
                duration,
                delay,
                count,
                iteration_start: 0.0,
                direction,
                fill,
                easing: a.animation_timing_function.cycle(i).cloned().unwrap_or(Easing::EASE),
                composite: a.animation_composition.cycle(i).copied().unwrap_or(AnimationComposition::Replace),
                frames,
                ranged,
                over,
                started,
                turn,
                link,
                progress_easing: None,
                source: Some((rule.clone(), st.clone())),
            });
            if let Some(run) = list.last_mut() {
                run.place_frames();
            }
        }
        list.reverse();
        // Las que salieron de `animation-name` sin acabar se cancelan.
        for o in old.iter().filter(|o| o.cancels()) {
            self.events.push(Event {
                node,
                pseudo,
                kind: "animationcancel",
                name: o.name.clone(),
                elapsed: o.active(now),
                id: o.handle.id,
                late: f32::INFINITY,
                generation: 0,
            });
            remember(&mut self.done, as_cancelled(o.info((node, pseudo), 0, now)));
        }
        if let Some(t) = self.targets.get_mut(&key) {
            t.animations = list;
        }
    }

    /// Impone los valores de este instante. Devuelve `true` si hay que recalcular estilos: no si
    /// son los que ya tenian (otra pasada en el mismo instante, o una animacion detenida).
    pub fn apply(&mut self, styles: &mut StyleEngine, now: Instant) -> bool {
        let mut changed = false;
        let registry = styles.registry();
        // Las de scripts van por encima de las de CSS y de las transiciones.
        let mut scripted: HashMap<Key, Vec<&mut Animation>> = HashMap::new();
        for s in &mut self.scripted {
            scripted.entry((s.node, s.pseudo)).or_default().push(&mut s.anim);
        }
        let mut done = Vec::new();
        for (&(node, pseudo), t) in &mut self.targets {
            let mut out = Sample { keywords: allows_keywords(styles, (node, pseudo)), ..Sample::default() };
            for a in t.animations.iter_mut().filter(|a| !a.cancelled) {
                let was = a.over;
                a.sample(now, &registry, None, &mut out);
                if a.link.is_some() {
                    a.link_events(node, pseudo, now, &mut self.events);
                    continue;
                }
                let local = a.local(now);
                let active_len = a.duration * a.count;
                if !a.started && (local >= 0.0 || a.over) {
                    a.started = true;
                    // Las vueltas que se salta al empezar no se avisan (CSS Animations 2, 4.2).
                    a.turn = if a.duration > 0.0 && local > 0.0 { (local / a.duration).floor() } else { 0.0 };
                    let elapsed = (-a.delay).clamp(0.0, active_len.max(0.0));
                    self.events.push(Event {
                        node,
                        pseudo,
                        kind: "animationstart",
                        name: a.name.clone(),
                        elapsed,
                        id: a.handle.id,
                        late: local - elapsed,
                        generation: 0,
                    });
                }
                if !a.over && a.duration > 0.0 && local > 0.0 {
                    let turn = (local / a.duration).floor();
                    if turn > a.turn {
                        a.turn = turn;
                        self.events.push(Event {
                            node,
                            pseudo,
                            kind: "animationiteration",
                            name: a.name.clone(),
                            elapsed: turn * a.duration,
                            id: a.handle.id,
                            late: local - turn * a.duration,
                            generation: 0,
                        });
                    }
                }
                if a.over && !was {
                    self.events.push(Event {
                        node,
                        pseudo,
                        kind: "animationend",
                        name: a.name.clone(),
                        elapsed: active_len.max(0.0),
                        id: a.handle.id,
                        late: local - active_len.max(0.0),
                        generation: 0,
                    });
                }
            }
            if let Some(list) = scripted.remove(&(node, pseudo)) {
                let base = base_of(styles, (node, pseudo));
                for a in list {
                    a.sample(now, &registry, base.as_deref(), &mut out);
                }
            }
            // Una transicion en curso queda por encima de las animaciones, tambien de las de scripts.
            let mut above = Vec::new();
            t.transitions.retain(|id, x| {
                let elapsed = x.elapsed(now);
                if !x.started && elapsed >= x.delay {
                    x.started = true;
                    self.events.push(Event {
                        node,
                        pseudo,
                        kind: "transitionstart",
                        name: id.name().into(),
                        elapsed: (-x.delay).clamp(0.0, x.duration),
                        id: x.handle.id,
                        late: elapsed - x.delay.max(0.0),
                        generation: x.generation,
                    });
                }
                let ended = x.ended(elapsed);
                if ended {
                    self.events.push(Event {
                        node,
                        pseudo,
                        kind: "transitionend",
                        name: id.name().into(),
                        elapsed: x.duration,
                        id: x.handle.id,
                        late: elapsed - x.delay - x.duration,
                        generation: x.generation,
                    });
                    done.push(x.info((node, pseudo), id.name().into(), now));
                } else {
                    out.values.insert(*id, x.value(now));
                    above.push(*id);
                }
                !ended
            });
            t.custom_transitions.retain(|name, x| {
                let elapsed = x.elapsed(now);
                if !x.started && elapsed >= x.delay {
                    x.started = true;
                    self.events.push(Event {
                        node,
                        pseudo,
                        kind: "transitionstart",
                        name: name.clone(),
                        elapsed: (-x.delay).clamp(0.0, x.duration),
                        id: x.handle.id,
                        late: elapsed - x.delay.max(0.0),
                        generation: x.generation,
                    });
                }
                let ended = x.ended(elapsed);
                if ended {
                    self.events.push(Event {
                        node,
                        pseudo,
                        kind: "transitionend",
                        name: name.clone(),
                        elapsed: x.duration,
                        id: x.handle.id,
                        late: elapsed - x.delay - x.duration,
                        generation: x.generation,
                    });
                    done.push(x.info((node, pseudo), name.clone(), now));
                } else {
                    out.custom.insert(name.clone(), x.custom_value(&registry, name, now));
                }
                !ended
            });
            above.sort_unstable_by_key(|id| id.index());
            changed |= styles.set_above_important(node, pseudo, above);
            match pseudo {
                None => {
                    changed |= impose(styles, &mut self.applied, node, out.values);
                    changed |= impose_custom(styles, &mut self.applied_custom, node, out.custom);
                }
                Some(p) => changed |= impose_pseudo(styles, &mut self.applied_pseudo, (node, p), out),
            }
        }
        for ((n, pseudo), list) in scripted {
            let mut out = Sample { keywords: allows_keywords(styles, (n, pseudo)), ..Sample::default() };
            let base = base_of(styles, (n, pseudo));
            for a in list {
                a.sample(now, &registry, base.as_deref(), &mut out);
            }
            // Sin transicion que valga, nada de esto pasa por encima de lo importante.
            changed |= styles.set_above_important(n, pseudo, Vec::new());
            match pseudo {
                None => {
                    changed |= impose(styles, &mut self.applied, n, out.values);
                    changed |= impose_custom(styles, &mut self.applied_custom, n, out.custom);
                }
                Some(p) => changed |= impose_pseudo(styles, &mut self.applied_pseudo, (n, p), out),
            }
        }
        for info in done {
            remember(&mut self.done, info);
        }
        let live: HashSet<NodeId> = self.scripted.iter().filter(|s| s.pseudo.is_none()).map(|s| s.node).collect();
        let gone: Vec<NodeId> = self.applied.iter().copied().filter(|n| !self.targets.contains_key(&(*n, None)) && !live.contains(n)).collect();
        for n in gone {
            self.applied.remove(&n);
            changed |= styles.set_animated(n, None) | styles.set_above_important(n, None, Vec::new());
        }
        let gone: Vec<NodeId> = self.applied_custom.iter().copied().filter(|n| !self.targets.contains_key(&(*n, None)) && !live.contains(n)).collect();
        for n in gone {
            self.applied_custom.remove(&n);
            changed |= styles.set_animated_custom(n, None);
        }
        let live: HashSet<(NodeId, PseudoElement)> = self.scripted.iter().filter_map(|s| Some((s.node, s.pseudo?))).collect();
        let gone: Vec<(NodeId, PseudoElement)> =
            self.applied_pseudo.iter().copied().filter(|k| !self.targets.contains_key(&(k.0, Some(k.1))) && !live.contains(k)).collect();
        for k in gone {
            self.applied_pseudo.remove(&k);
            changed |= styles.set_animated_pseudo(k.0, k.1, None, None) | styles.set_above_important(k.0, Some(k.1), Vec::new());
        }
        // Sin scripts nadie recoge los avisos.
        if self.events.len() > MAX_ANIMATIONS {
            self.events.clear();
        }
        changed
    }

    /// Los avisos pendientes en el orden en que se lanzan (Web Animations 1, "update animations
    /// and send events"): por el momento en que les tocaba y, a la vez, por orden de composicion
    /// (transiciones antes que animaciones, arbol, pseudoelemento). Los de un mismo elemento
    /// conservan el de `animation-name`; los de sus transiciones, el nombre de la propiedad.
    pub fn take_events(&mut self, doc: &Document) -> Vec<Event> {
        let mut events = std::mem::take(&mut self.events);
        let pseudo = |p: Option<PseudoElement>| match p {
            None => 0,
            Some(PseudoElement::Marker) => 1,
            Some(PseudoElement::Before) => 2,
            Some(PseudoElement::After) => 4,
            Some(_) => 3,
        };
        let wanted: HashSet<NodeId> = events.iter().map(|e| e.node).collect();
        let places = if wanted.len() > 1 { tree_places(doc, wanted) } else { HashMap::new() };
        events.sort_by(|a, b| {
            let transition = |e: &Event| e.kind.starts_with("transition");
            let tree = || places.get(&a.node).cmp(&places.get(&b.node)).then_with(|| a.node.cmp(&b.node));
            // Al milisegundo, y sin distinguir -0: el ruido de las restas no rompe un empate.
            let late = |e: &Event| (e.late * 1000.0).round() + 0.0;
            late(b)
                .total_cmp(&late(a))
                .then_with(|| transition(b).cmp(&transition(a)))
                .then_with(|| a.generation.cmp(&b.generation))
                .then_with(tree)
                .then_with(|| pseudo(a.pseudo).cmp(&pseudo(b.pseudo)))
                .then_with(|| if transition(a) { a.name.cmp(&b.name) } else { std::cmp::Ordering::Equal })
        });
        events
    }

    /// Tras estar oculta, la pagina retoma las animaciones donde estaban.
    pub fn shift(&mut self, by: Duration) {
        for t in self.targets.values_mut() {
            t.transitions.values_mut().for_each(|x| x.clock.shift(by));
            t.custom_transitions.values_mut().for_each(|x| x.clock.shift(by));
            t.animations.iter_mut().for_each(|a| a.clock.shift(by));
        }
        self.scripted.iter_mut().for_each(|s| s.anim.clock.shift(by));
    }

    /// Las transiciones y animaciones de CSS de lo que `want` elija, sin orden. Las canceladas
    /// no salen.
    pub fn css_list(&mut self, want: impl Fn(NodeId, Option<PseudoElement>) -> bool, now: Instant) -> Vec<CssAnimation> {
        let mut out = Vec::new();
        for (&key, t) in self.targets.iter_mut().filter(|(k, _)| want(k.0, k.1)) {
            for (id, x) in &mut t.transitions {
                out.push(x.info(key, id.name().into(), now));
            }
            for (name, x) in &mut t.custom_transitions {
                out.push(x.info(key, name.clone(), now));
            }
            let shown = |a: &Animation| !a.cancelled && !a.link.as_ref().is_some_and(|l| l.state == TimelineState::Missing);
            for (i, a) in t.animations.iter_mut().enumerate().filter(|(_, a)| shown(a)) {
                out.push(a.info(key, i, now));
            }
        }
        out
    }

    /// Como esta ahora la transicion o animacion `id`; `None` si ya no existe. De una transicion
    /// terminada se contesta una sola vez.
    pub fn css_info(&mut self, id: u64, now: Instant) -> Option<CssAnimation> {
        for (&key, t) in &self.targets {
            if let Some((p, x)) = t.transitions.iter().find(|(_, x)| x.handle.id == id) {
                return Some(x.info(key, p.name().into(), now));
            }
            if let Some((name, x)) = t.custom_transitions.iter().find(|(_, x)| x.handle.id == id) {
                return Some(x.info(key, name.clone(), now));
            }
            if let Some((i, a)) = t.animations.iter().enumerate().find(|(_, a)| a.handle.id == id) {
                return Some(a.info(key, i, now));
            }
        }
        self.done.remove(&id)
    }

    /// Los fotogramas clave de `id`, y de quien es.
    pub fn css_frames(&self, id: u64) -> Option<(Key, Vec<CssFrame>)> {
        for (&key, t) in &self.targets {
            if let Some((p, x)) = t.transitions.iter().find(|(_, x)| x.handle.id == id) {
                let frame = |offset, v: &PropertyValue| CssFrame {
                    offset,
                    range: None,
                    easing: Easing::Linear,
                    composite: None,
                    values: vec![v.clone()],
                    custom: Vec::new(),
                };
                debug_assert_eq!(x.from.id(), *p);
                return Some((key, vec![frame(0.0, &x.from), frame(1.0, &x.to)]));
            }
            if let Some((name, x)) = t.custom_transitions.iter().find(|(_, x)| x.handle.id == id) {
                let frame = |offset, v: &Custom| CssFrame {
                    offset,
                    range: None,
                    easing: Easing::Linear,
                    composite: None,
                    values: Vec::new(),
                    custom: vec![(name.clone(), v.clone())],
                };
                return Some((key, vec![frame(0.0, &x.from), frame(1.0, &x.to)]));
            }
            if let Some(a) = t.animations.iter().find(|a| a.handle.id == id) {
                // Primero los de porcentaje, en orden, y detras los de tramos con nombre como se
                // declararon (css-animations-2 3.2); sin donde caer, su posicion es `NaN`.
                let mut listed: Vec<(f32, &Frame)> = a.frames.iter().filter(|f| f.range.is_none()).map(|f| (f.at, f)).collect();
                if let Some(declared) = &a.ranged {
                    listed.retain(|(_, f)| !f.values.is_empty() || !f.custom.is_empty());
                    let ranges = a.link.as_ref().and_then(|l| l.ranges.as_ref());
                    let lead = a.lead();
                    listed.extend(declared.iter().filter_map(|f| Some((f.range?, f))).map(|(r, f)| (ranged_at(r, ranges, lead).unwrap_or(f32::NAN), f)));
                }
                let frame = |&(offset, f): &(f32, &Frame)| CssFrame {
                    offset,
                    range: f.range,
                    easing: f.easing.clone().unwrap_or_else(|| a.easing.clone()),
                    composite: f.composite,
                    values: f.values.clone(),
                    custom: f.custom.clone(),
                };
                let empty = listed.iter().all(|(_, f)| f.values.is_empty() && f.custom.is_empty());
                return Some((key, if empty { Vec::new() } else { listed.iter().map(frame).collect() }));
            }
        }
        None
    }

    /// Aplica lo que pide un script a `id`. Devuelve su revision, o `None` si no existe.
    pub fn css_control(&mut self, id: u64, control: CssControl, now: Instant) -> Option<u32> {
        let (events, done) = (&mut self.events, &mut self.done);
        for (&(node, pseudo), t) in &mut self.targets {
            if let Some(a) = t.animations.iter_mut().find(|a| a.handle.id == id) {
                match control.clone() {
                    CssControl::Playback { time, rate, paused, own } => {
                        a.clock = Clock { start: now, offset: time, rate, paused: paused.then_some(now) };
                        a.own_play |= own;
                        if a.cancelled {
                            a.cancelled = false;
                            a.started = false;
                            a.over = false;
                        }
                        a.handle.rev = a.handle.rev.wrapping_add(1);
                        self.unmeasured |= a.link.is_some();
                    }
                    CssControl::Linked { clock, rate, paused, own } => {
                        if let Some(link) = &mut a.link {
                            link.clock = clock;
                        }
                        a.clock = Clock { start: now, offset: 0.0, rate, paused: paused.then_some(now) };
                        a.own_play |= own;
                        if a.cancelled {
                            a.cancelled = false;
                            a.started = false;
                            a.over = false;
                        }
                        a.handle.rev = a.handle.rev.wrapping_add(1);
                        self.unmeasured = true;
                    }
                    CssControl::Range(range) => {
                        let [start, end] = *range;
                        let range = Attachment { start, end };
                        if let Some(link) = &mut a.link {
                            link.range = range.clone();
                            self.unmeasured = true;
                        }
                        a.own_timing.range = Some(range);
                    }
                    CssControl::Timing { delay, duration, count, direction, fill } => {
                        let own = &mut a.own_timing;
                        (own.delay, own.duration, own.count) =
                            (delay.or(own.delay), duration.map(|d| d.max(0.0)).or(own.duration), count.map(|c| c.max(0.0)).or(own.count));
                        (own.direction, own.fill) = (direction.or(own.direction), fill.or(own.fill));
                        a.delay = delay.unwrap_or(a.delay);
                        self.unmeasured |= a.link.is_some();
                        a.duration = own.duration.unwrap_or(a.duration);
                        a.count = own.count.unwrap_or(a.count);
                        a.direction = direction.unwrap_or(a.direction);
                        a.fill = fill.unwrap_or(a.fill);
                    }
                    CssControl::Cancel | CssControl::Detach => {
                        if control == CssControl::Cancel && !a.over && !a.cancelled {
                            events.push(Event {
                                node,
                                pseudo,
                                kind: "animationcancel",
                                name: a.name.clone(),
                                elapsed: a.active(now),
                                id,
                                late: f32::INFINITY,
                                generation: 0,
                            });
                        }
                        a.cancelled = true;
                    }
                }
                return Some(a.handle.rev);
            }
            if let Some(p) = t.transitions.iter().find(|(_, x)| x.handle.id == id).map(|(p, _)| *p) {
                let x = t.transitions.get_mut(&p)?;
                if matches!(control, CssControl::Cancel | CssControl::Detach) {
                    if control == CssControl::Cancel {
                        events.push(Event {
                            node,
                            pseudo,
                            kind: "transitioncancel",
                            name: p.name().into(),
                            elapsed: x.active(now),
                            id,
                            late: f32::INFINITY,
                            generation: 0,
                        });
                        remember(done, as_cancelled(x.info((node, pseudo), p.name().into(), now)));
                    }
                    let rev = x.handle.rev;
                    t.transitions.remove(&p);
                    return Some(rev);
                }
                return Some(x.control(control, now));
            }
            if let Some(name) = t.custom_transitions.iter().find(|(_, x)| x.handle.id == id).map(|(n, _)| n.clone()) {
                let x = t.custom_transitions.get_mut(&name)?;
                if matches!(control, CssControl::Cancel | CssControl::Detach) {
                    if control == CssControl::Cancel {
                        events.push(Event {
                            node,
                            pseudo,
                            kind: "transitioncancel",
                            name: name.clone(),
                            elapsed: x.active(now),
                            id,
                            late: f32::INFINITY,
                            generation: 0,
                        });
                        remember(done, as_cancelled(x.info((node, pseudo), name.clone(), now)));
                    }
                    let rev = x.handle.rev;
                    t.custom_transitions.remove(&name);
                    return Some(rev);
                }
                return Some(x.control(control, now));
            }
        }
        None
    }
}

/// El estilo de `key` sin los valores animados.
fn base_of(styles: &StyleEngine, (n, pseudo): Key) -> Option<Rc<ComputedStyle>> {
    match pseudo {
        None => styles.base_style(n),
        Some(p) => styles.base_pseudo_style(n, p),
    }
}

fn allows_keywords(styles: &StyleEngine, (n, pseudo): Key) -> bool {
    let style = match pseudo {
        None => styles.style(n),
        Some(p) => styles.pseudo_style(n, p),
    };
    style.is_some_and(|s| s.rare.interpolate_size == InterpolateSize::AllowKeywords)
}

/// Como `interpolate`, dejando que un tamano de palabra clave se interpole si `keywords`.
fn interpolate_sizes(from: &PropertyValue, to: &PropertyValue, t: f32, keywords: bool) -> PropertyValue {
    if !keywords {
        return interpolate(from, to, t);
    }
    let (mut a, mut b) = (from.clone(), to.clone());
    allow_keyword_sizes(&mut a, &mut b);
    interpolate(&a, &b, t)
}

/// Impone a `n` los valores de este instante, o le retira los que tuviera si no hay ninguno.
fn impose(styles: &mut StyleEngine, applied: &mut HashSet<NodeId>, n: NodeId, values: HashMap<LonghandId, PropertyValue>) -> bool {
    if values.is_empty() {
        return applied.remove(&n) && styles.set_animated(n, None);
    }
    let mut v: Vec<PropertyValue> = values.into_values().collect();
    v.sort_unstable_by_key(|p| p.id());
    applied.insert(n);
    styles.set_animated(n, Some(v.into()))
}

/// Como [`impose`], para las propiedades personalizadas.
fn impose_custom(styles: &mut StyleEngine, applied: &mut HashSet<NodeId>, n: NodeId, values: HashMap<Rc<str>, Custom>) -> bool {
    if values.is_empty() {
        return applied.remove(&n) && styles.set_animated_custom(n, None);
    }
    let mut v: Vec<AnimatedCustom> = values.into_iter().collect();
    v.sort_unstable();
    applied.insert(n);
    styles.set_animated_custom(n, Some(v.into()))
}

/// Como [`impose`] e [`impose_custom`] a la vez, sobre un pseudoelemento.
fn impose_pseudo(styles: &mut StyleEngine, applied: &mut HashSet<(NodeId, PseudoElement)>, key: (NodeId, PseudoElement), out: Sample) -> bool {
    if out.values.is_empty() && out.custom.is_empty() {
        return applied.remove(&key) && styles.set_animated_pseudo(key.0, key.1, None, None);
    }
    let mut values: Vec<PropertyValue> = out.values.into_values().collect();
    values.sort_unstable_by_key(|p| p.id());
    let mut custom: Vec<AnimatedCustom> = out.custom.into_iter().collect();
    custom.sort_unstable();
    applied.insert(key);
    styles.set_animated_pseudo(key.0, key.1, (!values.is_empty()).then(|| values.into()), (!custom.is_empty()).then(|| custom.into()))
}

impl<V: Clone + PartialEq> Transition<V> {
    fn elapsed(&self, now: Instant) -> f32 {
        self.clock.time(now)
    }
    /// Acabo: paso su final, o volvio al principio si un script la puso hacia atras. Detenida no
    /// acaba.
    fn ended(&self, elapsed: f32) -> bool {
        self.clock.paused.is_none() && if self.clock.rate < 0.0 { elapsed <= 0.0 } else { elapsed >= self.delay + self.duration }
    }
    /// Lo que un script pide, salvo cancelarla.
    fn control(&mut self, control: CssControl, now: Instant) -> u32 {
        match control {
            CssControl::Playback { time, rate, paused, .. } => {
                self.clock = Clock { start: now, offset: time, rate, paused: paused.then_some(now) };
                self.handle.rev = self.handle.rev.wrapping_add(1);
            }
            CssControl::Timing { delay, duration, .. } => {
                self.delay = delay.unwrap_or(self.delay);
                self.duration = duration.map_or(self.duration, |d| d.max(0.0));
            }
            // Una transicion no sigue ninguna linea.
            CssControl::Linked { .. } | CssControl::Range(_) | CssControl::Cancel | CssControl::Detach => {}
        }
        self.handle.rev
    }
    fn info(&self, (node, pseudo): Key, name: Rc<str>, now: Instant) -> CssAnimation {
        let time = self.elapsed(now);
        CssAnimation {
            id: self.handle.id,
            node,
            pseudo,
            transition: true,
            name,
            order: self.generation,
            time,
            link: None,
            paused: self.clock.paused.is_some(),
            rate: self.clock.rate,
            rev: self.handle.rev,
            delay: self.delay,
            duration: self.duration,
            count: 1.0,
            direction: AnimationDirection::Normal,
            fill: AnimationFillMode::Backwards,
            easing: self.easing.clone(),
            cancelled: false,
            finished: self.ended(time),
            removed: false,
        }
    }
    /// Parte recorrida, de 0 a 1. Sin duracion, todo al pasar el retraso.
    fn progress(&self, now: Instant) -> f32 {
        let past = self.elapsed(now) - self.delay;
        if self.duration > 0.0 {
            (past / self.duration).clamp(0.0, 1.0)
        } else if past >= 0.0 {
            1.0
        } else {
            0.0
        }
    }
    /// Lo que da la curva; `None` mientras el valor es el de partida tal cual: durante el retraso,
    /// o al empezar si la curva no salta. `steps(2, start)` si da ya su primer salto (CSS Easing 1, 2.3).
    fn eased(&self, now: Instant) -> Option<f32> {
        if self.elapsed(now) < self.delay {
            return None;
        }
        let p = self.progress(now);
        Some(self.easing.eval(p)).filter(|t| p != 0.0 || *t != 0.0)
    }
    /// Tiempo de la fase activa (para `elapsedTime`).
    fn active(&self, now: Instant) -> f32 {
        (self.elapsed(now) - self.delay).clamp(0.0, self.duration)
    }
    /// Volver al valor de partida de la que se interrumpio tarda lo que esta llevaba.
    fn reverse(&mut self, interrupted: Option<Self>, now: Instant) {
        let Some(x) = interrupted.filter(|x| x.reverse_from == self.to) else { return };
        let done = x.easing.eval(x.progress(now));
        self.shortening = (done * x.shortening + (1.0 - x.shortening)).abs().clamp(0.0, 1.0);
        self.reverse_from = x.to;
        self.duration *= self.shortening;
        if self.delay < 0.0 {
            self.delay *= self.shortening;
        }
    }
}

impl Transition {
    fn value(&self, now: Instant) -> PropertyValue {
        let Some(t) = self.eased(now) else { return self.from.clone() };
        interpolate_sizes(&self.from, &self.to, t, self.keywords)
    }
}

impl Transition<Custom> {
    fn custom_value(&self, registry: &Registry, name: &str, now: Instant) -> Custom {
        let Some(t) = self.eased(now) else { return self.from.clone() };
        registry.mix(name, &self.from, &self.to, t).0
    }
}

impl Animation {
    pub(crate) fn id(&self) -> u64 {
        self.handle.id
    }

    pub(crate) fn has_ranged_frames(&self) -> bool {
        self.ranged.is_some()
    }

    /// Que parte del tramo ocupa el retraso: las posiciones son las de una sola vuelta.
    fn lead(&self) -> f32 {
        let total = self.delay + self.duration;
        if total.is_finite() && total > 0.0 { self.delay / total } else { 0.0 }
    }

    /// Vuelve a situar los fotogramas en tramos con nombre segun donde caigan ahora.
    pub(crate) fn place_frames(&mut self) {
        let lead = self.lead();
        let (Some(declared), Some((_, base))) = (&self.ranged, &self.source) else { return };
        let ranges = self.link.as_ref().and_then(|l| l.ranges.as_ref());
        self.frames = place(declared.to_vec(), ranges, lead, base);
    }

    /// Tiempo local desde el final del retraso (negativo mientras dura).
    pub(crate) fn local(&self, now: Instant) -> f32 {
        self.time(now) - self.delay
    }
    /// Avanza con el tiempo.
    fn moving(&self) -> bool {
        !self.over && !self.cancelled && self.clock.paused.is_none() && self.link.is_none()
    }
    fn info(&self, (node, pseudo): Key, index: usize, now: Instant) -> CssAnimation {
        CssAnimation {
            id: self.handle.id,
            node,
            pseudo,
            transition: false,
            name: self.name.clone(),
            order: index as u32,
            time: self.time(now),
            paused: self.clock.paused.is_some(),
            rate: self.clock.rate,
            rev: self.handle.rev,
            delay: self.delay,
            duration: if self.link.as_ref().is_some_and(|l| l.shared_out) { 0.0 } else { self.duration },
            count: self.count,
            // Si no dura nada, su final es el principio: esta acabada donde haya recorrido.
            link: self.link.as_ref().map(|l| Box::new(l.told())),
            direction: self.direction,
            fill: self.fill,
            easing: Easing::Linear,
            cancelled: self.cancelled,
            finished: false,
            removed: false,
        }
    }
    /// Tiempo de la fase activa (para `elapsedTime`).
    fn active(&self, now: Instant) -> f32 {
        let len = if self.count.is_finite() { self.duration * self.count } else { f32::MAX };
        self.local(now).clamp(0.0, len.max(0.0))
    }
    /// Anade a `out`, que trae lo que hay debajo, los valores de este instante; `base` es el
    /// estilo del elemento sin animaciones, que las de CSS ya traen consigo.
    fn sample(&mut self, now: Instant, registry: &Registry, base: Option<&ComputedStyle>, out: &mut Sample) {
        let t = self.local(now);
        let active = if self.duration > 0.0 { self.duration * self.count } else { 0.0 };
        // Un script puede volver atras en una que ya habia acabado.
        self.over = false;
        // Sin linea no hace nada.
        if self.link.as_ref().is_some_and(|l| l.progress(self.clock.rate).is_none()) {
            return;
        }
        let at_end = self.at_timeline_end() && t >= active;
        let backwards = matches!(self.fill, AnimationFillMode::Backwards | AnimationFillMode::Both);
        let forwards = matches!(self.fill, AnimationFillMode::Forwards | AnimationFillMode::Both);
        let overall = if t < 0.0 {
            if !backwards {
                return;
            }
            0.0
        } else if t >= active {
            self.over = !at_end;
            if !forwards && !at_end {
                return;
            }
            // Sin fin y de duracion cero queda en el final de una vuelta (web-animations-1).
            if self.count.is_finite() { self.count } else { 1.0 }
        } else {
            t / self.duration
        };
        let overall = overall + self.iteration_start;
        // Al acabar justo en el final de una vuelta, vale el final y no el principio de otra.
        let (mut turn, mut p) = (overall.floor(), overall.fract());
        if (self.over || at_end) && p == 0.0 && overall > 0.0 && self.count > 0.0 {
            (turn, p) = (turn - 1.0, 1.0);
        }
        let odd = turn as u64 % 2 == 1;
        let reverse = match self.direction {
            AnimationDirection::Normal => false,
            AnimationDirection::Reverse => true,
            AnimationDirection::Alternate => odd,
            AnimationDirection::AlternateReverse => !odd,
        };
        if reverse {
            p = 1.0 - p;
        }
        if let Some(e) = &self.progress_easing {
            p = e.eval(p);
        }
        let mut ids: HashSet<LonghandId> = HashSet::new();
        for f in &self.frames {
            ids.extend(f.values.iter().map(PropertyValue::id));
        }
        let base = self.source.as_ref().map(|s| &*s.1).or(base);
        // Solo si otra animacion o transicion dejo algo hay que mirar ahi.
        let stacked = !out.values.is_empty();
        for id in ids {
            let find = |f: &Frame| {
                let v = f.values.iter().find(|v| v.id() == id)?;
                Some((v.clone(), (!f.implicit.contains(&id)).then(|| f.composite.unwrap_or(self.composite))))
            };
            let Some((va, to)) = self.around(p, find) else { continue };
            // El valor de un fotograma, compuesto sobre lo que haya debajo.
            let compose = |(v, how): (PropertyValue, Option<AnimationComposition>)| {
                if how == Some(AnimationComposition::Replace) {
                    return v;
                }
                let under = if stacked { out.values.get(&id) } else { None };
                // Sin nada debajo, el extremo que falta de una de CSS es el que ya se calculo.
                if how.is_none() && under.is_none() && self.source.is_some() {
                    return v;
                }
                let Some(below) = under.cloned().or_else(|| base.map(|b| b.get(id))) else { return v };
                match how {
                    None => below,
                    Some(how) => {
                        let (mut below, mut over) = (below, v);
                        if out.keywords {
                            allow_keyword_sizes(&mut below, &mut over);
                        }
                        below.composite(&over, how == AnimationComposition::Accumulate).unwrap_or(over)
                    }
                }
            };
            let v = match to {
                Some((vb, k)) => interpolate_sizes(&compose(va), &compose(vb), k, out.keywords),
                None => compose(va),
            };
            out.values.insert(id, v);
        }
        let names: HashSet<&Rc<str>> = self.frames.iter().flat_map(|f| f.custom.iter().map(|c| &c.0)).collect();
        let stacked = !out.custom.is_empty();
        for name in names {
            let find = |f: &Frame| {
                let v = f.custom.iter().find(|c| c.0 == *name)?.1.clone();
                Some((v, (!f.implicit_custom.contains(name)).then(|| f.composite.unwrap_or(self.composite))))
            };
            let Some((va, to)) = self.around(p, find) else { continue };
            // Como con las demas propiedades.
            let compose = |(v, how): (Custom, Option<AnimationComposition>)| {
                if how == Some(AnimationComposition::Replace) {
                    return v;
                }
                let under = if stacked { out.custom.get(name) } else { None };
                if how.is_none() && under.is_none() && self.source.is_some() {
                    return v;
                }
                let Some(below) = under.cloned().or_else(|| base.map(|b| b.custom.get(name).cloned())) else { return v };
                match how {
                    None => below,
                    Some(how) => registry.composite(name, &below, &v, how == AnimationComposition::Accumulate),
                }
            };
            let v = match to {
                Some((vb, k)) => registry.mix(name, &compose(va), &compose(vb), k).0,
                None => compose(va),
            };
            out.custom.insert(name.clone(), v);
        }
    }

    /// El valor en el fotograma anterior a `p` y, si hay otro despues, el suyo con la parte
    /// recorrida entre los dos.
    fn around<V>(&self, p: f32, find: impl Fn(&Frame) -> Option<V>) -> Option<(V, Option<(V, f32)>)> {
        // Una curva puede sacar `p` de [0, 1]: fuera se prolonga el tramo de ese extremo, salvo
        // si en el hay dos fotogramas, y entonces vale el de fuera. En 1 justo se mezcla entero
        // el ultimo tramo: dos listas de distinto largo quedan repetidas como en medio.
        let double_end = || self.frames.iter().filter(|f| f.at >= 1.0 && find(f).is_some()).nth(1).is_some();
        let pick = if p >= 1.0 && !double_end() { 1.0f32.next_down() } else { p };
        let mut a: Option<(&Frame, V)> = None;
        let mut b: Option<(&Frame, V)> = None;
        for f in &self.frames {
            let Some(v) = find(f) else { continue };
            if f.at <= pick || a.is_none() {
                a = Some((f, v));
            } else {
                b = Some((f, v));
                break;
            }
        }
        let (fa, va) = a?;
        let to = b.filter(|(fb, _)| fb.at > fa.at).map(|(fb, vb)| {
            let k = (p - fa.at) / (fb.at - fa.at);
            (vb, fa.easing.as_ref().unwrap_or(&self.easing).eval(k))
        });
        Some((va, to))
    }
}

/// Valores de los fotogramas clave declarados para un elemento o pseudoelemento; [`place`] los
/// deja listos para muestrear.
fn frames(doc: &Document, styles: &mut StyleEngine, state: &dyn ElementState, key: Key, rule: &KeyframesRule) -> Vec<Frame> {
    let mut out: Vec<Frame> = Vec::new();
    for k in rule.frames.iter().take(256) {
        let st = match key.1 {
            None => styles.computed_style(doc, state, key.0, Some(&k.block)),
            Some(p) => styles.computed_pseudo_style(doc, state, key.0, p, &k.block),
        };
        let Some(st) = st else { continue };
        let mut easing = None;
        let mut composite = None;
        let mut ids = Vec::new();
        let mut custom: Vec<AnimatedCustom> = Vec::new();
        for d in k.block.declarations() {
            if let DeclId::Custom(name) = &d.id {
                custom.retain(|c| c.0 != *name);
                custom.push((name.clone(), st.custom.get(name).cloned()));
            }
            if let DeclId::Longhand(id) = &d.id {
                if *id == LonghandId::animation_timing_function {
                    easing = st.animation.animation_timing_function.first().cloned();
                } else if *id == LonghandId::animation_composition {
                    composite = st.animation.animation_composition.first().copied();
                } else if !(LonghandId::transition_property.index()..=LonghandId::timeline_scope.index()).contains(&id.index())
                    && *id != LonghandId::interpolate_size
                {
                    // Las de transiciones y animaciones no se animan.
                    ids.push(id.physical(st.text.writing_mode, st.text.direction));
                }
            }
        }
        let values: Vec<PropertyValue> = ids.into_iter().map(|id| st.get(id)).collect();
        for offset in &k.offsets {
            let range = offset.range.map(|r| (r, offset.at));
            let at = if range.is_some() { 0.0 } else { offset.at };
            match out.iter_mut().find(|f| f.at == at && f.range == range) {
                Some(f) => {
                    f.values.retain(|v| values.iter().all(|w| w.id() != v.id()));
                    f.values.extend(values.iter().cloned());
                    f.custom.retain(|v| custom.iter().all(|w| w.0 != v.0));
                    f.custom.extend(custom.iter().cloned());
                    f.easing = easing.clone().or(f.easing.take());
                    f.composite = composite.or(f.composite);
                }
                None => {
                    let (values, custom, easing) = (values.clone(), custom.clone(), easing.clone());
                    out.push(Frame { at, range, easing, values, custom, composite, implicit: Vec::new(), implicit_custom: Vec::new() });
                }
            }
        }
    }
    out
}

/// Donde cae, en el progreso de una vuelta, un fotograma puesto en un tramo con nombre; `None`
/// si la linea no lo tiene.
fn ranged_at((name, part): (TimelineRangeName, f32), ranges: Option<&NamedRanges>, lead: f32) -> Option<f32> {
    let &(from, to) = ranges?.get(name as usize)?;
    let at = (from + (to - from) * part - lead) / (1.0 - lead);
    at.is_finite().then_some(at)
}

/// Situa los fotogramas en tramos con nombre (los de un tramo que la linea no tiene no cuentan:
/// scroll-animations-1 4.1), los ordena y da su valor propio a los extremos que falten.
fn place(mut out: Vec<Frame>, ranges: Option<&NamedRanges>, lead: f32, base: &ComputedStyle) -> Vec<Frame> {
    out.retain_mut(|f| {
        let Some(range) = f.range else { return true };
        let Some(at) = ranged_at(range, ranges, lead) else { return false };
        f.at = at;
        true
    });
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    let ids: HashSet<LonghandId> = out.iter().flat_map(|f| f.values.iter().map(PropertyValue::id)).collect();
    let names: HashSet<Rc<str>> = out.iter().flat_map(|f| f.custom.iter().map(|c| c.0.clone())).collect();
    for at in [0.0, 1.0] {
        // Lo que ya tiene un fotograma en ese extremo o mas alla no necesita otro.
        let beyond = |f: &&Frame| if at == 0.0 { f.at <= 0.0 } else { f.at >= 1.0 };
        let missing: Vec<LonghandId> = ids.iter().copied().filter(|id| !out.iter().filter(beyond).any(|f| f.values.iter().any(|v| v.id() == *id))).collect();
        let missing_custom: Vec<Rc<str>> = names.iter().filter(|n| !out.iter().filter(beyond).any(|f| f.custom.iter().any(|c| c.0 == **n))).cloned().collect();
        if missing.is_empty() && missing_custom.is_empty() && out.iter().any(|f| beyond(&f)) {
            continue;
        }
        let i = match out.iter().position(|f| f.at == at) {
            Some(i) => i,
            None => {
                let i = out.partition_point(|f| f.at < at);
                let empty = Frame {
                    at,
                    range: None,
                    easing: None,
                    values: Vec::new(),
                    custom: Vec::new(),
                    composite: None,
                    implicit: Vec::new(),
                    implicit_custom: Vec::new(),
                };
                out.insert(i, empty);
                i
            }
        };
        let f = &mut out[i];
        for id in missing {
            f.values.push(base.get(id));
            f.implicit.push(id);
        }
        for name in missing_custom {
            f.custom.push((name.clone(), base.custom.get(&name).cloned()));
            f.implicit_custom.push(name);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_css::{Device, KeyframeOffset, NoState, Origin, ParseOptions, StyleSheet};

    fn setup(css: &str) -> (Document, StyleEngine, NodeId, Animations) {
        let doc = sillar_html::parse_document("<div id=a>x</div>", sillar_html::ParserOptions::default());
        let mut s = StyleEngine::new(Device::default());
        s.add_sheet(Rc::new(StyleSheet::parse(css, ParseOptions::default())), Origin::Author);
        s.restyle(&doc, &NoState);
        let n = doc.element_by_id("a").unwrap();
        (doc, s, n, Animations::default())
    }

    fn opacity(doc: &Document, s: &mut StyleEngine, n: NodeId) -> f32 {
        s.restyle(doc, &NoState);
        s.style(n).unwrap().effects.opacity.0
    }

    #[test]
    fn transition_runs_and_ends() {
        let (mut doc, mut s, n, mut a) = setup("#a{opacity:1;transition:opacity 1s linear} #a.x{opacity:0}");
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        assert!(!a.running());
        doc.set_attr(n, "class", "x");
        s.attribute_changed(&doc, n, "class", None);
        s.restyle(&doc, &NoState);
        a.detect(&doc, &mut s, &NoState, t0);
        assert!(a.running());
        assert!(a.apply(&mut s, t0 + Duration::from_millis(250)));
        assert!((opacity(&doc, &mut s, n) - 0.75).abs() < 0.01);
        a.apply(&mut s, t0 + Duration::from_millis(1001));
        assert_eq!(opacity(&doc, &mut s, n), 0.0);
        assert!(!a.running());
        let seen: Vec<(&str, &str, f32)> = a.events.iter().map(|e| (e.kind, &*e.name, e.elapsed)).collect();
        assert_eq!(seen, vec![("transitionrun", "opacity", 0.0), ("transitionstart", "opacity", 0.0), ("transitionend", "opacity", 1.0)]);
    }

    /// Una pasada de estilos que toca un elemento animado sin cambiar su estilo no vuelve a
    /// resolver los fotogramas clave (una cascada por fotograma): en AliExpress eran 0,8 ms por
    /// consulta de layout. Si cambia el estilo, si.
    #[test]
    fn keyframes_are_resolved_again_only_when_the_style_changes() {
        let (mut doc, mut s, n, mut a) = setup("@keyframes k{from{opacity:.2} to{opacity:.8}} #a{animation:k 1s linear infinite} #a.y{font-size:30px}");
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        assert_eq!(a.resolved, 1);
        doc.set_attr(n, "title", "t");
        s.attribute_changed(&doc, n, "title", None);
        s.restyle(&doc, &NoState);
        a.detect_in(&doc, &mut s, &NoState, t0, Some(vec![n]));
        assert_eq!(a.resolved, 1, "mismo estilo: mismos fotogramas");
        doc.set_attr(n, "class", "y");
        s.attribute_changed(&doc, n, "class", None);
        s.restyle(&doc, &NoState);
        a.detect_in(&doc, &mut s, &NoState, t0, Some(vec![n]));
        assert_eq!(a.resolved, 2, "otro estilo: se resuelven de nuevo");
    }

    /// Como en Blink, lo que mueve una animacion no inicia transiciones (`transition: all`): se
    /// decide con el estilo base. Y repetir el mismo instante no pide otra pasada.
    #[test]
    fn animated_values_do_not_start_transitions() {
        let (doc, mut s, n, mut a) = setup("@keyframes k{from{opacity:.2} to{opacity:.8}} #a{animation:k 1s linear infinite;transition:all 1s}");
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        for ms in [100, 200, 300] {
            let t = t0 + Duration::from_millis(ms);
            assert!(a.apply(&mut s, t));
            s.restyle(&doc, &NoState);
            a.detect_in(&doc, &mut s, &NoState, t, Some(vec![n]));
            assert!(!a.apply(&mut s, t), "mismo instante, mismos valores");
        }
        assert!(a.targets[&(n, None)].transitions.is_empty());
        assert!((s.style(n).unwrap().effects.opacity.0 - 0.38).abs() < 0.01);
        assert_eq!(s.base_style(n).unwrap().effects.opacity.0, 1.0);
    }

    /// Las de `::before` y `::after` son suyas: su estilo, sus avisos y su cancelacion cuando
    /// dejan de generar caja.
    #[test]
    fn pseudo_elements_animate_on_their_own() {
        use PseudoElement::{After, Before};
        let (mut doc, mut s, n, mut a) = setup(
            "@keyframes k{from{opacity:.2} to{opacity:.8}} #a::before{content:'b';animation:k 1s linear infinite}
             #a::after{content:'a';transition:opacity 1s linear} #a.x::after{opacity:0} #a.y::before{content:none}",
        );
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        let shown = |doc: &Document, s: &mut StyleEngine, p| {
            s.restyle(doc, &NoState);
            (s.pseudo_style(n, p).unwrap().effects.opacity.0, s.base_pseudo_style(n, p).unwrap().effects.opacity.0)
        };
        assert!(a.apply(&mut s, t0 + Duration::from_millis(500)));
        let (now, base) = shown(&doc, &mut s, Before);
        assert!((now - 0.5).abs() < 0.01 && base == 1.0, "{now} {base}");
        assert_eq!(s.style(n).unwrap().effects.opacity.0, 1.0, "el elemento no se mueve");
        assert!(!a.apply(&mut s, t0 + Duration::from_millis(500)), "mismo instante, mismos valores");

        doc.set_attr(n, "class", "x");
        s.attribute_changed(&doc, n, "class", None);
        s.restyle(&doc, &NoState);
        a.detect_in(&doc, &mut s, &NoState, t0, Some(vec![n]));
        a.apply(&mut s, t0 + Duration::from_millis(250));
        let (now, base) = shown(&doc, &mut s, After);
        assert!((now - 0.75).abs() < 0.01 && base == 0.0, "{now} {base}");

        doc.set_attr(n, "class", "y");
        s.attribute_changed(&doc, n, "class", None);
        s.restyle(&doc, &NoState);
        a.detect_in(&doc, &mut s, &NoState, t0, Some(vec![n]));
        a.apply(&mut s, t0 + Duration::from_millis(300));
        s.restyle(&doc, &NoState);
        assert!(s.pseudo_style(n, Before).is_none());
        let seen: Vec<(Option<PseudoElement>, &str)> = a.events.iter().map(|e| (e.pseudo, e.kind)).collect();
        for want in [(Some(Before), "animationstart"), (Some(Before), "animationcancel"), (Some(After), "transitionrun"), (Some(After), "transitionstart")] {
            assert!(seen.contains(&want), "{want:?} en {seen:?}");
        }
        assert!(seen.iter().all(|e| e.0.is_some()), "{seen:?}");
    }

    #[test]
    fn a_pseudo_of_an_element_shown_again_starts_over() {
        let (mut doc, mut s, n, mut a) = setup("#a::after{content:'a';transition:opacity 1s linear} @starting-style{#a::after{opacity:0}} #a.x{display:none}");
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        a.apply(&mut s, t0 + Duration::from_secs(2));
        let t1 = t0 + Duration::from_secs(3);
        for class in ["x", ""] {
            doc.set_attr(n, "class", class);
            s.attribute_changed(&doc, n, "class", None);
            s.restyle(&doc, &NoState);
            a.detect_in(&doc, &mut s, &NoState, t1, Some(vec![n]));
        }
        a.apply(&mut s, t1 + Duration::from_millis(250));
        s.restyle(&doc, &NoState);
        let now = s.pseudo_style(n, PseudoElement::After).unwrap().effects.opacity.0;
        assert!((now - 0.25).abs() < 0.01, "{now}");
    }

    /// La regla que mueve el primer pseudoelemento llega con el valor que ha de transicionar.
    #[test]
    fn the_first_rule_that_moves_a_pseudo_element_can_bring_the_change() {
        let (doc, mut s, n, mut a) = setup("#a::after{content:'a';opacity:1}");
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        let sheet = StyleSheet::parse("#a::after{transition:opacity 1s linear;opacity:0}", ParseOptions::default());
        s.add_sheet(Rc::new(sheet), Origin::Author);
        s.restyle(&doc, &NoState);
        a.detect(&doc, &mut s, &NoState, t0);
        a.apply(&mut s, t0 + Duration::from_millis(250));
        s.restyle(&doc, &NoState);
        let now = s.pseudo_style(n, PseudoElement::After).unwrap().effects.opacity.0;
        assert!((now - 0.75).abs() < 0.01, "{now}");
    }

    #[test]
    fn removing_the_name_stops_the_animation_of_an_element_that_keeps_transitions() {
        let (doc, mut s, n, mut a) = setup("#a{opacity:1;transition:width 1s;animation:o 10s linear}@keyframes o{from{opacity:0}to{opacity:0}}");
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        let sheet = StyleSheet::parse("#a{animation:none}", ParseOptions::default());
        s.add_sheet(Rc::new(sheet), Origin::Author);
        s.restyle(&doc, &NoState);
        a.detect(&doc, &mut s, &NoState, t0);
        a.apply(&mut s, t0 + Duration::from_secs(1));
        s.restyle(&doc, &NoState);
        assert_eq!(s.style(n).unwrap().effects.opacity.0, 1.0);
        assert!(a.events.iter().any(|e| e.kind == "animationcancel"));
    }

    #[test]
    fn scripts_see_and_change_the_animations_of_the_style() {
        let (doc, mut s, _, mut a) = setup("#a{animation:o 10s 2s, o 20s;transition:width 1s;width:10px}@keyframes o{from{opacity:0}to{opacity:1}}");
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        let both = a.css_list(|_, _| true, t0);
        assert_eq!(both.iter().map(|x| x.duration).collect::<Vec<_>>(), [10.0, 20.0]);

        // Solo lo que se da; el estilo sigue mandando en lo demas.
        let only = CssControl::Timing { delay: None, duration: Some(5.0), count: None, direction: None, fill: None };
        a.css_control(both[0].id, only, t0).unwrap();
        let restyle = |s: &mut StyleEngine, css: &str| {
            s.add_sheet(Rc::new(StyleSheet::parse(css, ParseOptions::default())), Origin::Author);
            s.restyle(&doc, &NoState);
        };
        restyle(&mut s, "#a{animation-delay:3s, 0s;animation-duration:30s, 20s}");
        a.detect(&doc, &mut s, &NoState, t0);
        let first = a.css_info(both[0].id, t0).unwrap();
        assert_eq!((first.duration, first.delay), (5.0, 3.0));

        // Con dos del mismo nombre y uno que sobra, se queda la ultima.
        restyle(&mut s, "#a{animation-name:o}");
        a.detect(&doc, &mut s, &NoState, t0);
        let left = a.css_list(|_, _| true, t0);
        assert_eq!(left.iter().map(|x| x.id).collect::<Vec<_>>(), [both[1].id]);

        // Una propiedad que sale de `transition-property` cancela la suya.
        restyle(&mut s, "#a{animation:none;width:100px}");
        a.detect(&doc, &mut s, &NoState, t0);
        assert_eq!(a.css_list(|_, _| true, t0).len(), 1);
        restyle(&mut s, "#a{transition-property:height}");
        a.detect(&doc, &mut s, &NoState, t0);
        assert!(a.css_list(|_, _| true, t0).is_empty());
        assert!(a.events.iter().any(|e| e.kind == "transitioncancel"));
    }

    #[test]
    fn keyframes_alternate_and_fill() {
        let (doc, mut s, n, mut a) = setup("@keyframes k{50%{opacity:.5} to{opacity:0}} #a{animation:k 1s linear 2 alternate both}");
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        for (ms, v) in [(0, 1.0), (500, 0.5), (750, 0.25), (1250, 0.25), (5000, 1.0)] {
            a.apply(&mut s, t0 + Duration::from_millis(ms));
            let o = opacity(&doc, &mut s, n);
            assert!((o - v).abs() < 0.01, "{ms}: {o}");
        }
        assert!(!a.running());
    }

    #[test]
    fn keyframes_compose_over_what_is_underneath() {
        // Con `add`, lo del fotograma se suma al estilo base; el extremo que falta es lo de debajo,
        // que con dos animaciones es lo que deja la primera.
        let (doc, mut s, n, mut a) = setup(
            "@keyframes add{from,to{opacity:.25;animation-composition:add}} \
             @keyframes down{to{opacity:0}} #a{opacity:.5;animation:add 1s linear forwards}",
        );
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        a.apply(&mut s, t0 + Duration::from_millis(500));
        assert!((opacity(&doc, &mut s, n) - 0.75).abs() < 0.01);
        let (doc, mut s, n, mut a) =
            setup("@keyframes half{from,to{opacity:.5}} @keyframes down{to{opacity:0}} #a{animation:half 1s forwards, down 1s linear forwards}");
        a.detect(&doc, &mut s, &NoState, t0);
        a.apply(&mut s, t0 + Duration::from_millis(500));
        assert!((opacity(&doc, &mut s, n) - 0.25).abs() < 0.01);
    }

    #[test]
    fn script_animation_samples_and_holds() {
        let (doc, mut s, n, mut a) = setup("#a{opacity:1}");
        let t0 = Instant::now();
        let mut spec = ScriptAnimation {
            pseudo: None,
            keyframes: vec![(KeyframeOffset::plain(0.0), None, "opacity:0".into()), (KeyframeOffset::plain(1.0), None, "opacity:.5".into())],
            duration: 1.0,
            delay: 0.0,
            iterations: 1.0,
            iteration_start: 0.0,
            direction: AnimationDirection::Normal,
            fill: AnimationFillMode::Forwards,
            easing: "linear".into(),
            current_time: 0.5,
            rate: 0.5,
            paused: false,
            link: None,
        };
        a.set_scripted(&doc, &mut s, &NoState, (n, 7), Some(&spec), t0);
        assert!(a.running());
        // Medio segundo a media velocidad: de 0,5 a 0,75.
        a.apply(&mut s, t0 + Duration::from_millis(500));
        assert!((opacity(&doc, &mut s, n) - 0.375).abs() < 0.01);
        spec.paused = true;
        spec.current_time = 1.0;
        a.set_scripted(&doc, &mut s, &NoState, (n, 7), Some(&spec), t0);
        assert!(!a.running());
        a.apply(&mut s, t0 + Duration::from_secs(9));
        let o = opacity(&doc, &mut s, n);
        assert!((o - 0.5).abs() < 0.01, "rellena hacia delante: {o}");
        a.set_scripted(&doc, &mut s, &NoState, (n, 7), None, t0);
        a.apply(&mut s, t0);
        assert_eq!(opacity(&doc, &mut s, n), 1.0);
    }

    #[test]
    fn removed_animation_restores_style() {
        let (mut doc, mut s, n, mut a) = setup("@keyframes k{from,to{opacity:.5}} #a{animation:k 1s infinite} #a.x{animation:none}");
        let t0 = Instant::now();
        a.detect(&doc, &mut s, &NoState, t0);
        a.apply(&mut s, t0);
        assert_eq!(opacity(&doc, &mut s, n), 0.5);
        doc.set_attr(n, "class", "x");
        s.attribute_changed(&doc, n, "class", None);
        s.restyle(&doc, &NoState);
        a.detect(&doc, &mut s, &NoState, t0);
        a.apply(&mut s, t0);
        assert_eq!(opacity(&doc, &mut s, n), 1.0);
    }
}
