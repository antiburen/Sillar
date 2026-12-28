//! Pruebas sobre ventanas que nunca se ensenan. Aqui se llama a los proveedores como lo hace COM;
//! `client` pregunta por fuera, con el cliente de UI Automation.

mod client;
mod desktop;
mod hostile;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use sillar_a11y::{Action, ActionRequest, Change, DocKey, IntKey, NodeData, NodeId, NodeRef, Platform, Rect, Role, States, StrKey, TabTree};
use sillar_sys::window::{EventLoop, Window, WindowAttributes};
use sillar_sys_ffi::com::{ComPtr, E_INVALIDARG, E_NOINTERFACE, E_POINTER, GUID};
use sillar_sys_ffi::com_call;
use sillar_sys_ffi::w32::HRESULT;

use crate::ids::*;
use crate::model::Element;
use crate::provider::*;
use crate::win::{self, OleAut, UiaRect, VT_BOOL, VT_BSTR, VT_EMPTY, VT_I4, Variant};
use crate::{PROGRAM_NAME, Uia, WEB_FRAMEWORK_ID};

pub const UI: DocKey = DocKey(1);
pub const PAGE: DocKey = DocKey(2);
pub const PASSWORD_CHARS: u32 = 6;

pub fn at(doc: DocKey, id: u32) -> NodeRef {
    NodeRef { doc, node: NodeId(id) }
}

fn node(id: u32, data: NodeData) -> Change {
    Change::Node(NodeId(id), data)
}

fn element(role: Role, rect: (f32, f32, f32, f32), children: &[u32]) -> NodeData {
    NodeData::new(role).at(Rect::new(rect.0, rect.1, rect.2, rect.3)).children(children)
}

/// La interfaz: una barra con botones y un campo, y el marco de la pagina.
pub fn interface() -> Vec<Change> {
    let press = States::FOCUSABLE | States::CLICKABLE;
    vec![
        node(1, element(Role::Document, (0.0, 0.0, 400.0, 300.0), &[2, 7]).name("Interfaz")),
        node(2, element(Role::Toolbar, (0.0, 0.0, 400.0, 40.0), &[3, 4, 5, 6]).name("Barra")),
        node(3, element(Role::Button, (0.0, 0.0, 40.0, 40.0), &[]).name("Atras").state(press)),
        node(4, element(Role::Button, (40.0, 0.0, 40.0, 40.0), &[]).name("Marcar").state(press | States::PRESSABLE)),
        node(5, element(Role::TextBox, (80.0, 0.0, 200.0, 40.0), &[]).name("Direccion").value("about:blank").state(States::FOCUSABLE | States::EDITABLE)),
        node(6, element(Role::Button, (280.0, 0.0, 40.0, 40.0), &[]).name("Parar").state(States::DISABLED)),
        node(7, element(Role::Iframe, (0.0, 40.0, 400.0, 260.0), &[])),
    ]
}

pub fn page() -> Vec<Change> {
    vec![
        node(1, element(Role::Document, (0.0, 0.0, 400.0, 260.0), &[2, 4, 5, 6, 7]).name("Pagina").str(StrKey::Url, "https://ejemplo.invalid/ruta")),
        node(2, element(Role::Heading, (10.0, 10.0, 200.0, 20.0), &[3]).int(IntKey::Level, 1)),
        node(3, NodeData::text("Titulo").at(Rect::new(10.0, 10.0, 60.0, 20.0))),
        node(4, element(Role::Checkbox, (10.0, 40.0, 20.0, 20.0), &[]).name("Acepto").state(States::CHECKABLE | States::CHECKED | States::FOCUSABLE)),
        node(
            5,
            NodeData::secret(Role::PasswordInput, PASSWORD_CHARS)
                .name("Clave")
                .at(Rect::new(10.0, 70.0, 100.0, 20.0))
                .state(States::FOCUSABLE | States::EDITABLE),
        ),
        node(6, element(Role::Navigation, (10.0, 100.0, 100.0, 20.0), &[]).name("Menu").str(StrKey::Description, "De la pagina")),
        node(7, element(Role::TextBox, (10.0, 500.0, 100.0, 20.0), &[]).name("Fijo").value("no cambia").state(States::READONLY)),
    ]
}

/// La pestana de las pruebas, con la pagina cosida en su marco.
pub fn tab() -> TabTree {
    let mut tab = TabTree::new();
    tab.add_document(UI);
    tab.add_document(PAGE);
    tab.set_main(UI);
    tab.apply(UI, interface(), 0).unwrap();
    tab.apply(PAGE, page(), 0).unwrap();
    assert!(tab.attach(at(UI, 7), PAGE, (0.0, 0.0)));
    tab
}

