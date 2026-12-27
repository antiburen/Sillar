//! La parte de Media Foundation: sus bibliotecas, su arranque y `IMFAttributes`. La base COM es
//! `sillar_sys_ffi::com`. Ninguna de estas bibliotecas importa `user32`: se pueden cargar con win32k desactivado.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use crate::w32::{HRESULT, dll_api};
use std::ffi::c_void;
use std::io;
use std::sync::OnceLock;

pub(crate) use sillar_sys_ffi::com::{
    ComPtr, Combase, E_ABORT, E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, GUID, GUID_NULL, IID_ID3D11TEXTURE2D, IID_IUNKNOWN, PROPVARIANT, S_OK,
    VT_I8, VT_UI8, create_from_dll, guid, hr_check, hr_error, init_thread,
};
pub(crate) use sillar_sys_ffi::com_call;

/// GUID de subtipo derivado de un FOURCC o de una etiqueta de formato de onda.
pub(crate) const fn fourcc(v: u32) -> GUID {
    guid(v, 0, 0x10, [0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71])
}

dll_api! { pub(crate) struct Mfplat from "mfplat.dll" {
    fn MFStartup(version: u32, flags: u32) -> HRESULT;
    fn MFCreateMediaType(out: *mut *mut c_void) -> HRESULT;
    fn MFCreateSample(out: *mut *mut c_void) -> HRESULT;
    fn MFCreateMemoryBuffer(max: u32, out: *mut *mut c_void) -> HRESULT;
    fn MFCreateAsyncResult(object: *mut c_void, callback: *mut c_void, state: *mut c_void, out: *mut *mut c_void) -> HRESULT;
    fn MFInvokeCallback(result: *mut c_void) -> HRESULT;
}}

dll_api! { pub(crate) struct MfplatDxgi from "mfplat.dll" {
    fn MFCreateDXGIDeviceManager(token: *mut u32, out: *mut *mut c_void) -> HRESULT;
}}

dll_api! { pub(crate) struct Mfreadwrite from "mfreadwrite.dll" {
    fn MFCreateSourceReaderFromMediaSource(source: *mut c_void, attrs: *mut c_void, out: *mut *mut c_void) -> HRESULT;
    fn MFCreateSinkWriterFromURL(url: *const u16, stream: *mut c_void, attrs: *mut c_void, out: *mut *mut c_void) -> HRESULT;
}}

/// HRESULT de un error devuelto por este modulo (0 si no procede de una llamada COM).
pub fn error_code(e: &io::Error) -> u32 {
    e.raw_os_error().map_or(0, |c| c as u32)
}

/// Arranca Media Foundation una vez por proceso (sin sockets). No se apaga: dura lo que el proceso.
pub(crate) fn mf_startup() -> io::Result<&'static Mfplat> {
    static STARTED: OnceLock<Result<(), i32>> = OnceLock::new();
    let api = Mfplat::get()?;
    // En un proceso aislado COM puede no inicializarse (sin acceso al servicio de activacion):
    // no hace falta, porque los objetos se crean directamente desde su DLL.
    let _ = init_thread();
    let r = STARTED.get_or_init(|| {
        // SAFETY: MF_VERSION (0x00020070) y MFSTARTUP_LITE (1) son los valores documentados.
        let hr = unsafe { (api.MFStartup)(0x0002_0070, 1) };
        if hr < 0 { Err(hr) } else { Ok(()) }
    });
    match r {
        Ok(()) => Ok(api),
        Err(hr) => Err(hr_error(*hr)),
    }
}

/// Lo mismo para quien no usa la API que devuelve [`mf_startup`].
pub fn start_media_foundation() -> io::Result<()> {
    mf_startup().map(|_| ())
}

/// Envoltorio de `IMFAttributes` (y de lo que hereda de ella: tipos de medio y muestras).
pub(crate) struct Attrs<'a>(pub &'a ComPtr);

