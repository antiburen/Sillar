//! Lo que el navegador decide y prepara para los scripts de las paginas: si un sitio puede
//! ejecutarlos, la copia de cookies y de `localStorage` con la que empieza cada documento,
//! la zona horaria del usuario y los enlaces que cada sitio puede ver como visitados.
//!
//! - **Zona horaria**: el renderer no puede preguntar a Windows, asi que recibe la tabla de
//!   cambios de hora calculada aqui ([`user_zone`]): con el ICU del sistema, toda la historia de
//!   la zona entre [`ZONE_FROM_MS`] y [`ZONE_TO_MS`]; sin el, las reglas de Windows en
//!   [`ZONE_YEARS`] alrededor del ano en curso. La ultima entrada repite la anterior y marca
//!   el final de lo calculado: despues, `Date` repite las ultimas reglas.
//! - **Enlaces visitados**: el renderer nunca ve el historial. Cada sitio solo recibe los
//!   enlaces que el mismo llevo al usuario a seguir desde sus paginas (particion por sitio de
//!   nivel superior y origen), algo que ya sabe porque vio el clic. No hay nada que medir por
//!   tiempos: un enlace a una pagina que el usuario visito por otro camino no se marca. Vive
//!   en memoria durante la sesion y no se guarda en incognito.

use super::broker::DocContext;
use crate::host::NetContext;
use sillar_net::cookies::{CookieContext, SameSiteContext};
use sillar_protocol::{DocumentId, PageId, StorageOp, StorageResult, ToRenderer, limits};
use sillar_url::Url;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};

/// Anos antes y despues del actual que cubre la tabla de la zona horaria sin ICU.
pub const ZONE_YEARS: i64 = 40;
/// Principio y fin (1800 y 2101, ms UTC) de la tabla que se calcula con ICU.
pub const ZONE_FROM_MS: i64 = -5_364_662_400_000;
pub const ZONE_TO_MS: i64 = 4_133_980_800_000;
/// Enlaces visitados que se recuerdan por particion, y particiones.
const MAX_VISITED: usize = 2000;
const MAX_PARTITIONS: usize = 2000;
const DAY_MS: i64 = 86_400_000;

pub struct ScriptPolicy {
    /// JavaScript activado por defecto.
    pub enabled: bool,
    /// Excepciones por servidor: `true` permite, `false` bloquea.
    pub sites: HashMap<String, bool>,
    pub languages: Vec<String>,
    /// Hay proveedor de claves de acceso: los documentos ven `navigator.credentials`.
    pub passkeys: bool,
    pub(crate) document_pip: bool,
    /// El integrador captura: los documentos ven `navigator.mediaDevices`.
    pub(crate) capture: bool,
    /// El navegador da acceso a los dispositivos del equipo: los documentos ven
    /// `navigator.geolocation`.
    pub(crate) devices: bool,
    /// Admite arrastrar y soltar.
    pub(crate) drag: bool,
    /// Y ademas puede abrirlos: ven `getUserMedia`.
    pub(crate) capture_streams: bool,
    /// El navegador ofrece service workers: los documentos ven `navigator.serviceWorker`.
    pub(crate) service_workers: bool,
    /// Preferencia del sistema; las paginas la ven y el desplazamiento la respeta.
    pub reduced_motion: bool,
    /// «Abrir los PDF en Sillar»: si no, se descargan y las paginas no ven el visor.
    pub pdf_viewer: bool,
    /// La zona del usuario. Calcularla tarda unos 15 ms y lo hace un hilo al arrancar.
    zone: Arc<OnceLock<UserZone>>,
    /// Modo de prueba: la zona (nombre IANA) que se hace pasar por la de Windows.
    pub pretend_zone: Option<String>,
    /// Lo que el usuario cambio en incognito, encima de `sites`. Solo en memoria.
    incognito_sites: HashMap<String, bool>,
    visited: HashMap<(String, String), VecDeque<String>>,
}

