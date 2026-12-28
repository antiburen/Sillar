//! Los anuncios de las regiones vivas (`aria-live`, `alert`, `status`, `log`, `aria-atomic`,
//! `aria-relevant`, `aria-busy`): se compara lo que cada region dice ahora con lo que decia. Se
//! compara por texto, asi que volver a poner lo mismo no se repite.

use crate::state::{live, token};
use crate::tree::Built;
use crate::util::{blank, is_true, words};
use sillar_a11y::limits::{ANNOUNCEMENTS_PER_SECOND, MAX_ANNOUNCEMENT, clip};
use sillar_a11y::{Announcement, Content, Live, NodeId as Id, Politeness, Role, StrKey};
use sillar_dom::{Document, NodeId};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};

/// Lo que dice un nodo de una region.
struct Item {
    node: Id,
    hash: u64,
    /// El texto, solo si hay que decir lo que se quita.
    kept: Option<Box<str>>,
}

#[derive(Default)]
pub(crate) struct Regions {
    hasher: RandomState,
    /// `None` hasta la primera llamada, que no anuncia nada.
    known: Option<HashMap<NodeId, Vec<Item>>>,
}

struct Region {
    root: usize,
    assertive: bool,
    additions: bool,
    text: bool,
    removals: bool,
    busy: bool,
    /// Los nodos que dicen algo, en orden.
    items: Vec<usize>,
}

/// Lo que se hereda dentro de una region.
#[derive(Clone, Copy, Default)]
struct Within<'a> {
    region: Option<usize>,
    atomic: Option<usize>,
    busy: bool,
    relevant: Option<&'a str>,
}

/// El texto de un nodo: el suyo o, si no tiene nada dentro, su nombre. Un secreto no dice nada.
fn said(built: &Built, i: usize) -> Option<&str> {
    let (_, data, children) = &built.nodes[i];
    let text = match &data.content {
        Content::Text(t) => Some(&*t.text),
        Content::Element { .. } if children.is_empty() => data.get_str(StrKey::Name),
        _ => None,
    };
    text.filter(|t| !blank(t))
}

/// Junta textos hasta el tope de un anuncio.
fn join<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for part in parts {
        for word in words(clip(part, MAX_ANNOUNCEMENT)) {
            if out.len() + word.len() >= MAX_ANNOUNCEMENT {
                return out;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(word);
        }
    }
    out
}