pub fn hidden_window() -> (EventLoop, Window) {
    let el = EventLoop::new().unwrap();
    let attrs = WindowAttributes { title: "prueba".into(), size: (400, 300), visible: false, activate: false, ..Default::default() };
    let window = Window::new(&el, &attrs).unwrap();
    assert!(!window.is_visible());
    (el, window)
}

pub type Actions = Arc<Mutex<Vec<ActionRequest>>>;

/// Una plataforma ya preguntada, con su arbol puesto.
pub fn ready(window: &Window, tab: &TabTree) -> (Uia, Actions) {
    let mut uia = Uia::new(window, Box::new(|| {}));
    let actions = Actions::default();
    let sink = actions.clone();
    uia.set_actions(Box::new(move |a| sink.lock().unwrap().push(a)));
    uia.set_web_document(PAGE);
    uia.shared.activate();
    uia.update(tab, UI, &Default::default());
    (uia, actions)
}

// ----- llamar como COM -----

pub fn object(uia: &Uia, element: Element) -> ComPtr {
    let raw = Provider::new(uia.shared.clone(), element).into_raw(SIMPLE);
    // SAFETY: una interfaz COM cuya referencia se cede.
    unsafe { ComPtr::from_raw(raw) }.unwrap()
}

pub fn as_interface(p: &ComPtr, iid: &GUID) -> ComPtr {
    p.query(iid).unwrap()
}

/// Un metodo cuyo unico parametro es un puntero de interfaz de salida.
pub fn out_pointer(p: &ComPtr, slot: usize) -> Result<Option<ComPtr>, HRESULT> {
    let mut out = std::ptr::null_mut();
    // SAFETY: `slot` es un metodo con esa firma de la interfaz de `p`.
    let hr = unsafe { com_call!(p.as_ptr(), slot, fn(*mut *mut std::ffi::c_void) -> HRESULT, &mut out) };
    // SAFETY: la referencia de salida es nuestra.
    if hr < 0 { Err(hr) } else { Ok(unsafe { ComPtr::from_raw(out) }) }
}

pub fn navigate(p: &ComPtr, direction: i32) -> Result<Option<ComPtr>, HRESULT> {
    let fragment = p.query(&IID_FRAGMENT).map_err(|_| E_NOINTERFACE)?;
    let mut out = std::ptr::null_mut();
    // SAFETY: `Navigate` es el 3 de `IRawElementProviderFragment`.
    let hr = unsafe { com_call!(fragment.as_ptr(), 3, fn(i32, *mut *mut std::ffi::c_void) -> HRESULT, direction, &mut out) };
    // SAFETY: la referencia de salida es nuestra.
    if hr < 0 { Err(hr) } else { Ok(unsafe { ComPtr::from_raw(out) }) }
}

const PARENT: i32 = 0;
const NEXT: i32 = 1;
const PREVIOUS: i32 = 2;
const FIRST: i32 = 3;
const LAST: i32 = 4;

#[derive(Debug, PartialEq)]
pub enum Got {
    Empty,
    Bool(bool),
    I4(i32),
    Str(String),
}

/// Lee un `BSTR` y lo libera.
pub fn take_bstr(s: *mut u16) -> String {
    if s.is_null() {
        return String::new();
    }
    let api = OleAut::get().unwrap();
    // SAFETY: un `BSTR` nuestro, que mide lo que dice.
    let text = unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(s, (api.SysStringLen)(s) as usize)) };
    // SAFETY: nadie mas lo tiene.
    unsafe { win::bstr_free(s) };
    text
}

pub fn read_variant(v: Variant) -> Got {
    match v.vt {
        VT_EMPTY => Got::Empty,
        VT_BOOL => Got::Bool(v.data[0] as u16 != 0),
        VT_I4 => Got::I4(v.data[0] as u32 as i32),
        VT_BSTR => Got::Str(take_bstr(v.data[0] as usize as *mut u16)),
        other => panic!("VARIANT {other}"),
    }
}

/// La interfaz `IRawElementProviderSimple`, venga de donde venga el puntero.
fn simple(p: &ComPtr) -> ComPtr {
    as_interface(p, &IID_SIMPLE)
}

pub fn property(p: &ComPtr, id: i32) -> Result<Got, HRESULT> {
    let p = simple(p);
    let mut out = Variant::EMPTY;
    // SAFETY: `GetPropertyValue` es el 5 de `IRawElementProviderSimple`.
    let hr = unsafe { com_call!(p.as_ptr(), 5, fn(i32, *mut Variant) -> HRESULT, id, &mut out) };
    if hr < 0 { Err(hr) } else { Ok(read_variant(out)) }
}