impl Attrs<'_> {
    pub fn u32(&self, key: &GUID) -> Option<u32> {
        let mut v = 0u32;
        // SAFETY: GetUINT32 es la posicion 7 de IMFAttributes.
        let hr = unsafe { com_call!(self.0.as_ptr(), 7, fn(*const GUID, *mut u32) -> HRESULT, key, &mut v) };
        (hr >= 0).then_some(v)
    }
    pub fn u64(&self, key: &GUID) -> Option<u64> {
        let mut v = 0u64;
        // SAFETY: GetUINT64 es la posicion 8.
        let hr = unsafe { com_call!(self.0.as_ptr(), 8, fn(*const GUID, *mut u64) -> HRESULT, key, &mut v) };
        (hr >= 0).then_some(v)
    }
    /// Par (alto, bajo) de un UINT64 empaquetado (tamano, razon).
    pub fn pair(&self, key: &GUID) -> Option<(u32, u32)> {
        self.u64(key).map(|v| ((v >> 32) as u32, v as u32))
    }
    pub fn guid(&self, key: &GUID) -> Option<GUID> {
        let mut v = GUID_NULL;
        // SAFETY: GetGUID es la posicion 10.
        let hr = unsafe { com_call!(self.0.as_ptr(), 10, fn(*const GUID, *mut GUID) -> HRESULT, key, &mut v) };
        (hr >= 0).then_some(v)
    }
    /// Copia un blob de como mucho `max` bytes.
    pub fn blob(&self, key: &GUID, max: usize) -> Option<Vec<u8>> {
        let mut size = 0u32;
        // SAFETY: GetBlobSize es la posicion 14.
        let hr = unsafe { com_call!(self.0.as_ptr(), 14, fn(*const GUID, *mut u32) -> HRESULT, key, &mut size) };
        if hr < 0 || size as usize > max {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let mut got = 0u32;
        // SAFETY: GetBlob es la posicion 15; `buf` tiene `size` bytes.
        let hr = unsafe { com_call!(self.0.as_ptr(), 15, fn(*const GUID, *mut u8, u32, *mut u32) -> HRESULT, key, buf.as_mut_ptr(), size, &mut got) };
        (hr >= 0).then(|| {
            buf.truncate(got as usize);
            buf
        })
    }
    pub fn set_u32(&self, key: &GUID, v: u32) -> io::Result<()> {
        // SAFETY: SetUINT32 es la posicion 21.
        hr_check(unsafe { com_call!(self.0.as_ptr(), 21, fn(*const GUID, u32) -> HRESULT, key, v) })
    }
    pub fn set_u64(&self, key: &GUID, v: u64) -> io::Result<()> {
        // SAFETY: SetUINT64 es la posicion 22.
        hr_check(unsafe { com_call!(self.0.as_ptr(), 22, fn(*const GUID, u64) -> HRESULT, key, v) })
    }
    pub fn set_pair(&self, key: &GUID, hi: u32, lo: u32) -> io::Result<()> {
        self.set_u64(key, (u64::from(hi) << 32) | u64::from(lo))
    }
    pub fn set_blob(&self, key: &GUID, v: &[u8]) -> io::Result<()> {
        let len = u32::try_from(v.len()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: SetBlob es la posicion 26 de IMFAttributes; copia `len` bytes de `v`.
        hr_check(unsafe { com_call!(self.0.as_ptr(), 26, fn(*const GUID, *const u8, u32) -> HRESULT, key, v.as_ptr(), len) })
    }
    pub fn set_guid(&self, key: &GUID, v: &GUID) -> io::Result<()> {
        // SAFETY: SetGUID es la posicion 24.
        hr_check(unsafe { com_call!(self.0.as_ptr(), 24, fn(*const GUID, *const GUID) -> HRESULT, key, v) })
    }
}

/// Diagnostico: resultado de cada paso del arranque, para saber cual falla en un proceso aislado.
pub fn startup_steps() -> Vec<(&'static str, String)> {
    let show = |r: io::Result<()>| r.map_or_else(|e| format!("{e}"), |_| "ok".into());
    let mut v = vec![
        ("combase.dll", show(Combase::get().map(|_| ()))),
        ("CoInitializeEx", show(init_thread())),
        ("mfplat.dll", show(Mfplat::get().map(|_| ()))),
        ("mfreadwrite.dll", show(Mfreadwrite::get().map(|_| ()))),
    ];
    if let Ok(api) = Mfplat::get() {
        // SAFETY: mismos valores documentados que en `mf_startup`; solo diagnostico.
        let lite = unsafe { (api.MFStartup)(0x0002_0070, 1) };
        v.push(("MFStartup(LITE)", format!("0x{:08X}", lite as u32)));
    }
    v
}
