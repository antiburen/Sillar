//! Lo que Chrome anade a los eventos de usuario: los miembros antiguos (`which`, `layerX`,
//! `wheelDelta`, `fromElement`...), y las interfaces tactiles, que Chrome tiene aunque no haya
//! pantalla tactil (sin `ontouchstart` ni `createEvent('TouchEvent')`).

use sillar_dom::NodeId;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::{Cls, Reg, dict_bool, dict_get, list_from, need, num, sv, to_i32, to_num, to_str};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::events::{EventData, event_ctor, event_data, init_event, with_event};
use sillar_webapi_core::obj::ObjData;
use std::rc::Rc;

/// Toques que admite una lista.
const MAX_TOUCHES: usize = 1000;

fn this_event(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<u64> {
    match event_data(cx, rt, call.this) {
        Some(d) => Ok(d),
        None => Err(cx.type_error(rt, "Illegal invocation")),
    }
}

fn read<R: Default>(cx: &Cx, rt: &mut Runtime, call: &CallInfo, f: impl FnOnce(&mut EventData) -> R) -> Res<R> {
    let d = this_event(cx, rt, call)?;
    Ok(with_event(cx, d, f).unwrap_or_default())
}

fn has(e: &EventData, name: &str) -> bool {
    e.nums.iter().any(|x| x.0 == name)
}

/// `which`: la tecla, o el boton contando desde 1 (0 sin ninguno). El del navegador ya viene puesto.
fn which(e: &mut EventData) -> f64 {
    if has(e, "which") {
        e.num("which")
    } else if has(e, "keyCode") {
        // En uno creado por la pagina, Chrome no mira `charCode`.
        e.num("keyCode")
    } else if has(e, "button") {
        (e.num("button") + 1.0).max(0.0)
    } else {
        0.0
    }
}

/// El elemento que hace de capa para `layerX`: el objetivo o el primero de sus antepasados
/// posicionado o transformado.
fn layer_of(cx: &Cx, rt: &mut Runtime, this: Value) -> Res<Option<NodeId>> {
    let target = sillar_webapi_core::events::target_of_event(cx, rt, this);
    let Some(target) = cx.node_of(rt, target) else { return Ok(None) };
    let chain: Vec<NodeId> = {
        let d = cx.doc();
        std::iter::once(target).chain(d.ancestors(target)).filter(|&n| d.element(n).is_some()).collect()
    };
    Ok(chain.into_iter().find(|&n| {
        cx.with_host(|h, d| {
            h.used_value(d, n, None, "position").is_some_and(|p| p != "static") || h.used_value(d, n, None, "transform").is_some_and(|t| t != "none")
        })
    }))
}

fn layer(axis: usize) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        let client = read(cx, rt, call, |e| e.num(["clientX", "clientY"][axis]))?;
        let origin = match layer_of(cx, rt, call.this)? {
            // En coordenadas de la ventana: lo que hay del borde de la capa al puntero.
            Some(n) => cx.with_host(|h, d| h.client_rects(d, n)).first().map(|r| [r.x, r.y][axis]).unwrap_or(0.0),
            None => {
                let v = cx.host().viewport();
                -[v.scroll_x, v.scroll_y][axis]
            }
        };
        num((client - origin).trunc())
    }
}

/// `toElement` (hacia donde va el raton) y `fromElement` (de donde viene); no en `PointerEvent`.
fn element_of(to: bool) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        let (pointer, leaving) = read(cx, rt, call, |e| (has(e, "pointerId"), matches!(&*e.ty, "mouseout" | "mouseleave")))?;
        if pointer {
            return Ok(Value::NULL);
        }
        let v = if to == leaving { cx.slot_get(rt, call.this, "relatedTarget")? } else { sillar_webapi_core::events::target_of_event(cx, rt, call.this) };
        Ok(if cx.node_of(rt, v).is_some() { v } else { Value::NULL })
    }
}