fn string(p: &ComPtr, id: i32) -> String {
    match property(p, id).unwrap() {
        Got::Str(s) => s,
        Got::Empty => String::new(),
        other => panic!("{other:?}"),
    }
}

pub fn pattern(p: &ComPtr, id: i32) -> Result<Option<ComPtr>, HRESULT> {
    let p = simple(p);
    let mut out = std::ptr::null_mut();
    // SAFETY: `GetPatternProvider` es el 4 de `IRawElementProviderSimple`.
    let hr = unsafe { com_call!(p.as_ptr(), 4, fn(i32, *mut *mut std::ffi::c_void) -> HRESULT, id, &mut out) };
    // SAFETY: la referencia de salida es nuestra.
    if hr < 0 { Err(hr) } else { Ok(unsafe { ComPtr::from_raw(out) }) }
}

sillar_sys_ffi::dll_api! { pub struct Arrays from "oleaut32.dll" {
    fn SafeArrayGetUBound(array: *mut std::ffi::c_void, dimension: u32, bound: *mut i32) -> HRESULT;
    fn SafeArrayGetElement(array: *mut std::ffi::c_void, index: *const i32, value: *mut std::ffi::c_void) -> HRESULT;
    fn SafeArrayDestroy(array: *mut std::ffi::c_void) -> HRESULT;
}}

/// `GetRuntimeId`: el vector, o `None` si no lo pone el proveedor.
pub fn runtime_id(p: &ComPtr) -> Result<Option<Vec<i32>>, HRESULT> {
    let fragment = as_interface(p, &IID_FRAGMENT);
    let mut array = std::ptr::null_mut();
    // SAFETY: `GetRuntimeId` es el 4 de `IRawElementProviderFragment`.
    let hr = unsafe { com_call!(fragment.as_ptr(), 4, fn(*mut *mut std::ffi::c_void) -> HRESULT, &mut array) };
    if hr < 0 {
        return Err(hr);
    }
    if array.is_null() {
        return Ok(None);
    }
    let api = Arrays::get().unwrap();
    let mut last = 0;
    // SAFETY: un vector nuestro de una dimension de `i32`.
    unsafe {
        assert_eq!((api.SafeArrayGetUBound)(array, 1, &mut last), 0);
        let values = (0..=last)
            .map(|i| {
                let mut value = 0i32;
                assert_eq!((api.SafeArrayGetElement)(array, &i, std::ptr::from_mut(&mut value).cast()), 0);
                value
            })
            .collect();
        (api.SafeArrayDestroy)(array);
        Ok(Some(values))
    }
}

/// Un metodo sin parametros.
pub fn call(p: &ComPtr, slot: usize) -> HRESULT {
    // SAFETY: `slot` es un metodo sin parametros de la interfaz de `p`.
    unsafe { com_call!(p.as_ptr(), slot, fn() -> HRESULT,) }
}

pub fn number(p: &ComPtr, slot: usize) -> Result<i32, HRESULT> {
    let mut out = -1;
    // SAFETY: `slot` es un metodo con un `i32` de salida.
    let hr = unsafe { com_call!(p.as_ptr(), slot, fn(*mut i32) -> HRESULT, &mut out) };
    if hr < 0 { Err(hr) } else { Ok(out) }
}

pub fn set_value(p: &ComPtr, text: &[u16]) -> HRESULT {
    assert_eq!(text.last(), Some(&0));
    // SAFETY: `SetValue` es el 3 de `IValueProvider` y la cadena acaba en NUL.
    unsafe { com_call!(p.as_ptr(), 3, fn(*const u16) -> HRESULT, text.as_ptr()) }
}

pub fn get_value(p: &ComPtr) -> Result<String, HRESULT> {
    let mut out = std::ptr::null_mut();
    // SAFETY: `get_Value` es el 4 de `IValueProvider`.
    let hr = unsafe { com_call!(p.as_ptr(), 4, fn(*mut *mut u16) -> HRESULT, &mut out) };
    if hr < 0 { Err(hr) } else { Ok(take_bstr(out)) }
}

pub fn rect(p: &ComPtr) -> Result<UiaRect, HRESULT> {
    let fragment = as_interface(p, &IID_FRAGMENT);
    let mut out = UiaRect::default();
    // SAFETY: `get_BoundingRectangle` es el 5 de `IRawElementProviderFragment`.
    let hr = unsafe { com_call!(fragment.as_ptr(), 5, fn(*mut UiaRect) -> HRESULT, &mut out) };
    if hr < 0 { Err(hr) } else { Ok(out) }
}

