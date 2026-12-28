//! Lineas de tiempo de desplazamiento y de vista (scroll-animations-1): que caja sigue cada
//! animacion de `animation-timeline` y donde esta dentro del tramo que ocupa en ella. El muestreo
//! es de `sillar-anim` y la geometria de `sillar-layout`; aqui solo se unen.
//!
//! Interno del motor: se llama una vez por fotograma, con estilos y diseno al dia.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use sillar_anim::anim::{Animations, LinkSource, Measured, NamedRanges, Query, TimelinePosition, TimelineRange, TimelineRef, TimelineSample, TimelineState};
use sillar_css::values::{AnimationTimeline, AutoLength, RangeBound, Scroller, TimelineAxis, TimelineName, ViewInset};
use sillar_css::{ComputedStyle, NameScope, PseudoElement, StyleEngine, name_tree, tree_sees};
use sillar_dom::{Document, NodeId};
use sillar_layout::{Layout, ScrollMetrics, ViewSubject};
use std::rc::Rc;

mod names;
mod view;
use names::Found;
pub use names::Names;

/// Lo que hace falta para encontrar y medir las lineas.
pub struct Page<'a> {
    pub doc: &'a Document,
    pub styles: &'a StyleEngine,
    pub layout: &'a Layout,
    /// El elemento raiz, que representa al desplazamiento del documento.
    pub root: NodeId,
}

/// Mide la linea de cada animacion ligada. Devuelve `true` si alguna se ha movido y hay que
/// volver a aplicar las animaciones. Cuesta lo que las ligadas que haya; `names`, que es de
/// quien llama, solo existe mientras alguna siga un nombre.
pub fn update(anims: &mut Animations, page: &Page, names: &mut Option<Box<Names>>) -> bool {
    Names::keep(names, anims, page);
    let mut found = Found::new(names.as_deref());
    anims.update_timelines(&mut |query| page.measure(query, &mut found))
}

/// Para imprimir: las que siguen el desplazamiento del documento no estan activas en papel.
/// Devuelve si habia alguna; [`Animations::show_timelines`] las devuelve.
pub fn hide_document(anims: &mut Animations, page: &Page, names: &mut Option<Box<Names>>) -> bool {
    Names::keep(names, anims, page);
    let mut found = Found::new(names.as_deref());
    anims.hide_timelines(&mut |node, pseudo, timeline| page.source(node, pseudo, timeline, &mut found).is_some_and(|s| s.scroller(page) == page.root))
}

/// La linea que un script nombra: donde esta y donde cae en ella `range`.
pub fn sample(page: &Page, timeline: &TimelineRef, range: &TimelineRange) -> TimelineSample {
    let source = page.follow(timeline, None);
    let node = match &source {
        Source::Scroll(node, _) => Some(*node),
        Source::View(subject, ..) => Some(subject.scroller),
        Source::Inactive => None,
    };
    let position = page.scale(&source).map(|scale| {
        let start = attach(&range[0], 0.0, &scale);
        let end = attach(&range[1], 1.0, &scale);
        TimelinePosition { now: scale.now, range: (start, end), cover: scale.cover }
    });
    TimelineSample { source: node, position }
}

/// La linea que sigue la animacion de CSS `id`, para quien pida su `timeline`.
pub fn css_timeline(anims: &mut Animations, page: &Page, names: &mut Option<Box<Names>>, id: u64) -> Option<TimelineRef> {
    Names::keep(names, anims, page);
    let mut found = Found::new(names.as_deref());
    let (node, pseudo, LinkSource::Css(timeline)) = anims.css_link(id)? else { return None };
    page.declared_by_style(node, pseudo, timeline, &mut found).map(|(timeline, _)| timeline)
}

/// Lo que sigue una linea.
enum Source {
    /// El desplazamiento de esa caja en ese eje.
    Scroll(NodeId, TimelineAxis),
    /// Como se ve una caja mientras su contenedor se desplaza.
    View(ViewSubject, TimelineAxis, ViewInset),
    /// Hay linea, pero no esta activa.
    Inactive,
}

impl Source {
    fn scroller(&self, page: &Page) -> NodeId {
        match self {
            Source::Scroll(node, _) => *node,
            Source::View(subject, ..) => subject.scroller,
            // El nodo del documento, que nunca se desplaza.
            Source::Inactive => page.doc.root(),
        }
    }
}

/// Como declara un elemento un nombre.
enum Declared {
    Scroll(TimelineAxis),
    View(TimelineAxis, ViewInset),
}

