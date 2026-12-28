//! Las funciones de Windows que se usan y sus tipos: `VARIANT`, `BSTR` y `SAFEARRAY`.

use sillar_sys_ffi::dll_api;
use sillar_sys_ffi::w32::{BOOL, HRESULT, HWND};
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UiaRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// `GUITHREADINFO`.
#[repr(C)]
pub struct GuiThreadInfo {
    pub size: u32,
    pub flags: u32,
    pub active: HWND,
    pub focus: HWND,
    pub capture: HWND,
    pub menu_owner: HWND,
    pub move_size: HWND,
    pub caret: HWND,
    pub caret_rect: Rect,
}

pub const VT_EMPTY: u16 = 0;
pub const VT_I4: u16 = 3;
pub const VT_BSTR: u16 = 8;
pub const VT_BOOL: u16 = 11;

/// `VARIANT`: la etiqueta y la union, que ocupa dos punteros. Lo que guarda no se libera solo.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Variant {
    pub vt: u16,
    pub reserved: [u16; 3],
    pub data: [u64; 2],
}

const _: () = assert!(size_of::<Variant>() == 8 + 2 * size_of::<*const c_void>() || size_of::<*const c_void>() == 4);

dll_api! { pub struct Core from "uiautomationcore.dll" {
    fn UiaReturnRawElementProvider(hwnd: HWND, wparam: usize, lparam: isize, provider: *mut c_void) -> isize;
    fn UiaHostProviderFromHwnd(hwnd: HWND, provider: *mut *mut c_void) -> HRESULT;
    fn UiaDisconnectProvider(provider: *mut c_void) -> HRESULT;
    fn UiaClientsAreListening() -> BOOL;
    fn UiaRaiseAutomationEvent(provider: *mut c_void, event: i32) -> HRESULT;
    fn UiaRaiseAutomationPropertyChangedEvent(provider: *mut c_void, property: i32, old: Variant, new: Variant) -> HRESULT;
    fn UiaRaiseStructureChangedEvent(provider: *mut c_void, change: i32, runtime_id: *mut i32, len: i32) -> HRESULT;
    fn UiaRaiseNotificationEvent(provider: *mut c_void, kind: i32, processing: i32, text: *mut u16, activity: *mut u16) -> HRESULT;
}}

dll_api! { pub struct OleAut from "oleaut32.dll" {
    fn SysAllocStringLen(text: *const u16, len: u32) -> *mut u16;
    fn SysFreeString(text: *mut u16);
    fn SysStringLen(text: *mut u16) -> u32;
    fn SafeArrayCreateVector(vt: u16, lower: i32, count: u32) -> *mut c_void;
    fn SafeArrayPutElement(array: *mut c_void, index: *const i32, value: *const c_void) -> HRESULT;
    fn SafeArrayDestroy(array: *mut c_void) -> HRESULT;
}}

dll_api! { pub struct User from "user32.dll" {
    fn ClientToScreen(hwnd: HWND, point: *mut Point) -> BOOL;
    fn GetClientRect(hwnd: HWND, rect: *mut Rect) -> BOOL;
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn GetWindowThreadProcessId(hwnd: HWND, process: *mut u32) -> u32;
    fn GetGUIThreadInfo(thread: u32, info: *mut GuiThreadInfo) -> BOOL;
}}

/// Un `BSTR` nuevo, que libera quien lo recibe (o [`bstr_free`]); nulo si no hay memoria.
pub fn bstr(text: &str) -> *mut u16 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let (Ok(api), Ok(len)) = (OleAut::get(), u32::try_from(units.len())) else { return std::ptr::null_mut() };
    // SAFETY: `units` tiene `len` unidades, que se copian.
    unsafe { (api.SysAllocStringLen)(units.as_ptr(), len) }
}

/// # Safety
/// `text` es nulo o un `BSTR` propio que nadie mas va a usar.
pub unsafe fn bstr_free(text: *mut u16) {
    if let Ok(api) = OleAut::get() {
        // SAFETY: lo promete quien llama; `SysFreeString` admite el nulo.
        unsafe { (api.SysFreeString)(text) };
    }
}

impl Variant {
    pub const EMPTY: Variant = Variant { vt: VT_EMPTY, reserved: [0; 3], data: [0; 2] };

    fn with(vt: u16, value: u64) -> Variant {
        Variant { vt, data: [value, 0], ..Variant::EMPTY }
    }

    pub fn i4(v: i32) -> Variant {
        Variant::with(VT_I4, u64::from(v as u32))
    }

    pub fn boolean(v: bool) -> Variant {
        // `VARIANT_TRUE` es -1 en 16 bits.
        Variant::with(VT_BOOL, if v { 0xFFFF } else { 0 })
    }

    /// Vacio si no hay memoria.
    pub fn string(text: &str) -> Variant {
        let s = bstr(text);
        if s.is_null() { Variant::EMPTY } else { Variant::with(VT_BSTR, s as usize as u64) }
    }

    /// Libera la cadena que se creo con [`VARIANT::string`].
    ///
    /// # Safety
    /// El `VARIANT` salio de los constructores de aqui y ni el ni sus copias se vuelven a usar.
    pub unsafe fn clear(self) {
        if self.vt == VT_BSTR {
            // SAFETY: la cadena es la que reservo `string`, y no queda quien la use.
            unsafe { bstr_free(self.data[0] as usize as *mut u16) };
        }
    }
}

/// Un `SAFEARRAY` de `VT_I4`, que libera quien lo recibe; nulo si no hay memoria.
pub fn safearray_i4(values: &[i32]) -> *mut c_void {
    let (Ok(api), Ok(len)) = (OleAut::get(), u32::try_from(values.len())) else { return std::ptr::null_mut() };
    // SAFETY: sin punteros de entrada.
    let array = unsafe { (api.SafeArrayCreateVector)(VT_I4, 0, len) };
    if array.is_null() {
        return array;
    }
    for (index, value) in (0..).zip(values) {
        // SAFETY: indice dentro del vector recien creado; `value` es un `i32` legible, su tipo.
        let hr = unsafe { (api.SafeArrayPutElement)(array, &index, std::ptr::from_ref(value).cast()) };
        if hr < 0 {
            // SAFETY: es nuestro y no ha salido de aqui.
            unsafe { (api.SafeArrayDestroy)(array) };
            return std::ptr::null_mut();
        }
    }
    array
}