pub fn from_point(root: &ComPtr, x: f64, y: f64) -> Result<Option<ComPtr>, HRESULT> {
    let root = as_interface(root, &IID_FRAGMENT_ROOT);
    let mut out = std::ptr::null_mut();
    // SAFETY: `ElementProviderFromPoint` es el 3 de `IRawElementProviderFragmentRoot`.
    let hr = unsafe { com_call!(root.as_ptr(), 3, fn(f64, f64, *mut *mut std::ffi::c_void) -> HRESULT, x, y, &mut out) };
    // SAFETY: la referencia de salida es nuestra.
    if hr < 0 { Err(hr) } else { Ok(unsafe { ComPtr::from_raw(out) }) }
}

/// Todos los elementos en preorden, navegando.
fn walk(window: &ComPtr) -> Vec<ComPtr> {
    let mut all = Vec::new();
    let mut stack = vec![window.clone()];
    while let Some(p) = stack.pop() {
        all.push(p.clone());
        let mut child = navigate(&p, LAST).unwrap();
        while let Some(c) = child {
            child = navigate(&c, PREVIOUS).unwrap();
            // Volver al padre y al hermano cierra el circulo.
            let up = navigate(&c, PARENT).unwrap().unwrap();
            assert_eq!(property(&up, NAME).unwrap(), property(&p, NAME).unwrap());
            stack.push(c);
        }
    }
    all
}

fn named(all: &[ComPtr], name: &str) -> ComPtr {
    let wanted = Ok(Got::Str(name.into()));
    all.iter().find(|p| property(p, NAME) == wanted).unwrap_or_else(|| panic!("falta {name}")).clone()
}

#[test]
fn the_tree_is_navigated_and_names_itself_sillar_except_the_page() {
    let (_el, window) = hidden_window();
    let (uia, _) = ready(&window, &tab());
    let top = object(&uia, Element::Window);
    let all = walk(&top);
    let names: Vec<String> = all.iter().map(|p| string(p, NAME)).collect();
    assert_eq!(names, ["", "Interfaz", "Barra", "Atras", "Marcar", "Direccion", "Parar", "", "Pagina", "", "Titulo", "Acepto", "Clave", "Menu", "Fijo"]);
    let types: Vec<Got> = all.iter().map(|p| property(p, CONTROL_TYPE).unwrap()).collect();
    let expected = [PANE, TOOL_BAR, BUTTON, BUTTON, EDIT, BUTTON, PANE, DOCUMENT, TEXT, TEXT, CHECKBOX, EDIT, GROUP, EDIT];
    assert_eq!(types[0], Got::Empty, "el tipo de la ventana lo pone el sistema");
    assert_eq!(types[1..], expected.map(Got::I4));
    // Solo lo de la pagina, desde su documento, se presenta como pide el lector.
    for (i, p) in all.iter().enumerate() {
        let expected = if i >= 8 { WEB_FRAMEWORK_ID } else { PROGRAM_NAME };
        assert_eq!(string(p, FRAMEWORK_ID), expected, "{}", names[i]);
    }
    assert_eq!((PROGRAM_NAME, WEB_FRAMEWORK_ID), ("Sillar", "Chrome"));
    let page = named(&all, "Pagina");
    assert_eq!(string(&page, ARIA_ROLE), "");
    assert_eq!(string(&named(&all, "Acepto"), ARIA_ROLE), "checkbox");
    assert_eq!(string(&named(&all, "Atras"), ARIA_ROLE), "", "la interfaz no lleva ARIA");
    let heading = &all[9];
    assert_eq!(property(heading, HEADING_LEVEL).unwrap(), Got::I4(HEADING_NONE + 1));
    assert_eq!(string(heading, ARIA_PROPERTIES), "level=1;");
    let nav = named(&all, "Menu");
    assert_eq!(property(&nav, LANDMARK_TYPE).unwrap(), Got::I4(LANDMARK_NAVIGATION));
    assert_eq!(string(&nav, HELP_TEXT), "De la pagina");
    assert_eq!(property(&named(&all, "Parar"), IS_ENABLED).unwrap(), Got::Bool(false));
    assert_eq!(property(&named(&all, "Fijo"), IS_OFFSCREEN).unwrap(), Got::Bool(true));
    assert_eq!(property(&named(&all, "Atras"), IS_OFFSCREEN).unwrap(), Got::Bool(false));
    assert_eq!(property(&nav, 99_999).unwrap(), Got::Empty);
}