impl Default for ScriptPolicy {
    fn default() -> Self {
        let zone = Arc::new(OnceLock::new());
        let cell = zone.clone();
        // Si no se pudiera crear el hilo, la calcula quien la pida.
        let _ = std::thread::Builder::new().name("zona horaria".into()).spawn(move || {
            cell.get_or_init(|| user_zone(unix_ms()));
        });
        ScriptPolicy {
            enabled: true,
            sites: HashMap::new(),
            languages: Vec::new(),
            reduced_motion: sillar_sys::window::prefers_reduced_motion(),
            pdf_viewer: true,
            passkeys: false,
            document_pip: false,
            capture: false,
            devices: false,
            drag: false,
            capture_streams: false,
            service_workers: false,
            zone,
            pretend_zone: None,
            incognito_sites: HashMap::new(),
            visited: HashMap::new(),
        }
    }
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

struct UserZone {
    /// Nombre IANA; vacio si Windows no sabe traducir su zona.
    name: String,
    /// Sus cambios de hora, en segundos al este de UTC, y la marca del final.
    changes: Vec<(i64, i32)>,
    /// [`sillar_sys::time::zone_key`] de cuando se calculo.
    key: String,
}

fn user_zone(now: i64) -> UserZone {
    // Antes de calcular: si cambia a la vez, el aviso siguiente la rehace.
    let key = sillar_sys::time::zone_key();
    let database = sillar_sys::time::ZoneDatabase::open();
    let name = database.as_ref().and_then(|d| d.local_name()).unwrap_or_default();
    let history = database.and_then(|d| zone_history(&d, &name));
    let changes = match history {
        Some(table) => table,
        None => {
            let span = ZONE_YEARS * 366 * DAY_MS;
            let seconds = |t| sillar_sys::time::offsets_at(t).map_or(0, |o| o.total_minutes * 60);
            let mut table = zone_table(now - span, now + span, &seconds);
            table.truncate(limits::MAX_TIME_CHANGES - 1);
            // Antes de la tabla rige el horario estandar, sea cual sea el mes en que empieza.
            if let (Some(first), Ok(o)) = (table.first_mut(), sillar_sys::time::offsets_at(now - span)) {
                first.1 = o.standard_minutes() * 60;
            }
            end_mark(&mut table, now + span);
            table
        }
    };
    UserZone { name, changes, key }
}

/// La ultima entrada repite el desplazamiento de la anterior: hasta `end` esta calculada.
fn end_mark(table: &mut Vec<(i64, i32)>, end: i64) {
    if let Some(&(_, last)) = table.last() {
        table.push((end, last));
    }
}

/// Los cambios de hora de `zone` con su historia (1800 a 2101), en segundos al este de UTC, y la
/// marca del final. `None` si el sistema no tiene esa zona.
pub(crate) fn zone_history(database: &sillar_sys::time::ZoneDatabase, zone: &str) -> Option<Vec<(i64, i32)>> {
    // Un hueco para la marca del final.
    let mut table = database.changes(zone, ZONE_FROM_MS, ZONE_TO_MS, limits::MAX_TIME_CHANGES - 1)?;
    end_mark(&mut table, ZONE_TO_MS);
    Some(table)
}

/// Cambios de desplazamiento entre `from` y `to` (ms UTC), con precision de un minuto.
/// Muestrea cada dia y afina cada cambio por biseccion.
pub fn zone_table(from: i64, to: i64, offset: &dyn Fn(i64) -> i32) -> Vec<(i64, i32)> {
    let mut out = vec![(from, offset(from))];
    let mut t = from;
    while t < to && out.len() < limits::MAX_TIME_CHANGES {
        let next = (t + DAY_MS).min(to);
        let (a, b) = (offset(t), offset(next));
        if a != b {
            let (mut lo, mut hi) = (t, next);
            while hi - lo > 60_000 {
                let mid = lo + (hi - lo) / 2;
                if offset(mid) == a { lo = mid } else { hi = mid }
            }
            // El cambio cae en un minuto exacto.
            out.push((hi - hi.rem_euclid(60_000), b));
        }
        t = next;
    }
    out
}

/// Como se guarda la preferencia de JavaScript entre los permisos del perfil: tipo propio y
/// una clave que no es un origen (`js:*` para el ajuste general, `js:servidor` por sitio).
pub const KIND: u32 = 30;
const PREFIX: &str = "js:";

impl ScriptPolicy {
    /// La de un navegador que ofrece (o no) claves de acceso.
    pub(crate) fn offering_passkeys(passkeys: bool) -> ScriptPolicy {
        ScriptPolicy { passkeys, ..ScriptPolicy::default() }
    }

