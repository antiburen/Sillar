//! `window.find`: lleva la seleccion a la siguiente aparicion de un texto visible.
//!
//! Busca desde el final de la seleccion (hacia atras, desde su principio) y solo da la vuelta si se
//! pide. No mira dentro de los campos de formulario, los arboles de sombra ni los marcos.

use sillar_js::Value;
use sillar_webapi_core::bind::Cls;
use sillar_webapi_core::range::{cmp_points, selection_points, set_selection_points};
use std::cmp::Ordering;

/// Mas largo no se busca.
const MAX_QUERY: usize = 4096;

pub(crate) fn window_members(c: Cls) -> Cls {
    c.method("find", 0, |cx, rt, call| {
        let text = match call.args.first() {
            None => return Ok(Value::boolean(false)),
            Some(_) => sillar_webapi_core::bind::arg_str(cx, rt, call, 0)?,
        };
        if text.is_empty() || text.len() > MAX_QUERY {
            return Ok(Value::boolean(false));
        }
        let flag = |i| rt.to_boolean(call.arg(i));
        let (case, backwards, wrap) = (flag(1), flag(2), flag(3));
        let found = {
            let doc = cx.doc();
            let matches = cx.host().find_text(&doc, &text, case);
            // Desde donde se sigue: el extremo de la seleccion que va por delante.
            let from = selection_points(cx).map(|(a, b)| {
                let forward = cmp_points(&doc, a, b) != Ordering::Greater;
                if forward != backwards { b } else { a }
            });
            // Vienen en orden: se busca partiendo en dos, sin comparar con cada una.
            let next = match from {
                None if backwards => matches.last(),
                None => matches.first(),
                Some(p) if backwards => matches.partition_point(|m| cmp_points(&doc, m[1], p) != Ordering::Greater).checked_sub(1).and_then(|i| matches.get(i)),
                Some(p) => matches.get(matches.partition_point(|m| cmp_points(&doc, m[0], p) == Ordering::Less)),
            };
            next.or_else(|| if backwards { matches.last() } else { matches.first() }.filter(|_| wrap)).copied()
        };
        let Some([start, end]) = found else { return Ok(Value::boolean(false)) };
        set_selection_points(cx, rt, start, end)?;
        let doc = cx.doc();
        let element = doc.get(start.0).and_then(|n| n.parent()).unwrap_or(start.0);
        cx.host().scroll_into_view(&doc, element, "center", "nearest", sillar_webapi_host::host::ScrollBehavior::Auto);
        Ok(Value::boolean(true))
    })
}