#[test]
fn identities_are_unique_and_only_the_window_is_a_root() {
    let (_el, window) = hidden_window();
    let (uia, _) = ready(&window, &tab());
    let top = object(&uia, Element::Window);
    let all = walk(&top);
    assert!(top.query(&IID_FRAGMENT_ROOT).is_ok());
    for p in &all[1..] {
        assert_eq!(p.query(&IID_FRAGMENT_ROOT).map(|_| ()).unwrap_err().raw_os_error(), Some(E_NOINTERFACE));
        let root = out_pointer(&as_interface(p, &IID_FRAGMENT), 8).unwrap().unwrap();
        assert!(navigate(&as_interface(&root, &IID_SIMPLE), PARENT).unwrap().is_none(), "la raiz es la ventana");
    }
    assert_eq!(runtime_id(&all[0]).unwrap(), None, "el de la ventana lo pone el sistema");
    let mut ids: Vec<Vec<i32>> = all[1..].iter().map(|p| runtime_id(p).unwrap().unwrap()).collect();
    assert_eq!(ids[0], [3, 1, 0, 1]);
    let before = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), before, "los nodos de dos documentos no se confunden");
    // La ventana trae el proveedor del sistema; los nodos, ninguno.
    assert!(out_pointer(&top, 6).unwrap().is_some());
    assert!(out_pointer(&as_interface(&all[1], &IID_SIMPLE), 6).unwrap().is_none());
    assert_eq!(number(&top, 3).unwrap(), 2, "de servidor y sin apartamento");
}

#[test]
fn patterns_send_actions_and_disabled_or_read_only_refuse() {
    let (_el, window) = hidden_window();
    let (uia, actions) = ready(&window, &tab());
    let all = walk(&object(&uia, Element::Window));
    let has = |name: &str, id: i32| pattern(&named(&all, name), id).unwrap().is_some();
    assert!(has("Atras", PATTERN_INVOKE) && !has("Atras", PATTERN_TOGGLE) && !has("Atras", PATTERN_VALUE));
    assert!(has("Marcar", PATTERN_TOGGLE) && !has("Marcar", PATTERN_INVOKE));
    assert!(has("Direccion", PATTERN_VALUE) && !has("Direccion", PATTERN_INVOKE));
    assert!(has("Acepto", PATTERN_TOGGLE));
    assert!(has("Pagina", PATTERN_VALUE));
    assert!(!has("Menu", PATTERN_INVOKE) && !has("Barra", PATTERN_VALUE));
    assert!(pattern(&all[0], PATTERN_INVOKE).unwrap().is_none());

    let take = |name: &str, id: i32, iid: &GUID| as_interface(&pattern(&named(&all, name), id).unwrap().unwrap(), iid);
    assert_eq!(call(&take("Atras", PATTERN_INVOKE, &IID_INVOKE), 3), 0);
    let box_ = take("Acepto", PATTERN_TOGGLE, &IID_TOGGLE);
    assert_eq!((call(&box_, 3), number(&box_, 4).unwrap()), (0, 1));
    assert_eq!(number(&take("Marcar", PATTERN_TOGGLE, &IID_TOGGLE), 4).unwrap(), 0);
    let address = take("Direccion", PATTERN_VALUE, &IID_VALUE);
    assert_eq!((get_value(&address).unwrap().as_str(), number(&address, 5).unwrap()), ("about:blank", 0));
    let written: Vec<u16> = "sillar.dev \u{1F600}".encode_utf16().chain([0]).collect();
    assert_eq!(set_value(&address, &written), 0);
    let too_long: Vec<u16> = std::iter::repeat_n(65, MAX_SET_VALUE + 1).chain([0]).collect();
    assert_eq!(set_value(&address, &too_long), E_INVALIDARG);
    let document = take("Pagina", PATTERN_VALUE, &IID_VALUE);
    assert_eq!((get_value(&document).unwrap().as_str(), number(&document, 5).unwrap()), ("https://ejemplo.invalid/ruta", 1));
    assert_eq!(set_value(&document, &[65, 0]), UIA_E_INVALIDOPERATION);
    assert_eq!(set_value(&take("Fijo", PATTERN_VALUE, &IID_VALUE), &[65, 0]), UIA_E_INVALIDOPERATION);
    // Aunque lo pida por la interfaz que no le corresponde o este desactivado.
    let stop = named(&all, "Parar");
    assert_eq!(call(&as_interface(&stop, &IID_INVOKE), 3), UIA_E_ELEMENTNOTENABLED);
    assert_eq!(call(&as_interface(&named(&all, "Menu"), &IID_INVOKE), 3), UIA_E_INVALIDOPERATION);
    assert_eq!(call(&as_interface(&named(&all, "Barra"), &IID_TOGGLE), 3), UIA_E_INVALIDOPERATION);
    assert_eq!(call(&as_interface(&all[0], &IID_INVOKE), 3), UIA_E_INVALIDOPERATION);
    assert_eq!(call(&as_interface(&named(&all, "Atras"), &IID_FRAGMENT), 7), 0);
    // Pedir el foco de lo que no lo admite no hace nada, ni falla.
    for name in ["Parar", "Menu", "Barra"] {
        assert_eq!(call(&as_interface(&named(&all, name), &IID_FRAGMENT), 7), 0);
    }

    let got = actions.lock().unwrap();
    let got: Vec<(NodeRef, &Action)> = got.iter().map(|a| (a.target, &a.action)).collect();
    let text = Action::SetValue("sillar.dev \u{1F600}".into());
    assert_eq!(got, [(at(UI, 3), &Action::Press), (at(PAGE, 4), &Action::Press), (at(UI, 5), &text), (at(UI, 3), &Action::Focus)]);
}

