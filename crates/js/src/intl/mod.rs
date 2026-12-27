//! `Intl` (ECMA-402) con datos de CLDR para un conjunto reducido de idiomas.
//!
//! Los datos ([`data`]) van en el ejecutable y se leen sin copiarlos. Los idiomas sin datos
//! caen al incluido mas cercano o al idioma por defecto, como pide la especificacion, y
//! `supportedLocalesOf` no los anuncia. Solo hay calendario gregoriano, digitos latinos y la
//! zona horaria local que el anfitrion dio a `Date` (mas UTC y los desplazamientos fijos).

pub(crate) use crate::builtins::*;
pub(crate) use sillar_intl::pattern::{Part, join};
pub(crate) use std::rc::Rc;

pub(crate) mod collator;
pub(crate) use sillar_intl::data;
pub(crate) mod datetime;
pub(crate) mod duration;
pub(crate) mod locale;
mod locale_info;
mod misc;
pub(crate) mod number;
mod plural;
mod segmenter;
pub(crate) mod zones;

use data::Node;
use locale::Tag;
use std::fmt::Write;

/// Los formateadores guardados y su clave ([`Runtime::intl_cached`]).
#[derive(Default)]
pub(crate) struct Cache {
    made: Vec<(String, Rc<dyn std::any::Any>)>,
    /// Donde se escribe la clave de cada llamada: asi buscar no pide memoria.
    key: String,
}

impl Cache {
    pub(crate) fn clear(&mut self) {
        self.made.clear();
    }
}
/// Cuantos se guardan como mucho.
const CACHE: usize = 8;
/// Y lo que puede medir una clave, que vive fuera del monton de la pagina.
const MAX_KEY: usize = 512;
/// Y las propiedades de `options` o de `Object.prototype` que se miran para hacerla.
const MAX_PROPS: usize = 32;
/// Y los idiomas de una lista `locales`.
const MAX_LOCALES: usize = 4;
/// Las claves propias de un `Object.prototype` intacto: ninguna es una opcion de `Intl`.
const OBJECT_PROTO: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// Estado interno de un objeto de `Intl`.
pub(crate) struct IntlData {
    /// Valor del heap asociado: la funcion `format` o `compare` ya enlazada, o la cadena
    /// que se esta segmentando.
    pub held: Value,
    pub state: State,
}

pub(crate) enum State {
    Locale(Rc<Tag>),
    Collator(Rc<collator::Collator>),
    Number(Rc<number::NumberFormat>),
    Plural(Rc<plural::PluralRules>),
    Date(Rc<datetime::DateFormat>),
    Duration(Rc<duration::DurationFormat>),
    Relative(Rc<misc::Relative>),
    List(Rc<misc::ListFormat>),
    Display(Rc<misc::DisplayNames>),
    Segmenter(Rc<segmenter::Segmenter>),
    /// Granularidad de los segmentos de la cadena retenida.
    Segments(u8),
    /// Granularidad y posicion del iterador sobre la cadena retenida.
    SegmentIter(u8, usize),
}

/// Idioma resuelto para un servicio.
pub(crate) struct Resolved {
    /// Idioma cuyos datos se usan.
    pub node: Node,
    /// Etiqueta que se anuncia en `resolvedOptions().locale`.
    pub locale: String,
    pub lang: String,
    pub region: String,
    /// Etiqueta de los datos (`es`, `en-GB`...).
    pub data: &'static str,
}

/// Clave de extension Unicode que admite un servicio.
pub(crate) struct KeyReq {
    pub key: &'static str,
    /// Valores admitidos; el primero es el del idioma.
    pub supported: Vec<&'static str>,
    /// Valor pedido en las opciones.
    pub option: Option<String>,
    pub value: &'static str,
}

impl KeyReq {
    pub fn new(key: &'static str, supported: &[&'static str], option: Option<String>) -> KeyReq {
        KeyReq { key, supported: supported.to_vec(), option, value: supported.first().copied().unwrap_or("") }
    }
}

/// Region mas probable de un idioma incluido (`es` -> `ES`).
fn likely_region(lang: &str) -> String {
    let mut t = Tag { lang: lang.to_string(), ..Tag::default() };
    t.maximize();
    t.region
}

