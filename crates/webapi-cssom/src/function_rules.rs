//! CSSOM de `@function` (css-mixins-1): `CSSFunctionRule`, `CSSFunctionDeclarations` y
//! `CSSFunctionDescriptors`.

use crate::bind::*;
use crate::cx::{Cx, Res, UNDEF};
use crate::rules::{of_rule, style_accessor};
use crate::style::{get_value, indexed_declarations, set_value, this_style};
use sillar_css::CssRule;
use sillar_js::{CallInfo, ClassId, HostResult, Runtime, Value};
use std::rc::Rc;

pub(crate) fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg, rule: ClassId, group: ClassId) {
    Cls::new(cx, "CSSFunctionRule")
        .parent(group)
        .getter("name", |cx, rt, call| {
            let t = of_rule(cx, rt, call, String::new(), |r| match r {
                CssRule::Function(f) => Some(f.name.to_string()),
                _ => None,
            })?;
            sv(rt, &t)
        })
        .method("getParameters", 0, parameters)
        .getter("returnType", |cx, rt, call| {
            let t = of_rule(cx, rt, call, String::new(), |r| match r {
                CssRule::Function(f) => Some(f.returns.text.to_string()),
                _ => None,
            })?;
            sv(rt, &t)
        })
        .obj(rt, reg);
    let declarations = Cls::new(cx, "CSSFunctionDeclarations").parent(rule);
    style_accessor(declarations, false).obj(rt, reg);
}

/// `CSSFunctionDescriptors` hereda de `CSSStyleDeclaration`: se registra justo despues de ella.
pub(crate) fn register_descriptors(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg, declaration: ClassId) {
    indexed_declarations(Cls::new(cx, "CSSFunctionDescriptors"))
        .parent(declaration)
        .accessor(
            "result",
            |cx, rt, call| {
                let s = this_style(cx, rt, call)?;
                let v = get_value(cx, &s, "result");
                sv(rt, &v)
            },
            |cx, rt, call| {
                let s = this_style(cx, rt, call)?;
                // `[LegacyNullToEmptyString]`.
                let value = if call.arg(0).is_null() { String::new() } else { arg_str(cx, rt, call, 0)?.into() };
                set_value(cx, rt, &s, "result", &value, "")?;
                UNDEF
            },
        )
        .obj(rt, reg);
}

/// `getParameters()`: una secuencia nueva de diccionarios cada vez.
fn parameters(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let list = of_rule(cx, rt, call, Vec::new(), |r| match r {
        CssRule::Function(f) => Some(f.parameters.clone()),
        _ => None,
    })?;
    let out = rt.array(&[])?;
    for (at, p) in (0u32..).zip(&list) {
        let entry = rt.object();
        // En orden alfabetico, como convierte Web IDL un diccionario.
        let members = [("defaultValue", p.default.as_deref()), ("name", Some(&*p.name)), ("type", Some(&*p.syntax.text))];
        for (key, text) in members.into_iter().filter_map(|(k, v)| Some((k, v?))) {
            define(cx, rt, entry, key, text)?;
        }
        rt.define_property(out, &at.to_string(), entry, true).map_err(|e| cx.jerr(e))?;
    }
    Ok(out)
}

fn define(cx: &Cx, rt: &mut Runtime, object: Value, key: &str, text: &str) -> Res<()> {
    let v = rt.string(text)?;
    rt.define_property(object, key, v, true).map_err(|e| cx.jerr(e))
}
