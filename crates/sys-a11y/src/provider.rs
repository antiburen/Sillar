//! Los objetos COM: uno por cada pregunta que devuelve un elemento. Cada uno guarda que elemento es
//! y comparte [`Shared`] por un `Arc`; las propiedades se leen de la foto de ese momento, asi que un
//! objeto que sobrevive a su nodo o a la ventana contesta `UIA_E_ELEMENTNOTAVAILABLE`.
//!
//! Vida: cada objeto se libera cuando su contador llega a cero, en el hilo que sea; [`Shared`] dura
//! lo que dure el ultimo.

use crate::ids::*;
use crate::model::{Direction, Element, Snapshot, Value};
use crate::win::{self, Core, GuiThreadInfo, Point, Rect, UiaRect, User, Variant};
use sillar_a11y::{Action, ActionRequest, ActionSink, NodeRef};
use sillar_sys_ffi::com::{E_INVALIDARG, E_NOINTERFACE, E_POINTER, GUID, IID_IUNKNOWN, S_OK, guid};
use sillar_sys_ffi::w32::{HRESULT, HWND};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering, fence};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub const IID_SIMPLE: GUID = guid(0xd6dd68d1, 0x86fd, 0x4332, [0x86, 0x66, 0x9a, 0xbe, 0xde, 0xa2, 0xd2, 0x4c]);
pub const IID_FRAGMENT: GUID = guid(0xf7063da8, 0x8359, 0x439c, [0x92, 0x97, 0xbb, 0xc5, 0x29, 0x9a, 0x7d, 0x87]);
pub const IID_FRAGMENT_ROOT: GUID = guid(0x620ce2a5, 0xab8f, 0x40a9, [0x86, 0xcb, 0xde, 0x3c, 0x75, 0x59, 0x9b, 0x58]);
pub const IID_INVOKE: GUID = guid(0x54fcb24b, 0xe18e, 0x47a2, [0xb4, 0xd3, 0xec, 0xcb, 0xe7, 0x75, 0x99, 0xa2]);
pub const IID_TOGGLE: GUID = guid(0x56d00bd0, 0xc4f4, 0x433c, [0xa8, 0x36, 0x1a, 0x52, 0xa5, 0x7e, 0x08, 0x92]);
pub const IID_VALUE: GUID = guid(0xc7935180, 0x6fb3, 0x4201, [0xb1, 0x74, 0x7d, 0xf7, 0x3a, 0xdb, 0xf6, 0x4a]);

pub const UIA_E_ELEMENTNOTENABLED: HRESULT = 0x8004_0200u32 as i32;
pub const UIA_E_ELEMENTNOTAVAILABLE: HRESULT = 0x8004_0201u32 as i32;
pub const UIA_E_INVALIDOPERATION: HRESULT = 0x8013_1509u32 as i32;
/// `ProviderOptions_ServerSideProvider`, sin apartamento de COM: llaman desde cualquier hilo.
const SERVER_SIDE: i32 = 0x2;
/// Lo mas largo que se acepta escribir de una vez, en unidades UTF-16.
pub const MAX_SET_VALUE: usize = 1 << 20;

/// Cual de las tablas del objeto.
pub const SIMPLE: usize = 0;
pub const FRAGMENT: usize = 1;
pub const ROOT: usize = 2;
pub const INVOKE: usize = 3;
pub const TOGGLE: usize = 4;
pub const VALUE: usize = 5;

pub type Sink = dyn Fn(ActionRequest) + Send + Sync;
pub type Wake = Arc<dyn Fn() + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lo que comparten la plataforma y los objetos que ha entregado. Los cerrojos solo duran lo que
/// se tarda en copiar un `Arc`.
#[derive(Default)]
pub struct Shared {
    /// El `HWND`; solo se usa para preguntar, y deja de usarse con `dead`.
    hwnd: usize,
    dead: AtomicBool,
    /// Alguien ha preguntado.
    active: AtomicBool,
    /// Ha preguntado desde la ultima vez que se miro.
    queried: AtomicBool,
    /// Dormido: a quien avisar con la siguiente pregunta.
    wake: Mutex<Option<Wake>>,
    snapshot: Mutex<Arc<Snapshot>>,
    actions: Mutex<Option<Arc<Sink>>>,
    /// Las pruebas no pueden dar el foco a una ventana que no ensenan.
    #[cfg(test)]
    pub pretend_focused: AtomicBool,
}

