//! El mapa resuelto, como lo calcula quien cumple la especificacion XKB: tipos deducidos, interpretaciones
//! aplicadas, modificadores virtuales convertidos en reales y, para cada tecla, sus simbolos por grupo y nivel.

use crate::keysym::Sym;
use crate::parse::{self, Interpret, Match, Mods, OutOfRange, Parser, Raw, Target};
use crate::{Error, MAX_TEXT, mask};
use std::collections::{BTreeMap, HashMap};

struct Entry {
    mods: u32,
    level: usize,
    preserve: u32,
}

#[derive(Default)]
struct Type {
    mods: u32,
    entries: Vec<Entry>,
}

struct Group {
    kind: usize,
    syms: Vec<Sym>,
}

#[derive(Default)]
struct Key {
    groups: Vec<Group>,
    wrap: OutOfRange,
    repeats: bool,
    modmap: u32,
}

/// Lo que sale de una tecla con unos modificadores y un grupo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lookup {
    pub sym: Sym,
    /// Los modificadores gastados en elegir el simbolo.
    pub consumed: u32,
}

pub struct Keymap {
    /// Por codigo de tecla XKB (el de evdev mas 8).
    keys: HashMap<u32, Key>,
    types: Vec<Type>,
    alt: u32,
    logo: u32,
    level3: u32,
}

/// El tipo que corresponde a una tecla que no dice el suyo.
fn automatic(syms: &[Sym]) -> &'static str {
    let width = syms.iter().rposition(|&s| s != Sym::NONE).map_or(0, |i| i + 1);
    let sym = |i: usize| syms.get(i).copied().unwrap_or(Sym::NONE);
    let letters = |i: usize| sym(i).is_lower() && sym(i + 1).is_upper();
    let keypad = sym(0).is_keypad() || sym(1).is_keypad();
    match width {
        0 | 1 => "ONE_LEVEL",
        2 if letters(0) => "ALPHABETIC",
        2 if keypad => "KEYPAD",
        2 => "TWO_LEVEL",
        3 | 4 if letters(0) && letters(2) => "FOUR_LEVEL_ALPHABETIC",
        3 | 4 if letters(0) => "FOUR_LEVEL_SEMIALPHABETIC",
        3 | 4 if keypad => "FOUR_LEVEL_KEYPAD",
        3 | 4 => "FOUR_LEVEL",
        _ => "ONE_LEVEL",
    }
}

/// Si los modificadores de la tecla son los que pide la interpretacion, que ya es la de su simbolo.
fn matches(interp: &Interpret, level: usize, modmap: u32) -> bool {
    let mods = if interp.level_one && level != 0 { 0 } else { modmap };
    let common = interp.mods & mods;
    match interp.matching {
        Match::NoneOf => common == 0,
        Match::AnyOfOrNone => mods == 0 || common != 0,
        Match::AnyOf => common != 0,
        Match::AllOf => common == interp.mods,
        Match::Exactly => interp.mods == mods,
    }
}

/// Los reales de una mascara sin resolver.
fn effective(mods: Mods, vmods: &[u32]) -> u32 {
    vmods.iter().enumerate().filter(|(i, _)| mods & (1 << (8 + i)) != 0).fold(mods & 0xFF, |all, (_, m)| all | m)
}

impl Keymap {
    /// Lee un mapa en el formato de texto. Admite el NUL final del protocolo.
    pub fn parse(text: &[u8]) -> Result<Keymap, Error> {
        let whole = |what| Error { line: 0, what };
        if text.len() > MAX_TEXT {
            return Err(whole("demasiado grande"));
        }
        let text = text.strip_suffix(&[0]).unwrap_or(text);
        let text = std::str::from_utf8(text).map_err(|_| whole("no es UTF-8"))?;
        Keymap::build(Parser::parse(text)?)
    }

