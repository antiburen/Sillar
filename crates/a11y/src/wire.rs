//! La codificacion de los cambios. Un mensaje es `version, banderas, cambios`; la bandera `more`
//! dice que el envio sigue en el siguiente y aun no se aplica.
//!
//! Se lee cambio a cambio: nada se reserva por lo que diga una cuenta sin mirar antes que sus
//! bytes estan, y quien lee puede rechazar el mensaje sin haberlo convertido entero.

use crate::limits::MAX_MESSAGE;
use crate::node::{Content, IntKey, Prop, Range, Relation, StrKey};
use crate::{Announcement, Change, Error, NodeData, NodeId, Politeness, Position, Rect, Role, Selection, States, TextLine, TextRun};

const VERSION: u8 = 1;
const MORE: u8 = 1;
const HEADER: usize = 2;

const NODE: u8 = 1;
const FOCUS: u8 = 2;
const SELECTION: u8 = 3;
const SCROLL: u8 = 4;
const ANNOUNCE: u8 = 5;

const ELEMENT: u8 = 0;
const TEXT: u8 = 1;
const SECRET: u8 = 2;
const HAS_VALUE: u8 = 4;
const HAS_RANGE: u8 = 8;
const HAS_CHILDREN: u8 = 16;

/// Primer numero de propiedad de cada familia.
const INTS: u8 = 8;
const RELATIONS: u8 = 17;

/// Bytes minimos de un trozo de linea.
const MIN_LINE: usize = 3 + 16;

/// Los cambios como mensajes de [`MAX_MESSAGE`] bytes como mucho; todos menos el ultimo llevan
/// `more`. Falla si un solo cambio no cabe.
pub fn encode(changes: &[Change]) -> Result<Vec<Vec<u8>>, Error> {
    let mut out = Vec::new();
    let mut message = vec![VERSION, 0];
    let mut one = Vec::new();
    for change in changes {
        one.clear();
        put_change(&mut one, change);
        if HEADER + one.len() > MAX_MESSAGE {
            return Err(Error::MessageTooBig);
        }
        if message.len() + one.len() > MAX_MESSAGE {
            message[1] |= MORE;
            out.push(std::mem::replace(&mut message, vec![VERSION, 0]));
        }
        message.extend_from_slice(&one);
    }
    out.push(message);
    Ok(out)
}

