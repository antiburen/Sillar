//! La parte de zonas horarias del ICU de Windows (`icu.dll`, desde Windows 10 1903): el nombre
//! IANA que corresponde a una zona de Windows y los cambios de desplazamiento de una zona IANA,
//! con toda su historia. Se carga para preguntar y se suelta despues; sin ella, quien llama
//! sigue con lo que dicen las funciones de Windows.

use crate::w32::dll_api;
use sillar_sys_ffi::SystemLibrary;
use std::ffi::c_void;

dll_api! { struct Api {
    fn ucal_open(zone: *const u16, len: i32, locale: *const u8, calendar: i32, status: *mut i32) -> *mut c_void;
    fn ucal_close(calendar: *mut c_void);
    fn ucal_setMillis(calendar: *mut c_void, millis: f64, status: *mut i32);
    fn ucal_get(calendar: *const c_void, field: i32, status: *mut i32) -> i32;
    fn ucal_getCanonicalTimeZoneID(zone: *const u16, len: i32, result: *mut u16, capacity: i32, system: *mut i8, status: *mut i32) -> i32;
    fn ucal_getTimeZoneTransitionDate(calendar: *const c_void, kind: i32, transition: *mut f64, status: *mut i32) -> i8;
    fn ucal_getTimeZoneIDForWindowsID(windows: *const u16, len: i32, region: *const u8, id: *mut u16, capacity: i32, status: *mut i32) -> i32;
}}

/// `icu.dll` cargada; al soltarla se descarga.
pub(super) struct Icu {
    api: Api,
    module: SystemLibrary,
}

impl Icu {
    pub(super) fn load() -> Option<Icu> {
        let module = SystemLibrary::load("icu.dll").ok()?;
        match Api::load_from(&module) {
            Ok(api) => Some(Icu { api, module }),
            Err(_) => {
                // SAFETY: no ha salido ninguna direccion de aqui.
                unsafe { module.unload() };
                None
            }
        }
    }
}

impl Drop for Icu {
    fn drop(&mut self) {
        // SAFETY: las direcciones solo estan en `api`, que muere aqui, y lo que ICU entrega (los
        // calendarios) toma prestado `self`: no queda ninguno.
        unsafe { self.module.unload() };
    }
}

/// Nombre IANA mas largo que se admite.
const MAX_ID: usize = 64;

/// El nombre IANA, segun la tabla de CLDR que trae Windows, de la zona de Windows `windows` para
/// un usuario de `region` (dos letras; si no lo es o la tabla no la distingue, la general).
pub(super) fn zone_for_windows(icu: &Icu, windows: &str, region: &str) -> Option<String> {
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
    let n = unsafe { (icu.api.ucal_getTimeZoneIDForWindowsID)(windows.as_ptr(), len, region, id.as_mut_ptr(), MAX_ID as i32, &mut status) };
    let n = usize::try_from(n).ok().filter(|n| status <= 0 && (1..MAX_ID).contains(n))?;
    String::from_utf16(&id[..n]).ok()
}

/// Si `zone` es una zona de la base de ICU (no una que se invente con `GMT+05:00`, ni una que no
/// conozca, que al abrirla seria UTC).
fn is_system_zone(icu: &Icu, zone: &str) -> bool {
    let id: Vec<u16> = zone.encode_utf16().collect();
    // ICU lee hasta el primer nulo: un nombre que lo lleva pasaria por el de su principio.
    let Some(len) = i32::try_from(id.len()).ok().filter(|n| (1..=MAX_ID as i32).contains(n) && !id.contains(&0)) else { return false };
    let mut canonical = [0u16; MAX_ID];
    let (mut system, mut status) = (0, 0);
    // SAFETY: `id` tiene `len` unidades, `canonical` tiene `MAX_ID`, y `system` y `status` son
    // escribibles; `status` empieza a cero.
    unsafe { (icu.api.ucal_getCanonicalTimeZoneID)(id.as_ptr(), len, canonical.as_mut_ptr(), MAX_ID as i32, &mut system, &mut status) };
    status <= 0 && system != 0
}

/// Un calendario de ICU abierto en una zona.
struct Calendar<'a> {
    icu: &'a Api,
    raw: *mut c_void,
}

impl<'a> Calendar<'a> {
    fn open(library: &'a Icu, zone: &str) -> Option<Calendar<'a>> {
        let icu = &library.api;
        let id: Vec<u16> = zone.encode_utf16().collect();
        let len = i32::try_from(id.len()).ok().filter(|n| (1..=MAX_ID as i32).contains(n))?;
        let mut status = 0;
        // SAFETY: `id` tiene `len` unidades, sin idioma (NULL) y `status` empieza a cero.
        let raw = unsafe { (icu.ucal_open)(id.as_ptr(), len, std::ptr::null(), 0, &mut status) };
        // Se posee antes de mirar el estado: asi se cierra tambien si lo devuelve con un error.
        let calendar = (!raw.is_null()).then_some(Calendar { icu, raw })?;
        (status <= 0).then_some(calendar)
    }

    /// Segundos al este de UTC en el instante `ms`, horario de verano incluido.
    fn offset_at(&self, ms: f64) -> Option<i32> {
        /// `UCAL_ZONE_OFFSET` y `UCAL_DST_OFFSET`.
        const FIELDS: [i32; 2] = [15, 16];
        let mut status = 0;
        // SAFETY: `raw` es un calendario abierto mientras viva `self`.
        unsafe { (self.icu.ucal_setMillis)(self.raw, ms, &mut status) };
        // SAFETY: igual; los campos existen en todo calendario.
        let [zone, daylight] = FIELDS.map(|f| unsafe { (self.icu.ucal_get)(self.raw, f, &mut status) });
        (status <= 0).then_some(zone.saturating_add(daylight) / 1000)
    }

    /// El primer cambio posterior al instante que dejo [`Self::offset_at`].
    fn next_change(&self) -> Option<f64> {
        const NEXT: i32 = 0;
        let (mut at, mut status) = (0.0, 0);
        // SAFETY: `raw` es un calendario abierto; `at` y `status` son escribibles.
        let found = unsafe { (self.icu.ucal_getTimeZoneTransitionDate)(self.raw, NEXT, &mut at, &mut status) };
        (found != 0 && status <= 0).then_some(at)
    }
}

impl Drop for Calendar<'_> {
    fn drop(&mut self) {
        // SAFETY: `raw` se abrio con `ucal_open` y solo se cierra aqui.
        unsafe { (self.icu.ucal_close)(self.raw) };
    }
}

/// Los cambios de la zona IANA `zone` entre `from_ms` y `to_ms` (UTC): desde cada instante rigen
/// esos segundos al este de UTC. El primero es `from_ms`; como mucho `max` entradas. `None` si
/// ICU no tiene esa zona.
pub(super) fn zone_changes(icu: &Icu, zone: &str, from_ms: i64, to_ms: i64, max: usize) -> Option<Vec<(i64, i32)>> {
    let calendar = is_system_zone(icu, zone).then(|| Calendar::open(icu, zone)).flatten()?;
    let mut t = from_ms as f64;
    let mut current = calendar.offset_at(t)?;
    let mut out = vec![(from_ms, current)];
    // Hay cambios que solo mueven la abreviatura o el reparto con el verano: no cuentan.
    for _ in 0..max.saturating_mul(4) {
        let Some(next) = calendar.next_change().filter(|n| *n > t && *n < to_ms as f64) else { break };
        t = next;
        let offset = calendar.offset_at(t)?;
        if offset != current && out.len() < max {
            current = offset;
            out.push((t as i64, offset));
        }
    }
    Some(out)
}