/// Miembros que se anaden a las clases de evento.
pub(crate) fn event_members(class: &str, c: Cls) -> Cls {
    match class {
        "UIEvent" => c.getter("which", |cx, rt, call| num(read(cx, rt, call, which)?)),
        "MouseEvent" => c.getter("layerX", layer(0)).getter("layerY", layer(1)).getter("fromElement", element_of(false)).getter("toElement", element_of(true)),
        "WheelEvent" => c.getter("wheelDelta", |cx, rt, call| {
            num(read(cx, rt, call, |e| if e.num("wheelDeltaY") != 0.0 { e.num("wheelDeltaY") } else { e.num("wheelDeltaX") })?)
        }),
        _ => c,
    }
}

/// Un objeto de la clase `class` (para la comprobacion de `this` y de argumentos).
fn is_a(cx: &Cx, rt: &Runtime, v: Value, class: &str) -> bool {
    cx.own_data(rt, v).is_some_and(|(c, _)| c == cx.c().get(class))
}

fn slot_getter(mut c: Cls, class: &'static str, name: &'static str) -> Cls {
    c = c.getter(name, move |cx, rt, call| {
        if !is_a(cx, rt, call.this, class) {
            return Err(cx.type_error(rt, "Illegal invocation"));
        }
        cx.slot_get(rt, call.this, name)
    });
    c
}

const TOUCH_NUMBERS: [&str; 10] = ["screenX", "screenY", "clientX", "clientY", "pageX", "pageY", "radiusX", "radiusY", "rotationAngle", "force"];

fn new_touch(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    const FAIL: &str = "Failed to construct 'Touch': Failed to read the";
    if call.new_target.is_none() {
        return Err(cx.type_error(rt, "Failed to construct 'Touch': Please use the 'new' operator."));
    }
    let dict = call.arg(0);
    if !dict.is_object() {
        return Err(cx.type_error(rt, "Failed to construct 'Touch': The provided value is not of type 'TouchInit'."));
    }
    let identifier = dict_get(cx, rt, dict, "identifier")?;
    if identifier.is_undefined() {
        return Err(cx.type_error(rt, &format!("{FAIL} 'identifier' property from 'TouchInit': Required member is undefined.")));
    }
    let identifier = Value::number(f64::from(to_i32(cx, rt, identifier)?));
    let target = dict_get(cx, rt, dict, "target")?;
    if !target.is_object() {
        return Err(cx.type_error(rt, &format!("{FAIL} 'target' property from 'TouchInit': Required member is undefined.")));
    }
    let mut numbers = [0.0; 10];
    for (v, name) in numbers.iter_mut().zip(TOUCH_NUMBERS) {
        let given = dict_get(cx, rt, dict, name)?;
        if !given.is_undefined() {
            *v = to_num(cx, rt, given)?;
        }
    }
    let o = cx.new_obj_for(rt, call, cx.c().get("Touch"), ObjData::Plain)?;
    cx.slot_set(rt, o, "identifier", identifier)?;
    cx.slot_set(rt, o, "target", target)?;
    for (v, name) in numbers.iter().zip(TOUCH_NUMBERS) {
        cx.slot_set(rt, o, name, Value::number(*v))?;
    }
    Ok(o)
}

/// Una `TouchList` con estos toques como propiedades indexadas.
fn touch_list(cx: &Cx, rt: &mut Runtime, items: &[Value]) -> HostResult {
    let list = cx.new_obj(rt, cx.c().get("TouchList"), ObjData::Plain)?;
    for (i, &v) in items.iter().enumerate() {
        rt.define_property(list, &i.to_string(), v, true).map_err(|e| cx.jerr(e))?;
    }
    cx.slot_set(rt, list, "length", Value::number(items.len() as f64))?;
    Ok(list)
}