impl Regions {
    pub fn update(&mut self, doc: &Document, built: &Built) -> Vec<Announcement> {
        let count = built.nodes.len();
        let mut within: Vec<Within> = vec![Within::default(); count];
        // Donde acaba el subarbol de cada nodo (van en preorden).
        let mut end: Vec<usize> = (1..=count).collect();
        let mut up = vec![0usize; count];
        for (i, (_, _, children)) in built.nodes.iter().enumerate() {
            for id in children {
                if let Some(&c) = built.at.get(id) {
                    up[c] = i;
                }
            }
        }
        for i in (1..count).rev() {
            end[up[i]] = end[up[i]].max(end[i]);
        }
        let mut regions: Vec<Region> = Vec::new();
        for i in 1..count {
            let mut w = within[up[i]];
            let element = built.origin[i].and_then(|n| doc.element(n));
            let mut starts = false;
            if let Some(e) = element {
                w.busy |= is_true(e, "aria-busy");
                w.relevant = e.attr("aria-relevant").or(w.relevant);
                let role = built.nodes[i].1.role;
                match live(e, role) {
                    Some(Live::Off) => (w.region, w.atomic) = (None, None),
                    Some(how) => {
                        starts = true;
                        // Se recorta antes de recorrerlo: lo heredan muchas regiones.
                        let relevant = clip(w.relevant.unwrap_or("additions text"), 64);
                        let has = |t: &str| words(relevant).any(|r| r.eq_ignore_ascii_case(t) || r.eq_ignore_ascii_case("all"));
                        (w.region, w.atomic) = (Some(regions.len()), None);
                        regions.push(Region {
                            root: i,
                            assertive: how == Live::Assertive,
                            additions: has("additions"),
                            text: has("text"),
                            removals: has("removals"),
                            busy: w.busy,
                            items: Vec::new(),
                        });
                    }
                    None => {}
                }
                match token(e, "aria-atomic").as_deref() {
                    Some("true") => w.atomic = w.region.map(|_| i),
                    Some("false") => w.atomic = None,
                    _ if starts && matches!(role, Role::Alert | Role::Status) => w.atomic = Some(i),
                    _ => {}
                }
            }
            within[i] = w;
            if let Some(r) = w.region {
                // El nombre de la region no es parte de lo que dice.
                if !starts && said(built, i).is_some() {
                    regions[r].items.push(i);
                }
            }
        }
        let first = self.known.is_none();
        let mut before = self.known.take().unwrap_or_default();
        let mut now = HashMap::with_capacity(regions.len());
        let mut out: Vec<Announcement> = Vec::new();
        for region in &regions {
            let Some(key) = built.origin[region.root] else { continue };
            let old = before.remove(&key);
            // Mientras esta ocupada se guarda lo de antes: al acabar se dice la diferencia.
            if region.busy {
                now.insert(key, old.unwrap_or_default());
                continue;
            }
            let item = |i: usize| {
                let text = said(built, i).unwrap_or("");
                Item { node: built.nodes[i].0, hash: self.hasher.hash_one(text), kept: region.removals.then(|| clip(text, MAX_ANNOUNCEMENT).into()) }
            };
            let items: Vec<Item> = region.items.iter().map(|&i| item(i)).collect();
            let alert = built.nodes[region.root].1.role == Role::Alert;
            let old = match old {
                Some(old) => Some(old),
                // Una alerta que aparece se dice entera.
                None => (alert && !first).then(Vec::new),
            };
            if let Some(old) = old
                && let Some(text) = self.change(built, region, &end, &within, &old, &items)
                && out.len() < 4 * ANNOUNCEMENTS_PER_SECOND as usize
            {
                let politeness = if region.assertive { Politeness::Assertive } else { Politeness::Polite };
                let next = Announcement { text: text.into(), politeness };
                if !out.contains(&next) {
                    out.push(next);
                }
            }
            now.insert(key, items);
        }
        self.known = Some(now);
        out.sort_by_key(|a| a.politeness != Politeness::Assertive);
        out.truncate(ANNOUNCEMENTS_PER_SECOND as usize);
        out
    }

    /// Lo que hay que decir de una region que antes tenia `old`.
    fn change(&self, built: &Built, region: &Region, end: &[usize], within: &[Within], old: &[Item], items: &[Item]) -> Option<String> {
        let mut unmatched: HashMap<u64, u32> = HashMap::new();
        for o in old {
            *unmatched.entry(o.hash).or_default() += 1;
        }
        let known: HashSet<Id> = old.iter().map(|o| o.node).collect();
        let mut added = Vec::new();
        for (item, &i) in items.iter().zip(&region.items) {
            match unmatched.get_mut(&item.hash).filter(|c| **c > 0) {
                Some(c) => *c -= 1,
                None if if known.contains(&item.node) { region.text } else { region.additions } => added.push(i),
                None => {}
            }
        }
        let present: HashSet<Id> = items.iter().map(|i| i.node).collect();
        let mut removed = Vec::new();
        for o in old {
            if let Some(c) = unmatched.get_mut(&o.hash).filter(|c| **c > 0) {
                *c -= 1;
                if region.removals && !present.contains(&o.node) {
                    removed.extend(o.kept.as_deref());
                }
            }
        }
        // Lo que esta bajo `atomic` se dice entero, con su nombre, una vez.
        let whole = |a: usize| {
            let from = region.items.partition_point(|&i| i < a);
            let inside = region.items[from..].iter().take_while(|&&i| i < end[a]).filter_map(|&i| said(built, i));
            let name = built.nodes[a].1.get_str(StrKey::Name).filter(|_| !built.nodes[a].2.is_empty());
            join(name.into_iter().chain(inside))
        };
        let mut parts: Vec<String> = Vec::new();
        let mut spoken = HashSet::new();
        for &i in &added {
            match within[i].atomic {
                Some(a) if spoken.insert(a) => parts.push(whole(a)),
                Some(_) => {}
                None => parts.extend(said(built, i).map(str::to_string)),
            }
            if parts.len() > 256 {
                break;
            }
        }
        if !removed.is_empty() {
            match within[region.root].atomic {
                Some(a) if spoken.insert(a) => parts.push(whole(a)),
                Some(_) => {}
                None => parts.extend(removed.into_iter().take(256).map(str::to_string)),
            }
        }
        Some(join(parts.iter().map(String::as_str))).filter(|t| !t.is_empty())
    }
}
