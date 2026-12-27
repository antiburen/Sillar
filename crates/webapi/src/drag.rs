//! `dragstart`, `drag`, `dragenter`, `dragover`, `dragleave`, `drop` y `dragend`, cada uno con su
//! `DataTransfer`. Que sucesos hay y a quien van lo decide el motor.

use crate::window::Window;
use sillar_dom::NodeId;
use sillar_js::{Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::events::{self, Tgt};
use sillar_webapi_core::input::{Modifiers, MouseData, mouse_fields};

/// Un suceso de arrastre del usuario.
#[derive(Clone, Debug, Default)]
pub struct DragEvent {
    pub kind: &'static str,
    /// (tipo, datos) de `dataTransfer`. Fuera de `dragstart` y `drop` la pagina no ve los datos.
    pub items: Vec<(String, String)>,
    /// `effectAllowed` y `dropEffect` con los que llega.
    pub allowed: &'static str,
    pub drop: &'static str,
    /// Donde esta el raton, en px CSS de la ventana del elemento, y las teclas.
    pub x: f32,
    pub y: f32,
    /// Y en la pantalla (`screenX/screenY`), si se sabe donde esta la ventana.
    pub screen: Option<(f64, f64)>,
    pub modifiers: Modifiers,
    /// Al entrar o salir, el otro elemento.
    pub related: Option<NodeId>,
}

/// Como quedo tras los oyentes.
#[derive(Clone, Debug, Default)]
pub struct DragOutcome {
    pub cancelled: bool,
    pub drop: String,
    pub allowed: String,
    /// Solo al empezar: lo que se arrastra.
    pub items: Vec<(String, String)>,
}

impl Window {
    /// Lanza un suceso de arrastre en `target`.
    pub fn drag_event(&mut self, target: NodeId, event: DragEvent) -> DragOutcome {
        self.run(move |cx, rt| dispatch(cx, rt, target, &event).unwrap_or_default()).unwrap_or_default()
    }
}

fn dispatch(cx: &Cx, rt: &mut Runtime, target: NodeId, event: &DragEvent) -> Res<DragOutcome> {
    if cx.doc().get(target).is_none() {
        return Ok(DragOutcome::default());
    }
    let tv = cx.wrap(rt, target)?;
    let mode = match event.kind {
        "dragstart" => "rw",
        "drop" => "ro",
        _ => "pr",
    };
    let mut args = [Value::UNDEFINED; 3];
    let mut keep = Vec::new();
    for (slot, s) in args.iter_mut().zip([event.allowed, event.drop, mode]) {
        *slot = rt.string(s).map_err(|e| cx.jerr(e))?;
        keep.push(rt.root(*slot));
    }
    let make = cx.misc(rt, "dragMake");
    let transfer = call(cx, rt, make, Value::UNDEFINED, &args)?;
    keep.push(rt.root(transfer));
    let push = cx.misc(rt, "dragPush");
    for (kind, data) in &event.items {
        let kind = rt.string(kind).map_err(|e| cx.jerr(e))?;
        let held = rt.root(kind);
        // Protegidos, los datos ni llegan a la pagina.
        let data = rt.string(if mode == "pr" { "" } else { data }).map_err(|e| cx.jerr(e))?;
        keep.extend([held, rt.root(data)]);
        call(cx, rt, push, Value::UNDEFINED, &[transfer, kind, data])?;
    }
    let cancelable = !matches!(event.kind, "dragleave" | "dragend");
    let (ev, d) = events::new_trusted_event(cx, rt, "DragEvent", event.kind, true, cancelable)?;
    let (x, y) = (f64::from(event.x), f64::from(event.y));
    let buttons = u16::from(event.kind != "dragend");
    // Como los demas del raton, en pixeles enteros.
    let (screen_x, screen_y) = event.screen.map_or((x, y), |(x, y)| (x.floor(), y.floor()));
    let mouse = MouseData { client_x: x, client_y: y, screen_x, screen_y, buttons, modifiers: event.modifiers, ..MouseData::default() };
    events::with_event(cx, d, |e| {
        e.composed = true;
        mouse_fields(e, &mouse);
    });
    let view = rt.global_object();
    cx.slot_set(rt, ev, "view", view)?;
    let related = cx.wrap_opt(rt, event.related)?;
    cx.slot_set(rt, ev, "relatedTarget", related)?;
    cx.slot_set(rt, ev, "dataTransfer", transfer)?;
    let go = events::dispatch(cx, rt, Tgt::Node(target), tv, ev, d)?;
    let state = cx.misc(rt, "dragState");
    let out = call(cx, rt, state, Value::UNDEFINED, &[transfer])?;
    keep.push(rt.root(out));
    let text = |rt: &mut Runtime, i: u32| -> Res<String> {
        let v = rt.get_index(out, i).map_err(|e| e.value)?;
        to_str(cx, rt, v).map(Into::into)
    };
    let mut outcome = DragOutcome { cancelled: !go, allowed: text(rt, 0)?, drop: text(rt, 1)?, items: Vec::new() };
    if event.kind == "dragstart" {
        let length = get(cx, rt, out, "length")?;
        let length = to_u32(cx, rt, length)?;
        let mut i = 2;
        while i + 1 < length {
            outcome.items.push((text(rt, i)?, text(rt, i + 1)?));
            i += 2;
        }
    }
    let seal = cx.misc(rt, "clipSeal");
    call(cx, rt, seal, Value::UNDEFINED, &[transfer])?;
    Ok(outcome)
}
