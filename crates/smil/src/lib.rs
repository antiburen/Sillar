//! Animaciones SMIL de SVG: `<animate>`, `<animateTransform>` y `<set>`.
//!
//! No sabe pintar ni mirar la hora. Quien lo usa le da los elementos de animacion y el valor de
//! partida de lo que animan ([`Timeline::sync`]), le dice el tiempo del documento
//! ([`Timeline::advance`]) y recoge lo que cambia ([`Timeline::sample`]). [`Timeline::wake`] dice
//! cuando merece la pena volver a preguntar.
//!
//! No soportado: `<animateMotion>`, `begin` y `end` por eventos, teclas o `repeat()`, `beginElement`
//! y `min`/`max`. Una animacion de `href` nunca da una direccion `javascript:`.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod limits;
mod parse;
mod timing;
mod value;

use limits::{MAX_ANIMATORS, MAX_SAMPLE_BYTES, MAX_TRANSFORM, MAX_TRIGGERS, MAX_VALUE_BYTES};
use parse::Trigger;
use sillar_dom::{Document, Namespace, NodeId};
use std::collections::HashMap;
use std::rc::Rc;
use timing::{Link, Schedule, Timing};
use value::{Template, Value};

/// Si un elemento SVG con este nombre anima.
pub fn is_animator(name: &str) -> bool {
    matches!(name, "animate" | "animateTransform" | "set")
}

/// Un valor que las animaciones ponen en lugar del que tiene el documento.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub target: NodeId,
    /// Como se escribio en `attributeName`.
    pub attribute: Rc<str>,
    /// Lo que diga `attributeType`: `CSS`, `XML`, o nada para lo que corresponda.
    pub css: Option<bool>,
    pub value: String,
}

