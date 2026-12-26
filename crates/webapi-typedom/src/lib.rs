//! CSS Typed OM (`CSSStyleValue` y familia, `StylePropertyMap`): las clases estan en `typedom.js`,
//! que no corre hasta que la pagina usa algo suyo; aqui van los nombres que se publican y lo que el
//! guion no puede hacer por si mismo (analizar un valor como lo hace el motor y leer el estilo
//! computado). En un worker van solo las que Chrome le da, sin `CSS` ni los miembros de elementos.
//!
//! Interno de rsm-webapi: la fachada lo engancha.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod natives;

use rsm_js::{HostResult, Runtime, Value};
use rsm_webapi_core::bind::{call, get};
use rsm_webapi_core::cx::{Cx, Res};
use std::rc::Rc;

/// Las interfaces que se publican en la ventana.
/// Cada una detras de la que hereda: es el orden en que quedan en el global.
/// Cada una detras de la que hereda: es el orden en que quedan en el global.
const NAMES: &[&str] = &[
    "CSSStyleValue",
    "CSSImageValue",
    "CSSKeywordValue",
    "CSSNumericValue",
    "CSSMathValue",
    "CSSMathClamp",
    "CSSMathInvert",
    "CSSMathMax",
    "CSSMathMin",
    "CSSMathNegate",
    "CSSMathProduct",
    "CSSMathSum",
    "CSSTransformComponent",
    "CSSMatrixComponent",
    "CSSNumericArray",
    "CSSPerspective",
    "CSSPositionValue",
    "CSSRotate",
    "CSSScale",
    "CSSSkew",
    "CSSSkewX",
    "CSSSkewY",
    "CSSTransformValue",
    "CSSTranslate",
    "CSSUnitValue",
    "CSSUnparsedValue",
    "CSSVariableReferenceValue",
    "StylePropertyMapReadOnly",
    "StylePropertyMap",
];

/// Las que Chrome publica tambien en un worker.
/// Cada una detras de la que hereda: es el orden en que quedan en el global.
/// Cada una detras de la que hereda: es el orden en que quedan en el global.
const WORKER_NAMES: &[&str] = &[
    "CSSStyleValue",
    "CSSKeywordValue",
    "CSSNumericValue",
    "CSSMathValue",
    "CSSMathClamp",
    "CSSMathInvert",
    "CSSMathMax",
    "CSSMathMin",
    "CSSMathNegate",
    "CSSMathProduct",
    "CSSMathSum",
    "CSSNumericArray",
    "CSSSkewX",
    "CSSSkewY",
    "CSSUnitValue",
    "CSSUnparsedValue",
];

/// Las operaciones que el CSSOM deja en `CSS`.
const OPERATIONS: &[&str] = &["escape", "registerProperty", "supports"];

/// Las fabricas de `CSS`.
const UNITS: &[&str] = &[
    "Hz", "Q", "cap", "ch", "cm", "cqb", "cqh", "cqi", "cqmax", "cqmin", "cqw", "deg", "dpcm", "dpi", "dppx", "dvb", "dvh", "dvi", "dvmax", "dvmin", "dvw",
    "em", "ex", "fr", "grad", "ic", "in", "kHz", "lh", "lvb", "lvh", "lvi", "lvmax", "lvmin", "lvw", "mm", "ms", "number", "pc", "percent", "pt", "px", "rad",
    "rcap", "rch", "rem", "rex", "ric", "rlh", "s", "svb", "svh", "svi", "svmax", "svmin", "svw", "turn", "vb", "vh", "vi", "vmax", "vmin", "vw", "x",
];

/// Deja en la ventana los nombres, las fabricas de `CSS` y los miembros de los elementos y de las
/// reglas, sin evaluar el guion.
#[doc(hidden)] // interno de rsm-webapi
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let global = rt.global_object();
    // La instalacion que sigue al cambio de ambito de un worker llega antes de que conste que lo
    // es: se le conoce por su clase base.
    let worker = rsm_webapi_core::worker::is_worker(cx) || rt.own_data_property(global, "WorkerGlobalScope").is_some();
    for &name in if worker { WORKER_NAMES } else { NAMES } {
        let c = cx.clone();
        rt.define_lazy_property(global, name, false, move |rt, _| {
            let api = ensure(&c, rt)?;
            get(&c, rt, api, name)
        })
        .map_err(|e| cx.jerr(e))?;
    }
    // Lo que se toma de los prototipos para el guion; en un worker se queda vacio.
    let taken = rt.object();
    cx.set_misc(rt, "typedomTaken", taken);
    if worker {
        return Ok(());
    }
    if let Some(css) = rt.own_data_property(global, "CSS") {
        factories(cx, rt, css)?;
    }
    members(cx, rt)
}