impl Shared {
    pub fn new(hwnd: HWND) -> Shared {
        Shared { hwnd: hwnd as usize, ..Shared::default() }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd as HWND
    }

    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Acquire)
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire) && !self.is_dead() && lock(&self.wake).is_none()
    }

    /// Devuelve si es la primera vez.
    pub fn activate(&self) -> bool {
        !self.active.swap(true, Ordering::AcqRel)
    }

    /// Ha llegado una pregunta: queda apuntado y, si dormia, se avisa (sin ningun cerrojo cogido).
    pub fn touch(&self) {
        self.queried.store(true, Ordering::Release);
        let wake = lock(&self.wake).take();
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Si ha habido preguntas desde la ultima llamada.
    pub fn take_queried(&self) -> bool {
        self.queried.swap(false, Ordering::AcqRel)
    }

    /// Suelta el arbol hasta la siguiente pregunta.
    pub fn sleep(&self, wake: Wake) {
        *lock(&self.wake) = Some(wake);
        drop(self.replace(Arc::default()));
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        lock(&self.snapshot).clone()
    }

    /// Pone una foto nueva y devuelve la anterior.
    pub fn replace(&self, next: Arc<Snapshot>) -> Arc<Snapshot> {
        std::mem::replace(&mut *lock(&self.snapshot), next)
    }

    pub fn set_actions(&self, sink: ActionSink) {
        let old = lock(&self.actions).replace(Arc::from(sink));
        drop(old);
    }

    /// Manda una accion por el canal, sin ningun cerrojo cogido.
    fn send(&self, target: NodeRef, action: Action) {
        let sink = lock(&self.actions).clone();
        if let Some(sink) = sink {
            sink(ActionRequest { target, action });
        }
    }

    /// Deja de contestar y suelta el arbol y el canal. Se llama en el hilo de la ventana.
    pub fn disconnect(self: &Arc<Shared>) {
        if self.is_dead() {
            return;
        }
        if self.active.load(Ordering::Acquire)
            && let Ok(core) = Core::get()
        {
            // Antes de morir: el sistema lo identifica preguntandole.
            let root = Provider::new(self.clone(), Element::Window);
            // SAFETY: un proveedor vivo; el sistema toma las referencias que necesite.
            unsafe { (core.UiaDisconnectProvider)(root.ptr(SIMPLE)) };
            // SAFETY: con el proveedor nulo solo suelta lo que el sistema guarda de la ventana.
            unsafe { (core.UiaReturnRawElementProvider)(self.hwnd(), 0, 0, std::ptr::null_mut()) };
        }
        self.dead.store(true, Ordering::Release);
        drop(self.replace(Arc::default()));
        let sink = lock(&self.actions).take();
        drop(sink);
        let wake = lock(&self.wake).take();
        drop(wake);
    }

    /// El teclado esta en la ventana.
    pub fn window_focused(&self) -> bool {
        #[cfg(test)]
        if self.pretend_focused.load(Ordering::Acquire) {
            return !self.is_dead();
        }
        let Ok(user) = User::get() else { return false };
        if self.is_dead() {
            return false;
        }
        // SAFETY: con un puntero de proceso nulo solo devuelve el hilo; una ventana que ya no esta da 0.
        let thread = unsafe { (user.GetWindowThreadProcessId)(self.hwnd(), std::ptr::null_mut()) };
        let nothing: HWND = std::ptr::null_mut();
        let mut info = GuiThreadInfo {
            size: size_of::<GuiThreadInfo>() as u32,
            flags: 0,
            active: nothing,
            focus: nothing,
            capture: nothing,
            menu_owner: nothing,
            move_size: nothing,
            caret: nothing,
            caret_rect: Rect::default(),
        };
        // SAFETY: `info` es escribible y dice su tamano.
        thread != 0 && unsafe { (user.GetGUIThreadInfo)(thread, &mut info) } != 0 && info.focus == self.hwnd()
    }

    /// Donde cae en la pantalla el area cliente, cuantos pixeles es un DIP y cuanto mide, en DIP.
    pub fn viewport(&self) -> Option<(Point, f64, (f64, f64))> {
        let user = User::get().ok()?;
        if self.is_dead() {
            return None;
        }
        let (mut origin, mut client) = (Point::default(), Rect::default());
        // SAFETY: `origin` es escribible; con una ventana que ya no esta falla.
        if unsafe { (user.ClientToScreen)(self.hwnd(), &mut origin) } == 0 {
            return None;
        }
        // SAFETY: igual, `client` es escribible.
        if unsafe { (user.GetClientRect)(self.hwnd(), &mut client) } == 0 {
            return None;
        }
        // SAFETY: sin punteros.
        let dpi = unsafe { (user.GetDpiForWindow)(self.hwnd()) };
        let scale = f64::from(if dpi == 0 { 96 } else { dpi }) / 96.0;
        let size = (f64::from(client.right - client.left) / scale, f64::from(client.bottom - client.top) / scale);
        Some((origin, scale, size))
    }
}