#[test]
fn a_password_is_only_dots() {
    let (_el, window) = hidden_window();
    let (uia, actions) = ready(&window, &tab());
    let all = walk(&object(&uia, Element::Window));
    let password = named(&all, "Clave");
    assert_eq!(property(&password, IS_PASSWORD).unwrap(), Got::Bool(true));
    let dots = "\u{2022}".repeat(PASSWORD_CHARS as usize);
    assert_eq!(property(&password, VALUE_VALUE).unwrap(), Got::Str(dots.clone()));
    let value = as_interface(&pattern(&password, PATTERN_VALUE).unwrap().unwrap(), &IID_VALUE);
    assert_eq!(get_value(&value).unwrap(), dots);
    assert!(navigate(&password, FIRST).unwrap().is_none(), "sin hijos con el texto");
    assert_eq!(set_value(&value, &[65, 0]), 0, "escribirla si");
    assert_eq!(actions.lock().unwrap().len(), 1);
    assert_eq!(property(&named(&all, "Atras"), IS_PASSWORD).unwrap(), Got::Bool(false));
}

#[test]
fn rectangles_and_hit_testing_are_in_screen_pixels() {
    let (_el, window) = hidden_window();
    let (uia, _) = ready(&window, &tab());
    let top = object(&uia, Element::Window);
    let all = walk(&top);
    let (ox, oy) = window.client_to_screen(0, 0);
    let scale = f64::from(window.scale_factor());
    let check = rect(&named(&all, "Acepto")).unwrap();
    // La casilla de la pagina: su marco esta 40 DIP mas abajo.
    assert_eq!((check.left, check.top), (f64::from(ox) + 10.0 * scale, f64::from(oy) + 80.0 * scale));
    assert_eq!((check.width, check.height), (20.0 * scale, 20.0 * scale));
    assert_eq!(rect(&top).unwrap().width, 0.0, "el de la ventana lo pone el sistema");
    let hit = |x: f64, y: f64| from_point(&top, f64::from(ox) + x * scale, f64::from(oy) + y * scale).unwrap().map(|p| string(&p, NAME));
    assert_eq!(hit(15.0, 85.0).as_deref(), Some("Acepto"));
    assert_eq!(hit(50.0, 10.0).as_deref(), Some("Marcar"));
    assert_eq!(hit(399.0, 299.0).as_deref(), Some("Pagina"));
    assert_eq!(hit(-5.0, 10.0), None);
    assert_eq!(hit(50.0, 100_000.0), None);
    assert!(from_point(&top, f64::NAN, f64::INFINITY).unwrap().is_none());
}

