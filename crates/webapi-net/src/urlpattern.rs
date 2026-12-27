//! `URLPattern` (URL Pattern Standard). El analisis de los patrones y la forma canonica son de
//! [`sillar_url::pattern`]; aqui estan los argumentos, las expresiones (las compila y ejecuta el motor,
//! con los topes de `RegExp` y sin nada que la pagina pueda cambiar) y los resultados.

use crate::bind::{Cls, Reg, array, boolean, define, dict_bool, dict_str, opt_str, sv, to_str};
use crate::cx::{Cx, Res};
use crate::obj::ObjData;
use sillar_js::{CallInfo, ErrorKind, HostResult, JsError, Matcher, Runtime, Value};
use sillar_url::pattern::{self, Component, Error, Init, NAMES, Source};
use std::rc::Rc;

/// Los patrones de los ocho componentes y sus expresiones.
struct Compiled {
    components: [Component; 8],
    matchers: Vec<Matcher>,
}

/// `URLPatternInput`.
enum Input {
    Text(String),
    Init(Init),
}

/// Los miembros de `URLPatternInit` en el orden en que WebIDL los lee y escribe, con el componente
/// de cada uno (`None`: `baseURL`).
const MEMBERS: [(&str, Option<usize>); 9] = [
    ("baseURL", None),
    ("hash", Some(pattern::HASH)),
    ("hostname", Some(pattern::HOSTNAME)),
    ("password", Some(pattern::PASSWORD)),
    ("pathname", Some(pattern::PATHNAME)),
    ("port", Some(pattern::PORT)),
    ("protocol", Some(pattern::PROTOCOL)),
    ("search", Some(pattern::SEARCH)),
    ("username", Some(pattern::USERNAME)),
];

pub(crate) fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) {
    let mut class = Cls::new(cx, "URLPattern").ctor(construct);
    for (i, name) in NAMES.into_iter().enumerate() {
        class = class.getter(name, move |cx, rt, call| {
            let p = this(cx, rt, call.this)?;
            sv(rt, &p.components[i].pattern)
        });
    }
    class
        .getter("hasRegExpGroups", |cx, rt, call| {
            let p = this(cx, rt, call.this)?;
            boolean(p.components.iter().any(|c| c.has_regexp_groups))
        })
        .method("exec", 0, exec)
        .method("test", 0, test)
        .obj(rt, reg);
}

