//! La parte de zonas horarias del ICU de Windows (`icu.dll`, desde Windows 10 1903): el nombre
//! IANA que corresponde a una zona de Windows. Se carga al usarse por primera vez; sin ella, quien
//! llama sigue con lo que dicen las funciones de Windows.

use crate::w32::dll_api;

dll_api! { struct Icu from "icu.dll" {
    fn ucal_getTimeZoneIDForWindowsID(windows: *const u16, len: i32, region: *const u8, id: *mut u16, capacity: i32, status: *mut i32) -> i32;
}}

/// Nombre IANA mas largo que se admite.
const MAX_ID: usize = 64;

/// El nombre IANA, segun la tabla de CLDR que trae Windows, de la zona de Windows `windows` para
/// un usuario de `region` (dos letras; si no lo es o la tabla no la distingue, la general).
pub(super) fn zone_for_windows(windows: &str, region: &str) -> Option<String> {
    let icu = Icu::get().ok()?;
    let windows: Vec<u16> = windows.encode_utf16().collect();
    let len = i32::try_from(windows.len()).ok().filter(|n| (1..128).contains(n))?;
    let mut iso = [0u8; 3];
    let known = region.len() == 2 && region.bytes().all(|b| b.is_ascii_alphabetic());
    if known {
        iso[..2].copy_from_slice(region.as_bytes());
        iso.make_ascii_uppercase();
    }
    let region = if known { iso.as_ptr() } else { std::ptr::null() };
    let mut id = [0u16; MAX_ID];
    let mut status = 0;
    // SAFETY: `windows` tiene `len` unidades, `region` es NULL o una cadena terminada en NUL, `id`
    // tiene `MAX_ID` unidades y `status` empieza a cero, como pide ICU.
    let n = unsafe { (icu.ucal_getTimeZoneIDForWindowsID)(windows.as_ptr(), len, region, id.as_mut_ptr(), MAX_ID as i32, &mut status) };
    let n = usize::try_from(n).ok().filter(|n| status <= 0 && (1..MAX_ID).contains(n))?;
    String::from_utf16(&id[..n]).ok()
}