/// Cuando volver a preguntar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wake {
    /// Nada va a cambiar.
    Never,
    /// Algo cambia sin parar: en el siguiente fotograma.
    Frame,
    /// Nada cambia hasta este tiempo del documento.
    At(f64),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) enum Restart {
    #[default]
    Always,
    WhenNotActive,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CalcMode {
    Discrete,
    Linear,
    Paced,
    Spline,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Transform {
    Translate,
    Scale,
    Rotate,
    SkewX,
    SkewY,
}

impl Transform {
    fn name(self) -> &'static str {
        match self {
            Self::Translate => "translate",
            Self::Scale => "scale",
            Self::Rotate => "rotate",
            Self::SkewX => "skewX",
            Self::SkewY => "skewY",
        }
    }

    /// Los numeros de un valor de esta transformacion, completados.
    fn normal(self, value: &str) -> Option<String> {
        let parts = value.split([' ', ',', '\t', '\n', '\r']).filter(|v| !v.is_empty()).take(4);
        let n: Vec<f64> = parts.map(|v| v.parse::<f64>().ok().filter(|v| v.is_finite())).collect::<Option<_>>()?;
        let full = match (self, n[..].len()) {
            (Self::Translate, 1) => vec![n[0], 0.0],
            (Self::Scale, 1) => vec![n[0], n[0]],
            (Self::Translate | Self::Scale, 2) | (Self::Rotate, 3) | (Self::SkewX | Self::SkewY, 1) => n,
            (Self::Rotate, 1) => vec![n[0], 0.0, 0.0],
            _ => return None,
        };
        Some(full.iter().map(|&v| value::written(v)).collect::<Vec<_>>().join(" "))
    }

    /// Los numeros de la primera transformacion de este tipo que haya en `list`.
    fn first_in(self, list: &str) -> Option<String> {
        let after = &list[list.find(self.name())? + self.name().len()..];
        let inside = after.trim_start().strip_prefix('(')?;
        self.normal(&inside[..inside.find(')')?])
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Set,
    Animate,
    Transform(Transform),
}

/// Un elemento de animacion ya leido.
#[derive(Debug, Clone, PartialEq)]
struct Animator {
    node: NodeId,
    target: NodeId,
    attribute: Rc<str>,
    css: Option<bool>,
    kind: Kind,
    from: Option<String>,
    to: Option<String>,
    by: Option<String>,
    values: Option<Vec<String>>,
    key_times: Option<Vec<f64>>,
    key_splines: Option<Vec<[f64; 4]>>,
    calc_mode: CalcMode,
    additive: bool,
    accumulate: bool,
    freeze: bool,
    /// Algo mal escrito que anula la animacion, sin quitarle su sitio en la sincronia.
    broken: bool,
}

/// Los valores de una animacion, preparados una vez para mezclarlos en cada fotograma.
enum Prepared {
    /// No pone nada: esta mal escrita.
    Nothing,
    Set(String),
    /// Los de `values`, `from`/`to` o `by`, con `additive` puesto.
    List(List, bool),
    /// Solo `to`: se va del valor que hubiera hasta el.
    To(Value),
}

/// Una lista de valores y lo que hace falta saber de sus tramos.
struct List {
    values: Vec<Value>,
    /// Todos los tramos se pueden mezclar.
    mixes: bool,
    /// Lo largo de cada tramo, para `paced`.
    steps: Vec<f64>,
}

impl List {
    fn new(values: Vec<Value>) -> Self {
        let distances: Vec<Option<f64>> = values.windows(2).map(|w| value::distance(&w[0].template, &w[1].template)).collect();
        let mixes = distances.iter().all(Option::is_some);
        Self { steps: distances.into_iter().map(|d| d.unwrap_or(0.0)).collect(), mixes, values }
    }
}

/// Lo que una animacion pone sobre el valor de debajo.
enum Put {
    Replace(String),
    /// Otra transformacion detras de las que haya.
    Append(String),
}

/// Las animaciones de un documento y su reloj.
#[derive(Default)]
pub struct Timeline {
    animators: Vec<Animator>,
    /// Los valores de cada una.
    prepared: Vec<Rc<Prepared>>,
    timings: Vec<Timing>,
    links: Vec<Link>,
    schedule: Schedule,
    base: HashMap<(NodeId, Rc<str>), Option<String>>,
}

/// El elemento que `n` nombra con `href` o `xlink:href`, o su padre.
fn target_of(doc: &Document, n: NodeId) -> Option<NodeId> {
    let e = doc.element(n)?;
    let named = e.attributes.iter().filter(|a| a.name == *"href").min_by_key(|a| a.namespace.is_some());
    match named {
        Some(a) => by_id(doc, n, a.value.trim().strip_prefix('#')?),
        None => doc.get(n)?.parent().filter(|&p| doc.element(p).is_some()),
    }
}

/// El elemento con `id` en el arbol de `near`.
fn by_id(doc: &Document, near: NodeId, id: &str) -> Option<NodeId> {
    let mut root = near;
    while let Some(p) = doc.get(root).and_then(|x| x.parent()) {
        root = p;
    }
    doc.element_by_id_in(root, id)
}

/// Lee una animacion, su tiempo y sus `begin`/`end` por sincronia.
fn read(doc: &Document, n: NodeId) -> Option<(Animator, Timing, Vec<Trigger>, Vec<Trigger>)> {
    let e = doc.element(n).filter(|e| e.namespace == Namespace::Svg)?;
    let kind = match e.name.as_str().as_ref() {
        "set" => Kind::Set,
        "animate" => Kind::Animate,
        "animateTransform" => Kind::Transform(match doc.attr(n, "type").map(str::trim) {
            None | Some("translate") => Transform::Translate,
            Some("scale") => Transform::Scale,
            Some("rotate") => Transform::Rotate,
            Some("skewX") => Transform::SkewX,
            Some("skewY") => Transform::SkewY,
            Some(_) => return None,
        }),
        _ => return None,
    };
    let target = target_of(doc, n)?;
    let attribute: Rc<str> = doc.attr(n, "attributeName").filter(|a| !a.is_empty() && a.len() < 128)?.into();
    let css = match doc.attr(n, "attributeType").map(str::trim) {
        Some("CSS") => Some(true),
        Some("XML") => Some(false),
        _ => None,
    };
    let one = |name: &str| doc.attr(n, name).and_then(parse::value);
    let begin = doc.attr(n, "begin").map(parse::triggers);
    let end_text = doc.attr(n, "end");
    let end = end_text.map(parse::triggers).unwrap_or_default();
    let offsets = |t: &[Trigger]| t.iter().filter_map(|t| if let Trigger::At(v) = t { Some(*v) } else { None }).collect::<Vec<f64>>();
    let mut ends = offsets(&end);
    ends.sort_by(f64::total_cmp);
    let timing = Timing {
        begin: begin.as_deref().map_or_else(|| vec![0.0], offsets),
        end_open: end_text.is_some_and(|s| s.split(';').filter(|s| !s.trim().is_empty()).count() > ends.len()),
        end: ends,
        dur: doc.attr(n, "dur").and_then(parse::duration),
        repeat_count: doc.attr(n, "repeatCount").and_then(parse::repeat_count),
        repeat_dur: doc.attr(n, "repeatDur").and_then(parse::repeat_dur),
        restart: doc.attr(n, "restart").map_or(Restart::Always, parse::restart),
    };
    let calc_mode = doc.attr(n, "calcMode").map_or(CalcMode::Linear, parse::calc_mode);
    let values = doc.attr(n, "values");
    let key_times = doc.attr(n, "keyTimes");
    let key_splines = doc.attr(n, "keySplines");
    let animator = Animator {
        node: n,
        target,
        attribute,
        css,
        kind,
        from: one("from"),
        to: one("to"),
        by: one("by"),
        values: values.and_then(parse::values),
        key_times: key_times.and_then(parse::key_times),
        key_splines: key_splines.and_then(parse::key_splines),
        calc_mode,
        additive: doc.attr(n, "additive").is_some_and(|s| s.trim() == "sum"),
        accumulate: doc.attr(n, "accumulate").is_some_and(|s| s.trim() == "sum"),
        freeze: doc.attr(n, "fill").is_some_and(|s| s.trim() == "freeze"),
        broken: values.is_some_and(|v| parse::values(v).is_none())
            || calc_mode != CalcMode::Paced && key_times.is_some_and(|v| parse::key_times(v).is_none())
            || calc_mode == CalcMode::Spline && key_splines.and_then(parse::key_splines).is_none(),
    };
    let syncs = |t: Vec<Trigger>| t.into_iter().filter(|t| matches!(t, Trigger::Sync { .. })).collect();
    Some((animator, timing, syncs(begin.unwrap_or_default()), syncs(end)))
}

/// Una direccion que ejecuta script, escrita como se escriba.
fn runs_script(value: &str) -> bool {
    let bare: String = value.chars().filter(|&c| c > ' ').take(11).collect();
    bare.eq_ignore_ascii_case("javascript:")
}

impl Timeline {
    /// No hay ninguna animacion.
    pub fn is_empty(&self) -> bool {
        self.animators.is_empty()
    }

    /// Lee las animaciones `nodes`, en orden de documento, y el valor de partida de lo que animan.
    /// Si las animaciones cambiaron, los intervalos se rehacen desde el principio hasta el tiempo
    /// en que se estaba.
    pub fn sync(&mut self, doc: &Document, nodes: &[NodeId], base: &dyn Fn(NodeId, &str) -> Option<String>) {
        let mut read: Vec<_> = nodes.iter().filter_map(|&n| read(doc, n)).take(MAX_ANIMATORS).collect();
        // Los topes del documento: entradas de `begin`/`end` y bytes de valores.
        let (mut triggers, mut bytes) = (MAX_TRIGGERS, MAX_VALUE_BYTES);
        for (a, t, begin, end) in &mut read {
            let mut keep = |length: usize| {
                let kept = length.min(triggers);
                triggers -= kept;
                kept
            };
            t.begin.truncate(keep(t.begin.len()));
            t.end.truncate(keep(t.end.len()));
            begin.truncate(keep(begin.len()));
            end.truncate(keep(end.len()));
            let size = a.bytes();
            if size > bytes {
                (a.broken, a.values, a.from, a.to, a.by) = (true, None, None, None, None);
            } else {
                bytes -= size;
            }
        }
        let index: HashMap<NodeId, usize> = read.iter().enumerate().map(|(i, r)| (r.0.node, i)).collect();
        let mut links = Vec::new();
        for (to, (a, _, begin, end)) in read.iter().enumerate() {
            for (list, into_end) in [(begin, false), (end, true)] {
                for t in list {
                    let Trigger::Sync { id, end: on_end, offset } = t else { continue };
                    if let Some(&from) = by_id(doc, a.node, id).and_then(|n| index.get(&n)) {
                        links.push(Link { from, on_end: *on_end, to, into_end, offset: *offset });
                    }
                }
            }
        }
        let (mut animators, mut timings) = (Vec::with_capacity(read.len()), Vec::with_capacity(read.len()));
        for (a, t, _, _) in read {
            animators.push(a);
            timings.push(t);
        }
        // Los valores de las que no cambiaron ya estan preparados.
        self.prepared = animators
            .iter()
            .enumerate()
            .map(|(i, a)| match self.animators.get(i) {
                Some(old) if old == a => self.prepared[i].clone(),
                _ => Rc::new(a.prepare()),
            })
            .collect();
        self.base.clear();
        for a in &animators {
            self.base.entry((a.target, a.attribute.clone())).or_insert_with(|| base(a.target, &a.attribute));
        }
        let same = timings == self.timings && links == self.links;
        self.animators = animators;
        if !same {
            let now = self.schedule.now;
            (self.timings, self.links) = (timings, links);
            self.schedule = Schedule::new(self.timings.clone(), &self.links);
            self.schedule.advance(now);
        }
    }

    /// Lleva el reloj al tiempo `t` del documento, en segundos; puede ir hacia atras.
    pub fn advance(&mut self, t: f64) {
        self.schedule.advance(t);
    }

    /// Los sucesos en espera (para medir la memoria en las pruebas).
    pub fn queued(&self) -> usize {
        self.schedule.queued()
    }

    /// Los sucesos atendidos desde que se rehicieron los intervalos.
    pub fn steps(&self) -> u64 {
        self.schedule.steps
    }

    /// Lo que las animaciones ponen ahora.
    pub fn sample(&self) -> Vec<Change> {
        let now = self.schedule.now;
        // (animacion, principio, progreso, repeticion)
        let mut active: Vec<(usize, f64, f64, f64)> = Vec::new();
        for (i, a) in self.animators.iter().enumerate() {
            let Some(c) = self.schedule.interval(i) else { continue };
            let (at, frozen) = if now < c.end {
                (now - c.begin, false)
            } else if a.freeze {
                (c.end - c.begin, true)
            } else {
                continue;
            };
            let (progress, iteration) = match self.timings[i].dur {
                None => (0.0, 0.0),
                Some(d) => {
                    let q = at.max(0.0) / d;
                    let (whole, part) = (q.floor(), q - q.floor());
                    // Parada justo al final de una repeticion, se queda en su final.
                    match (frozen, part < 1e-7, part > 1.0 - 1e-7) {
                        (true, true, _) if whole >= 1.0 => (1.0, whole - 1.0),
                        (true, _, true) => (1.0, whole),
                        _ => (part, whole),
                    }
                }
            };
            active.push((i, c.begin, progress, iteration));
        }
        // Las de un mismo valor, juntas; la que empezo despues manda.
        let mut order: HashMap<(NodeId, &str), usize> = HashMap::new();
        let mut groups: Vec<Vec<(usize, f64, f64, f64)>> = Vec::new();
        for e in active {
            let a = &self.animators[e.0];
            let g = *order.entry((a.target, &a.attribute)).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[g].push(e);
        }
        let mut out = Vec::with_capacity(groups.len());
        let mut read = 0;
        for mut group in groups {
            group.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            let first = &self.animators[group[0].0];
            let mut under = self.base.get(&(first.target, first.attribute.clone())).cloned().flatten();
            let mut touched = false;
            for &(i, _, progress, iteration) in &group {
                // Sumar lee lo de debajo: con muchas sobre un mismo valor largo, se para.
                if read > MAX_SAMPLE_BYTES {
                    break;
                }
                let a = &self.animators[i];
                if a.additive || matches!(*self.prepared[i], Prepared::List(_, true) | Prepared::To(_)) {
                    read += under.as_ref().map_or(0, String::len);
                }
                match a.at(&self.prepared[i], progress, iteration, under.as_deref()) {
                    Some(Put::Replace(v)) if matches!(&*a.attribute, "href" | "xlink:href") && runs_script(&v) => continue,
                    Some(Put::Replace(v)) => under = Some(v),
                    Some(Put::Append(one)) => match &mut under {
                        Some(u) if u.len() + one.len() < MAX_TRANSFORM => {
                            u.push(' ');
                            u.push_str(&one);
                        }
                        Some(u) if !u.is_empty() => continue,
                        _ => under = Some(one),
                    },
                    None => continue,
                }
                touched = true;
            }
            if let Some(value) = under.filter(|_| touched) {
                out.push(Change { target: first.target, attribute: first.attribute.clone(), css: first.css, value });
            }
        }
        out
    }

    /// Cuando volver a preguntar.
    pub fn wake(&self) -> Wake {
        let now = self.schedule.now;
        let mut next = self.schedule.next();
        for (i, a) in self.animators.iter().enumerate() {
            let Some(c) = self.schedule.interval(i).filter(|c| now < c.end) else { continue };
            let varies = a.kind != Kind::Set && self.timings[i].dur.is_some() && !a.broken && a.values.as_ref().is_none_or(|v| v.len() > 1);
            if varies {
                return Wake::Frame;
            }
            if c.end.is_finite() {
                next = Some(next.map_or(c.end, |n| n.min(c.end)));
            }
        }
        next.map_or(Wake::Never, |t| if t <= now { Wake::Frame } else { Wake::At(t) })
    }
}

impl Animator {
    /// Los bytes de sus valores.
    fn bytes(&self) -> usize {
        let one = |v: &Option<String>| v.as_ref().map_or(0, String::len);
        one(&self.from) + one(&self.to) + one(&self.by) + self.values.iter().flatten().map(|v| v.len() + 1).sum::<usize>()
    }

    /// Un valor como se va a mezclar: los colores como `rgb()`, las transformaciones completas.
    fn normal(&self, s: &str) -> Option<String> {
        match self.kind {
            Kind::Transform(t) => t.normal(s),
            _ if value::is_color(&self.attribute) => Some(value::as_rgb(s)),
            _ => Some(s.to_string()),
        }
    }

    fn prepare(&self) -> Prepared {
        if self.broken {
            return Prepared::Nothing;
        }
        let found = || -> Option<Prepared> {
            if self.kind == Kind::Set {
                return Some(Prepared::Set(self.normal(self.to.as_deref()?)?));
            }
            let value = |s: &str| self.normal(s).map(Value::new);
            let list = |values: Vec<Value>, additive: bool| Some(Prepared::List(List::new(values), additive));
            if let Some(values) = &self.values {
                return list(values.iter().map(|v| value(v)).collect::<Option<_>>()?, self.additive);
            }
            match (self.from.as_deref(), self.to.as_deref(), self.by.as_deref()) {
                (Some(from), Some(to), _) => list(vec![value(from)?, value(to)?], self.additive),
                (None, Some(to), _) => Some(Prepared::To(value(to)?)),
                (Some(from), None, Some(by)) => {
                    let from = value(from)?;
                    let to = Value::new(value::plus(&from.template, &value(by)?.template, 1.0)?);
                    list(vec![from, to], self.additive)
                }
                (None, None, Some(by)) => {
                    let by = value(by)?;
                    list(vec![Value::new(zero(&by.template)), by], true)
                }
                _ => None,
            }
        };
        found().unwrap_or(Prepared::Nothing)
    }

    /// Lo que pone en el punto `progress` de la repeticion `iteration`, sobre `under`.
    fn at(&self, prepared: &Prepared, progress: f64, iteration: f64, under: Option<&str>) -> Option<Put> {
        let only_to;
        let (mut v, last, additive) = match prepared {
            Prepared::Nothing => return None,
            Prepared::Set(to) => return Some(Put::Replace(to.clone())),
            Prepared::List(list, additive) => (self.along(list, progress)?, list.values.last()?, *additive),
            Prepared::To(to) => {
                let from = match self.kind {
                    // De la primera transformacion de ese tipo que haya, y si no, de cero.
                    Kind::Transform(t) => under.and_then(|u| t.first_in(u)),
                    _ => under.and_then(|u| self.normal(u)),
                };
                only_to = List::new(vec![Value::new(from.unwrap_or_else(|| zero(&to.template))), to.clone()]);
                // Ni suma ni acumula.
                let v = self.along(&only_to, progress)?;
                return Some(Put::Replace(match self.kind {
                    Kind::Transform(t) => format!("{}({v})", t.name()),
                    _ => v,
                }));
            }
        };
        if self.accumulate && iteration > 0.0 {
            v = value::plus(&Template::new(&v), &last.template, iteration).unwrap_or(v);
        }
        if let Kind::Transform(t) = self.kind {
            let one = format!("{}({v})", t.name());
            // Sumar transformaciones es ponerlas una detras de otra.
            return Some(if additive { Put::Append(one) } else { Put::Replace(one) });
        }
        if additive && let Some(under) = under.and_then(|u| self.normal(u)) {
            v = value::plus(&Template::new(&under), &Template::new(&v), 1.0).unwrap_or(v);
        }
        Some(Put::Replace(v))
    }

    /// El punto `progress` de la lista, segun `calcMode`.
    fn along(&self, list: &List, progress: f64) -> Option<String> {
        let values = &list.values;
        let n = values.len();
        if n == 1 {
            return Some(values[0].text.clone());
        }
        let times = match &self.key_times {
            Some(t) if self.calc_mode != CalcMode::Paced => {
                // Uno por valor; si se mezcla, el ultimo es 1.
                if t.len() != n || self.calc_mode != CalcMode::Discrete && t[n - 1] != 1.0 {
                    return None;
                }
                Some(t)
            }
            _ => None,
        };
        if self.calc_mode == CalcMode::Discrete || !list.mixes {
            let i = match times {
                Some(t) => t.partition_point(|&k| k <= progress).saturating_sub(1),
                None => ((progress * n as f64) as usize).min(n - 1),
            };
            return Some(values[i].text.clone());
        }
        // Las transformaciones no se miden para `paced`: tramos iguales, como en Chrome.
        let paced = self.calc_mode == CalcMode::Paced && !matches!(self.kind, Kind::Transform(_));
        let (i, mut s) = if paced {
            let steps = &list.steps;
            let total: f64 = steps.iter().sum();
            if total <= 0.0 {
                return Some(values[0].text.clone());
            }
            let mut left = progress * total;
            let mut i = 0;
            while i + 1 < steps.len() && left > steps[i] {
                left -= steps[i];
                i += 1;
            }
            (i, if steps[i] > 0.0 { left / steps[i] } else { 1.0 })
        } else if let Some(t) = times {
            let i = t.partition_point(|&k| k <= progress).saturating_sub(1).min(n - 2);
            let span = t[i + 1] - t[i];
            (i, if span > 0.0 { (progress - t[i]) / span } else { 1.0 })
        } else {
            let at = progress * (n - 1) as f64;
            let i = (at as usize).min(n - 2);
            (i, at - i as f64)
        };
        if self.calc_mode == CalcMode::Spline {
            s = bezier(*self.key_splines.as_ref().filter(|k| k.len() == n - 1)?.get(i)?, s);
        }
        Some(value::mix(&values[i], &values[i + 1], s.clamp(0.0, 1.0)))
    }
}

/// El cero con la forma de `like`.
fn zero(like: &Template) -> String {
    like.write(&vec![0.0; like.numbers.len()])
}

/// La `y` de la curva de Bezier de `(0,0)` a `(1,1)` con esos dos puntos de control, en `x`.
fn bezier([x1, y1, x2, y2]: [f64; 4], x: f64) -> f64 {
    let at = |a: f64, b: f64, t: f64| 3.0 * a * t * (1.0 - t) * (1.0 - t) + 3.0 * b * t * t * (1.0 - t) + t * t * t;
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..40 {
        let mid = (low + high) / 2.0;
        if at(x1, x2, mid) < x { low = mid } else { high = mid }
    }
    at(y1, y2, (low + high) / 2.0)
}