/// Idioma con datos que corresponde a una etiqueta sin extensiones: (anunciado, datos).
pub(crate) fn best_available(tag: &str) -> Option<(String, &'static str)> {
    let mut cand = tag.to_string();
    loop {
        if let Some(l) = data::LOCALES.iter().find(|l| **l == cand) {
            return Some((cand, l));
        }
        if let Some(p) = data::table("parents").get_str(&cand)
            && let Some(l) = data::LOCALES.iter().find(|l| **l == p)
        {
            return Some((cand, l));
        }
        // `es-ES` es el contenido por defecto de `es`.
        if let Some((lang, region)) = cand.split_once('-')
            && let Some(l) = data::LOCALES.iter().find(|l| **l == lang)
            && region.len() <= 3
            && likely_region(lang) == region
        {
            return Some((cand, l));
        }
        let cut = cand.rfind('-')?;
        cand.truncate(cut);
        if cand.len() >= 2 && cand.as_bytes()[cand.len() - 2] == b'-' {
            cand.truncate(cand.len() - 2);
        }
    }
}

/// Parte de una etiqueta anterior a la extension `u` (y a las demas).
fn without_extensions(tag: &str) -> String {
    Tag::parse(tag).map_or_else(|| tag.to_string(), |t| t.base_name())
}