#[test]
fn focus_is_reported_and_follows_what_the_caller_says() {
    let (_el, window) = hidden_window();
    let mut tab = tab();
    let (mut uia, _) = ready(&window, &tab);
    let top = object(&uia, Element::Window);
    let focused = |top: &ComPtr| out_pointer(&as_interface(top, &IID_FRAGMENT_ROOT), 4).unwrap().map(|p| string(&p, NAME));
    assert_eq!(focused(&top), None);
    // El del arbol, entrando en los marcos.
    let changes = tab.apply(UI, [Change::Focus(Some(NodeId(7)))], 0).unwrap();
    uia.update(&tab, UI, &changes);
    let changes = tab.apply(PAGE, [Change::Focus(Some(NodeId(4)))], 0).unwrap();
    uia.update(&tab, PAGE, &changes);
    assert_eq!(focused(&top).as_deref(), Some("Acepto"));
    let check = named(&walk(&top), "Acepto");
    assert_eq!(property(&check, HAS_KEYBOARD_FOCUS).unwrap(), Got::Bool(false), "la ventana no tiene el teclado");
    uia.shared.pretend_focused.store(true, Ordering::Release);
    assert_eq!(property(&check, HAS_KEYBOARD_FOCUS).unwrap(), Got::Bool(true));
    // Sin fingirlo al moverlo: no se avisa a nadie de un foco que no hay.
    uia.shared.pretend_focused.store(false, Ordering::Release);
    uia.focus(&tab, Some(at(UI, 3)));
    uia.shared.pretend_focused.store(true, Ordering::Release);
    assert_eq!(focused(&top).as_deref(), Some("Atras"));
    assert_eq!(property(&check, HAS_KEYBOARD_FOCUS).unwrap(), Got::Bool(false));
    // Lo dicho se mantiene mientras el arbol no mueva el suyo.
    let changes = tab.apply(UI, [node(2, element(Role::Toolbar, (0.0, 0.0, 400.0, 40.0), &[3, 4, 5, 6]).name("Barra"))], 0).unwrap();
    uia.update(&tab, UI, &changes);
    assert_eq!(focused(&top).as_deref(), Some("Atras"));
    uia.focus(&tab, None);
    assert_eq!(focused(&top), None);
    // Sin texto: si hubiera un lector encendido, no diria nada.
    uia.announce(&sillar_a11y::Announcement { text: "".into(), politeness: sillar_a11y::Politeness::Polite });
}

#[test]
fn nothing_is_built_until_someone_asks() {
    let (_el, window) = hidden_window();
    let mut uia = Uia::new(&window, Box::new(|| panic!("nadie ha preguntado")));
    let tab = tab();
    uia.update(&tab, UI, &Default::default());
    uia.focus(&tab, Some(at(UI, 3)));
    uia.announce(&sillar_a11y::Announcement { text: "x".into(), politeness: sillar_a11y::Politeness::Assertive });
    assert!(!uia.is_active());
    assert_eq!(uia.shared.snapshot().tree.len(), 0);
    assert_eq!(Arc::strong_count(&uia.shared), 2, "la plataforma y el enganche, ningun objeto");
}

#[test]
fn a_node_that_is_gone_is_not_available() {
    let (_el, window) = hidden_window();
    let mut tab = tab();
    let (mut uia, actions) = ready(&window, &tab);
    let all = walk(&object(&uia, Element::Window));
    let back = named(&all, "Atras");
    let invoke = as_interface(&back, &IID_INVOKE);
    let changes = tab.apply(UI, [node(2, element(Role::Toolbar, (0.0, 0.0, 400.0, 40.0), &[4, 5, 6]).name("Barra"))], 0).unwrap();
    uia.update(&tab, UI, &changes);
    assert_gone(&back);
    assert_eq!(call(&invoke, 3), UIA_E_ELEMENTNOTAVAILABLE);
    assert_eq!(property(&named(&all, "Marcar"), NAME).unwrap(), Got::Str("Marcar".into()));
    tab.remove_document(PAGE);
    uia.update(&tab, PAGE, &Default::default());
    // El octavo en preorden era el documento de la pagina.
    assert_gone(&all[8]);
    assert!(actions.lock().unwrap().is_empty());
}

/// Todo contesta que ya no esta, sin fallar.
pub fn assert_gone(p: &ComPtr) {
    let gone = Err::<(), _>(UIA_E_ELEMENTNOTAVAILABLE);
    assert_eq!(property(p, NAME).map(|_| ()), gone);
    assert_eq!(pattern(p, PATTERN_INVOKE).map(|_| ()), gone);
    for direction in [PARENT, NEXT, PREVIOUS, FIRST, LAST] {
        assert_eq!(navigate(p, direction).map(|_| ()), gone);
    }
    assert_eq!(rect(p).map(|_| ()), gone);
    assert_eq!(runtime_id(p).map(|_| ()), gone);
    assert_eq!(out_pointer(&as_interface(p, &IID_FRAGMENT), 8).map(|_| ()), gone);
    assert_eq!(out_pointer(&simple(p), 6).map(|_| ()), gone);
    assert_eq!(call(&as_interface(p, &IID_FRAGMENT), 7), UIA_E_ELEMENTNOTAVAILABLE);
    assert_eq!(call(&as_interface(p, &IID_TOGGLE), 3), UIA_E_ELEMENTNOTAVAILABLE);
    let value = as_interface(p, &IID_VALUE);
    assert_eq!(set_value(&value, &[65, 0]), UIA_E_ELEMENTNOTAVAILABLE);
    assert_eq!(get_value(&value).map(|_| ()), gone);
    assert_eq!(number(&value, 5).map(|_| ()), gone);
}