    /// Lee la preferencia del usuario de los permisos guardados y sus idiomas.
    pub fn load(&mut self, permissions: &[(String, u32)], languages: &[String]) {
        self.enabled = true;
        self.sites.clear();
        self.languages = languages.to_vec();
        self.pdf_viewer = pdf_viewer_enabled(permissions);
        for (key, v) in permissions {
            let Some(host) = key.strip_prefix(PREFIX).filter(|_| v >> 1 == KIND) else { continue };
            if host == "*" {
                self.enabled = v & 1 == 1;
            } else {
                self.sites.insert(host.to_string(), v & 1 == 1);
            }
        }
    }

    /// Cambia el ajuste general y lo anota en los permisos del perfil.
    pub fn set_enabled(&mut self, permissions: &mut Vec<(String, u32)>, enabled: bool) {
        self.enabled = enabled;
        permissions.retain(|(k, _)| k != "js:*");
        if !enabled {
            permissions.push(("js:*".into(), KIND << 1));
        }
    }

    /// Cambia la excepcion de un servidor: si coincide con el ajuste general, se quita.
    pub fn set_site(&mut self, permissions: &mut Vec<(String, u32)>, host: &str, allow: bool) {
        let key = format!("{PREFIX}{host}");
        permissions.retain(|(k, _)| *k != key);
        self.sites.remove(host);
        if allow != self.enabled && !host.is_empty() && host != "*" {
            self.sites.insert(host.to_string(), allow);
            permissions.push((key, (KIND << 1) | u32::from(allow)));
        }
    }

    /// El usuario cambia si el sitio de `url` puede ejecutar scripts. En incognito se recuerda
    /// solo en memoria; si no, en `permissions`, y devuelve `true` (hay que guardar el perfil).
    pub fn toggle_site(&mut self, permissions: &mut Vec<(String, u32)>, url: &Url, incognito: bool) -> bool {
        let allow = !self.allows_in(url, incognito);
        let host = url.host_str().unwrap_or("");
        if !incognito {
            self.set_site(permissions, host, allow);
            return true;
        }
        if !host.is_empty() {
            self.incognito_sites.insert(host.to_string(), allow);
        }
        false
    }

    /// Se cerro la ultima ventana de incognito.
    pub fn forget_incognito(&mut self) {
        self.incognito_sites.clear();
    }

    /// Es una preferencia de JavaScript: sobrevive a "restablecer permisos".
    pub fn is_preference(key: &str) -> bool {
        key.starts_with(PREFIX)
            || key == WEBM_KEY
            || key == GPU_OFF_KEY
            || key == sillar_profile::locale::UI_LANGUAGE_KEY
            || key == crate::local_files::ALL_DISK_KEY
            || key == PDF_DOWNLOAD_KEY
            || key == crate::frames::storage_access::THIRD_PARTY_KEY
            || key == crate::frames::storage_access::CLEAR_ON_EXIT_KEY
    }

    /// "Restablecer permisos": quita los de los sitios y se queda con las preferencias.
    pub fn reset_site_settings(permissions: &mut Vec<(String, u32)>) {
        permissions.retain(|(k, _)| Self::is_preference(k));
    }

