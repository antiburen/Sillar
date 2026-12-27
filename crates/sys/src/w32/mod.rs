//! Lo de Win32 de este crate: la base cruda es `sillar-sys-ffi` y aqui quedan las ventanas ([`gui`]) y lo que toma
//! posesion de un HANDLE.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms, dead_code)]

use std::io;
use std::os::windows::io::{FromRawHandle, OwnedHandle};

pub(crate) mod gui;

pub(crate) use sillar_sys_ffi::w32::*;
pub(crate) use sillar_sys_ffi::{dll_api, k32};

/// Toma posesion de un HANDLE devuelto por una funcion que usa NULL como error.
pub(crate) fn owned_or_null(h: HANDLE) -> io::Result<OwnedHandle> {
    if h.is_null() {
        Err(io::Error::last_os_error())
    } else {
        // SAFETY: `h` es un handle valido recien devuelto por el sistema y nadie mas lo posee.
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }
}

/// Igual que [`owned_or_null`] para funciones que usan INVALID_HANDLE_VALUE como error.
pub(crate) fn owned_or_invalid(h: HANDLE) -> io::Result<OwnedHandle> {
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        Err(io::Error::last_os_error())
    } else {
        // SAFETY: `h` es un handle valido recien devuelto por el sistema y nadie mas lo posee.
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }
}