#[repr(C)]
struct Object {
    /// Una por interfaz; el puntero a cada casilla es el puntero COM de esa interfaz.
    tables: [*const c_void; 6],
    refs: AtomicU32,
    shared: Arc<Shared>,
    element: Element,
}

/// Una referencia propia a un objeto.
pub struct Provider(NonNull<Object>);

impl Provider {
    pub fn new(shared: Arc<Shared>, element: Element) -> Provider {
        let tables = [
            std::ptr::from_ref(&SIMPLE_TABLE).cast(),
            std::ptr::from_ref(&FRAGMENT_TABLE).cast(),
            std::ptr::from_ref(&ROOT_TABLE).cast(),
            std::ptr::from_ref(&INVOKE_TABLE).cast(),
            std::ptr::from_ref(&TOGGLE_TABLE).cast(),
            std::ptr::from_ref(&VALUE_TABLE).cast(),
        ];
        let object = Box::new(Object { tables, refs: AtomicU32::new(1), shared, element });
        // `Box::into_raw` nunca da nulo.
        Provider(NonNull::from(Box::leak(object)))
    }

    /// El puntero de la interfaz `table`, sin ceder la referencia.
    pub fn ptr(&self, table: usize) -> *mut c_void {
        debug_assert!(table < 6);
        // SAFETY: `tables` es el primer campo y `table` es una de sus seis casillas.
        unsafe { self.0.as_ptr().cast::<*const c_void>().add(table).cast() }
    }

    /// El puntero de la interfaz `table`, cediendo la referencia a quien lo recibe.
    pub fn into_raw(self, table: usize) -> *mut c_void {
        let p = self.ptr(table);
        std::mem::forget(self);
        p
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        // SAFETY: el puntero de la casilla 0 es el de un objeto vivo y se suelta nuestra referencia.
        unsafe { release::<SIMPLE>(self.ptr(SIMPLE)) };
    }
}

/// El objeto de un puntero de la interfaz `I`.
///
/// # Safety
/// `this` es el puntero de la interfaz `I` de un objeto vivo, y la referencia no dura mas que el.
unsafe fn object<'a, const I: usize>(this: *mut c_void) -> &'a Object {
    // SAFETY: la casilla `I` esta `I` punteros despues del principio del objeto.
    unsafe { &*this.cast::<*const c_void>().sub(I).cast::<Object>() }
}

unsafe extern "system" fn query<const I: usize>(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: `this` es esta interfaz de un objeto vivo (contrato de COM).
    let o = unsafe { object::<I>(this) };
    // SAFETY: `iid` apunta a un GUID legible.
    let table = match unsafe { *iid } {
        IID_IUNKNOWN | IID_SIMPLE => SIMPLE,
        IID_FRAGMENT => FRAGMENT,
        IID_FRAGMENT_ROOT if o.element == Element::Window => ROOT,
        IID_INVOKE => INVOKE,
        IID_TOGGLE => TOGGLE,
        IID_VALUE => VALUE,
        _ => {
            // SAFETY: `out` es escribible.
            unsafe { *out = std::ptr::null_mut() };
            return E_NOINTERFACE;
        }
    };
    o.refs.fetch_add(1, Ordering::Relaxed);
    // SAFETY: `out` es escribible; la casilla `table` sale de la misma direccion base que `this`.
    unsafe { *out = this.cast::<*const c_void>().sub(I).add(table).cast() };
    S_OK
}