    /// Si los documentos de `url` pueden ejecutar scripts en el perfil normal.
    pub fn allows(&self, url: &Url) -> bool {
        self.allows_in(url, false)
    }

    /// [`Self::allows_in`] o, para un documento del disco (que no tiene sitio), el ajuste general.
    pub(crate) fn runs_in(&self, url: &Url, incognito: bool) -> bool {
        url.scheme() == "file" && self.enabled || self.allows_in(url, incognito)
    }

    /// Como [`Self::allows`] en el perfil que sea: incognito hereda lo del normal (como Chrome
    /// con JavaScript) y pone encima lo elegido en el.
    pub fn allows_in(&self, url: &Url, incognito: bool) -> bool {
        if !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        let own = |h: &str| self.incognito_sites.get(h).filter(|_| incognito);
        url.host_str().and_then(|h| own(h).or_else(|| self.sites.get(h)).copied()).unwrap_or(self.enabled)
    }

    /// Vuelve a mirar la zona del sistema. `true` si es otra que la que se venia diciendo: hay
    /// que repetir [`Self::environment`].
    pub fn refresh_zone(&mut self) -> bool {
        let key = match &self.pretend_zone {
            Some(name) => format!("prueba:{name}"),
            None => sillar_sys::time::zone_key(),
        };
        if self.user().key == key {
            return false;
        }
        let zone = match &self.pretend_zone {
            Some(name) => {
                let changes = sillar_sys::time::ZoneDatabase::open().and_then(|d| zone_history(&d, name));
                UserZone { name: name.clone(), changes: changes.unwrap_or_default(), key }
            }
            None => user_zone(unix_ms()),
        };
        self.zone = Arc::new(OnceLock::from(zone));
        true
    }

    fn user(&self) -> &UserZone {
        // Espera al hilo del arranque si aun no hubiera acabado.
        self.zone.get_or_init(|| user_zone(unix_ms()))
    }

    pub fn environment(&self) -> ToRenderer {
        let user = self.user();
        ToRenderer::Environment {
            reduced_motion: self.reduced_motion,
            time_zone: user.changes.clone(),
            zone: user.name.clone(),
            languages: self.languages.iter().take(32).cloned().collect(),
            pdf_viewer: self.pdf_viewer,
        }
    }

    /// Anota que un documento llevo al usuario a `url`.
    pub fn visited(&mut self, from: &DocContext, url: &Url) {
        // Todos los opacos (documentos del disco, `data:`) se escriben igual: no comparten enlaces.
        if from.origin.is_opaque() || url.as_str().len() > limits::MAX_VISITED_URL {
            return;
        }
        let key = (from.top_site.serialize(), from.origin.serialize());
        if self.visited.len() >= MAX_PARTITIONS && !self.visited.contains_key(&key) {
            return;
        }
        let list = self.visited.entry(key).or_default();
        if !list.iter().any(|u| u == url.as_str()) {
            if list.len() >= MAX_VISITED {
                list.pop_front();
            }
            list.push_back(url.as_str().to_string());
        }
    }

    /// Olvida los enlaces visitados (al borrar datos de navegacion).
    pub fn clear_visited(&mut self) {
        self.visited.clear();
    }