/// El recorrido de un contenedor en el eje de una linea.
struct Run {
    /// Desplazamiento actual contado desde el principio, y el mayor posible.
    now: f32,
    max: f32,
    across: bool,
    /// De derecha a izquierda: el desplazamiento va hacia los negativos.
    reversed: bool,
}

impl Run {
    /// En un tope del recorrido (web-animations-2, "at timeline boundary").
    fn at_edge(&self) -> bool {
        self.now <= 0.5 || self.now >= self.max - 0.5
    }
}

/// La linea medida: en que desplazamiento esta su 0 %, cuanto mide y sus tramos con nombre.
struct Scale {
    now: f32,
    length: f32,
    ranges: Option<NamedRanges>,
    edge: bool,
    /// En una de vista, los desplazamientos de su 0 % y su 100 %.
    cover: Option<(f32, f32)>,
}

/// Donde cae `bound` en la linea, como fraccion de ella (scroll-animations-1, apendice A).
fn attach(bound: &RangeBound, normal: f32, scale: &Scale) -> f32 {
    let Some((name, offset)) = &bound.0 else { return normal };
    // Sin tramos con nombre, como los de la linea de un desplazamiento, vale la linea entera.
    let (from, to) = name.and_then(|n| scale.ranges.and_then(|r| r.get(n as usize).copied())).unwrap_or((0.0, 1.0));
    let at = from + offset.resolve((to - from) * scale.length) / scale.length;
    if at.is_nan() { normal } else { at.clamp(-FAR, FAR) }
}

/// Mas lejos que esto no hace falta distinguir, y los tiempos siguen siendo finitos.
const FAR: f32 = 1e12;

