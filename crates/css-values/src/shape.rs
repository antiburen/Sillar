//! `shape()` (CSS Shapes 2): un camino escrito con longitudes y porcentajes de la caja de
//! referencia, que se resuelve a las ordenes de `path()`.

use crate::calc::{LengthPercentage, Range, parse_angle, parse_lp};
use crate::context::Ctx;
use crate::motion::position;
use crate::parser::Parser;
use crate::util::{lower, write_string, write_unit};
use crate::values::{CssValue, PathData, Point, Segment};
use std::rc::Rc;

/// Las mismas ordenes que admite `path()`.
const MAX_COMMANDS: usize = 100_000;

#[derive(Clone, PartialEq, Debug)]
pub struct Shape {
    pub evenodd: bool,
    pub from: Point,
    pub commands: Rc<[ShapeCommand]>,
}

/// Desde donde se mide un punto de control.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ControlBase {
    Start,
    End,
    Origin,
}

impl ControlBase {
    /// Sin decirlo: `by` mide desde donde empieza la orden, y `to` desde la caja.
    fn of(by: bool) -> Self {
        if by { Self::Start } else { Self::Origin }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Control {
    pub at: Point,
    pub base: ControlBase,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ShapeArc {
    /// Un radio, o los de cada eje.
    pub radius: (LengthPercentage, Option<LengthPercentage>),
    pub cw: bool,
    pub large: bool,
    /// Grados.
    pub rotate: f32,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ShapeCommand {
    Move {
        by: bool,
        to: Point,
    },
    Line {
        by: bool,
        to: Point,
    },
    HLine {
        by: bool,
        to: LengthPercentage,
    },
    VLine {
        by: bool,
        to: LengthPercentage,
    },
    /// Con un punto de control (cuadratica) o dos (cubica).
    Curve {
        by: bool,
        to: Point,
        first: Box<Control>,
        second: Option<Box<Control>>,
    },
    Smooth {
        by: bool,
        to: Point,
        control: Option<Box<Control>>,
    },
    Arc {
        by: bool,
        to: Point,
        arc: Box<ShapeArc>,
    },
    Close,
}

fn pair(p: &mut Parser, cx: &Ctx) -> Option<Point> {
    Some(Point { x: parse_lp(p, cx, Range::All)?, y: parse_lp(p, cx, Range::All)? })
}

/// `to <position>` o `by <coordinate-pair>`.
fn end(p: &mut Parser, cx: &Ctx) -> Option<(bool, Point)> {
    if p.keyword("by") {
        return Some((true, pair(p, cx)?));
    }
    if !p.keyword("to") {
        return None;
    }
    Some((false, position(p, cx)?))
}

fn base(p: &mut Parser) -> Option<ControlBase> {
    let bases = [("start", ControlBase::Start), ("end", ControlBase::End), ("origin", ControlBase::Origin)];
    bases.into_iter().find(|(name, _)| p.keyword(name)).map(|b| b.1)
}

fn control(p: &mut Parser, cx: &Ctx, by: bool) -> Option<Control> {
    // Un par medido desde otro sitio, o (en `to`) una posicion.
    let relative = p.attempt(|p| {
        let at = pair(p, cx)?;
        p.keyword("from").then_some(())?;
        Some(Control { at, base: base(p)? })
    });
    if relative.is_some() {
        return relative;
    }
    let at = if by { pair(p, cx)? } else { position(p, cx)? };
    Some(Control { at, base: ControlBase::of(by) })
}

fn line_end(p: &mut Parser, cx: &Ctx, horizontal: bool) -> Option<(bool, LengthPercentage)> {
    if p.keyword("by") {
        return Some((true, parse_lp(p, cx, Range::All)?));
    }
    p.keyword("to").then_some(())?;
    let keywords: [(&str, f32); 5] = if horizontal {
        [("left", 0.0), ("center", 50.0), ("right", 100.0), ("x-start", 0.0), ("x-end", 100.0)]
    } else {
        [("top", 0.0), ("center", 50.0), ("bottom", 100.0), ("y-start", 0.0), ("y-end", 100.0)]
    };
    match keywords.into_iter().find(|(name, _)| p.keyword(name)) {
        Some((_, at)) => Some((false, LengthPercentage::Percent(at))),
        None => Some((false, parse_lp(p, cx, Range::All)?)),
    }
}

impl ShapeCommand {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        let name = lower(p.ident()?);
        Some(match &*name {
            "close" => Self::Close,
            "move" => {
                let (by, to) = end(p, cx)?;
                Self::Move { by, to }
            }
            "line" => {
                let (by, to) = end(p, cx)?;
                Self::Line { by, to }
            }
            "hline" => {
                let (by, to) = line_end(p, cx, true)?;
                Self::HLine { by, to }
            }
            "vline" => {
                let (by, to) = line_end(p, cx, false)?;
                Self::VLine { by, to }
            }
            "curve" => {
                let (by, to) = end(p, cx)?;
                p.keyword("with").then_some(())?;
                let first = Box::new(control(p, cx, by)?);
                let second = if p.delim('/') { Some(Box::new(control(p, cx, by)?)) } else { None };
                Self::Curve { by, to, first, second }
            }
            "smooth" => {
                let (by, to) = end(p, cx)?;
                let control = if p.keyword("with") { Some(Box::new(control(p, cx, by)?)) } else { None };
                Self::Smooth { by, to, control }
            }
            "arc" => {
                let (by, to) = end(p, cx)?;
                p.keyword("of").then_some(())?;
                let x = parse_lp(p, cx, Range::All)?;
                let y = p.attempt(|p| parse_lp(p, cx, Range::All));
                let (mut sweep, mut size, mut rotate) = (None, None, None);
                loop {
                    if sweep.is_none() && p.keyword("cw") {
                        sweep = Some(true);
                    } else if sweep.is_none() && p.keyword("ccw") {
                        sweep = Some(false);
                    } else if size.is_none() && p.keyword("large") {
                        size = Some(true);
                    } else if size.is_none() && p.keyword("small") {
                        size = Some(false);
                    } else if rotate.is_none() && p.keyword("rotate") {
                        rotate = Some(parse_angle(p, cx, false)?);
                    } else {
                        break;
                    }
                }
                let arc = ShapeArc { radius: (x, y), cw: sweep.unwrap_or(false), large: size.unwrap_or(false), rotate: rotate.unwrap_or(0.0) };
                Self::Arc { by, to, arc: Box::new(arc) }
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut String) {
        let head = |out: &mut String, name: &str, by: bool| {
            out.push_str(name);
            out.push_str(if by { " by " } else { " to " });
        };
        let control = |out: &mut String, c: &Control, by: bool| {
            c.at.write(out);
            if c.base != ControlBase::of(by) {
                out.push_str(match c.base {
                    ControlBase::Start => " from start",
                    ControlBase::End => " from end",
                    ControlBase::Origin => " from origin",
                });
            }
        };
        match self {
            Self::Close => out.push_str("close"),
            Self::Move { by, to } => {
                head(out, "move", *by);
                to.write(out);
            }
            Self::Line { by, to } => {
                head(out, "line", *by);
                to.write(out);
            }
            Self::HLine { by, to } => {
                head(out, "hline", *by);
                to.write(out);
            }
            Self::VLine { by, to } => {
                head(out, "vline", *by);
                to.write(out);
            }
            Self::Curve { by, to, first, second } => {
                head(out, "curve", *by);
                to.write(out);
                out.push_str(" with ");
                control(out, first, *by);
                if let Some(second) = second {
                    out.push_str(" / ");
                    control(out, second, *by);
                }
            }
            Self::Smooth { by, to, control: c } => {
                head(out, "smooth", *by);
                to.write(out);
                if let Some(c) = c {
                    out.push_str(" with ");
                    control(out, c, *by);
                }
            }
            Self::Arc { by, to, arc } => {
                head(out, "arc", *by);
                to.write(out);
                out.push_str(" of ");
                arc.radius.0.write(out);
                if let Some(y) = &arc.radius.1 {
                    out.push(' ');
                    y.write(out);
                }
                if arc.cw {
                    out.push_str(" cw");
                }
                if arc.large {
                    out.push_str(" large");
                }
                if arc.rotate != 0.0 {
                    out.push_str(" rotate ");
                    write_unit(arc.rotate, "deg", out);
                }
            }
        }
    }

    /// Dos ordenes iguales con sus numeros combinados por `f`; `None` si no son de la misma
    /// clase.
    fn combine(&self, o: &Self, f: &dyn Fn(&LengthPercentage, &LengthPercentage) -> Option<LengthPercentage>) -> Option<Self> {
        let point = |a: &Point, b: &Point| Some(Point { x: f(&a.x, &b.x)?, y: f(&a.y, &b.y)? });
        let control = |a: &Control, b: &Control| Some(Box::new(Control { at: point(&a.at, &b.at)?, base: (a.base == b.base).then_some(a.base)? }));
        let number = |a: f32, b: f32| match f(&LengthPercentage::Px(a), &LengthPercentage::Px(b))? {
            LengthPercentage::Px(v) => Some(v),
            _ => None,
        };
        // Las marcas de un arco, como las de `path()`: puestas mientras la mezcla pase de cero.
        let flag = |a: bool, b: bool| Some(number(f32::from(u8::from(a)), f32::from(u8::from(b)))? > 0.0);
        let same = |a: bool, b: bool| (a == b).then_some(a);
        Some(match (self, o) {
            (Self::Close, Self::Close) => Self::Close,
            (Self::Move { by, to }, Self::Move { by: b, to: t }) => Self::Move { by: same(*by, *b)?, to: point(to, t)? },
            (Self::Line { by, to }, Self::Line { by: b, to: t }) => Self::Line { by: same(*by, *b)?, to: point(to, t)? },
            (Self::HLine { by, to }, Self::HLine { by: b, to: t }) => Self::HLine { by: same(*by, *b)?, to: f(to, t)? },
            (Self::VLine { by, to }, Self::VLine { by: b, to: t }) => Self::VLine { by: same(*by, *b)?, to: f(to, t)? },
            (Self::Curve { by, to, first, second }, Self::Curve { by: b, to: t, first: f2, second: s2 }) => {
                let second = match (second, s2) {
                    (Some(a), Some(b)) => Some(control(a, b)?),
                    (None, None) => None,
                    _ => return None,
                };
                Self::Curve { by: same(*by, *b)?, to: point(to, t)?, first: control(first, f2)?, second }
            }
            (Self::Smooth { by, to, control: c }, Self::Smooth { by: b, to: t, control: c2 }) => {
                let c = match (c, c2) {
                    (Some(a), Some(b)) => Some(control(a, b)?),
                    (None, None) => None,
                    _ => return None,
                };
                Self::Smooth { by: same(*by, *b)?, to: point(to, t)?, control: c }
            }
            (Self::Arc { by, to, arc }, Self::Arc { by: b, to: t, arc: other }) => {
                let y = match (&arc.radius.1, &other.radius.1) {
                    (Some(a), Some(b)) => Some(f(a, b)?),
                    (None, None) => None,
                    _ => return None,
                };
                let arc = ShapeArc {
                    radius: (f(&arc.radius.0, &other.radius.0)?, y),
                    cw: flag(arc.cw, other.cw)?,
                    large: flag(arc.large, other.large)?,
                    rotate: number(arc.rotate, other.rotate)?,
                };
                Self::Arc { by: same(*by, *b)?, to: point(to, t)?, arc: Box::new(arc) }
            }
            _ => return None,
        })
    }
}

impl Shape {
    /// Lo que va dentro de `shape()`.
    pub(crate) fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        let evenodd = p.keyword("evenodd");
        if !evenodd {
            p.keyword("nonzero");
        }
        p.keyword("from").then_some(())?;
        let from = position(p, cx)?;
        p.comma().then_some(())?;
        let commands = p.comma_list(|p| ShapeCommand::parse(p, cx))?;
        (commands.len() <= MAX_COMMANDS).then(|| Self { evenodd, from, commands: commands.into() })
    }

    /// Sin el parentesis que la cierra.
    pub(crate) fn write(&self, out: &mut String) {
        out.push_str(if self.evenodd { "shape(evenodd from " } else { "shape(from " });
        self.from.write(out);
        for command in &*self.commands {
            out.push_str(", ");
            command.write(out);
        }
    }

    pub(crate) fn combine(&self, o: &Self, f: &dyn Fn(&LengthPercentage, &LengthPercentage) -> Option<LengthPercentage>) -> Option<Self> {
        if self.evenodd != o.evenodd || self.commands.len() != o.commands.len() {
            return None;
        }
        let from = Point { x: f(&self.from.x, &o.from.x)?, y: f(&self.from.y, &o.from.y)? };
        let commands = self.commands.iter().zip(&*o.commands).map(|(a, b)| a.combine(b, f)).collect::<Option<Vec<_>>>()?;
        Some(Self { evenodd: self.evenodd, from, commands: commands.into() })
    }

    /// Las ordenes de un `path()` como las de `shape()`, para mezclarlas con otra.
    pub(crate) fn from_path(evenodd: bool, data: &PathData) -> Option<Self> {
        let PathData::Path(list) = data else { return None };
        let at = |x: f32, y: f32| Point { x: LengthPercentage::Px(x), y: LengthPercentage::Px(y) };
        let (first, rest) = list.split_first()?;
        if !first.command.eq_ignore_ascii_case(&b'M') {
            return None;
        }
        let command = |s: &Segment| {
            let (a, by) = (s.args, s.command.is_ascii_lowercase());
            let control = |x: f32, y: f32| Box::new(Control { at: at(x, y), base: ControlBase::of(by) });
            Some(match s.command.to_ascii_uppercase() {
                b'M' => ShapeCommand::Move { by, to: at(a[0], a[1]) },
                b'L' => ShapeCommand::Line { by, to: at(a[0], a[1]) },
                b'H' => ShapeCommand::HLine { by, to: LengthPercentage::Px(a[0]) },
                b'V' => ShapeCommand::VLine { by, to: LengthPercentage::Px(a[0]) },
                b'C' => ShapeCommand::Curve { by, to: at(a[4], a[5]), first: control(a[0], a[1]), second: Some(control(a[2], a[3])) },
                b'Q' => ShapeCommand::Curve { by, to: at(a[2], a[3]), first: control(a[0], a[1]), second: None },
                b'S' => ShapeCommand::Smooth { by, to: at(a[2], a[3]), control: Some(control(a[0], a[1])) },
                b'T' => ShapeCommand::Smooth { by, to: at(a[0], a[1]), control: None },
                b'A' => {
                    let radius = (LengthPercentage::Px(a[0]), Some(LengthPercentage::Px(a[1])));
                    let arc = ShapeArc { radius, rotate: a[2], large: a[3] != 0.0, cw: a[4] != 0.0 };
                    ShapeCommand::Arc { by, to: at(a[5], a[6]), arc: Box::new(arc) }
                }
                b'Z' => ShapeCommand::Close,
                _ => return None,
            })
        };
        let commands = rest.iter().map(command).collect::<Option<Vec<_>>>()?;
        Some(Self { evenodd, from: at(first.args[0], first.args[1]), commands: commands.into() })
    }

    /// Las ordenes de `path()`, absolutas, en una caja de referencia de `w` por `h`.
    pub fn path(&self, w: f32, h: f32) -> PathData {
        let resolve = |p: &Point| (p.x.resolve(w), p.y.resolve(h));
        let add = |a: (f32, f32), b: (f32, f32)| (a.0 + b.0, a.1 + b.1);
        let segment = |command: u8, values: &[f32]| {
            let mut args = [0.0; 7];
            for (slot, v) in args.iter_mut().zip(values) {
                *slot = *v;
            }
            Segment { command, args }
        };
        let mut at = resolve(&self.from);
        let mut start = at;
        let mut out = Vec::with_capacity(self.commands.len() + 1);
        out.push(segment(b'M', &[at.0, at.1]));
        for command in &*self.commands {
            let target = |by: bool, p: &Point| if by { add(at, resolve(p)) } else { resolve(p) };
            let next = match command {
                ShapeCommand::Move { by, to } => {
                    let to = target(*by, to);
                    out.push(segment(b'M', &[to.0, to.1]));
                    start = to;
                    to
                }
                ShapeCommand::Line { by, to } => {
                    let to = target(*by, to);
                    out.push(segment(b'L', &[to.0, to.1]));
                    to
                }
                ShapeCommand::HLine { by, to } => {
                    let x = to.resolve(w) + if *by { at.0 } else { 0.0 };
                    out.push(segment(b'L', &[x, at.1]));
                    (x, at.1)
                }
                ShapeCommand::VLine { by, to } => {
                    let y = to.resolve(h) + if *by { at.1 } else { 0.0 };
                    out.push(segment(b'L', &[at.0, y]));
                    (at.0, y)
                }
                ShapeCommand::Curve { by, to, first, second } => {
                    let to = target(*by, to);
                    let control = |c: &Control| match c.base {
                        ControlBase::Origin => resolve(&c.at),
                        ControlBase::Start => add(at, resolve(&c.at)),
                        ControlBase::End => add(to, resolve(&c.at)),
                    };
                    let a = control(first);
                    match second {
                        Some(second) => {
                            let b = control(second);
                            out.push(segment(b'C', &[a.0, a.1, b.0, b.1, to.0, to.1]));
                        }
                        None => out.push(segment(b'Q', &[a.0, a.1, to.0, to.1])),
                    }
                    to
                }
                ShapeCommand::Smooth { by, to, control } => {
                    let to = target(*by, to);
                    match control {
                        Some(c) => {
                            let c = match c.base {
                                ControlBase::Origin => resolve(&c.at),
                                ControlBase::Start => add(at, resolve(&c.at)),
                                ControlBase::End => add(to, resolve(&c.at)),
                            };
                            out.push(segment(b'S', &[c.0, c.1, to.0, to.1]));
                        }
                        None => out.push(segment(b'T', &[to.0, to.1])),
                    }
                    to
                }
                ShapeCommand::Arc { by, to, arc } => {
                    let to = target(*by, to);
                    let (rx, ry) = match &arc.radius {
                        // Con un radio, su porcentaje no depende de la direccion.
                        (r, None) => {
                            let r = r.resolve((w * w + h * h).sqrt() / std::f32::consts::SQRT_2);
                            (r, r)
                        }
                        (x, Some(y)) => (x.resolve(w), y.resolve(h)),
                    };
                    let flags = [f32::from(u8::from(arc.large)), f32::from(u8::from(arc.cw))];
                    out.push(segment(b'A', &[rx.abs(), ry.abs(), arc.rotate, flags[0], flags[1], to.0, to.1]));
                    to
                }
                ShapeCommand::Close => {
                    out.push(segment(b'Z', &[]));
                    start
                }
            };
            at = next;
        }
        PathData::Path(out.into())
    }
}

/// Dos `path()` con las mismas ordenes, numero a numero sobre sus formas absolutas.
pub(crate) fn combine_paths(a: &PathData, b: &PathData, f: &dyn Fn(&LengthPercentage, &LengthPercentage) -> Option<LengthPercentage>) -> Option<PathData> {
    let (PathData::Path(a), PathData::Path(b)) = (a.absolute(), b.absolute()) else { return None };
    if a.len() != b.len() {
        return None;
    }
    let mix = |(x, y): (&Segment, &Segment)| {
        if x.command != y.command {
            return None;
        }
        let mut args = [0.0; 7];
        for (k, slot) in args.iter_mut().enumerate() {
            let LengthPercentage::Px(v) = f(&LengthPercentage::Px(x.args[k]), &LengthPercentage::Px(y.args[k]))? else { return None };
            // Las dos marcas de un arco, puestas mientras la mezcla pase de cero.
            *slot = if x.command == b'A' && (k == 3 || k == 4) { f32::from(u8::from(v > 0.0)) } else { v };
        }
        Some(Segment { command: x.command, args })
    };
    Some(PathData::Path(a.iter().zip(&*b).map(mix).collect::<Option<Vec<_>>>()?.into()))
}

/// `path()` de `clip-path`, con su regla de relleno y sin el parentesis que lo cierra.
pub(crate) fn write_path(evenodd: bool, data: &PathData, out: &mut String) {
    out.push_str(if evenodd { "path(evenodd, " } else { "path(" });
    let mut text = String::new();
    data.write_data(&mut text);
    write_string(&text, out);
}