    fn build(mut raw: Raw<'_>) -> Result<Keymap, Error> {
        let code_of = |name: &str| raw.codes.get(name).or_else(|| raw.codes.get(raw.aliases.get(name)?)).copied();
        // En orden de codigo, para que el resultado no dependa del azar de las tablas.
        let mut sources: BTreeMap<u32, parse::Key> = BTreeMap::new();
        let mut names: Vec<&str> = raw.keys.keys().copied().collect();
        names.sort_unstable();
        for name in names {
            if let (Some(code), Some(key)) = (code_of(name), raw.keys.remove(name)) {
                sources.insert(code, key);
            }
        }

        // Que teclas aporta cada modificador real.
        let mut modmaps: HashMap<u32, u32> = HashMap::new();
        for (bit, target) in &raw.modmap {
            let code = match target {
                Target::Key(name) => code_of(name),
                // La primera tecla que tiene el simbolo en el grupo y nivel mas bajos.
                Target::Sym(sym) => sources
                    .iter()
                    .flat_map(|(&code, key)| {
                        key.groups.iter().enumerate().filter_map(move |(g, group)| group.syms.iter().position(|s| s == sym).map(|l| (g, l, code)))
                    })
                    .min()
                    .map(|found| found.2)
                    .filter(|_| *sym != Sym::NONE && *sym != Sym::OPAQUE),
            };
            if let Some(code) = code {
                *modmaps.entry(code).or_default() |= bit;
            }
        }

        raw.interprets.sort_by_key(|i| (i.sym.is_none(), i.matching as u8));
        // Las que nombran un simbolo, por el: la busqueda no recorre todas por cada nivel.
        let any: Vec<Interpret> = raw.interprets.iter().filter(|i| i.sym.is_none()).copied().collect();
        let mut by_sym: HashMap<u32, Vec<Interpret>> = HashMap::new();
        for i in &raw.interprets {
            if let Some(s) = i.sym {
                by_sym.entry(s.0).or_default().push(*i);
            }
        }

        let mut vmods: Vec<u32> = raw.vmods.iter().map(|v| v.1).collect();
        let mut key_vmods: Vec<(u32, Mods)> = Vec::new();
        let mut repeats: HashMap<u32, bool> = HashMap::new();
        for (&code, key) in &sources {
            let modmap = modmaps.get(&code).copied().unwrap_or(0);
            let mut found: Mods = 0;
            let mut repeat = false;
            for (g, group) in key.groups.iter().enumerate() {
                for (level, &sym) in group.syms.iter().enumerate() {
                    if sym == Sym::NONE {
                        continue;
                    }
                    let named = by_sym.get(&sym.0).map_or(&[][..], Vec::as_slice);
                    let interp = named.iter().chain(&any).find(|i| matches(i, level, modmap));
                    let base = g == 0 && level == 0;
                    // Sin interpretacion, la tecla se repite.
                    repeat |= base && interp.is_none_or(|i| i.repeat);
                    if let Some(i) = interp
                        && let Some(v) = i.vmod
                        && (base || !i.level_one)
                    {
                        found |= 1 << (8 + v);
                    }
                }
            }
            repeats.insert(code, key.repeat.unwrap_or(repeat));
            key_vmods.push((modmap, key.vmods.unwrap_or(found)));
        }
        for (modmap, mine) in key_vmods {
            for (i, mapping) in vmods.iter_mut().enumerate() {
                if mine & (1 << (8 + i)) != 0 {
                    *mapping |= modmap;
                }
            }
        }

        let mut types = Vec::new();
        let mut type_index: HashMap<&str, usize> = HashMap::new();
        for (name, t) in &raw.types {
            let mods = effective(t.mods, &vmods);
            let entries = t.map.iter().filter_map(|&(wanted, level)| {
                let mask = effective(wanted & t.mods, &vmods);
                // Con modificadores virtuales sin asignar, la entrada no cuenta.
                if wanted != 0 && mask == 0 {
                    return None;
                }
                let preserve = t.preserve.iter().find(|p| p.0 == wanted).map_or(0, |p| effective(p.1, &vmods));
                Some(Entry { mods: mask, level, preserve })
            });
            type_index.insert(name, types.len());
            types.push(Type { mods, entries: entries.collect() });
        }
        // El de una sola columna, por si el mapa no trae el que hace falta.
        let plain = types.len();
        types.push(Type::default());

        let mut keys = HashMap::new();
        for (code, source) in sources {
            let wrap = source.wrap;
            let groups = source.groups.into_iter().map(|g| {
                let name = g.kind.as_deref().or(source.kind.as_deref());
                let kind = match name {
                    Some(name) => type_index.get(name).copied().ok_or(Error { line: 0, what: "una tecla usa un tipo que no esta" })?,
                    None => type_index.get(automatic(&g.syms)).copied().unwrap_or(plain),
                };
                Ok(Group { kind, syms: g.syms })
            });
            let groups = groups.collect::<Result<Vec<Group>, Error>>()?;
            let modmap = modmaps.get(&code).copied().unwrap_or(0);
            keys.insert(code, Key { groups, wrap, repeats: repeats.get(&code) == Some(&true), modmap });
        }

        let named = |name: &str| raw.vmods.iter().position(|v| v.0 == name).map_or(0, |i| vmods[i]);
        let or = |mask: u32, fallback: u32| if mask == 0 { fallback } else { mask };
        Ok(Keymap { keys, types, alt: or(named("Alt"), mask::MOD1), logo: or(named("Super"), mask::MOD4), level3: named("LevelThree") })
    }