fn new_touch_event(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let event = event_ctor("TouchEvent", "UIEvent")(cx, rt, call)?;
    let dict = call.arg(1);
    for name in ["touches", "targetTouches", "changedTouches"] {
        let v = dict_get(cx, rt, dict, name)?;
        let items = if v.is_undefined() {
            Vec::new()
        } else {
            let items = list_from(cx, rt, v, MAX_TOUCHES)?;
            if items.iter().any(|&t| !is_a(cx, rt, t, "Touch")) {
                let message = format!(
                    "Failed to construct 'TouchEvent': Failed to read the '{name}' property from 'TouchEventInit': Failed to convert value to 'Touch'."
                );
                return Err(cx.type_error(rt, &message));
            }
            items
        };
        let list = touch_list(cx, rt, &items)?;
        cx.slot_set(rt, event, name, list)?;
    }
    for name in ["altKey", "metaKey", "ctrlKey", "shiftKey"] {
        let on = dict_bool(cx, rt, dict, name, false)?;
        let d = event_data(cx, rt, event).unwrap_or(0);
        with_event(cx, d, |e| e.set_num(name, f64::from(u8::from(on))));
    }
    Ok(event)
}

/// `initTextEvent(type, bubbles, cancelable, view, data)`. Durante su despacho no hace nada.
fn init_text_event(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    if !is_a(cx, rt, call.this, "TextEvent") {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    need(cx, rt, call, 1, "initTextEvent")?;
    let view = call.arg(3);
    if !view.is_nullish() && view != rt.global_object() && view != rt.window_object() && !(sillar_webapi_core::areas::areas().is_window_proxy)(cx, rt, view) {
        return Err(cx.type_error(rt, "Failed to execute 'initTextEvent' on 'TextEvent': parameter 4 is not of type 'Window'."));
    }
    // Sin `data`, su valor por defecto en la IDL es la cadena "undefined".
    let data = to_str(cx, rt, call.arg(4))?;
    init_event(cx, rt, call)?;
    let d = this_event(cx, rt, call)?;
    if with_event(cx, d, |e| e.dispatching).unwrap_or(true) {
        return Ok(Value::UNDEFINED);
    }
    cx.slot_set(rt, call.this, "view", if view.is_undefined() { Value::NULL } else { view })?;
    with_event(cx, d, |e| {
        e.set_num("detail", 0.0);
        e.set_str("data", Some(data.into()));
    });
    Ok(Value::UNDEFINED)
}

/// El argumento `n` como `DOMString?` (por omision, `null`).
fn nullable(cx: &Cx, rt: &mut Runtime, call: &CallInfo, n: usize) -> Res<Option<Rc<str>>> {
    let v = call.arg(n);
    Ok(if v.is_nullish() { None } else { Some((&*to_str(cx, rt, v)?).into()) })
}

fn is_window(cx: &Cx, rt: &mut Runtime, v: Value) -> bool {
    v == rt.global_object() || v == rt.window_object() || (sillar_webapi_core::areas::areas().is_window_proxy)(cx, rt, v)
}

/// Comun a los `init*Event` de abajo: comprueba el receptor y que venga el tipo.
fn init_of(cx: &Cx, rt: &mut Runtime, call: &CallInfo, class: &str, method: &str) -> Res<u64> {
    if !is_a(cx, rt, call.this, class) {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    if call.args.is_empty() {
        let message = format!("Failed to execute '{method}' on '{class}': 1 argument required, but only 0 present.");
        return Err(cx.type_error(rt, &message));
    }
    this_event(cx, rt, call)
}

/// `initMessageEvent(type, bubbles, cancelable, data, origin, lastEventId, source, ports)`.
/// Como todos los `init*Event`, durante su despacho no hace nada.
fn init_message_event(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let d = init_of(cx, rt, call, "MessageEvent", "initMessageEvent")?;
    let fail = |cx: &Cx, rt: &mut Runtime, n: u32, what: &str| {
        let message = format!("Failed to execute 'initMessageEvent' on 'MessageEvent': parameter {n} is not of type '{what}'.");
        cx.type_error(rt, &message)
    };
    let text = |cx: &Cx, rt: &mut Runtime, v: Value| Ok::<Rc<str>, Value>(if v.is_undefined() { "".into() } else { (&*to_str(cx, rt, v)?).into() });
    let origin = text(cx, rt, call.arg(4))?;
    let last_id = text(cx, rt, call.arg(5))?;
    let source = call.arg(6);
    if !(source.is_nullish() || is_window(cx, rt, source) || is_a(cx, rt, source, "MessagePort") || is_a(cx, rt, source, "ServiceWorker")) {
        return Err(fail(cx, rt, 7, "EventTarget"));
    }
    let ports = if call.arg(7).is_undefined() { Vec::new() } else { list_from(cx, rt, call.arg(7), MAX_TOUCHES)? };
    if ports.iter().any(|&p| !is_a(cx, rt, p, "MessagePort")) {
        return Err(fail(cx, rt, 8, "MessagePort"));
    }
    init_event(cx, rt, call)?;
    if with_event(cx, d, |e| e.dispatching).unwrap_or(true) {
        return Ok(Value::UNDEFINED);
    }
    let data = if call.arg(3).is_undefined() { Value::NULL } else { call.arg(3) };
    let ports = rt.array(&ports).map_err(|e| cx.jerr(e))?;
    let freeze = cx.misc(rt, "freeze");
    let ports = sillar_webapi_core::bind::call(cx, rt, freeze, Value::UNDEFINED, &[ports])?;
    for (name, v) in [("data", data), ("source", if source.is_undefined() { Value::NULL } else { source }), ("ports", ports)] {
        cx.slot_set(rt, call.this, name, v)?;
    }
    with_event(cx, d, |e| {
        e.set_str("origin", Some(origin));
        e.set_str("lastEventId", Some(last_id));
    });
    Ok(Value::UNDEFINED)
}

/// `initStorageEvent(type, bubbles, cancelable, key, oldValue, newValue, url, storageArea)`.
fn init_storage_event(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let d = init_of(cx, rt, call, "StorageEvent", "initStorageEvent")?;
    let key = nullable(cx, rt, call, 3)?;
    let old = nullable(cx, rt, call, 4)?;
    let new = nullable(cx, rt, call, 5)?;
    let url: Rc<str> = if call.arg(6).is_undefined() { "".into() } else { (&*to_str(cx, rt, call.arg(6))?).into() };
    let area = call.arg(7);
    if !(area.is_nullish() || is_a(cx, rt, area, "Storage")) {
        return Err(cx.type_error(rt, "Failed to execute 'initStorageEvent' on 'StorageEvent': parameter 8 is not of type 'Storage'."));
    }
    init_event(cx, rt, call)?;
    if with_event(cx, d, |e| e.dispatching).unwrap_or(true) {
        return Ok(Value::UNDEFINED);
    }
    cx.slot_set(rt, call.this, "storageArea", if area.is_undefined() { Value::NULL } else { area })?;
    with_event(cx, d, |e| {
        for (name, v) in [("key", key), ("oldValue", old), ("newValue", new), ("url", Some(url))] {
            e.set_str(name, v);
        }
    });
    Ok(Value::UNDEFINED)
}

/// `initCompositionEvent(type, bubbles, cancelable, view, data)`.
fn init_composition_event(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let d = init_of(cx, rt, call, "CompositionEvent", "initCompositionEvent")?;
    let view = call.arg(3);
    if !(view.is_nullish() || is_window(cx, rt, view)) {
        return Err(cx.type_error(rt, "Failed to execute 'initCompositionEvent' on 'CompositionEvent': parameter 4 is not of type 'Window'."));
    }
    // Sin `data` queda la cadena "undefined", como en Chrome.
    let data: Rc<str> = (&*to_str(cx, rt, call.arg(4))?).into();
    init_event(cx, rt, call)?;
    if with_event(cx, d, |e| e.dispatching).unwrap_or(true) {
        return Ok(Value::UNDEFINED);
    }
    cx.slot_set(rt, call.this, "view", if view.is_undefined() { Value::NULL } else { view })?;
    with_event(cx, d, |e| {
        e.set_num("detail", 0.0);
        e.set_str("data", Some(data));
    });
    Ok(Value::UNDEFINED)
}

type Method = fn(&Cx, &mut Runtime, &CallInfo) -> HostResult;

/// `init*Event` de clases que registra el nucleo: se crean y se ponen en su prototipo cuando
/// se construye la clase, asi que un documento que no las usa no paga nada.
fn legacy_inits(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) {
    let list: [(&'static str, &'static str, Method); 3] = [
        ("MessageEvent", "initMessageEvent", init_message_event),
        ("StorageEvent", "initStorageEvent", init_storage_event),
        ("CompositionEvent", "initCompositionEvent", init_composition_event),
    ];
    for (class, name, f) in list {
        let c = cx.clone();
        rt.when_built(reg.get(class), move |rt, _, proto| {
            let method = rt.new_function(name, 1, move |rt, call| f(&c, rt, call));
            let method = rt.root(method);
            // En un prototipo recien hecho no puede fallar.
            let m = method.get(rt);
            let _ = rt.define_property(proto, name, m, true);
        });
    }
}

/// `TextEvent`, `TouchEvent`, `Touch`, `TouchList` e `InputDeviceCapabilities`.
pub(crate) fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    legacy_inits(cx, rt, reg);
    // Sin constructor: solo la da `createEvent`.
    Cls::new(cx, "TextEvent")
        .parent(reg.get("UIEvent"))
        .getter("data", |cx, rt, call| {
            if !is_a(cx, rt, call.this, "TextEvent") {
                return Err(cx.type_error(rt, "Illegal invocation"));
            }
            let data = read(cx, rt, call, |e| e.str("data"))?;
            sv(rt, data.as_deref().unwrap_or(""))
        })
        .method("initTextEvent", 1, init_text_event)
        .obj(rt, reg);
    let mut touch = Cls::new(cx, "Touch").ctor(new_touch);
    for name in ["identifier", "target"].into_iter().chain(TOUCH_NUMBERS) {
        touch = slot_getter(touch, "Touch", name);
    }
    touch.obj(rt, reg);
    let list = Cls::new(cx, "TouchList").own_indices().method("item", 1, |cx, rt, call| {
        if !is_a(cx, rt, call.this, "TouchList") {
            return Err(cx.type_error(rt, "Illegal invocation"));
        }
        let i = to_i32(cx, rt, call.arg(0))?;
        let length = cx.slot_get(rt, call.this, "length")?.as_number().unwrap_or(0.0);
        if i < 0 || f64::from(i) >= length {
            return Ok(Value::NULL);
        }
        rt.get_index(call.this, i as u32).map_err(|e| cx.jerr(e))
    });
    slot_getter(list, "TouchList", "length").obj(rt, reg);
    let mut event = Cls::new(cx, "TouchEvent").parent(reg.get("UIEvent")).ctor(new_touch_event);
    for name in ["touches", "targetTouches", "changedTouches"] {
        event = slot_getter(event, "TouchEvent", name);
    }
    for name in ["altKey", "metaKey", "ctrlKey", "shiftKey"] {
        event = event.getter(name, move |cx, rt, call| Ok(Value::boolean(read(cx, rt, call, |e| e.num(name) != 0.0)?)));
    }
    event.obj(rt, reg);

    Cls::new(cx, "InputDeviceCapabilities")
        .ctor(|cx, rt, call| {
            if call.new_target.is_none() {
                return Err(cx.type_error(rt, "Failed to construct 'InputDeviceCapabilities': Please use the 'new' operator."));
            }
            let fires = dict_bool(cx, rt, call.arg(0), "firesTouchEvents", false)?;
            let o = cx.new_obj_for(rt, call, cx.c().get("InputDeviceCapabilities"), ObjData::Plain)?;
            cx.slot_set(rt, o, "firesTouchEvents", Value::boolean(fires))?;
            Ok(o)
        })
        .getter("firesTouchEvents", |cx, rt, call| {
            if !is_a(cx, rt, call.this, "InputDeviceCapabilities") {
                return Err(cx.type_error(rt, "Illegal invocation"));
            }
            cx.slot_get(rt, call.this, "firesTouchEvents")
        })
        .obj(rt, reg);
    // El del raton y el teclado, el mismo para todos sus eventos.
    let mouse = cx.new_obj(rt, reg.get("InputDeviceCapabilities"), ObjData::Plain)?;
    cx.slot_set(rt, mouse, "firesTouchEvents", Value::FALSE)?;
    cx.set_misc(rt, "inputCapabilities", mouse);
    Ok(())
}
