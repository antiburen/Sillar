//! `Intl.Segmenter`, sobre los limites de `sillar_intl::segmenter`.

use super::*;
use sillar_intl::segmenter::{segment_end, word_like};

pub(crate) struct Segmenter {
    pub locale: String,
    /// 0 grafemas, 1 palabras, 2 frases.
    pub granularity: u8,
}

const GRANULARITIES: [&str; 3] = ["grapheme", "word", "sentence"];

fn this_segmenter(rt: &mut Runtime, v: Value) -> Res<Rc<Segmenter>> {
    match rt.intl_state(v) {
        Some(State::Segmenter(s)) => Ok(s.clone()),
        _ => Err(rt.type_err("Intl.Segmenter method called on incompatible receiver")),
    }
}

fn ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    if a.new_target.is_empty() {
        return Err(rt.type_err("Constructor Intl.Segmenter requires 'new'"));
    }
    let proto = rt.proto_from_ctor(a.new_target, P::IntlSegmenter)?;
    let requested = rt.canonical_locales(rt.arg(&a, 0))?;
    let o = rt.opts_object(rt.arg(&a, 1))?;
    rt.opt_matcher(o)?;
    let r = rt.resolve_locale(&requested, &mut []);
    let gran = rt.opt_enum_or(o, "granularity", &GRANULARITIES, "grapheme")?;
    let granularity = GRANULARITIES.iter().position(|x| *x == gran).unwrap_or(0) as u8;
    Ok(Value::obj(rt.intl_object(proto, State::Segmenter(Rc::new(Segmenter { locale: r.locale, granularity })))))
}

fn resolved_options(rt: &mut Runtime, a: Args) -> Res<Value> {
    let s = this_segmenter(rt, a.this)?;
    let props = [("locale", rt.str(&s.locale)), ("granularity", rt.str(GRANULARITIES[s.granularity as usize % 3]))];
    rt.plain(&props)
}

fn segment(rt: &mut Runtime, a: Args) -> Res<Value> {
    let s = this_segmenter(rt, a.this)?;
    let text = rt.to_string(rt.arg(&a, 0))?;
    let proto = Value::obj(rt.proto(P::IntlSegments));
    let o = rt.intl_object(proto, State::Segments(s.granularity));
    if let Kind::Intl(d) = &mut rt.heap.obj_mut(o).kind {
        d.held = text;
    }
    Ok(Value::obj(o))
}

/// Objeto `{ segment, index, input, isWordLike }` del segmento [a, b).
fn segment_object(rt: &mut Runtime, text: Value, s: &Str, a: usize, b: usize, granularity: u8) -> Res<Value> {
    let seg = rt.substr(s, a, b);
    let mut props = vec![("segment", seg), ("index", Value::number(a as f64)), ("input", text)];
    if granularity == 1 {
        props.push(("isWordLike", Value::boolean(word_like(s.view(), a, b))));
    }
    rt.plain(&props)
}

fn held(rt: &mut Runtime, v: Value) -> Option<(Value, &State)> {
    match v.as_obj().map(|o| &rt.heap.obj(o).kind) {
        Some(Kind::Intl(d)) => Some((d.held, &d.state)),
        _ => None,
    }
}

fn containing(rt: &mut Runtime, a: Args) -> Res<Value> {
    let Some((text, &State::Segments(gran))) = held(rt, a.this) else { return Err(rt.type_err("Segments method called on incompatible receiver")) };
    let s = rt.to_str(text)?;
    let n = rt.to_integer(rt.arg(&a, 0))?;
    if n < 0.0 || n >= s.len() as f64 {
        return Ok(Value::UNDEFINED);
    }
    let n = n as usize;
    rt.work(n + 16)?;
    let mut start = 0;
    loop {
        let end = segment_end(s.view(), start, gran);
        if n < end || end <= start {
            return segment_object(rt, text, &s, start, end, gran);
        }
        start = end;
    }
}

fn segments_iterator(rt: &mut Runtime, a: Args) -> Res<Value> {
    let Some((text, &State::Segments(gran))) = held(rt, a.this) else { return Err(rt.type_err("Segments method called on incompatible receiver")) };
    let proto = Value::obj(rt.proto(P::IntlSegmentIter));
    let o = rt.intl_object(proto, State::SegmentIter(gran, 0));
    if let Kind::Intl(d) = &mut rt.heap.obj_mut(o).kind {
        d.held = text;
    }
    Ok(Value::obj(o))
}

fn iterator_next(rt: &mut Runtime, a: Args) -> Res<Value> {
    let Some((text, &State::SegmentIter(gran, pos))) = held(rt, a.this) else {
        return Err(rt.type_err("Segment iterator method called on incompatible receiver"));
    };
    let s = rt.to_str(text)?;
    if pos >= s.len() {
        return Ok(rt.iter_result(Value::UNDEFINED, true));
    }
    let end = segment_end(s.view(), pos, gran);
    rt.work(end - pos + 8)?;
    if let Some(Kind::Intl(d)) = a.this.as_obj().map(|o| &mut rt.heap.obj_mut(o).kind) {
        d.state = State::SegmentIter(gran, end);
    }
    let v = segment_object(rt, text, &s, pos, end, gran)?;
    Ok(rt.iter_result(v, false))
}

pub(super) fn init(rt: &mut Runtime, intl: ObjId) {
    let p = rt.proto(P::IntlSegmenter);
    rt.intl_ctor(intl, "Segmenter", 0, ctor, p);
    rt.method(p, "segment", 1, segment);
    rt.method(p, "resolvedOptions", 0, resolved_options);
    rt.tag(p, "Intl.Segmenter");

    let p = rt.proto(P::IntlSegments);
    rt.method(p, "containing", 1, containing);
    rt.method_key(p, sym::ITERATOR, "[Symbol.iterator]", 0, segments_iterator);

    let p = rt.proto(P::IntlSegmentIter);
    let iter_proto = Value::obj(rt.proto(P::Iterator));
    rt.heap.obj_mut(p).proto = iter_proto.into();
    rt.method(p, "next", 0, iterator_next);
    rt.tag(p, "Segmenter String Iterator");
}