fn this(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Rc<Compiled>> {
    let found = cx.obj_data(rt, v).and_then(|d| cx.s.borrow().objs.get(d).and_then(|o| o.area::<Rc<Compiled>>().cloned()));
    found.ok_or_else(|| cx.type_error(rt, "Illegal invocation"))
}

fn read_input(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Input> {
    if !(v.is_undefined() || v.is_null() || v.is_object()) {
        return to_str(cx, rt, v).map(|s| Input::Text(s.into()));
    }
    let mut init = Init::default();
    for (name, component) in MEMBERS {
        let value = dict_str(cx, rt, v, name)?;
        match component {
            Some(i) => init.values[i] = value,
            None => init.base_url = value,
        }
    }
    Ok(Input::Init(init))
}

/// Un patron que no compila es un `TypeError`; lo que para el script sigue su camino.
fn invalid(cx: &Cx, rt: &mut Runtime, e: JsError) -> Value {
    if e.kind == ErrorKind::Thrown { failed(cx, rt, &e.message) } else { cx.jerr(e) }
}

fn failed(cx: &Cx, rt: &mut Runtime, why: &str) -> Value {
    cx.type_error(rt, &format!("Failed to construct 'URLPattern': {why}"))
}

/// `new URLPattern(input, baseURL, options)` o `new URLPattern(input, options)`.
fn construct(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let input = read_input(cx, rt, call.arg(0))?;
    let second = call.arg(1);
    // La sobrecarga de WebIDL: con dos argumentos, el segundo es la base si no puede ser opciones.
    let is_options = second.is_object() || second.is_undefined() || second.is_null();
    let (base, options) = if call.args.len() >= 3 {
        (Some(to_str(cx, rt, second)?), call.arg(2))
    } else if is_options {
        (None, second)
    } else {
        (Some(to_str(cx, rt, second)?), Value::UNDEFINED)
    };
    if !(options.is_undefined() || options.is_null() || options.is_object()) {
        return Err(failed(cx, rt, "parameter 3 is not of type 'URLPatternOptions'."));
    }
    let ignore_case = dict_bool(cx, rt, options, "ignoreCase", false)?;
    let source = match input {
        Input::Text(ref text) => Source::Text(text, base.as_deref()),
        Input::Init(init) => {
            if base.is_some() {
                return Err(failed(cx, rt, "A baseURL is not allowed with a URLPatternInit."));
            }
            Source::Init(init)
        }
    };
    let mut matches_special = |regexp: &str| -> Res<bool> {
        let m = rt.compile_matcher(regexp, "v").map_err(|e| invalid(cx, rt, e))?;
        for scheme in pattern::SPECIAL_SCHEMES {
            if rt.run_matcher(&m, scheme).map_err(|e| cx.jerr(e))?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let components = match pattern::compile(source, ignore_case, sillar_js::identifier_char, &mut matches_special) {
        Ok(c) => c,
        Err(Error::Type(why)) => return Err(failed(cx, rt, &why)),
        Err(Error::Engine(e)) => return Err(e),
    };
    let mut matchers = Vec::with_capacity(components.len());
    for c in &components {
        let flags = if c.ignore_case { "vi" } else { "v" };
        matchers.push(rt.compile_matcher(&c.regexp, flags).map_err(|e| invalid(cx, rt, e))?);
    }
    let bytes: usize = components.iter().map(|c| c.pattern.len() + c.regexp.len() + c.names.iter().map(|n| n.len() + 24).sum::<usize>()).sum::<usize>()
        + matchers.iter().map(Matcher::bytes).sum::<usize>();
    let class = cx.c().get("URLPattern");
    let object = cx.new_obj_for(rt, call, class, ObjData::area_new(Rc::new(Compiled { components, matchers })))?;
    // Cuentan como del heap: un bucle que crea patrones enormes llega al limite.
    if !rt.set_host_extra_bytes(object, u32::try_from(bytes).unwrap_or(u32::MAX)) {
        return Err(failed(cx, rt, "Out of memory."));
    }
    Ok(object)
}

/// Una coincidencia: lo que se dio, el texto de cada componente y lo que capturo.
struct Match {
    input: Input,
    base: Option<String>,
    texts: [String; 8],
    groups: Vec<Vec<Option<String>>>,
}

/// "Match": `None` si alguna parte no casa o lo dado no es una URL.
fn matched(cx: &Cx, rt: &mut Runtime, call: &CallInfo, what: &str) -> Res<Option<Match>> {
    let p = this(cx, rt, call.this)?;
    let input = read_input(cx, rt, call.arg(0))?;
    let base = opt_str(cx, rt, call.arg(1))?;
    let texts = match &input {
        Input::Init(init) => {
            if base.is_some() {
                return Err(cx.type_error(rt, &format!("Failed to execute '{what}' on 'URLPattern': A baseURL is not allowed with a URLPatternInit.")));
            }
            pattern::init_inputs(init)
        }
        Input::Text(text) => pattern::url_inputs(text, base.as_deref()),
    };
    let Some(texts) = texts else { return Ok(None) };
    let mut groups = Vec::with_capacity(texts.len());
    for (matcher, text) in p.matchers.iter().zip(&texts) {
        match rt.run_matcher(matcher, text).map_err(|e| cx.jerr(e))? {
            Some(g) => groups.push(g),
            // Las expresiones no tienen efectos: las que quedan no se ejecutan.
            None => return Ok(None),
        }
    }
    Ok(Some(Match { input, base, texts, groups }))
}

fn test(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    boolean(matched(cx, rt, call, "test")?.is_some())
}

fn exec(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let p = this(cx, rt, call.this)?;
    let Some(m) = matched(cx, rt, call, "exec")? else { return Ok(Value::NULL) };
    let result = rt.object();
    // En el orden de los miembros de `URLPatternResult`, el alfabetico.
    for (name, component) in MEMBERS {
        let Some(i) = component else { continue };
        if i == pattern::PASSWORD {
            let inputs = inputs(cx, rt, &m)?;
            define(cx, rt, result, "inputs", inputs)?;
        }
        let one = component_result(cx, rt, &p.components[i], &m.texts[i], &m.groups[i])?;
        define(cx, rt, result, name, one)?;
    }
    Ok(result)
}

/// `inputs`: lo que se dio, ya convertido.
fn inputs(cx: &Cx, rt: &mut Runtime, m: &Match) -> HostResult {
    let mut items = Vec::new();
    match &m.input {
        Input::Text(text) => {
            items.push(sv(rt, text)?);
            if let Some(base) = &m.base {
                items.push(sv(rt, base)?);
            }
        }
        Input::Init(init) => {
            let dict = rt.object();
            for (name, component) in MEMBERS {
                let value = match component {
                    Some(i) => &init.values[i],
                    None => &init.base_url,
                };
                if let Some(value) = value {
                    let value = sv(rt, value)?;
                    define(cx, rt, dict, name, value)?;
                }
            }
            items.push(dict);
        }
    }
    array(rt, &items)
}

/// `URLPatternComponentResult`: `{ groups, input }`.
fn component_result(cx: &Cx, rt: &mut Runtime, c: &Component, text: &str, captured: &[Option<String>]) -> HostResult {
    let groups = rt.object();
    for (name, value) in c.names.iter().zip(captured) {
        let value = match value {
            Some(v) => sv(rt, v)?,
            None => Value::UNDEFINED,
        };
        define(cx, rt, groups, name, value)?;
    }
    let out = rt.object();
    define(cx, rt, out, "groups", groups)?;
    let text = sv(rt, text)?;
    define(cx, rt, out, "input", text)?;
    Ok(out)
}