impl Runtime {
    pub(crate) fn intl_state(&self, v: Value) -> Option<&State> {
        match v.as_obj().map(|o| &self.heap.obj(o).kind) {
            Some(Kind::Intl(d)) => Some(&d.state),
            _ => None,
        }
    }
    pub(crate) fn intl_object(&mut self, proto: Value, state: State) -> ObjId {
        self.heap.charge(256);
        self.new_obj_proto(proto, Kind::Intl(Box::new(IntlData { held: Value::UNDEFINED, state })))
    }
    /// El formateador de `localeCompare` o de un `toLocale*`: el guardado si ya se creo uno igual,
    /// o el de `make`. `kind` distingue quien pregunta.
    pub(crate) fn intl_cached<T: 'static>(
        &mut self,
        kind: u8,
        locales: Value,
        options: Value,
        make: impl FnOnce(&mut Runtime, Value, Value) -> Res<T>,
    ) -> Res<Rc<T>> {
        let mut key = std::mem::take(&mut self.intl_cache.key);
        key.clear();
        let keyed = self.intl_key(&mut key, kind, locales, options).is_some();
        if keyed && let Some(found) = self.intl_cache.made.iter().find(|e| e.0 == key).and_then(|e| e.1.clone().downcast::<T>().ok()) {
            self.intl_cache.key = key;
            return Ok(found);
        }
        let made = Rc::new(make(self, locales, options)?);
        if keyed {
            if self.intl_cache.made.len() >= CACHE {
                self.intl_cache.made.remove(0);
            }
            self.intl_cache.made.push((key.clone(), made.clone()));
        }
        self.intl_cache.key = key;
        Ok(made)
    }
    /// Escribe en `key` la clave con la que guardar un formateador. Solo la hay si leer `locales` y
    /// `options` no puede ejecutar nada de la pagina: una cadena o una lista corta y sin huecos de
    /// cadenas, y un objeto corriente con datos primitivos cuyo prototipo es un `Object.prototype`
    /// sin nada anadido (o ninguno). Ni el texto ni las propiedades pasan de sus topes, asi que
    /// hacerla cuesta lo mismo por grandes que sean.
    fn intl_key(&mut self, key: &mut String, kind: u8, locales: Value, options: Value) -> Option<()> {
        // `None` si el texto no cabe en la clave (se mira antes de copiarlo).
        fn add(rt: &mut Runtime, key: &mut String, tag: char, id: StrId) -> Option<()> {
            let len = rt.heap.str_len(id);
            if len > MAX_KEY {
                return None;
            }
            // Marca, cuantas unidades y las unidades.
            key.push(tag);
            key.push(char::from_u32(len as u32)?);
            let owned = rt.s(id);
            let text = owned.view();
            key.extend((0..len).map(|i| text.at(i).and_then(|u| char::from_u32(u32::from(u))).unwrap_or('\u{fffd}')));
            (key.len() <= MAX_KEY).then_some(())
        }
        key.push(char::from(kind));
        if let Some(s) = locales.as_str() {
            add(self, key, 's', s)?;
        } else if !locales.is_undefined() {
            // Lo que se lee de una lista asi son sus propios elementos, y nada mas.
            let list = locales.as_obj()?;
            if !self.is_full(list) || self.heap.obj(list).elems().len() > MAX_LOCALES {
                return None;
            }
            let mut ids = [None; MAX_LOCALES];
            for (id, e) in ids.iter_mut().zip(self.heap.obj(list).elems()) {
                *id = Some(e.as_str()?);
            }
            key.push('a');
            for id in ids.into_iter().flatten() {
                add(self, key, 's', id)?;
            }
        }
        if options.is_undefined() {
            return Some(());
        }
        let o = options.as_obj()?;
        let (base, object) = (self.proto(P::Object), self.heap.obj(o));
        let proto = object.proto.as_obj();
        if !matches!(object.kind, Kind::Plain) || proto.is_some_and(|p| p != base) {
            return None;
        }
        if object.slots.len() > MAX_PROPS || proto.is_some() && self.heap.obj(base).slots.len() > MAX_PROPS {
            return None;
        }
        if proto.is_some() {
            for k in self.ordinary_keys(base, true, false, false) {
                let PropKey::Str(s) = k else { continue };
                let name = self.s(s);
                if !OBJECT_PROTO.iter().any(|n| name.eq_ascii(n)) {
                    return None;
                }
            }
        }
        for k in self.ordinary_keys(o, true, false, false) {
            let PropKey::Str(name) = k else { continue };
            add(self, key, 'k', name)?;
            match self.own_data(o, k)?.v() {
                V::Str(v) => add(self, key, 's', v)?,
                V::Num(n) => write!(key, "n{n};").ok()?,
                V::Bool(b) => key.push_str(if b { "t" } else { "f" }),
                V::Undef => key.push('u'),
                V::Null => key.push('z'),
                _ => return None,
            }
        }
        (key.len() <= MAX_KEY).then_some(())
    }

    /// Constructor colgado del objeto `Intl`.
    pub(crate) fn intl_ctor(&mut self, intl: ObjId, name: &str, len: u32, f: NativeFn, proto: ObjId) -> ObjId {
        let c = self.native_fn(name, len, f);
        self.heap.obj_mut(c).flags |= oflags::CTOR;
        self.heap.add_prop(c, atom::PROTOTYPE, 0, Value::obj(proto));
        self.def(proto, atom::CONSTRUCTOR, Value::obj(c), A_WC);
        let k = self.key(name);
        self.def(intl, k, Value::obj(c), A_WC);
        // `Intl.Locale` no es un servicio: no lo tiene.
        if name != "Locale" {
            self.method(c, "supportedLocalesOf", 1, supported_locales_of);
        }
        c
    }

    /// Idioma por defecto: el que anuncia el anfitrion, si hay datos para el.
    pub(crate) fn default_locale(&self) -> (String, &'static str) {
        locale::canonical(&self.default_locale).and_then(|c| best_available(&without_extensions(&c))).unwrap_or(("en-US".to_string(), "en"))
    }

    // ---- opciones ----
    /// GetOptionsObject.
    pub(crate) fn opts_object(&mut self, v: Value) -> Res<Option<ObjId>> {
        if v.is_undefined() {
            return Ok(None);
        }
        match v.as_obj() {
            Some(o) => Ok(Some(o)),
            None => Err(self.type_err("Options must be an object")),
        }
    }
    /// CoerceOptionsToObject.
    pub(crate) fn coerce_opts(&mut self, v: Value) -> Res<Option<ObjId>> {
        if v.is_undefined() { Ok(None) } else { self.to_object(v).map(Some) }
    }
    pub(crate) fn opt_get(&mut self, o: Option<ObjId>, name: &str) -> Res<Value> {
        match o {
            Some(o) => {
                let k = self.key(name);
                self.get_o(o, k)
            }
            None => Ok(Value::UNDEFINED),
        }
    }
    pub(crate) fn opt_string(&mut self, o: Option<ObjId>, name: &str) -> Res<Option<String>> {
        let v = self.opt_get(o, name)?;
        if v.is_undefined() { Ok(None) } else { self.to_rust_string(v).map(Some) }
    }
    /// Opcion de cadena limitada a unos valores.
    pub(crate) fn opt_enum(&mut self, o: Option<ObjId>, name: &str, allowed: &[&'static str]) -> Res<Option<&'static str>> {
        let Some(s) = self.opt_string(o, name)? else { return Ok(None) };
        match allowed.iter().find(|a| **a == s) {
            Some(a) => Ok(Some(a)),
            None => Err(self.range_err(&format!("Value {} out of range for Intl option {name}", s.chars().take(64).collect::<String>()))),
        }
    }
    pub(crate) fn opt_enum_or(&mut self, o: Option<ObjId>, name: &str, allowed: &[&'static str], default: &'static str) -> Res<&'static str> {
        Ok(self.opt_enum(o, name, allowed)?.unwrap_or(default))
    }
    pub(crate) fn opt_bool(&mut self, o: Option<ObjId>, name: &str) -> Res<Option<bool>> {
        let v = self.opt_get(o, name)?;
        Ok(if v.is_undefined() { None } else { Some(self.truthy(v)) })
    }
    /// DefaultNumberOption.
    pub(crate) fn num_option(&mut self, v: Value, min: f64, max: f64, name: &str) -> Res<Option<f64>> {
        if v.is_undefined() {
            return Ok(None);
        }
        let n = self.to_number(v)?;
        if n.is_nan() || n < min || n > max {
            return Err(self.range_err(&format!("{name} value is out of range")));
        }
        Ok(Some(n.floor()))
    }
    /// GetNumberOption.
    pub(crate) fn opt_num(&mut self, o: Option<ObjId>, name: &str, min: f64, max: f64) -> Res<Option<f64>> {
        let v = self.opt_get(o, name)?;
        self.num_option(v, min, max, name)
    }
    pub(crate) fn opt_matcher(&mut self, o: Option<ObjId>) -> Res<()> {
        self.opt_enum(o, "localeMatcher", &["lookup", "best fit"]).map(|_| ())
    }

    // ---- idiomas ----
    /// CanonicalizeLocaleList.
    pub(crate) fn canonical_locales(&mut self, v: Value) -> Res<Vec<String>> {
        let mut out: Vec<String> = Vec::new();
        if v.is_undefined() {
            return Ok(out);
        }
        let one = |rt: &mut Runtime, v: Value| -> Res<String> {
            if !v.is_string() && !v.is_object() {
                return Err(rt.type_err("Language tag must be a string or an object"));
            }
            if let Some(State::Locale(t)) = rt.intl_state(v) {
                return Ok(t.to_string());
            }
            let s = rt.to_rust_string(v)?;
            match locale::canonical(&s) {
                Some(c) => Ok(c),
                None => Err(rt.range_err(&format!("Invalid language tag: {}", s.chars().take(64).collect::<String>()))),
            }
        };
        if v.is_string() || matches!(self.intl_state(v), Some(State::Locale(_))) {
            return Ok(vec![one(self, v)?]);
        }
        let o = self.to_object(v)?;
        let len = self.length_of(o)?;
        for i in 0..len {
            self.tick()?;
            let k = self.index_key(i);
            if self.has(o, k)? {
                let item = self.get_o(o, k)?;
                let tag = one(self, item)?;
                if !out.contains(&tag) {
                    out.push(tag);
                }
            }
        }
        Ok(out)
    }

    /// El idioma que dan el `Collator` y el `PluralRules` de Chrome: sin region, salvo que la
    /// etiqueta tenga reglas propias (`own`) o sea el idioma por defecto.
    pub(crate) fn without_region(&self, locale: String, own: &[&str]) -> String {
        let Some(mut tag) = Tag::parse(&locale) else { return locale };
        let base = tag.base_name();
        if base == self.default_locale().0 || own.contains(&base.as_str()) {
            return locale;
        }
        tag.region.clear();
        tag.to_string()
    }

    /// ResolveLocale con busqueda por recorte. Rellena el valor de cada clave de `keys`.
    pub(crate) fn resolve_locale(&mut self, requested: &[String], keys: &mut [KeyReq]) -> Resolved {
        let mut found: Option<(String, &'static str, Tag)> = None;
        for r in requested {
            let Some(tag) = Tag::parse(r) else { continue };
            if let Some((loc, data)) = best_available(&tag.base_name()) {
                found = Some((loc, data, tag));
                break;
            }
        }
        let (loc, data_tag, tag) = found.unwrap_or_else(|| {
            let (l, d) = self.default_locale();
            let t = Tag::parse(&l).unwrap_or_default();
            (l, d, Tag { lang: t.lang, script: t.script, region: t.region, ..Tag::default() })
        });
        let mut out = Tag::parse(&loc).unwrap_or_default();
        for k in keys.iter_mut() {
            let mut value = k.supported.first().copied().unwrap_or("");
            let mut in_ext = false;
            if let Some(req) = tag.keyword(k.key) {
                let req = if req.is_empty() { "true" } else { req };
                if let Some(s) = k.supported.iter().find(|s| **s == req) {
                    value = s;
                    in_ext = true;
                }
            }
            if let Some(opt) = &k.option
                && let Some(s) = k.supported.iter().find(|s| **s == opt)
                && *s != value
            {
                value = s;
                in_ext = false;
            }
            if in_ext {
                out.set_keyword(k.key, if value == "true" { "" } else { value });
            }
            k.value = value;
        }
        let region = if tag.region.is_empty() { likely_region(&tag.lang) } else { tag.region.clone() };
        Resolved { node: data::locale(data_tag), locale: out.to_string(), lang: tag.lang.clone(), region, data: data_tag }
    }

    /// Objeto con propiedades de datos, en orden.
    pub(crate) fn plain(&mut self, props: &[(&str, Value)]) -> Res<Value> {
        let o = self.new_object();
        for (k, v) in props {
            if !v.is_undefined() {
                let key = self.key(k);
                self.create_data(o, key, *v)?;
            }
        }
        Ok(Value::obj(o))
    }
    pub(crate) fn str_array(&mut self, items: &[String]) -> Value {
        let v: Vec<Value> = items.iter().map(|s| self.str(s)).collect();
        Value::obj(self.new_array(v))
    }
    /// Array de `{ type, value }` (mas `extra` si se indica) a partir de las partes.
    pub(crate) fn parts_array(&mut self, parts: &[Part], extra: Option<(&str, &[&str])>) -> Res<Value> {
        self.charge(parts.len() * 96)?;
        let mut out = Vec::with_capacity(parts.len());
        for (i, (t, v)) in parts.iter().enumerate() {
            let tv = self.str(t);
            let vv = self.str(v);
            let o = self.plain(&[("type", tv), ("value", vv)])?;
            if let (Some((name, vals)), Some(ob)) = (extra, o.as_obj())
                && let Some(x) = vals.get(i).filter(|x| !x.is_empty())
            {
                let xv = self.str(x);
                let k = self.key(name);
                self.create_data(ob, k, xv)?;
            }
            out.push(o);
        }
        Ok(Value::obj(self.new_array(out)))
    }
    /// Funcion enlazada al objeto (`format`, `compare`), creada la primera vez.
    pub(crate) fn bound_fn(&mut self, this: Value, len: u32, f: NativeFn) -> Res<Value> {
        let Some(o) = this.as_obj() else { return Ok(Value::UNDEFINED) };
        if let Kind::Intl(d) = &self.heap.obj(o).kind
            && !d.held.is_undefined()
        {
            return Ok(d.held);
        }
        let func = Value::obj(self.native_data("", len, f, 0, this));
        if let Kind::Intl(d) = &mut self.heap.obj_mut(o).kind {
            d.held = func;
        }
        Ok(func)
    }
}

/// Une las partes en una cadena.
fn supported_locales_of(rt: &mut Runtime, a: Args) -> Res<Value> {
    let list = rt.canonical_locales(rt.arg(&a, 0))?;
    let opts = rt.coerce_opts(rt.arg(&a, 1))?;
    rt.opt_matcher(opts)?;
    let ok: Vec<String> = list.into_iter().filter(|l| best_available(&without_extensions(l)).is_some()).collect();
    Ok(rt.str_array(&ok))
}

fn get_canonical_locales(rt: &mut Runtime, a: Args) -> Res<Value> {
    let list = rt.canonical_locales(rt.arg(&a, 0))?;
    Ok(rt.str_array(&list))
}

fn supported_values_of(rt: &mut Runtime, a: Args) -> Res<Value> {
    let key = rt.to_rust_string(rt.arg(&a, 0))?;
    let mut v: Vec<String> = match key.as_str() {
        "calendar" => vec!["gregory".into(), "iso8601".into()],
        "collation" => Vec::new(),
        "currency" => {
            let t = data::table("currencies");
            (0..t.len()).map(|i| t.s(i).to_string()).collect()
        }
        "numberingSystem" => vec!["latn".into()],
        "timeZone" => datetime::supported_zones(rt),
        "unit" => number::UNITS.iter().map(|s| s.to_string()).collect(),
        _ => return Err(rt.range_err(&format!("Invalid key : {}", key.chars().take(32).collect::<String>()))),
    };
    v.sort();
    v.dedup();
    Ok(rt.str_array(&v))
}

pub(crate) fn init(rt: &mut Runtime) {
    let intl = rt.new_object();
    rt.tag(intl, "Intl");
    rt.method(intl, "getCanonicalLocales", 1, get_canonical_locales);
    rt.method(intl, "supportedValuesOf", 1, supported_values_of);
    locale::init(rt, intl);
    collator::init(rt, intl);
    number::init(rt, intl);
    plural::init(rt, intl);
    datetime::init(rt, intl);
    duration::init(rt, intl);
    misc::init(rt, intl);
    segmenter::init(rt, intl);
    let g = rt.global;
    let k = rt.key("Intl");
    rt.def(g, k, Value::obj(intl), A_WC);
}
