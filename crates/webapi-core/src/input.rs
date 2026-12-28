//! Eventos de confianza que despacha el integrador (raton, puntero, rueda,
//! teclado, entrada de texto y eventos simples).

use crate::cx::{Cx, Res};
use crate::events::{self, Tgt};
use sillar_dom::NodeId;
use sillar_js::{Runtime, Value};

/// Teclas modificadoras pulsadas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

/// Datos comunes de raton, puntero y rueda (coordenadas en px CSS).
#[derive(Clone, Debug, Default)]
pub struct MouseData {
    pub client_x: f64,
    pub client_y: f64,
    pub screen_x: f64,
    pub screen_y: f64,
    pub movement_x: f64,
    pub movement_y: f64,
    pub button: i16,
    pub buttons: u16,
    pub detail: i32,
    pub modifiers: Modifiers,
    pub related: Option<NodeId>,
}

/// Evento de confianza.
#[derive(Clone, Debug)]
pub enum TrustedEvent {
    /// `scrollsnapchange` y `scrollsnapchanging`, con los elementos ajustados.
    Snap {
        kind: String,
        block: Option<NodeId>,
        inline: Option<NodeId>,
        bubbles: bool,
    },
    /// `click`, `mousedown`, `mouseup`, `mousemove`, `mouseover`, `contextmenu`...
    Mouse {
        kind: String,
        data: MouseData,
    },
    /// `pointerdown`, `pointermove`... (y `click`/`auxclick`, que son `PointerEvent`).
    Pointer {
        kind: String,
        data: MouseData,
        pointer_id: i32,
        pointer_type: String,
        width: f64,
        height: f64,
        pressure: f64,
        is_primary: bool,
    },
    Wheel {
        data: MouseData,
        delta_x: f64,
        delta_y: f64,
        delta_z: f64,
        delta_mode: u32,
    },
    /// `keydown`, `keyup`, `keypress`.
    Keyboard {
        kind: String,
        key: String,
        code: String,
        location: u32,
        repeat: bool,
        is_composing: bool,
        modifiers: Modifiers,
        key_code: u32,
        char_code: u32,
    },
    /// `beforeinput`, `input`, `textInput` o `composition*`.
    Input {
        kind: String,
        data: Option<String>,
        input_type: String,
        is_composing: bool,
    },
    /// `animationstart`, `animationiteration`, `animationend` o `animationcancel`; `elapsed` en segundos.
    Animation {
        kind: String,
        name: String,
        elapsed: f64,
        /// `::before` y demas si pasa a un pseudoelemento; vacio si es al propio elemento.
        pseudo: String,
        /// El identificador de la animacion, para `event.animation`.
        animation: u64,
    },
    /// `transitionrun`, `transitionstart`, `transitionend` o `transitioncancel`; `elapsed` en segundos.
    Transition {
        kind: String,
        property: String,
        elapsed: f64,
        pseudo: String,
        animation: u64,
    },
    /// Cualquier otro (`scroll`, `change`, `select`, `scrollend`...).
    Simple {
        kind: String,
        bubbles: bool,
        cancelable: bool,
    },
}

/// Como Chrome, el Escape que vacia un campo de busqueda se gasta en eso y no pide cerrar nada.
fn clears_search(cx: &Cx, target: Tgt) -> bool {
    let Tgt::Node(n) = target else { return false };
    let d = cx.doc();
    let search = d.element(n).is_some_and(|e| {
        e.is_html("input") && e.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("search")) && e.attr("readonly").is_none() && e.attr("disabled").is_none()
    });
    let s = cx.s.borrow();
    search && !s.node_extra.get(&n).and_then(|x| x.value.as_deref()).map_or_else(|| d.attr(n, "value").unwrap_or_default().is_empty(), str::is_empty)
}

#[doc(hidden)] // interno de sillar-webapi
pub fn mouse_fields(e: &mut events::EventData, m: &MouseData) {
    e.set_num("clientX", m.client_x);
    e.set_num("clientY", m.client_y);
    e.set_num("screenX", m.screen_x);
    e.set_num("screenY", m.screen_y);
    e.set_num("movementX", m.movement_x);
    e.set_num("movementY", m.movement_y);
    // -1 (ningun boton) solo lo ve `PointerEvent`.
    e.set_num("button", m.button.max(0) as f64);
    e.set_num("buttons", m.buttons as f64);
    e.set_num("detail", m.detail as f64);
    e.set_num("which", (m.button + 1).max(0) as f64);
    mods(e, &m.modifiers);
}
fn mods(e: &mut events::EventData, m: &Modifiers) {
    e.set_num("ctrlKey", m.ctrl as u8 as f64);
    e.set_num("shiftKey", m.shift as u8 as f64);
    e.set_num("altKey", m.alt as u8 as f64);
    e.set_num("metaKey", m.meta as u8 as f64);
}