unsafe extern "system" fn add_ref<const I: usize>(this: *mut c_void) -> u32 {
    // SAFETY: `this` es esta interfaz de un objeto vivo.
    let o = unsafe { object::<I>(this) };
    o.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release<const I: usize>(this: *mut c_void) -> u32 {
    // SAFETY: `this` es esta interfaz de un objeto vivo.
    let left = unsafe { object::<I>(this) }.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        fence(Ordering::Acquire);
        // SAFETY: era la ultima referencia; el objeto salio de un `Box` y nadie mas lo toca.
        drop(unsafe { Box::from_raw(this.cast::<*const c_void>().sub(I).cast::<Object>()) });
    }
    left
}

/// Escribe `value` en `out` si no es nulo.
///
/// # Safety
/// `out` es nulo o escribible.
unsafe fn put<T>(out: *mut T, value: T) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: no es nulo.
    unsafe { out.write(value) };
    S_OK
}

impl Object {
    /// La foto de ahora, si el elemento sigue en ella.
    fn view(&self) -> Result<Arc<Snapshot>, HRESULT> {
        if self.shared.is_dead() {
            return Err(UIA_E_ELEMENTNOTAVAILABLE);
        }
        self.shared.touch();
        let snapshot = self.shared.snapshot();
        if snapshot.exists(self.element) { Ok(snapshot) } else { Err(UIA_E_ELEMENTNOTAVAILABLE) }
    }

    fn node(&self) -> Result<(Arc<Snapshot>, NodeRef), HRESULT> {
        let snapshot = self.view()?;
        match self.element {
            Element::Node(r) => Ok((snapshot, r)),
            Element::Window => Err(UIA_E_INVALIDOPERATION),
        }
    }

    /// El puntero de `table` de un objeto nuevo para `element`, o nulo.
    fn other(&self, element: Option<Element>, table: usize) -> *mut c_void {
        element.map_or(std::ptr::null_mut(), |e| Provider::new(self.shared.clone(), e).into_raw(table))
    }
}

fn status(result: Result<(), HRESULT>) -> HRESULT {
    result.err().unwrap_or(S_OK)
}

/// El cuerpo comun de un metodo con un resultado: `out` recibe `empty` si algo falla.
///
/// # Safety
/// `this` es la interfaz `I` de un objeto vivo y `out` es nulo o escribible.
unsafe fn answer<const I: usize, T>(this: *mut c_void, out: *mut T, empty: T, f: impl FnOnce(&Object) -> Result<T, HRESULT>) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: lo promete quien llama.
    let o = unsafe { object::<I>(this) };
    let (value, code) = match f(o) {
        Ok(value) => (value, S_OK),
        Err(code) => (empty, code),
    };
    // SAFETY: `out` no es nulo y es escribible.
    unsafe { out.write(value) };
    code
}