    /// Mensaje que precede al documento `doc` de `page`.
    pub fn context(&self, page: PageId, doc: DocumentId, ctx: &DocContext, net: &NetContext, referrer: String, history_length: u32) -> ToRenderer {
        let allows = |u: &Url| self.allows_in(u, net.incognito);
        // El `about:` que escribio un documento del disco no tiene URL de red: manda el ajuste general.
        let written = ctx.url.scheme() == "about" && ctx.local.is_some() && self.enabled;
        let enabled = self.runs_in(&ctx.url, net.incognito) || ctx.url.scheme() == "about" && ctx.network_url().is_some_and(|u| allows(&u)) || written;
        let opaque = ctx.origin.is_opaque();
        // Aislado sin `allow-scripts` el documento no ejecuta ninguno; con `allow-same-origin` tiene
        // ventana igualmente (sin ejecutar, lo ve el renderer en el `sandbox`), porque los de su
        // origen llegan a su documento.
        let enabled = enabled
            && (sillar_protocol::sandbox::allows(ctx.sandbox, sillar_protocol::sandbox::SCRIPTS)
                || !opaque && sillar_protocol::sandbox::allows(ctx.sandbox, sillar_protocol::sandbox::SAME_ORIGIN));
        let (mut cookies, mut local, mut visited) = (String::new(), Vec::new(), Vec::new());
        // El usuario bloqueo las cookies y datos de este origen: el documento no ve ninguno.
        let data_blocked =
            ctx.network_url().and_then(|u| u.host_str().and_then(|h| net.client.cookies().site_rule(h))) == Some(sillar_net::cookies::SiteRule::Block);
        if let Some(url) = ctx.network_url().filter(|_| enabled && !data_blocked) {
            let c = CookieContext { url: &url, top_level_site: &ctx.top_site, same_site: SameSiteContext::SameSite, http_api: false, storage_access: false };
            cookies = net.client.cookies().cookie_header(&c).unwrap_or_default();
            if cookies.len() > limits::MAX_COOKIE_STRING {
                cookies.clear();
            }
        }
        // Uno del disco no usa la red y si guarda.
        if let Some(origin) = ctx.store_origin().filter(|_| enabled && !data_blocked) {
            let partition = crate::frames::storage_access::storage_partition(ctx, net);
            if let StorageResult::Keys { keys } = net.storage.apply(&partition, &origin, &StorageOp::Keys {}) {
                let mut bytes = 0;
                for key in keys {
                    let StorageResult::Value { value: Some(value) } = net.storage.apply(&partition, &origin, &StorageOp::Get { key: key.clone() }) else {
                        continue;
                    };
                    bytes += key.len() + value.len();
                    if bytes > limits::MAX_STORAGE_ITEM {
                        break;
                    }
                    local.push((key, value));
                }
            }
        }
        if !net.incognito
            && let Some(list) = self.visited.get(&(ctx.top_site.serialize(), ctx.origin.serialize()))
        {
            visited = list.iter().cloned().collect();
        }
        ToRenderer::ScriptContext {
            page,
            doc,
            history: Default::default(),
            enabled,
            cookies_allowed: enabled && !opaque && !data_blocked,
            data_blocked,
            cookies,
            local,
            session: Default::default(),
            visited,
            referrer,
            history_length: history_length.max(1),
            time_origin_ms: unix_ms(),
            navigation: Box::new(crate::timing::no_timing()),
            navigation_kind: 0,
            redirects: 0,
            // Lo pone quien carga el documento (ver `Processes::page_permissions`).
            permissions: 0,
            cross_origin_isolated: ctx.isolation.capability(&ctx.policy),
            features: ctx.features()
                | if self.passkeys { sillar_protocol::frame_features::CREDENTIALS } else { 0 }
                | if self.document_pip { sillar_protocol::frame_features::DOCUMENT_PIP } else { 0 }
                | if self.capture { sillar_protocol::frame_features::CAPTURE } else { 0 }
                | if self.devices { sillar_protocol::frame_features::DEVICES } else { 0 }
                | if self.drag { sillar_protocol::frame_features::DRAG } else { 0 }
                | if self.capture_streams { sillar_protocol::frame_features::CAPTURE_STREAMS } else { 0 }
                | if self.service_workers { sillar_protocol::frame_features::SERVICE_WORKERS } else { 0 },
            // Lo pone quien conoce el arbol de la pestana (`Processes::set_agent`).
            agent: 0,
            sandbox: ctx.sandbox,
            // Los pone quien carga un `about:blank` heredado.
            inherited_origin: String::new(),
            inherited_base: String::new(),
        }
    }
}

/// Clave, entre los permisos del perfil, del ajuste que permite el video WebM con un
/// aislamiento menor. Solo cuenta si esta y vale 1.
pub const WEBM_KEY: &str = "medios:webm";

pub fn webm_allowed(permissions: &[(String, u32)]) -> bool {
    permissions.iter().any(|(k, v)| k == WEBM_KEY && *v == 1)
}

/// Clave del ajuste de aceleracion por hardware. Activado por defecto: la clave solo aparece
/// (con valor 1) cuando el usuario lo apaga.
pub const GPU_OFF_KEY: &str = "sistema:sin-gpu";

pub fn gpu_enabled(permissions: &[(String, u32)]) -> bool {
    !permissions.iter().any(|(k, v)| k == GPU_OFF_KEY && *v == 1)
}

pub fn set_gpu_enabled(permissions: &mut Vec<(String, u32)>, on: bool) {
    permissions.retain(|(k, _)| k != GPU_OFF_KEY);
    if !on {
        permissions.push((GPU_OFF_KEY.into(), 1));
    }
}

/// Clave del ajuste «Abrir los PDF en Sillar». Activado por defecto: la clave solo aparece (con
/// valor 1) cuando el usuario prefiere descargarlos.
pub const PDF_DOWNLOAD_KEY: &str = "pdf:descargar";

pub fn pdf_viewer_enabled(permissions: &[(String, u32)]) -> bool {
    !permissions.iter().any(|(k, v)| k == PDF_DOWNLOAD_KEY && *v == 1)
}

pub fn set_pdf_viewer(permissions: &mut Vec<(String, u32)>, on: bool) {
    permissions.retain(|(k, _)| k != PDF_DOWNLOAD_KEY);
    if !on {
        permissions.push((PDF_DOWNLOAD_KEY.into(), 1));
    }
}

pub fn set_webm_allowed(permissions: &mut Vec<(String, u32)>, on: bool) {
    permissions.retain(|(k, _)| k != WEBM_KEY);
    if on {
        permissions.push((WEBM_KEY.into(), 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Europa central: +60, y +120 entre el ultimo domingo de marzo y el de octubre de 2024.
    fn cet(t: i64) -> i32 {
        if (1_711_846_800_000..1_729_990_800_000).contains(&t) { 120 } else { 60 }
    }

    #[test]
    fn zone_table_finds_changes_to_the_minute() {
        let t = zone_table(1_704_067_200_000, 1_735_689_600_000, &cet);
        assert_eq!(t, [(1_704_067_200_000, 60), (1_711_846_800_000, 120), (1_729_990_800_000, 60)]);
        assert_eq!(zone_table(0, 10 * DAY_MS, &|_| -300), [(0, -300)]);
        // Una zona que cambia sin parar no desborda la tabla.
        assert!(zone_table(0, 4000 * DAY_MS, &|t| ((t / DAY_MS) % 2) as i32).len() <= limits::MAX_TIME_CHANGES);
    }

    #[test]
    fn the_real_zone_table_is_small_and_valid() {
        let p = ScriptPolicy::default();
        let env = p.environment();
        assert!(env.validate().is_ok());
        let ToRenderer::Environment { time_zone, .. } = env else { panic!("otro mensaje") };
        assert!(!time_zone.is_empty() && time_zone.len() <= limits::MAX_TIME_CHANGES);
        // Acaba en la marca del final, y el ano 2080 aun tiene horario propio.
        let [.., before, last] = time_zone[..] else { panic!("tabla sin marca") };
        assert_eq!(before.1, last.1);
        assert!(last.0 > 3_471_292_800_000, "{}", last.0);
    }

    #[test]
    fn pdf_viewer_setting_is_on_by_default_and_saved() {
        let mut p = ScriptPolicy::default();
        let mut saved = Vec::new();
        p.load(&saved, &[]);
        assert!(p.pdf_viewer && pdf_viewer_enabled(&saved));
        set_pdf_viewer(&mut saved, false);
        p.load(&saved, &[]);
        assert!(!p.pdf_viewer);
        assert!(matches!(p.environment(), ToRenderer::Environment { pdf_viewer: false, .. }));
        // Es una preferencia: sobrevive a «restablecer permisos».
        assert!(ScriptPolicy::is_preference(PDF_DOWNLOAD_KEY));
        set_pdf_viewer(&mut saved, true);
        assert!(saved.is_empty());
    }

    #[test]
    fn script_policy_by_site() {
        let mut p = ScriptPolicy::default();
        let mut saved = Vec::new();
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(p.allows(&u("https://a.example/")));
        assert!(!p.allows(&u("file:///c:/x.html")));
        p.set_site(&mut saved, "a.example", false);
        assert!(!p.allows(&u("https://a.example/x")) && p.allows(&u("https://b.example/")));
        p.set_enabled(&mut saved, false);
        p.set_site(&mut saved, "b.example", true);
        assert!(p.allows(&u("https://b.example/")) && !p.allows(&u("https://c.example/")));
        // Lo guardado reproduce la politica al arrancar.
        let mut q = ScriptPolicy::default();
        q.load(&saved, &["es".into()]);
        assert!(!q.enabled && q.sites.get("b.example") == Some(&true) && q.sites.get("a.example") == Some(&false));
        // Una excepcion igual al ajuste general sobra.
        q.set_site(&mut saved, "a.example", false);
        assert!(!q.sites.contains_key("a.example") && saved.iter().all(|(k, _)| k != "js:a.example"));
        assert!(saved.iter().all(|(k, _)| ScriptPolicy::is_preference(k)));
    }

    /// Restablecer los permisos de los sitios no cambia el idioma de la interfaz.
    #[test]
    fn reset_keeps_the_interface_language() {
        use sillar_profile::locale::{UI_LANGUAGE_EN, set_ui_language, ui_language};
        let mut saved = vec![("camara:https://a.example".to_string(), 1)];
        set_ui_language(&mut saved, UI_LANGUAGE_EN);
        ScriptPolicy::default().set_site(&mut saved, "b.example", false);
        ScriptPolicy::reset_site_settings(&mut saved);
        assert_eq!(ui_language(&saved), UI_LANGUAGE_EN);
        assert!(saved.iter().all(|(k, _)| k != "camara:https://a.example"), "{saved:?}");
        assert!(saved.iter().any(|(k, _)| k == "js:b.example"), "la preferencia de JavaScript se queda");
    }

    #[test]
    fn visited_links_are_partitioned() {
        let mut p = ScriptPolicy::default();
        let ctx = |s: &str| {
            let url = Url::parse(s).unwrap();
            DocContext {
                top_site: sillar_url::Site::from_url(&url),
                top_origin: url.origin(),
                origin: url.origin(),
                address_space: sillar_net::AddressSpace::Public,
                url,
                isolation: Default::default(),
                policy: Default::default(),
                sandbox: 0,
                local: None,
                top_file: None,
            }
        };
        let (a, b) = (ctx("https://a.example/"), ctx("https://b.example/"));
        p.visited(&a, &Url::parse("https://destino.example/x").unwrap());
        let key = |c: &DocContext| (c.top_site.serialize(), c.origin.serialize());
        assert_eq!(p.visited.get(&key(&a)).map(VecDeque::len), Some(1));
        // Otro sitio no se entera de que el usuario estuvo alli.
        assert!(!p.visited.contains_key(&key(&b)));
        for i in 0..MAX_VISITED + 10 {
            p.visited(&a, &Url::parse(&format!("https://destino.example/{i}")).unwrap());
        }
        assert_eq!(p.visited[&key(&a)].len(), MAX_VISITED);
        p.clear_visited();
        assert!(p.visited.is_empty());
    }
}