/// Las fabricas de `CSS`, entre las operaciones que ya tenia; al acabar la instalacion quedan en el
/// orden del IDL.
fn factories(cx: &Rc<Cx>, rt: &mut Runtime, css: Value) -> Res<()> {
    let mut names: Vec<(&'static str, bool)> = UNITS.iter().map(|&u| (u, true)).chain(OPERATIONS.iter().map(|&o| (o, false))).collect();
    names.sort_unstable();
    for (name, unit) in names {
        if unit {
            let c = cx.clone();
            rt.define_lazy_property(css, name, true, move |rt, _| {
                let api = ensure(&c, rt)?;
                let units = get(&c, rt, api, "units")?;
                get(&c, rt, units, name)
            })
            .map_err(|e| cx.jerr(e))?;
        } else if let Some(f) = rt.own_data_property(css, name) {
            // Quitarla y volverla a poner la deja en su sitio.
            let _keep = rt.root(f);
            rt.delete_property(css, name).map_err(|e| cx.jerr(e))?;
            rt.define_property(css, name, f, true).map_err(|e| cx.jerr(e))?;
        }
    }
    Ok(())
}

/// Los miembros en los prototipos (`attributeStyleMap`, `computedStyleMap`, `styleMap`) y lo que se
/// toma de ellos para el guion antes de que la pagina pueda cambiarlo.
fn members(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let keep = |cx: &Rc<Cx>, rt: &mut Runtime, class: &str, what: &'static [(&'static str, &'static str, bool)]| {
        let id = cx.c().get(class);
        let c = cx.clone();
        rt.when_built(id, move |rt, _, proto| {
            let taken = c.misc(rt, "typedomTaken");
            for &(member, key, setter) in what {
                // Un prototipo recien hecho: ni lee nada de la pagina ni puede fallar.
                if let Ok((read, write)) = rt.lookup_functions(proto, member) {
                    let f = if setter { write } else { read };
                    let _ = rt.define_property(taken, key, f, false);
                }
            }
        });
    };
    keep(
        cx,
        rt,
        "CSSStyleDeclaration",
        &[
            ("getPropertyValue", "value", false),
            ("setProperty", "set", false),
            ("removeProperty", "remove", false),
            ("item", "item", false),
            ("length", "length", false),
            ("cssText", "text", true),
        ],
    );
    keep(cx, rt, "HTMLElement", &[("style", "htmlStyle", false)]);
    keep(cx, rt, "SVGElement", &[("style", "svgStyle", false)]);
    keep(cx, rt, "MathMLElement", &[("style", "mathStyle", false)]);
    keep(cx, rt, "CSSStyleRule", &[("style", "ruleStyle", false)]);

    for class in ["HTMLElement", "SVGElement", "MathMLElement"] {
        attribute(cx, rt, class, "attributeStyleMap", "inline")?;
    }
    attribute(cx, rt, "CSSStyleRule", "styleMap", "rule")?;

    let c = cx.clone();
    let element = cx.c().get("Element");
    rt.when_built(element, move |rt, _, proto| {
        let f = rt.new_function("computedStyleMap", 0, move |rt, call| forward(&c, rt, "computed", call.this));
        let _keep = rt.root(f);
        // En el prototipo de una clase recien hecha no puede fallar.
        let _ = rt.define_property(proto, "computedStyleMap", f, true);
    });
    Ok(())
}

/// El atributo `name` en el prototipo de `class`: llama a `f` del guion con `this`.
fn attribute(cx: &Rc<Cx>, rt: &mut Runtime, class: &str, name: &'static str, f: &'static str) -> Res<()> {
    let id = cx.c().get(class);
    let c = cx.clone();
    rt.when_built(id, move |rt, _, proto| {
        let g = rt.new_function(&format!("get {name}"), 0, move |rt, call| forward(&c, rt, f, call.this));
        let _keep = rt.root(g);
        let _ = rt.define_accessor(proto, name, g, Value::UNDEFINED);
    });
    Ok(())
}

fn forward(cx: &Rc<Cx>, rt: &mut Runtime, name: &str, this: Value) -> HostResult {
    let api = ensure(cx, rt)?;
    let f = get(cx, rt, api, name)?;
    call(cx, rt, f, Value::UNDEFINED, &[this])
}

/// Evalua el guion (una vez por ventana) y devuelve su objeto con lo que define.
fn ensure(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<Value> {
    let api = cx.misc(rt, "typedomApi");
    if api.is_object() {
        return Ok(api);
    }
    // Lo de las clases que aun no estan construidas se toma ahora: la pagina no las ha visto.
    for class in ["CSSStyleDeclaration", "HTMLElement", "SVGElement", "MathMLElement", "CSSStyleRule"] {
        let id = cx.c().get(class);
        rt.class_prototype(id);
    }
    let init = rt.eval_internal(include_str!("typedom.js"), "rsm:typedom").map_err(|e| cx.jerr(e))?;
    // Lo de abajo ejecuta codigo: el guion y las primitivas se sujetan mientras.
    let keep_init = rt.root(init);
    let n = natives::object(cx, rt)?;
    let keep = rt.root(n);
    let originals = cx.misc(rt, "originals");
    let originals = call(cx, rt, originals, Value::UNDEFINED, &[])?;
    let helpers = rsm_webapi_core::deferred::helpers(cx, rt);
    let taken = cx.misc(rt, "typedomTaken");
    let args = [n, originals, helpers[1], taken];
    let api = call(cx, rt, init, Value::UNDEFINED, &args)?;
    cx.set_misc(rt, "typedomApi", api);
    let names = rt.own_string_keys(api).map_err(|e| cx.jerr(e))?;
    rsm_webapi_core::deferred::order_named(cx, rt, api, &names)?;
    drop((keep, keep_init));
    Ok(api)
}
