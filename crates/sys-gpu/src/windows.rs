//! Direct3D 11, DXGI y DirectComposition. Las bibliotecas se cargan bajo demanda desde System32.
//! `d3d11.dll`, `dxgi.dll` y `d3dcompiler_47.dll` no exigen win32k para lo que se usa aqui (lo
//! comprueba la prueba de sandbox); `dcomp.dll` si, y solo la carga quien presenta.

pub use crate::compose::{Compositor, VideoTexture, gl_layer_usable};
pub use crate::d3d::{Device, Program, SharedTexture, Texture, compile, receive_shared_handle};
pub use crate::present::{Presenter, SurfaceProducer, SurfaceView, composition_device};
pub use crate::refuse::refuse_library_load;
pub use crate::vdec::HwDecoder;

use crate::d3d;
use std::os::windows::io::AsHandle;

/// Pone sobre el area cliente de `window` la superficie que el proceso de GPU `owner` creo y
/// nombra con `value` (ver [`receive_shared_handle`]).
pub fn surface_view(window: &sillar_sys::window::Window, owner: &impl AsHandle, value: u64) -> std::io::Result<SurfaceView> {
    receive_shared_handle(owner.as_handle(), value).and_then(|h| SurfaceView::new(window, h.as_handle()))
}

/// Diagnostico: carga de cada biblioteca, para saber cual falla en un proceso aislado.
pub fn library_steps() -> Vec<(&'static str, String)> {
    let show = |r: std::io::Result<()>| r.map_or_else(|e| e.to_string(), |_| "ok".into());
    vec![
        ("d3d11.dll", show(d3d::D3d11::get().map(|_| ()))),
        ("dxgi.dll", show(sillar_sys_ffi::w32::load_system_library("dxgi.dll").map(|_| ()))),
        ("d3dcompiler_47.dll", show(d3d::D3dCompiler::get().map(|_| ()))),
    ]
}

/// Toma posesion de un HANDLE que el sistema acaba de crear para este crate (NULL es un error). Del crate: nadie mas
/// puede pedir que un puntero cualquiera se tome por un handle propio.
pub(crate) fn owned_or_null(h: sillar_sys_ffi::w32::HANDLE) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    if h.is_null() {
        Err(std::io::Error::last_os_error())
    } else {
        // SAFETY: `h` es un handle valido recien devuelto por el sistema y nadie mas lo posee.
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }
}
