//! Lo de `SillarAnimHost` para las lineas de desplazamiento y de vista: lee y escribe las lineas y
//! los tramos que `animations.js` nombra, y pregunta al motor donde estan.

use sillar_css::values::{CssValue, RangeBound, TimelineAxis, ViewInset};
use sillar_css::{DeclarationBlock, ParseOptions, PropertyValue, Value as CssText};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_host::timeline::{CssLink, LinkClock, ScriptLink, TimelineRange, TimelineRef};

/// Lo mas largo que se lee de un tramo o de un margen.
const MAX_TEXT: usize = 1024;

/// El valor de una propiedad escrito solo, sin `var()` ni unidades que dependan de un elemento.
fn longhand(name: &str, text: &str) -> Option<PropertyValue> {
    if text.len() > MAX_TEXT || text.contains([';', '!']) {
        return None;
    }
    let block = DeclarationBlock::parse(&format!("{name}:{text}"), &ParseOptions::default());
    match block.declarations() {
        [d] => match &d.value {
            CssText::Parsed(v) => Some(v.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn range_bound(text: &str, end: bool) -> Option<RangeBound> {
    match longhand(if end { "animation-range-end" } else { "animation-range-start" }, text)? {
        PropertyValue::animation_range_start(list) if list.len() == 1 => Some(list[0].0.clone()),
        PropertyValue::animation_range_end(list) if list.len() == 1 => Some(list[0].0.clone()),
        _ => None,
    }
}

fn view_inset(start: &str, end: &str) -> Option<ViewInset> {
    match longhand("view-timeline-inset", &format!("{start} {end}"))? {
        PropertyValue::view_timeline_inset(list) if list.len() == 1 => Some(list[0].clone()),
        _ => None,
    }
}

fn inset_text(side: &Option<sillar_css::LengthPercentage>) -> String {
    side.as_ref().map_or_else(|| "auto".into(), |v| v.to_css())
}

fn range_text(range: &TimelineRange) -> [String; 2] {
    let start = sillar_css::values::AnimationRangeStart(range[0].clone()).to_css();
    [start, sillar_css::values::AnimationRangeEnd(range[1].clone()).to_css()]
}

fn index(cx: &Cx, rt: &mut Runtime, list: Value, i: u32) -> Res<Value> {
    rt.get_index(list, i).map_err(|e| cx.jerr(e))
}

fn text_at(cx: &Cx, rt: &mut Runtime, list: Value, i: u32) -> Res<String> {
    let v = index(cx, rt, list, i)?;
    Ok(opt_str(cx, rt, v)?.unwrap_or_default())
}

fn number_at(cx: &Cx, rt: &mut Runtime, list: Value, i: u32) -> Res<f32> {
    let v = index(cx, rt, list, i)?;
    let n = to_num(cx, rt, v)? as f32;
    Ok(if n.is_finite() { n } else { 0.0 })
}

/// La linea descrita por `[clase, caja, eje, margen, margen]` desde la posicion `at` de `list`.
fn timeline_at(cx: &Cx, rt: &mut Runtime, list: Value, at: u32) -> Res<TimelineRef> {
    let view = number_at(cx, rt, list, at)? > 0.0;
    let node = index(cx, rt, list, at + 1)?;
    let node = cx.node_of(rt, node);
    let axis = TimelineAxis::from_keyword(&text_at(cx, rt, list, at + 2)?).unwrap_or(TimelineAxis::Block);
    Ok(match node {
        Some(subject) if view => {
            let inset = view_inset(&text_at(cx, rt, list, at + 3)?, &text_at(cx, rt, list, at + 4)?);
            TimelineRef::View(subject, axis, inset.unwrap_or(ViewInset::AUTO))
        }
        node => TimelineRef::Scroll(node, axis),
    })
}

/// Lo que no se lee vale `normal`.
pub(crate) fn range_of(start: &str, end: &str) -> TimelineRange {
    [range_bound(start, false).unwrap_or(RangeBound::NORMAL), range_bound(end, true).unwrap_or(RangeBound::NORMAL)]
}

fn clock_of(kind: f32, value: f32) -> LinkClock {
    match kind as i32 {
        1 => LinkClock::Start(value),
        2 => LinkClock::Hold(value),
        _ => LinkClock::Auto,
    }
}

fn clock_parts(clock: LinkClock) -> (f64, f64) {
    match clock {
        LinkClock::Auto => (0.0, 0.0),
        LinkClock::Start(v) => (1.0, f64::from(v)),
        LinkClock::Hold(v) => (2.0, f64::from(v)),
    }
}

/// La linea de una animacion de un script: `[clase, caja, eje, margen, margen, tramo, tramo,
/// reloj, valor]`, o nada con el reloj.
pub(crate) fn script_link(cx: &Cx, rt: &mut Runtime, list: Value) -> Res<Option<Box<ScriptLink>>> {
    if !list.is_object() {
        return Ok(None);
    }
    let timeline = timeline_at(cx, rt, list, 0)?;
    let range = range_of(&text_at(cx, rt, list, 5)?, &text_at(cx, rt, list, 6)?);
    let clock = clock_of(number_at(cx, rt, list, 7)?, number_at(cx, rt, list, 8)?);
    Ok(Some(Box::new(ScriptLink { timeline, range, clock })))
}

/// Lo que se cuenta de una de CSS ligada: `[ahora | null, desde, hasta, reloj, valor, tramo, tramo,
/// repartida]`.
pub(crate) fn css_link(rt: &mut Runtime, link: &CssLink) -> Res<Value> {
    let (now, from, to) = match link.position {
        Some(p) => (Value::number(f64::from(p.now)), f64::from(p.range.0), f64::from(p.range.1)),
        None => (Value::NULL, 0.0, 1.0),
    };
    let (kind, value) = clock_parts(link.clock);
    let [start, end] = range_text(&link.range);
    let items = [
        now,
        Value::number(from),
        Value::number(to),
        Value::number(kind),
        Value::number(value),
        rt.string(&start)?,
        rt.string(&end)?,
        Value::boolean(link.shared_out),
    ];
    array(rt, &items)
}

/// `SillarAnimHost.sample(clase, caja, eje, margen, margen, tramo, tramo)`: `[desplazada, ahora |
/// null, desde, hasta, px del 0 % | null, px del 100 % | null]`.
pub(crate) fn sample(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let args: Vec<Value> = (0..7).map(|i| call.arg(i)).collect();
    let list = array(rt, &args)?;
    let timeline = timeline_at(cx, rt, list, 0)?;
    let range = range_of(&text_at(cx, rt, list, 5)?, &text_at(cx, rt, list, 6)?);
    let found = cx.with_host(|h, d| h.timeline_sample(d, &timeline, &range));
    let source = cx.wrap_opt(rt, found.source)?;
    let number = |v: f32| Value::number(f64::from(v));
    let items = match found.position {
        Some(p) => {
            let cover = p.cover.map_or([Value::NULL, Value::NULL], |c| [number(c.0), number(c.1)]);
            [source, number(p.now), number(p.range.0), number(p.range.1), cover[0], cover[1]]
        }
        None => [source, Value::NULL, number(0.0), number(1.0), Value::NULL, Value::NULL],
    };
    array(rt, &items)
}

/// `SillarAnimHost.cssTimeline(id)`: la linea de una de CSS como `[clase, caja, eje, margen, margen]`,
/// o `null`.
pub(crate) fn css_timeline(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let id = to_num(cx, rt, call.arg(0))? as u64;
    let Some(timeline) = cx.with_host(|h, d| h.css_timeline(d, id)) else { return Ok(Value::NULL) };
    let items = match timeline {
        TimelineRef::Scroll(node, axis) => [Value::number(0.0), cx.wrap_opt(rt, node)?, rt.string(axis.as_str())?, rt.string("auto")?, rt.string("auto")?],
        TimelineRef::View(node, axis, inset) => {
            [Value::number(1.0), cx.wrap(rt, node)?, rt.string(axis.as_str())?, rt.string(&inset_text(&inset.start))?, rt.string(&inset_text(&inset.end))?]
        }
    };
    array(rt, &items)
}

/// `SillarAnimHost.parseRange(texto, es_el_final)`: `null` si no lo es, `"normal"`, o `[nombre |
/// null, desplazamiento]`.
pub(crate) fn parse_range(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let text = to_str(cx, rt, call.arg(0))?;
    let Some(bound) = range_bound(&text, rt.to_boolean(call.arg(1))) else { return Ok(Value::NULL) };
    match bound.0 {
        None => Ok(rt.string("normal")?),
        Some((name, offset)) => {
            let name = match name {
                Some(n) => rt.string(n.as_str())?,
                None => Value::NULL,
            };
            let items = [name, rt.string(&offset.to_css())?];
            array(rt, &items)
        }
    }
}

/// `SillarAnimHost.parseInset(texto)`: los dos margenes, o `null` si no lo es.
pub(crate) fn parse_inset(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let text = to_str(cx, rt, call.arg(0))?;
    let found = match longhand("view-timeline-inset", &text) {
        Some(PropertyValue::view_timeline_inset(list)) if list.len() == 1 => list[0].clone(),
        _ => return Ok(Value::NULL),
    };
    let items = [rt.string(&inset_text(&found.start))?, rt.string(&inset_text(&found.end))?];
    array(rt, &items)
}
