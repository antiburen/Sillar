//! Eventos que el motor ofrece a los scripts antes de ejecutar la accion por defecto.
//! [`crate::script::trusted`] los traduce a los eventos de confianza de `sillar-webapi`.

use sillar_dom::NodeId;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DomEvent {
    /// `mousedown`, `mouseup`, `click`, `dblclick`, `auxclick`, `contextmenu` o `mousemove`,
    /// en px CSS.
    Mouse { kind: &'static str, x: f32, y: f32, button: u8, clicks: u8 },
    /// `mouseover`, `mouseout`, `mouseenter` o `mouseleave`, con el elemento del otro lado.
    Hover { kind: &'static str, x: f32, y: f32, related: Option<NodeId> },
    /// `wheel`, con el desplazamiento en px CSS.
    Wheel { x: f32, y: f32, dx: f32, dy: f32 },
    /// `keydown` o `keyup`; `vk` es el codigo virtual de la tecla.
    Key { kind: &'static str, key: crate::host::Key, vk: u16 },
    /// `keypress` de un caracter.
    KeyPress(char),
    /// `beforeinput` con el texto que se va a insertar y su `inputType`.
    BeforeInput(String, &'static str),
    /// `textInput` de lo que se teclea, tras `beforeinput`.
    TextInput(String),
    /// `input` de un cambio que no es teclear (pegar, cortar), con su `inputType`.
    Input(&'static str),
    /// `composition*`, con su `data`.
    Composition(&'static str, String),
    /// `input` de un texto que entra en un campo (teclear, pegar, soltar), con el y su `inputType`.
    Inserted(String, &'static str),
    /// `animation*` o `transition*`: nombre de la animacion o propiedad y tiempo transcurrido en
    /// segundos.
    Anim { kind: &'static str, name: std::rc::Rc<str>, elapsed: f32, pseudo: Option<sillar_css::PseudoElement>, id: u64 },
    /// `scroll` y `scrollend` de una caja o un campo: a diferencia de los del documento, no
    /// burbujean.
    BoxScroll(&'static str),
    /// `scrollsnapchange` y `scrollsnapchanging`: los elementos ajustados (bloque y linea); en el
    /// documento burbujean.
    Snap { kind: &'static str, targets: [Option<NodeId>; 2], document: bool },
    /// Eventos sin datos: `input`, `change`, `submit`, `reset`, `scroll`, `toggle`...
    Simple(&'static str),
}