#[repr(C)]
struct Unknown {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

const fn unknown<const I: usize>() -> Unknown {
    Unknown { query: query::<I>, add_ref: add_ref::<I>, release: release::<I> }
}

type Out = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
type Do = unsafe extern "system" fn(*mut c_void) -> HRESULT;

// ----- IRawElementProviderSimple -----

#[repr(C)]
struct SimpleTable {
    unknown: Unknown,
    options: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
    pattern: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT,
    property: unsafe extern "system" fn(*mut c_void, i32, *mut Variant) -> HRESULT,
    host: Out,
}

static SIMPLE_TABLE: SimpleTable =
    SimpleTable { unknown: unknown::<SIMPLE>(), options: provider_options, pattern: pattern_provider, property: property_value, host: host_provider };

unsafe extern "system" fn provider_options(_this: *mut c_void, out: *mut i32) -> HRESULT {
    // SAFETY: parametro de salida de COM.
    unsafe { put(out, SERVER_SIDE) }
}

unsafe extern "system" fn pattern_provider(this: *mut c_void, pattern: i32, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM.
    unsafe {
        answer::<SIMPLE, _>(this, out, std::ptr::null_mut(), |o| {
            let snapshot = o.view()?;
            let Element::Node(r) = o.element else { return Ok(std::ptr::null_mut()) };
            let table = match pattern {
                PATTERN_INVOKE if snapshot.has_invoke(r) => INVOKE,
                PATTERN_TOGGLE if snapshot.has_toggle(r) => TOGGLE,
                PATTERN_VALUE if snapshot.has_value(r) => VALUE,
                _ => return Ok(std::ptr::null_mut()),
            };
            Ok(o.other(Some(o.element), table))
        })
    }
}

/// El valor de una propiedad, con lo que depende de la ventana puesto.
pub fn property(shared: &Shared, snapshot: &Snapshot, element: Element, id: i32) -> Value {
    match (element, id) {
        (Element::Node(_), HAS_KEYBOARD_FOCUS) => Value::Bool(snapshot.focused() == Some(element) && shared.window_focused()),
        (Element::Node(r), IS_OFFSCREEN) => {
            let outside = shared.viewport().zip(snapshot.tree.bounds(r)).is_none_or(|((_, _, (w, h)), b)| {
                let (x, y) = (f64::from(b.x), f64::from(b.y));
                b.width <= 0.0 || b.height <= 0.0 || x >= w || y >= h || x + f64::from(b.width) <= 0.0 || y + f64::from(b.height) <= 0.0
            });
            Value::Bool(outside)
        }
        _ => snapshot.property(element, id),
    }
}

pub fn variant(value: &Value) -> Variant {
    match value {
        Value::Empty => Variant::EMPTY,
        Value::Bool(v) => Variant::boolean(*v),
        Value::I4(v) => Variant::i4(*v),
        Value::Str(v) => Variant::string(v),
    }
}

unsafe extern "system" fn property_value(this: *mut c_void, id: i32, out: *mut Variant) -> HRESULT {
    // SAFETY: contrato de COM; la cadena que pueda ir dentro la libera quien la recibe.
    unsafe {
        answer::<SIMPLE, _>(this, out, Variant::EMPTY, |o| {
            let snapshot = o.view()?;
            Ok(variant(&property(&o.shared, &snapshot, o.element, id)))
        })
    }
}

unsafe extern "system" fn host_provider(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM.
    unsafe {
        answer::<SIMPLE, _>(this, out, std::ptr::null_mut(), |o| {
            o.view()?;
            let mut host = std::ptr::null_mut();
            if o.element == Element::Window
                && let Ok(core) = Core::get()
            {
                // SAFETY: `host` es escribible y recibe una referencia que se pasa a quien pregunta.
                let hr = (core.UiaHostProviderFromHwnd)(o.shared.hwnd(), &mut host);
                if hr < 0 {
                    return Err(hr);
                }
            }
            Ok(host)
        })
    }
}

// ----- IRawElementProviderFragment -----

#[repr(C)]
struct FragmentTable {
    unknown: Unknown,
    navigate: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT,
    runtime_id: Out,
    bounds: unsafe extern "system" fn(*mut c_void, *mut UiaRect) -> HRESULT,
    embedded_roots: Out,
    set_focus: Do,
    root: Out,
}

static FRAGMENT_TABLE: FragmentTable =
    FragmentTable { unknown: unknown::<FRAGMENT>(), navigate, runtime_id, bounds: bounding_rectangle, embedded_roots, set_focus, root: fragment_root };

unsafe extern "system" fn navigate(this: *mut c_void, direction: i32, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM.
    unsafe {
        answer::<FRAGMENT, _>(this, out, std::ptr::null_mut(), |o| {
            let direction = match direction {
                0 => Direction::Parent,
                1 => Direction::NextSibling,
                2 => Direction::PreviousSibling,
                3 => Direction::FirstChild,
                4 => Direction::LastChild,
                _ => return Err(E_INVALIDARG),
            };
            Ok(o.other(o.view()?.navigate(o.element, direction), FRAGMENT))
        })
    }
}

/// Lo que se suma al identificador de la ventana para nombrar un nodo.
pub fn runtime_id_of(r: NodeRef) -> [i32; 4] {
    [APPEND_RUNTIME_ID, r.doc.0 as u32 as i32, (r.doc.0 >> 32) as u32 as i32, r.node.0 as i32]
}

unsafe extern "system" fn runtime_id(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM; el vector lo libera quien lo recibe.
    unsafe {
        answer::<FRAGMENT, _>(this, out, std::ptr::null_mut(), |o| {
            o.view()?;
            Ok(match o.element {
                // El de la ventana lo pone el sistema.
                Element::Window => std::ptr::null_mut(),
                Element::Node(r) => win::safearray_i4(&runtime_id_of(r)),
            })
        })
    }
}

/// El rectangulo de un nodo en la pantalla.
fn on_screen(shared: &Shared, snapshot: &Snapshot, r: NodeRef) -> UiaRect {
    let Some(((origin, scale, _), b)) = shared.viewport().zip(snapshot.tree.bounds(r)) else { return UiaRect::default() };
    UiaRect {
        left: f64::from(origin.x) + f64::from(b.x) * scale,
        top: f64::from(origin.y) + f64::from(b.y) * scale,
        width: f64::from(b.width) * scale,
        height: f64::from(b.height) * scale,
    }
}

unsafe extern "system" fn bounding_rectangle(this: *mut c_void, out: *mut UiaRect) -> HRESULT {
    // SAFETY: contrato de COM.
    unsafe {
        answer::<FRAGMENT, _>(this, out, UiaRect::default(), |o| {
            let snapshot = o.view()?;
            Ok(match o.element {
                // Vacio: el del proveedor del sistema.
                Element::Window => UiaRect::default(),
                Element::Node(r) => on_screen(&o.shared, &snapshot, r),
            })
        })
    }
}

unsafe extern "system" fn embedded_roots(_this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: parametro de salida de COM.
    unsafe { put(out, std::ptr::null_mut()) }
}

unsafe extern "system" fn set_focus(this: *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM.
    let o = unsafe { object::<FRAGMENT>(this) };
    status(o.view().map(|snapshot| {
        // El foco de la ventana lo da el sistema. El cliente pide el foco antes de pulsar: lo que no
        // lo admite se ignora sin error, para no estropear la pulsacion.
        if let Element::Node(r) = o.element
            && snapshot.takes_focus(r)
        {
            o.shared.send(r, Action::Focus);
        }
    }))
}

unsafe extern "system" fn fragment_root(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM.
    unsafe {
        answer::<FRAGMENT, _>(this, out, std::ptr::null_mut(), |o| {
            o.view()?;
            Ok(o.other(Some(Element::Window), ROOT))
        })
    }
}

// ----- IRawElementProviderFragmentRoot -----

#[repr(C)]
struct RootTable {
    unknown: Unknown,
    from_point: unsafe extern "system" fn(*mut c_void, f64, f64, *mut *mut c_void) -> HRESULT,
    focus: Out,
}

static ROOT_TABLE: RootTable = RootTable { unknown: unknown::<ROOT>(), from_point: element_from_point, focus: get_focus };

unsafe extern "system" fn element_from_point(this: *mut c_void, x: f64, y: f64, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM.
    unsafe {
        answer::<ROOT, _>(this, out, std::ptr::null_mut(), |o| {
            let snapshot = o.view()?;
            let Some((origin, scale, (w, h))) = o.shared.viewport() else { return Ok(std::ptr::null_mut()) };
            let (x, y) = ((x - f64::from(origin.x)) / scale, (y - f64::from(origin.y)) / scale);
            if !(x >= 0.0 && x < w && y >= 0.0 && y < h) {
                return Ok(std::ptr::null_mut());
            }
            let hit = snapshot.tree.hit_test(x as f32, y as f32).map_or(Element::Window, Element::Node);
            Ok(o.other(Some(hit), FRAGMENT))
        })
    }
}

unsafe extern "system" fn get_focus(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM.
    unsafe { answer::<ROOT, _>(this, out, std::ptr::null_mut(), |o| Ok(o.other(o.view()?.focused(), FRAGMENT))) }
}

// ----- IInvokeProvider y IToggleProvider -----

#[repr(C)]
struct InvokeTable {
    unknown: Unknown,
    invoke: Do,
}

static INVOKE_TABLE: InvokeTable = InvokeTable { unknown: unknown::<INVOKE>(), invoke };

/// Pulsar, desde cualquiera de los dos patrones. La accion vuelve al navegador, que decide: aqui no
/// se concede nada.
fn press(o: &Object, supported: impl FnOnce(&Snapshot, NodeRef) -> bool) -> Result<(), HRESULT> {
    let (snapshot, r) = o.node()?;
    if !supported(&snapshot, r) {
        return Err(UIA_E_INVALIDOPERATION);
    }
    if !snapshot.is_enabled(r) {
        return Err(UIA_E_ELEMENTNOTENABLED);
    }
    o.shared.send(r, Action::Press);
    Ok(())
}

unsafe extern "system" fn invoke(this: *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM.
    let o = unsafe { object::<INVOKE>(this) };
    // Sin suceso aqui: levantarlo dentro de la llamada se queda esperando a quien la hace. Lo
    // levanta `Platform::invoked`.
    status(press(o, Snapshot::has_invoke))
}

#[repr(C)]
struct ToggleTable {
    unknown: Unknown,
    toggle: Do,
    state: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
}

static TOGGLE_TABLE: ToggleTable = ToggleTable { unknown: unknown::<TOGGLE>(), toggle, state: toggle_state };

unsafe extern "system" fn toggle(this: *mut c_void) -> HRESULT {
    // SAFETY: contrato de COM.
    status(press(unsafe { object::<TOGGLE>(this) }, Snapshot::has_toggle))
}

unsafe extern "system" fn toggle_state(this: *mut c_void, out: *mut i32) -> HRESULT {
    // SAFETY: contrato de COM.
    unsafe {
        answer::<TOGGLE, _>(this, out, 0, |o| {
            let (snapshot, r) = o.node()?;
            Ok(snapshot.toggle_state(r))
        })
    }
}

// ----- IValueProvider -----

#[repr(C)]
struct ValueTable {
    unknown: Unknown,
    set: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT,
    get: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT,
    read_only: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
}

static VALUE_TABLE: ValueTable = ValueTable { unknown: unknown::<VALUE>(), set: set_value, get: get_value, read_only: is_read_only };

/// Una cadena terminada en NUL de como mucho [`MAX_SET_VALUE`] unidades.
///
/// # Safety
/// `p` no es nulo y se puede leer hasta su NUL.
unsafe fn read_wide(p: *const u16) -> Option<String> {
    let mut units = Vec::new();
    for i in 0..=MAX_SET_VALUE {
        // SAFETY: no se ha pasado del NUL.
        let unit = unsafe { p.add(i).read() };
        if unit == 0 {
            return Some(String::from_utf16_lossy(&units));
        }
        units.push(unit);
    }
    None
}

unsafe extern "system" fn set_value(this: *mut c_void, value: *const u16) -> HRESULT {
    if value.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: contrato de COM.
    let o = unsafe { object::<VALUE>(this) };
    status(o.node().and_then(|(snapshot, r)| {
        if !snapshot.is_enabled(r) {
            return Err(UIA_E_ELEMENTNOTENABLED);
        }
        if snapshot.is_read_only(r) {
            return Err(UIA_E_INVALIDOPERATION);
        }
        // SAFETY: `value` es una cadena terminada en NUL (contrato de `SetValue`).
        let text = unsafe { read_wide(value) }.ok_or(E_INVALIDARG)?;
        o.shared.send(r, Action::SetValue(text.into()));
        Ok(())
    }))
}

unsafe extern "system" fn get_value(this: *mut c_void, out: *mut *mut u16) -> HRESULT {
    // SAFETY: contrato de COM; la cadena la libera quien la recibe.
    unsafe {
        answer::<VALUE, _>(this, out, std::ptr::null_mut(), |o| {
            let (snapshot, r) = o.node()?;
            Ok(win::bstr(&snapshot.value(r)))
        })
    }
}

unsafe extern "system" fn is_read_only(this: *mut c_void, out: *mut i32) -> HRESULT {
    // SAFETY: contrato de COM.
    unsafe {
        answer::<VALUE, _>(this, out, 1, |o| {
            let (snapshot, r) = o.node()?;
            Ok(i32::from(snapshot.is_read_only(r)))
        })
    }
}
