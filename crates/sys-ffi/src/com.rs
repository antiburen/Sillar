//! Base COM minima: GUID, punteros contados, llamadas por posicion en la tabla virtual, `combase.dll` (que no
//! importa `user32`) y los objetos que se crean desde su DLL.

use crate::dll_api;
use crate::w32::{self, HRESULT};
use std::ffi::c_void;
use std::io;
use std::ptr::NonNull;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct GUID {
    pub d1: u32,
    pub d2: u16,
    pub d3: u16,
    pub d4: [u8; 8],
}

/// `ID3D11Texture2D`: la piden el decodificador de Media Foundation y la GPU.
pub const IID_ID3D11TEXTURE2D: GUID = guid(0x6f15aaf2, 0xd208, 0x4e89, [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c]);

pub const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> GUID {
    GUID { d1, d2, d3, d4 }
}

pub const GUID_NULL: GUID = guid(0, 0, 0, [0; 8]);
pub const IID_IUNKNOWN: GUID = guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_ICLASSFACTORY: GUID = guid(1, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);

pub const S_OK: HRESULT = 0;
pub const E_NOTIMPL: HRESULT = 0x8000_4001u32 as i32;
pub const E_NOINTERFACE: HRESULT = 0x8000_4002u32 as i32;
pub const E_POINTER: HRESULT = 0x8000_4003u32 as i32;
pub const E_FAIL: HRESULT = 0x8000_4005u32 as i32;
pub const E_INVALIDARG: HRESULT = 0x8007_0057u32 as i32;
pub const E_ABORT: HRESULT = 0x8000_4004u32 as i32;

dll_api! { pub struct Combase from "combase.dll" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> HRESULT;
    fn CoCreateInstance(clsid: *const GUID, outer: *mut c_void, ctx: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}}

/// Llama al metodo de la posicion `$slot` de la tabla virtual de `$obj`.
#[doc(hidden)]
#[macro_export]
macro_rules! com_call {
    ($obj:expr, $slot:expr, fn($($t:ty),*) $(-> $r:ty)?, $($a:expr),* $(,)?) => {{
        let o: *mut ::std::ffi::c_void = $obj;
        // El objeto empieza por el puntero a su tabla de metodos.
        let vt = *(o as *const *const *const ::std::ffi::c_void);
        let f: unsafe extern "system" fn(*mut ::std::ffi::c_void $(, $t)*) $(-> $r)? = ::std::mem::transmute(*vt.add($slot));
        f(o $(, $a)*)
    }};
}
/// Puntero COM con una referencia propia.
pub struct ComPtr(NonNull<c_void>);

// SAFETY: los objetos de Media Foundation y de WASAPI que se guardan aqui son de hilo libre
// (se crean en el apartamento multihilo) y su contador de referencias es atomico.
unsafe impl Send for ComPtr {}
// SAFETY: igual que arriba; los metodos que se llaman a traves de `&ComPtr` son seguros entre hilos.
unsafe impl Sync for ComPtr {}

impl ComPtr {
    /// Toma posesion de una referencia ya contada.
    ///
    /// # Safety
    /// `p` es nulo o un puntero de interfaz COM valido cuya referencia se cede.
    pub unsafe fn from_raw(p: *mut c_void) -> Option<ComPtr> {
        NonNull::new(p).map(ComPtr)
    }

    /// Comprueba el HRESULT y toma posesion del puntero de salida.
    ///
    /// # Safety
    /// Igual que [`ComPtr::from_raw`].
    pub unsafe fn from_out(hr: HRESULT, p: *mut c_void) -> io::Result<ComPtr> {
        hr_check(hr)?;
        // SAFETY: lo garantiza quien llama.
        unsafe { ComPtr::from_raw(p) }.ok_or_else(|| hr_error(E_POINTER))
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    pub fn query(&self, iid: &GUID) -> io::Result<ComPtr> {
        let mut out = std::ptr::null_mut();
        // SAFETY: QueryInterface es la posicion 0 de todo objeto COM; `out` recibe una referencia.
        unsafe {
            let hr = com_call!(self.as_ptr(), 0, fn(*const GUID, *mut *mut c_void) -> HRESULT, iid, &mut out);
            ComPtr::from_out(hr, out)
        }
    }
}

impl Clone for ComPtr {
    fn clone(&self) -> ComPtr {
        // SAFETY: AddRef es la posicion 1 de todo objeto COM.
        unsafe { com_call!(self.as_ptr(), 1, fn() -> u32,) };
        ComPtr(self.0)
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        // SAFETY: Release es la posicion 2; se suelta la referencia propia.
        unsafe { com_call!(self.as_ptr(), 2, fn() -> u32,) };
    }
}

pub fn hr_error(hr: HRESULT) -> io::Error {
    io::Error::from_raw_os_error(hr)
}

pub fn hr_check(hr: HRESULT) -> io::Result<()> {
    if hr < 0 { Err(hr_error(hr)) } else { Ok(()) }
}

/// Inicializa COM en el hilo actual (apartamento multihilo). Se puede llamar varias veces.
pub fn init_thread() -> io::Result<()> {
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if DONE.with(|d| d.get()) {
        return Ok(());
    }
    let api = Combase::get()?;
    // SAFETY: llamada documentada; COINIT_MULTITHREADED = 0. El hilo conserva COM hasta terminar.
    let hr = unsafe { (api.CoInitializeEx)(std::ptr::null_mut(), 0) };
    // RPC_E_CHANGED_MODE: el hilo ya tenia otro apartamento; sirve igual para objetos de hilo libre.
    if hr < 0 && hr != 0x8001_0106u32 as i32 {
        return Err(hr_error(hr));
    }
    DONE.with(|d| d.set(true));
    Ok(())
}

/// Crea un objeto de una DLL de System32 sin pasar por el registro: `DllGetClassObject` y
/// `IClassFactory::CreateInstance`. Asi funciona en un proceso que no puede leer el registro.
pub fn create_from_dll(dll: &str, clsid: &GUID, iid: &GUID) -> io::Result<ComPtr> {
    if dll.is_empty() || !dll.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "nombre de biblioteca invalido"));
    }
    let module = w32::load_system_library(dll)?;
    let entry = w32::proc_address(module, "DllGetClassObject\0")?;
    // SAFETY: firma documentada de DllGetClassObject; la DLL no se descarga nunca.
    let get: unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT = unsafe { std::mem::transmute(entry) };
    let mut out = std::ptr::null_mut();
    // SAFETY: punteros validos durante la llamada; `out` recibe una referencia.
    let factory = unsafe {
        let hr = get(clsid, &IID_ICLASSFACTORY, &mut out);
        ComPtr::from_out(hr, out)?
    };
    let mut obj = std::ptr::null_mut();
    // SAFETY: IClassFactory::CreateInstance es la posicion 3; sin agregacion.
    unsafe {
        let hr = com_call!(factory.as_ptr(), 3, fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT, std::ptr::null_mut(), iid, &mut obj);
        ComPtr::from_out(hr, obj)
    }
}

/// PROPVARIANT reducido a los tipos enteros de 64 bits que se usan aqui.
#[repr(C)]
#[derive(Default)]
pub struct PROPVARIANT {
    pub vt: u16,
    pub reserved: [u16; 3],
    pub value: u64,
    pub extra: u64,
}

pub const VT_I8: u16 = 20;
pub const VT_UI8: u16 = 21;