impl Page<'_> {
    /// Donde esta la linea de una ligada dentro del tramo que ocupa en ella.
    fn measure(&self, query: &Query, found: &mut Found) -> Measured {
        let Some(source) = self.source(query.node, query.pseudo, query.timeline, found) else {
            // Un nombre que nadie declara no la suelta: queda sin linea activa.
            let named = matches!(query.timeline, LinkSource::Css(AnimationTimeline::Name(_)));
            return if named { TimelineState::Inactive } else { TimelineState::Missing }.into();
        };
        let Some(scale) = self.scale(&source) else { return TimelineState::Inactive.into() };
        let (start, end) = (attach(&query.range.start, 0.0, &scale), attach(&query.range.end, 1.0, &scale));
        let length = end - start;
        // Un tramo vacio o del reves: antes de su principio, sin empezar; despues, acabada.
        let within = |p: f32| match length > 1e-9 {
            true => ((p - start) / length).clamp(-FAR, FAR),
            false if p < start => -1.0,
            false => 2.0,
        };
        let ranges = scale.ranges.filter(|_| query.named && length > 1e-9).map(|r| r.map(|(a, b)| (within(a), within(b))));
        Measured { state: TimelineState::At { at: within(scale.now), edge: scale.edge, now: scale.now, range: (start, end) }, ranges }
    }

    fn scale(&self, source: &Source) -> Option<Scale> {
        match source {
            Source::Scroll(node, axis) => self.scroll_scale(*node, *axis),
            Source::View(subject, axis, inset) => self.view_scale(subject, *axis, inset),
            Source::Inactive => None,
        }
    }

    /// La caja que sigue esa linea; `None` si no hay linea.
    fn source(&self, node: NodeId, pseudo: Option<PseudoElement>, timeline: &LinkSource, found: &mut Found) -> Option<Source> {
        match timeline {
            LinkSource::Own(timeline) => Some(self.follow(timeline, None)),
            LinkSource::Css(timeline) => self.declared_by_style(node, pseudo, timeline, found).map(|(t, of)| self.follow(&t, of)),
        }
    }

    /// La caja de una linea; `of` es el pseudoelemento de la que mira, que no se sabe medir.
    fn follow(&self, timeline: &TimelineRef, of: Option<PseudoElement>) -> Source {
        match timeline {
            TimelineRef::Scroll(None, _) => Source::Inactive,
            TimelineRef::Scroll(Some(node), axis) => Source::Scroll(self.scroller_of(*node), *axis),
            TimelineRef::View(node, axis, inset) => self.seen(*node, of, *axis, inset.clone()),
        }
    }

    /// En modo quirks, `scrollingElement` es `body` y representa al desplazamiento del documento.
    fn scroller_of(&self, node: NodeId) -> NodeId {
        let quirks = self.doc.quirks_mode == sillar_dom::QuirksMode::Quirks;
        let body = quirks && self.doc.flat_parent(node) == Some(self.root) && self.doc.element(node).is_some_and(|e| e.is_html("body"));
        if body && !self.layout.is_scroll_container(node) { self.root } else { node }
    }

    /// La linea que `animation-timeline` pone a `node`; con ella, el pseudoelemento si la que
    /// mira es la suya.
    fn declared_by_style(
        &self,
        node: NodeId,
        pseudo: Option<PseudoElement>,
        timeline: &AnimationTimeline,
        found: &mut Found,
    ) -> Option<(TimelineRef, Option<PseudoElement>)> {
        match timeline {
            // Con `auto` no hay enlace que medir.
            AnimationTimeline::Auto | AnimationTimeline::None => None,
            AnimationTimeline::Scroll(scroller, axis) => {
                let source = match scroller {
                    Scroller::Root => Some(self.root),
                    // La caja propia; la de un pseudoelemento no se sabe medir y queda inactiva.
                    Scroller::Itself => pseudo.is_none().then_some(node),
                    // El de un pseudoelemento empieza en el elemento que lo genera.
                    Scroller::Nearest if pseudo.is_some() && self.layout.is_scroll_container(node) => Some(node),
                    Scroller::Nearest => self.layout.scroll_container_of(node, self.root),
                };
                Some((TimelineRef::Scroll(source, *axis), None))
            }
            AnimationTimeline::View(axis, inset) => Some((TimelineRef::View(node, *axis, inset.clone()), pseudo)),
            // Un nombre que nadie declara no da linea.
            AnimationTimeline::Name(name) => self.named(node, pseudo, &name.0, found).map(|(at, of, declared)| match declared {
                Declared::Scroll(axis) => (TimelineRef::Scroll(Some(at), axis), None),
                Declared::View(axis, inset) => (TimelineRef::View(at, axis, inset), of),
            }),
        }
    }

    /// La linea de vista de una caja. La de un pseudoelemento no se sabe medir y queda inactiva.
    fn seen(&self, node: NodeId, pseudo: Option<PseudoElement>, axis: TimelineAxis, inset: ViewInset) -> Source {
        let subject = if pseudo.is_none() { self.layout.view_subject(node, self.root) } else { None };
        subject.map_or(Source::Inactive, |s| Source::View(s, axis, inset))
    }

    /// Con que declara `style`, el de `node`, el nombre `name`, si lo declara y se ve desde el arbol
    /// `from`. Del mismo nombre repetido vale el ultimo, y en un mismo elemento el de un
    /// desplazamiento gana al de una vista (scroll-animations-1 4.2).
    fn declared(&self, node: NodeId, style: Option<&Rc<ComputedStyle>>, name: &str, from: NodeId) -> Option<Declared> {
        let style = style?;
        let a = &style.animation;
        // Los nombres son de arbol: el de una sombra no se ve desde fuera de ella.
        let seen = |scope: NameScope| tree_sees(self.doc, from, name_tree(self.doc, node, scope));
        let last = |names: &[TimelineName]| names.iter().rposition(|n| n.0.as_ref().is_some_and(|n| &*n.0 == name));
        let axis = |axes: &[TimelineAxis], i: usize| axes.get(i % axes.len().max(1)).copied().unwrap_or(TimelineAxis::Block);
        if let Some(i) = last(&a.scroll_timeline_name).filter(|_| seen(style.name_scopes.scroll_timeline_name)) {
            return Some(Declared::Scroll(axis(&a.scroll_timeline_axis, i)));
        }
        let i = last(&a.view_timeline_name).filter(|_| seen(style.name_scopes.view_timeline_name))?;
        let inset = a.view_timeline_inset.cycle(i).cloned().unwrap_or(ViewInset::AUTO);
        Some(Declared::View(axis(&a.view_timeline_axis, i), inset))
    }

    /// La linea `name` para `node` (scroll-animations-1 4.2): la suya; si no, subiendo por el
    /// arbol plano, la de cada ancestro, y en el primero que acota el nombre (o en la raiz), la
    /// ultima que lo declare entre sus descendientes. Solo cuentan las declaraciones que se ven
    /// desde el arbol de la regla que dio `animation-timeline`.
    fn named(&self, node: NodeId, pseudo: Option<PseudoElement>, name: &str, found: &mut Found) -> Option<(NodeId, Option<PseudoElement>, Declared)> {
        let asking = match pseudo {
            Some(p) => self.styles.pseudo_style(node, p),
            None => self.styles.style(node),
        };
        let from = name_tree(self.doc, node, asking.map_or_else(NameScope::default, |s| s.name_scopes.animation_timeline));
        if let Some(p) = pseudo
            && let Some(declared) = self.declared(node, self.styles.pseudo_style(node, p).as_ref(), name, from)
        {
            return Some((node, pseudo, declared));
        }
        let mut at = Some(node);
        while let Some(n) = at {
            let style = self.styles.style(n);
            if let Some(declared) = self.declared(n, style.as_ref(), name, from) {
                return Some((n, None, declared));
            }
            if n == self.root || style.is_some_and(|s| s.animation.timeline_scope.covers(name)) {
                let d = found.last(self, name, n, from)?;
                return Some((d, None, self.declared(d, self.styles.style(d).as_ref(), name, from)?));
            }
            at = self.doc.flat_parent(n);
        }
        None
    }

    /// El recorrido de `source` en `axis`; `None` si no es un contenedor con desplazamiento.
    fn run(&self, source: NodeId, axis: TimelineAxis) -> Option<Run> {
        if !self.layout.is_scroll_container(source) {
            return None;
        }
        let m: ScrollMetrics = self.layout.scroll_metrics(source);
        let vertical = self.styles.style(source).is_some_and(|s| s.is_vertical());
        let across = match axis {
            TimelineAxis::X => true,
            TimelineAxis::Y => false,
            TimelineAxis::Inline => !vertical,
            TimelineAxis::Block => vertical,
        };
        let reversed = if across { m.min_left < 0.0 } else { m.min_top < 0.0 };
        let (now, max) = match across {
            true if reversed => (-m.left, -m.min_left),
            true => (m.left, m.max_left),
            false if reversed => (-m.top, -m.min_top),
            false => (m.top, m.max_top),
        };
        // Sin nada que desplazar la linea no esta activa.
        (max >= 0.5).then_some(Run { now, max, across, reversed })
    }

    fn scroll_scale(&self, source: NodeId, axis: TimelineAxis) -> Option<Scale> {
        let run = self.run(source, axis)?;
        Some(Scale { now: (run.now / run.max).clamp(0.0, 1.0), length: run.max, ranges: None, edge: run.at_edge(), cover: None })
    }

    /// La linea de vista: de 0 % a 100 % es el tramo `cover`, y fuera de el sigue.
    fn view_scale(&self, subject: &ViewSubject, axis: TimelineAxis, inset: &ViewInset) -> Option<Scale> {
        let run = self.run(subject.scroller, axis)?;
        let (area, port) = (&subject.area, &subject.port);
        let (port_at, port_len, at, len) = match run.across {
            true => (port.x, port.w, area.x, area.w),
            false => (port.y, port.h, area.y, area.h),
        };
        // Con `auto`, lo que diga `scroll-padding` del contenedor.
        let style = self.styles.style(subject.scroller);
        let padding = |start: bool| {
            let Some(m) = style.as_ref().map(|s| &s.misc) else { return 0.0 };
            let side = match (run.across, start != run.reversed) {
                (true, true) => &m.scroll_padding_left,
                (true, false) => &m.scroll_padding_right,
                (false, true) => &m.scroll_padding_top,
                (false, false) => &m.scroll_padding_bottom,
            };
            match side {
                AutoLength::Length(l) => l.resolve(port_len).max(0.0),
                AutoLength::Auto => 0.0,
            }
        };
        let start = inset.start.as_ref().map_or_else(|| padding(true), |v| v.resolve(port_len));
        let end = inset.end.as_ref().map_or_else(|| padding(false), |v| v.resolve(port_len));
        // Desde el principio de la escritura: de derecha a izquierda, en espejo.
        let sign = if run.reversed { -1.0 } else { 1.0 };
        let from_start = if run.reversed { port_at + port_len - (at + len) } else { at - port_at };
        let rules = || subject.sticky.iter().map(|s| if run.across { &s.x } else { &s.y });
        let mut turns = Vec::new();
        rules().for_each(|rule| rule.turns(&mut turns));
        turns.iter_mut().for_each(|t| *t *= sign);
        turns.sort_by(f32::total_cmp);
        let shift = |u: f32| rules().map(|rule| rule.at(u * sign) * sign).sum::<f32>();
        let axis = view::Axis { at: from_start - start, len, view: port_len - start - end, shift: &shift, turns: &turns };
        let ranges = axis.ranges(run.max);
        let (from, to) = ranges[0];
        let length = to - from;
        // La norma la da por inactiva si el 0 % y el 100 % coinciden. Si ademas se cruzan (margenes
        // mayores que la zona visible) no hay recorrido que medir, como en Chrome.
        if !length.is_finite() || length < 0.01 {
            return None;
        }
        let part = |p: f32| ((p - from) / length).clamp(-FAR, FAR);
        Some(Scale { now: part(run.now), length, ranges: Some(ranges.map(|(a, b)| (part(a), part(b)))), edge: run.at_edge(), cover: Some((from, to)) })
    }
}