#[test]
fn objects_outlive_the_window_and_the_platform() {
    for window_first in [true, false] {
        let (el, window) = hidden_window();
        let (uia, actions) = ready(&window, &tab());
        let shared = uia.shared.clone();
        let mut all = walk(&object(&uia, Element::Window));
        let mut uia = Some(uia);
        if window_first {
            drop(window);
            assert!(!uia.as_ref().unwrap().is_active());
        } else {
            uia = None;
        }
        el.pump();
        for p in &all {
            assert_gone(p);
        }
        let top = all.remove(0);
        assert_eq!(from_point(&top, 0.0, 0.0).map(|_| ()), Err(UIA_E_ELEMENTNOTAVAILABLE));
        assert_eq!(out_pointer(&as_interface(&top, &IID_FRAGMENT_ROOT), 4).map(|_| ()), Err(UIA_E_ELEMENTNOTAVAILABLE));
        drop(uia);
        drop(all);
        drop(top);
        assert!(actions.lock().unwrap().is_empty());
        // Solo queda el enganche si la ventana sigue: ningun objeto se ha quedado sin soltar.
        assert_eq!(Arc::strong_count(&shared), if window_first { 1 } else { 2 });
        assert_eq!(shared.snapshot().tree.len(), 0, "el arbol se suelta");
    }
}

#[test]
fn com_rules_and_null_pointers() {
    let (_el, window) = hidden_window();
    let (uia, _) = ready(&window, &tab());
    let top = object(&uia, Element::Window);
    let other = GUID { d1: 1, d2: 2, d3: 3, d4: [4; 8] };
    assert_eq!(top.query(&other).map(|_| ()).unwrap_err().raw_os_error(), Some(E_NOINTERFACE));
    for iid in [IID_SIMPLE, IID_FRAGMENT, IID_FRAGMENT_ROOT, IID_INVOKE, IID_TOGGLE, IID_VALUE, sillar_sys_ffi::com::IID_IUNKNOWN] {
        let face = as_interface(&top, &iid);
        // Desde cualquier interfaz se llega a la misma `IUnknown`.
        assert_eq!(as_interface(&face, &sillar_sys_ffi::com::IID_IUNKNOWN).as_ptr(), top.as_ptr());
    }
    // SAFETY: cada metodo con un puntero de salida nulo, que debe rechazar.
    unsafe {
        assert_eq!(com_call!(top.as_ptr(), 0, fn(*const GUID, *mut *mut u8) -> HRESULT, &IID_SIMPLE, std::ptr::null_mut()), E_POINTER);
        assert_eq!(com_call!(top.as_ptr(), 3, fn(*mut i32) -> HRESULT, std::ptr::null_mut()), E_POINTER);
        assert_eq!(com_call!(top.as_ptr(), 4, fn(i32, *mut *mut u8) -> HRESULT, 0, std::ptr::null_mut()), E_POINTER);
        assert_eq!(com_call!(top.as_ptr(), 5, fn(i32, *mut Variant) -> HRESULT, NAME, std::ptr::null_mut()), E_POINTER);
        assert_eq!(com_call!(top.as_ptr(), 6, fn(*mut *mut u8) -> HRESULT, std::ptr::null_mut()), E_POINTER);
        let value = as_interface(&top, &IID_VALUE);
        assert_eq!(com_call!(value.as_ptr(), 3, fn(*const u16) -> HRESULT, std::ptr::null()), E_INVALIDARG);
    }
    assert_eq!(navigate(&top, 9).map(|_| ()), Err(E_INVALIDARG));
}

#[test]
fn asleep_it_keeps_no_snapshot_and_the_next_question_wakes_it() {
    let (_el, window) = hidden_window();
    let tab = tab();
    let (mut uia, _) = ready(&window, &tab);
    let root = object(&uia, Element::Window);
    uia.shared.take_queried();
    let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = woken.clone();
    uia.sleep(Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
    }));
    assert!(!uia.is_active());
    assert_eq!(uia.shared.snapshot().tree.len(), 0);
    uia.update(&tab, UI, &Default::default());
    assert_eq!(uia.shared.snapshot().tree.len(), 0);
    assert_eq!(woken.load(Ordering::SeqCst), 0);
    // Un objeto que el cliente conservaba: su pregunta despierta, y solo una vez.
    let _ = property(&root, NAME);
    let _ = property(&root, NAME);
    assert_eq!(woken.load(Ordering::SeqCst), 1);
    assert!(uia.is_active() && uia.heard());
    uia.update(&tab, UI, &Default::default());
    assert!(!uia.shared.snapshot().tree.is_empty());
}