fn put(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_rect(out: &mut Vec<u8>, r: &Rect) {
    for v in [r.x, r.y, r.width, r.height] {
        put_f32(out, v);
    }
}

fn put_change(out: &mut Vec<u8>, change: &Change) {
    match change {
        Change::Node(id, data) => {
            out.push(NODE);
            put(out, id.0.into());
            put_node(out, data);
        }
        Change::Focus(id) => {
            out.push(FOCUS);
            put(out, id.map_or(0, |i| i.0.into()));
        }
        Change::Selection(s) => {
            out.push(SELECTION);
            out.push(u8::from(s.is_some()));
            for p in s.iter().flat_map(|s| [s.anchor, s.focus]) {
                put(out, p.node.0.into());
                put(out, p.offset.into());
            }
        }
        Change::Scroll { node, x, y } => {
            out.push(SCROLL);
            put(out, node.0.into());
            put_f32(out, *x);
            put_f32(out, *y);
        }
        Change::Announce(a) => {
            out.push(ANNOUNCE);
            out.push(u8::from(a.politeness == Politeness::Assertive));
            put_str(out, &a.text);
        }
    }
}

fn put_node(out: &mut Vec<u8>, n: &NodeData) {
    out.push(n.role as u8);
    put(out, n.states.bits());
    put_rect(out, &n.rect);
    put(out, n.props.len() as u64);
    for p in &n.props {
        match p {
            Prop::Str(k, v) => {
                out.push(*k as u8);
                put_str(out, v);
            }
            Prop::Int(k, v) => {
                out.push(INTS + *k as u8);
                put(out, (*v).into());
            }
            Prop::Related(k, v) => {
                out.push(RELATIONS + *k as u8);
                put(out, v.len() as u64);
                v.iter().for_each(|id| put(out, id.0.into()));
            }
        }
    }
    match &n.content {
        Content::Element { value, range, children } => {
            let flag = |on: bool, f: u8| if on { f } else { 0 };
            out.push(ELEMENT | flag(value.is_some(), HAS_VALUE) | flag(range.is_some(), HAS_RANGE) | flag(children.is_some(), HAS_CHILDREN));
            if let Some(v) = value {
                put_str(out, v);
            }
            if let Some(r) = range {
                let all = [r.now, r.min, r.max, r.step];
                out.push(all.iter().enumerate().fold(0, |m, (i, v)| m | u8::from(v.is_some()) << i));
                all.iter().flatten().for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
            }
            if let Some(c) = children {
                put(out, c.len() as u64);
                c.iter().for_each(|id| put(out, id.0.into()));
            }
        }
        Content::Text(t) => {
            out.push(TEXT);
            put_str(out, &t.text);
            put(out, t.lines.len() as u64);
            for l in &t.lines {
                put(out, l.start.into());
                put(out, l.end.wrapping_sub(l.start).into());
                out.push(u8::from(l.new_line));
                put_rect(out, &l.rect);
            }
        }
        Content::Secret { chars } => {
            out.push(SECRET);
            put(out, (*chars).into());
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (head, tail) = self.0.split_at_checked(n).ok_or(Error::Truncated)?;
        self.0 = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.bytes(N)?.try_into().map_err(|_| Error::Truncated)
    }

    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.array::<1>()?[0])
    }

    fn varint(&mut self) -> Result<u64, Error> {
        let mut v = 0;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            if shift == 63 && b > 1 {
                break;
            }
            v |= u64::from(b & 0x7f) << shift;
            if b < 0x80 {
                return Ok(v);
            }
        }
        Err(Error::Malformed)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        u32::try_from(self.varint()?).map_err(|_| Error::Number)
    }

    fn id(&mut self) -> Result<NodeId, Error> {
        match self.u32()? {
            0 => Err(Error::Malformed),
            v => Ok(NodeId(v)),
        }
    }

    /// Una cuenta de elementos de al menos `min` bytes: nunca mayor de los que caben en lo que
    /// queda, asi que se puede reservar.
    fn count(&mut self, min: usize) -> Result<usize, Error> {
        let n = self.varint()?;
        if n > (self.0.len() / min) as u64 {
            return Err(Error::Truncated);
        }
        Ok(n as usize)
    }

    fn str(&mut self) -> Result<Box<str>, Error> {
        let n = self.count(1)?;
        std::str::from_utf8(self.bytes(n)?).map(Box::from).map_err(|_| Error::Utf8)
    }

    fn f32(&mut self) -> Result<f32, Error> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    fn rect(&mut self) -> Result<Rect, Error> {
        Ok(Rect::new(self.f32()?, self.f32()?, self.f32()?, self.f32()?))
    }

    fn ids(&mut self) -> Result<Vec<NodeId>, Error> {
        let n = self.count(1)?;
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(self.id()?);
        }
        Ok(v)
    }

    fn change(&mut self) -> Result<Change, Error> {
        Ok(match self.byte()? {
            NODE => Change::Node(self.id()?, self.node()?),
            FOCUS => Change::Focus(Some(NodeId(self.u32()?)).filter(|i| i.0 != 0)),
            SELECTION => Change::Selection(match self.byte()? {
                0 => None,
                1 => {
                    let anchor = Position { node: self.id()?, offset: self.u32()? };
                    let focus = Position { node: self.id()?, offset: self.u32()? };
                    Some(Selection { anchor, focus })
                }
                _ => return Err(Error::Malformed),
            }),
            SCROLL => Change::Scroll { node: self.id()?, x: self.f32()?, y: self.f32()? },
            ANNOUNCE => {
                let politeness = match self.byte()? {
                    0 => Politeness::Polite,
                    1 => Politeness::Assertive,
                    _ => return Err(Error::Malformed),
                };
                Change::Announce(Announcement { politeness, text: self.str()? })
            }
            _ => return Err(Error::Malformed),
        })
    }

    fn node(&mut self) -> Result<NodeData, Error> {
        let role = Role::from_u8(self.byte()?).ok_or(Error::Malformed)?;
        let states = States::from_bits(self.varint()?).ok_or(Error::Malformed)?;
        let rect = self.rect()?;
        let n = self.count(2)?;
        // No hay mas claves: con mas propiedades alguna se repite.
        if n > StrKey::ALL.len() + IntKey::ALL.len() + Relation::ALL.len() {
            return Err(Error::Duplicate);
        }
        let mut props = Vec::with_capacity(n);
        for _ in 0..n {
            let slot = self.byte()?;
            props.push(if let Some(&k) = StrKey::ALL.get(usize::from(slot)) {
                Prop::Str(k, self.str()?)
            } else if let Some(&k) = slot.checked_sub(INTS).and_then(|i| IntKey::ALL.get(usize::from(i))) {
                Prop::Int(k, self.u32()?)
            } else if let Some(&k) = slot.checked_sub(RELATIONS).and_then(|i| Relation::ALL.get(usize::from(i))) {
                Prop::Related(k, self.ids()?.into())
            } else {
                return Err(Error::Malformed);
            });
        }
        let kind = self.byte()?;
        let content = match kind {
            TEXT => {
                let text = self.str()?;
                let n = self.count(MIN_LINE)?;
                let mut lines = Vec::with_capacity(n);
                for _ in 0..n {
                    let start = self.u32()?;
                    let end = start.checked_add(self.u32()?).ok_or(Error::Number)?;
                    let new_line = match self.byte()? {
                        0 => false,
                        1 => true,
                        _ => return Err(Error::Malformed),
                    };
                    lines.push(TextLine { start, end, new_line, rect: self.rect()? });
                }
                Content::Text(TextRun { text, lines: lines.into() })
            }
            SECRET => Content::Secret { chars: self.u32()? },
            _ if kind & !(HAS_VALUE | HAS_RANGE | HAS_CHILDREN) == ELEMENT => {
                let value = if kind & HAS_VALUE != 0 { Some(self.str()?) } else { None };
                let range = if kind & HAS_RANGE != 0 {
                    let mask = self.byte()?;
                    if mask > 15 {
                        return Err(Error::Malformed);
                    }
                    let mut all = [None; 4];
                    for (i, v) in all.iter_mut().enumerate() {
                        if mask & (1 << i) != 0 {
                            *v = Some(f64::from_le_bytes(self.array()?));
                        }
                    }
                    let [now, min, max, step] = all;
                    Some(Box::new(Range { now, min, max, step }))
                } else {
                    None
                };
                let children = if kind & HAS_CHILDREN != 0 { Some(self.ids()?) } else { None };
                Content::Element { value, range, children }
            }
            _ => return Err(Error::Malformed),
        };
        Ok(NodeData { role, states, rect, props, content })
    }
}

/// Un mensaje que se va leyendo; tras el primer error no da nada mas.
pub struct Message<'a> {
    /// El envio sigue en otro mensaje.
    pub more: bool,
    reader: Reader<'a>,
}

impl Iterator for Message<'_> {
    type Item = Result<Change, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.reader.0.is_empty() {
            return None;
        }
        let change = self.reader.change();
        if change.is_err() {
            self.reader.0 = &[];
        }
        Some(change)
    }
}

/// Abre un mensaje. Cada cambio se comprueba al pedirlo; lo que depende del arbol, al aplicarlo.
pub fn decode(bytes: &[u8]) -> Result<Message<'_>, Error> {
    if bytes.len() > MAX_MESSAGE {
        return Err(Error::MessageTooBig);
    }
    let mut reader = Reader(bytes);
    let [version, flags] = reader.array()?;
    if version != VERSION || flags & !MORE != 0 {
        return Err(Error::Malformed);
    }
    Ok(Message { more: flags & MORE != 0, reader })
}