fn mouse_flags(kind: &str) -> (bool, bool) {
    match kind {
        "mouseenter" | "mouseleave" | "pointerenter" | "pointerleave" => (false, false),
        "mousemove" | "mousedown" | "mouseup" | "click" | "dblclick" | "auxclick" | "contextmenu" | "mouseover" | "mouseout" | "pointerdown" | "pointerup"
        | "pointermove" | "pointerover" | "pointerout" => (true, kind != "pointercancel"),
        _ => (true, false),
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn dispatch_trusted(cx: &Cx, rt: &mut Runtime, target: Option<NodeId>, ev: &TrustedEvent) -> Res<bool> {
    // `pointerrawupdate` es solo de contextos seguros.
    if matches!(ev, TrustedEvent::Pointer { kind, .. } if kind == "pointerrawupdate") && !crate::page::secure_context(cx) {
        return Ok(true);
    }
    let (tv, t) = match target {
        Some(n) if cx.doc().get(n).is_some() => (cx.wrap(rt, n)?, Tgt::Node(n)),
        Some(_) => return Ok(true),
        None => (rt.global_object(), Tgt::Window),
    };
    // Escape no activa: es la tecla con la que el usuario se libra de la pagina.
    let user = matches!(ev, TrustedEvent::Keyboard { kind, key, .. } if kind == "keydown" && key != "Escape")
        || matches!(ev, TrustedEvent::Mouse { kind, .. } | TrustedEvent::Pointer { kind, .. } if matches!(kind.as_str(), "mousedown" | "pointerdown" | "click" | "pointerup" | "mouseup"));
    let prev = cx.page.borrow().user_activation;
    if user {
        // El gesto es de toda la familia: la pagina y sus documentos en blanco.
        let now = Some(std::time::Instant::now());
        for c in crate::blank::activation_family(cx) {
            let mut pg = c.page.borrow_mut();
            (pg.last_activation, pg.has_been_active) = (now, true);
        }
        cx.page.borrow_mut().user_activation = true;
    }
    let (class, ty, bubbles, cancelable) = match ev {
        TrustedEvent::Mouse { kind, .. } => {
            let (b, c) = mouse_flags(kind);
            ("MouseEvent", kind.clone(), b, c)
        }
        TrustedEvent::Pointer { kind, .. } => {
            let (b, c) = mouse_flags(kind);
            ("PointerEvent", kind.clone(), b, c)
        }
        TrustedEvent::Wheel { .. } => ("WheelEvent", "wheel".to_string(), true, true),
        TrustedEvent::Keyboard { kind, .. } => ("KeyboardEvent", kind.clone(), true, true),
        TrustedEvent::Input { kind, .. } if kind == "textInput" => ("TextEvent", kind.clone(), true, true),
        TrustedEvent::Input { kind, .. } if kind.starts_with("composition") => ("CompositionEvent", kind.clone(), true, kind == "compositionstart"),
        // Lo que compone un IME no se puede impedir.
        TrustedEvent::Input { kind, input_type, .. } => ("InputEvent", kind.clone(), true, kind == "beforeinput" && input_type != "insertCompositionText"),
        TrustedEvent::Animation { kind, .. } => ("AnimationEvent", kind.clone(), true, false),
        TrustedEvent::Transition { kind, .. } => ("TransitionEvent", kind.clone(), true, false),
        TrustedEvent::Snap { kind, bubbles, .. } => ("SnapEvent", kind.clone(), *bubbles, false),
        TrustedEvent::Simple { kind, bubbles, cancelable } => ("Event", kind.clone(), *bubbles, *cancelable),
    };
    let (v, d) = events::new_trusted_event(cx, rt, class, &ty, bubbles, cancelable)?;
    // Los sucesos de una misma entrada del usuario llevan su hora, como en Chrome.
    let entry = match ev {
        TrustedEvent::Mouse { .. } | TrustedEvent::Pointer { .. } | TrustedEvent::Wheel { .. } => Some(0),
        TrustedEvent::Keyboard { .. } => Some(1),
        _ => None,
    };
    if let Some(i) = entry {
        let own = events::with_event(cx, d, |e| e.time).unwrap_or(0.0);
        let time = *cx.page.borrow_mut().input_time[i].get_or_insert(own);
        events::with_event(cx, d, |e| e.time = time);
    }
    let related = match ev {
        TrustedEvent::Mouse { data, .. } | TrustedEvent::Pointer { data, .. } | TrustedEvent::Wheel { data, .. } => data.related,
        _ => None,
    };
    events::with_event(cx, d, |e| {
        // Los de entrar y salir se mandan a cada elemento: no atraviesan las raices de sombra.
        // El `input` de un control sale de las sombras, como los demas `input`.
        e.composed =
            (!matches!(ev, TrustedEvent::Snap { .. } | TrustedEvent::Simple { .. } | TrustedEvent::Animation { .. } | TrustedEvent::Transition { .. })
                || ty == "input")
                && !matches!(&*ty, "mouseenter" | "mouseleave" | "pointerenter" | "pointerleave");
        match ev {
            TrustedEvent::Mouse { data, .. } => mouse_fields(e, data),
            TrustedEvent::Pointer { data, pointer_id, pointer_type, width, height, pressure, is_primary, .. } => {
                mouse_fields(e, data);
                e.set_num("button", data.button as f64);
                e.set_num("altitudeAngle", std::f64::consts::FRAC_PI_2);
                e.set_num("pointerId", *pointer_id as f64);
                e.set_str("pointerType", Some(pointer_type.as_str().into()));
                e.set_num("width", *width);
                e.set_num("height", *height);
                e.set_num("pressure", *pressure);
                e.set_num("isPrimary", *is_primary as u8 as f64);
                // El raton es el mismo aparato toda la sesion; el clic y lo demas no lo dicen.
                e.set_num("persistentDeviceId", *is_primary as u8 as f64);
            }
            TrustedEvent::Wheel { data, delta_x, delta_y, delta_z, delta_mode } => {
                mouse_fields(e, data);
                e.set_num("deltaX", *delta_x);
                e.set_num("deltaY", *delta_y);
                e.set_num("deltaZ", *delta_z);
                e.set_num("deltaMode", *delta_mode as f64);
                // Los de antes: 120 por cada 100 px, al reves y sin decimales (`long`), como Chrome.
                let (x, y) = ((-delta_x * 120.0 / 100.0).trunc() + 0.0, (-delta_y * 120.0 / 100.0).trunc() + 0.0);
                e.set_num("wheelDeltaX", x);
                e.set_num("wheelDeltaY", y);
                e.set_num("wheelDelta", events::wheel_delta(x, y));
            }
            TrustedEvent::Keyboard { key, code, location, repeat, is_composing, modifiers, key_code, char_code, .. } => {
                e.set_str("key", Some(key.as_str().into()));
                e.set_str("code", Some(code.as_str().into()));
                e.set_num("location", *location as f64);
                e.set_num("repeat", *repeat as u8 as f64);
                e.set_num("isComposing", *is_composing as u8 as f64);
                e.set_num("keyCode", *key_code as f64);
                e.set_num("charCode", *char_code as f64);
                e.set_num("which", if *char_code != 0 { *char_code } else { *key_code } as f64);
                mods(e, modifiers);
            }
            TrustedEvent::Input { data, input_type, is_composing, .. } => {
                e.set_str("data", data.as_deref().map(Into::into));
                e.set_str("inputType", Some(input_type.as_str().into()));
                e.set_num("isComposing", *is_composing as u8 as f64);
            }
            TrustedEvent::Animation { name, elapsed, pseudo, .. } => {
                e.set_str("animationName", Some(name.as_str().into()));
                e.set_num("elapsedTime", *elapsed);
                e.set_str("pseudoElement", Some(pseudo.as_str().into()));
            }
            TrustedEvent::Transition { property, elapsed, pseudo, .. } => {
                e.set_str("propertyName", Some(property.as_str().into()));
                e.set_num("elapsedTime", *elapsed);
                e.set_str("pseudoElement", Some(pseudo.as_str().into()));
            }
            TrustedEvent::Simple { .. } | TrustedEvent::Snap { .. } => {}
        }
    });
    if let TrustedEvent::Animation { animation, .. } | TrustedEvent::Transition { animation, .. } = ev {
        // `animation` se resuelve al leerlo (`animations.js`).
        cx.slot_set(rt, v, "animationId", Value::number(*animation as f64))?;
    }
    if let TrustedEvent::Snap { block, inline, .. } = ev {
        for (slot, node) in [("snapTargetBlock", block), ("snapTargetInline", inline)] {
            let node = cx.wrap_opt(rt, *node)?;
            cx.slot_set(rt, v, slot, node)?;
        }
    }
    if !matches!(class, "Event" | "AnimationEvent" | "TransitionEvent" | "SnapEvent") {
        let g = rt.global_object();
        cx.slot_set(rt, v, "view", g)?;
    }
    let rv = cx.wrap_opt(rt, related)?;
    cx.slot_set(rt, v, "relatedTarget", rv)?;
    // Como en Chrome, los del raton, el teclado y las pulsaciones, no los de puntero ni la rueda.
    let keyboard_click = matches!(ev, TrustedEvent::Pointer { pointer_id: -1, .. });
    if class == "MouseEvent" || class == "KeyboardEvent" || matches!(&*ty, "click" | "auxclick" | "contextmenu") && !keyboard_click {
        let mouse = cx.misc(rt, "inputCapabilities");
        if mouse.is_object() {
            cx.slot_set(rt, v, "sourceCapabilities", mouse)?;
        }
    }
    // Pulsar fuera de los popovers `auto` y dialogos `closedby=any` abiertos los cierra (cierre ligero).
    if ty == "pointerdown" || ty == "pointerup" {
        light_dismiss(cx, rt, &ty, t, ev)?;
    }
    let r = match t {
        Tgt::Node(n) if ty == "click" => (crate::areas::areas().forms.dispatch_click)(cx, rt, n, tv, v, d),
        _ => events::dispatch(cx, rt, t, tv, v, d),
    };
    // Escape, si la pagina no lo impide, pide cerrar lo de encima.
    if ty == "keydown" && matches!(ev, TrustedEvent::Keyboard { key, .. } if key == "Escape") && matches!(r, Ok(true)) && !clears_search(cx, t) {
        (crate::areas::areas().forms.close_request)(cx, rt)?;
    }
    cx.page.borrow_mut().user_activation = prev;
    let _ = Value::UNDEFINED;
    r
}

/// El cierre ligero de popovers y dialogos, con `ty` `pointerdown`, `pointerup` o `release` (ya
/// dados los sucesos de soltar).
#[doc(hidden)] // interno de sillar-webapi
pub fn light_dismiss(cx: &Cx, rt: &mut Runtime, ty: &str, t: Tgt, ev: &TrustedEvent) -> Res<()> {
    (crate::areas::areas().forms.light_dismiss)(
        cx,
        rt,
        ty,
        match t {
            Tgt::Node(n) => Some(n),
            _ => None,
        },
        match ev {
            TrustedEvent::Mouse { data, .. } | TrustedEvent::Pointer { data, .. } => Some((data.client_x, data.client_y)),
            _ => None,
        },
    )
}

/// El `input` de un control que el usuario (o su clic) cambia: sale de las raices de sombra.
#[doc(hidden)] // interno de sillar-webapi
pub fn fire_input(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<bool> {
    let w = cx.wrap(rt, n)?;
    let (ev, d) = events::new_trusted_event(cx, rt, "Event", "input", true, false)?;
    events::with_event(cx, d, |e| e.composed = true);
    events::dispatch(cx, rt, Tgt::Node(n), w, ev, d)
}

/// El `click` que una etiqueta pasa a su control: con las coordenadas, las teclas y los datos del
/// puntero del suyo (`from`), y de confianza solo si aquel lo era.
#[doc(hidden)] // interno de sillar-webapi
pub fn relayed_click(cx: &Cx, rt: &mut Runtime, control: NodeId, from: u64) -> Res<(Value, Value, u64)> {
    let w = cx.wrap(rt, control)?;
    let Some(from) = events::with_event(cx, from, |e| e.clone()) else { return Err(cx.type_error(rt, "not an event")) };
    let (ev, d) = events::new_event_by(cx, rt, "PointerEvent", "click", true, true, from.is_trusted())?;
    events::with_event(cx, d, |e| {
        (e.composed, e.time, e.nums, e.strs) = (true, from.time, from.nums, from.strs);
    });
    let g = rt.global_object();
    cx.slot_set(rt, ev, "view", g)?;
    Ok((w, ev, d))
}
