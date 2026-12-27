//! El `IStream` al que sintetiza SAPI: guarda las muestras hasta que se recogen y frena al que
//! escribe cuando ya hay bastante, para que una frase larga no ocupe memoria sin limite.

use sillar_sys_ffi::com::{E_ABORT, E_NOINTERFACE, E_NOTIMPL, E_POINTER, GUID, IID_IUNKNOWN, S_OK, guid};
use sillar_sys_ffi::w32::HRESULT;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

const STG_E_INVALIDFUNCTION: HRESULT = 0x8003_0001_u32 as i32;

const IID_SEQUENTIAL_STREAM: GUID = guid(0x0c73_3a30, 0x2a1c, 0x11ce, [0xad, 0xe5, 0x00, 0xaa, 0x00, 0x44, 0x77, 0x3d]);
const IID_STREAM: GUID = guid(0x0000_000c, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
/// Marca de los objetos que se llaman desde cualquier apartamento sin intermediarios.
const IID_AGILE: GUID = guid(0x94ea_2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);

#[derive(Default)]
struct State {
    data: VecDeque<u8>,
    /// Bytes escritos desde el principio: la posicion del flujo.
    written: u64,
    cancelled: bool,
}

pub(super) struct Pcm {
    state: Mutex<State>,
    room: Condvar,
    /// Con mas que esto sin recoger, quien escribe espera.
    limit: usize,
}

impl Pcm {
    pub(super) fn new(limit: usize) -> Arc<Pcm> {
        Arc::new(Pcm { state: Mutex::default(), room: Condvar::new(), limit })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self, bytes: &[u8]) -> bool {
        let mut state = self.lock();
        if state.cancelled {
            return false;
        }
        state.data.extend(bytes);
        state.written += bytes.len() as u64;
        while state.data.len() > self.limit && !state.cancelled {
            state = self.room.wait(state).unwrap_or_else(|p| p.into_inner());
        }
        !state.cancelled
    }

    /// Saca hasta `samples` muestras de 16 bits.
    pub(super) fn take(&self, samples: usize) -> Vec<i16> {
        let mut state = self.lock();
        let n = (state.data.len() / 2).min(samples);
        let out = state.data.drain(..n * 2).collect::<Vec<u8>>();
        drop(state);
        self.room.notify_all();
        out.as_chunks::<2>().0.iter().map(|&b| i16::from_le_bytes(b)).collect()
    }

    /// Si no queda ninguna muestra por recoger.
    pub(super) fn is_empty(&self) -> bool {
        self.lock().data.len() < 2
    }

    /// Nadie va a recoger mas: quien escribe recibe un error y deja de esperar.
    pub(super) fn cancel(&self) {
        let mut state = self.lock();
        state.cancelled = true;
        state.data.clear();
        drop(state);
        self.room.notify_all();
    }
}

/// Las posiciones de `IStream`, tras `IUnknown`.
#[repr(C)]
struct Vtbl {
    query: unsafe extern "system" fn(*mut Stream, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut Stream) -> u32,
    release: unsafe extern "system" fn(*mut Stream) -> u32,
    read: unsafe extern "system" fn(*mut Stream, *mut c_void, u32, *mut u32) -> HRESULT,
    write: unsafe extern "system" fn(*mut Stream, *const c_void, u32, *mut u32) -> HRESULT,
    seek: unsafe extern "system" fn(*mut Stream, i64, u32, *mut u64) -> HRESULT,
    set_size: unsafe extern "system" fn(*mut Stream, u64) -> HRESULT,
    copy_to: unsafe extern "system" fn(*mut Stream, *mut c_void, u64, *mut u64, *mut u64) -> HRESULT,
    commit: unsafe extern "system" fn(*mut Stream, u32) -> HRESULT,
    revert: unsafe extern "system" fn(*mut Stream) -> HRESULT,
    lock_region: unsafe extern "system" fn(*mut Stream, u64, u64, u32) -> HRESULT,
    unlock_region: unsafe extern "system" fn(*mut Stream, u64, u64, u32) -> HRESULT,
    stat: unsafe extern "system" fn(*mut Stream, *mut Stat, u32) -> HRESULT,
    clone: unsafe extern "system" fn(*mut Stream, *mut *mut c_void) -> HRESULT,
}

/// `STATSTG`.
#[repr(C)]
struct Stat {
    name: *mut u16,
    kind: u32,
    size: u64,
    times: [u64; 3],
    mode: u32,
    locks: u32,
    class: [u8; 16],
    state_bits: u32,
    reserved: u32,
}

#[repr(C)]
struct Stream {
    vtbl: &'static Vtbl,
    refs: AtomicU32,
    pcm: Arc<Pcm>,
}

static VTBL: Vtbl =
    Vtbl { query, add_ref, release, read, write, seek, set_size, copy_to, commit, revert, lock_region, unlock_region: lock_region, stat, clone };

/// Un `IStream` que escribe en `pcm`, con una referencia que es de quien lo pide.
pub(super) fn stream(pcm: Arc<Pcm>) -> *mut c_void {
    Box::into_raw(Box::new(Stream { vtbl: &VTBL, refs: AtomicU32::new(1), pcm })).cast()
}

unsafe extern "system" fn query(this: *mut Stream, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: punteros no nulos que COM garantiza validos durante la llamada, y `this` es un
    // `Stream` vivo (quien llama tiene una referencia).
    unsafe {
        if [IID_IUNKNOWN, IID_SEQUENTIAL_STREAM, IID_STREAM, IID_AGILE].contains(&*iid) {
            add_ref(this);
            *out = this.cast();
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn add_ref(this: *mut Stream) -> u32 {
    // SAFETY: `this` es un `Stream` vivo (quien llama tiene una referencia).
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release(this: *mut Stream) -> u32 {
    // SAFETY: como en `add_ref`.
    let left = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1 };
    if left == 0 {
        // SAFETY: era la ultima referencia del `Box` de `stream`.
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

unsafe extern "system" fn read(_: *mut Stream, _: *mut c_void, _: u32, _: *mut u32) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn write(this: *mut Stream, data: *const c_void, len: u32, written: *mut u32) -> HRESULT {
    if data.is_null() && len > 0 {
        return E_POINTER;
    }
    // SAFETY: `this` esta vivo y `data` tiene `len` bytes durante la llamada.
    let (pcm, bytes) = unsafe { (&(*this).pcm, if len == 0 { &[] } else { std::slice::from_raw_parts(data.cast::<u8>(), len as usize) }) };
    let kept = pcm.write(bytes);
    if !written.is_null() {
        // SAFETY: si no es nulo, recibe los bytes escritos.
        unsafe { *written = if kept { len } else { 0 } };
    }
    if kept { S_OK } else { E_ABORT }
}

unsafe extern "system" fn seek(this: *mut Stream, to: i64, origin: u32, position: *mut u64) -> HRESULT {
    // SAFETY: `this` esta vivo.
    let written = unsafe { (*this).pcm.lock().written };
    // No se vuelve atras: solo se admite preguntar la posicion (o ir a donde ya esta).
    let target = match origin {
        0 => u64::try_from(to).ok(),
        1 | 2 => written.checked_add_signed(to),
        _ => None,
    };
    if target != Some(written) {
        return STG_E_INVALIDFUNCTION;
    }
    if !position.is_null() {
        // SAFETY: si no es nulo, recibe la posicion.
        unsafe { *position = written };
    }
    S_OK
}

unsafe extern "system" fn set_size(_: *mut Stream, _: u64) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn copy_to(_: *mut Stream, _: *mut c_void, _: u64, _: *mut u64, _: *mut u64) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn commit(_: *mut Stream, _: u32) -> HRESULT {
    S_OK
}

unsafe extern "system" fn revert(_: *mut Stream) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn lock_region(_: *mut Stream, _: u64, _: u64, _: u32) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn stat(this: *mut Stream, out: *mut Stat, _: u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: `this` esta vivo y `out` es un `STATSTG` que rellenar (sin nombre).
    unsafe {
        let size = (*this).pcm.lock().written;
        out.write(Stat { name: std::ptr::null_mut(), kind: 2, size, times: [0; 3], mode: 0, locks: 0, class: [0; 16], state_bits: 0, reserved: 0 });
    }
    S_OK
}

unsafe extern "system" fn clone(_: *mut Stream, _: *mut *mut c_void) -> HRESULT {
    E_NOTIMPL
}

const _: () = assert!(size_of::<Stat>() == 80);