    fn group_of(key: &Key, group: u32) -> Option<&Group> {
        let n = key.groups.len();
        let asked = group as usize;
        let i = match key.wrap {
            _ if asked < n => asked,
            OutOfRange::Wrap => asked.checked_rem(n)?,
            OutOfRange::Clamp => n.checked_sub(1)?,
            OutOfRange::Redirect(to) if to < n => to,
            OutOfRange::Redirect(_) => 0,
        };
        key.groups.get(i)
    }

    /// El simbolo de la tecla `code` (XKB) con los modificadores reales `mods` en el grupo `group`.
    pub fn lookup(&self, code: u32, mods: u32, group: u32) -> Option<Lookup> {
        let g = Self::group_of(self.keys.get(&code)?, group)?;
        let kind = self.types.get(g.kind)?;
        let active = mods & kind.mods;
        let entry = kind.entries.iter().find(|e| e.mods == active);
        let (level, preserve) = entry.map_or((0, 0), |e| (e.level, e.preserve));
        let consumed = kind.mods & !preserve;
        let mut sym = g.syms.get(level).copied().unwrap_or(Sym::NONE);
        // El bloqueo de mayusculas que el tipo no haya gastado.
        if mods & mask::LOCK != 0 && consumed & mask::LOCK == 0 {
            sym = sym.upper();
        }
        Some(Lookup { sym, consumed })
    }

    /// El simbolo sin modificadores, en ese grupo.
    pub fn base(&self, code: u32, group: u32) -> Sym {
        let g = self.keys.get(&code).and_then(|k| Self::group_of(k, group));
        g.and_then(|g| g.syms.first().copied()).unwrap_or(Sym::NONE)
    }

    pub fn repeats(&self, code: u32) -> bool {
        self.keys.get(&code).is_some_and(|k| k.repeats)
    }

    /// Los modificadores reales que la tecla pone (`modifier_map`).
    pub fn modmap(&self, code: u32) -> u32 {
        self.keys.get(&code).map_or(0, |k| k.modmap)
    }

    /// El modificador real de Alt.
    pub fn alt(&self) -> u32 {
        self.alt
    }

    /// El de AltGr (`LevelThree`); 0 si el mapa no lo tiene.
    pub fn level3(&self) -> u32 {
        self.level3
    }

    /// El de la tecla del sistema (Super).
    pub fn logo(&self) -> u32 {
        self.logo
    }
}
