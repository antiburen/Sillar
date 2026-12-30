//! Enganches del nucleo hacia las areas que pueden vivir en su propio crate: CSSOM, WebGL, lienzo 2D, IndexedDB, Cache
//! Storage, medios y MSE, WebCrypto, los scripts y workers y las interfaces de `Window`. El nucleo no nombra sus
//! modulos ni sus tipos; los llama por esta tabla, que la ventana rellena una sola vez (la primera que se crea; las
//! siguientes ya la encuentran puesta) y que despues no cambia. Son punteros a funciones de Rust: nada de esto es
//! accesible desde JavaScript.

use crate::bind::{Cls, Reg};
use crate::cx::{Cx, Res, State};
use crate::obj::ObjData;
use sillar_dom::{Document, NodeId};
use sillar_idb::tlv::{Item, Stream};
use sillar_js::Rooted;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_host::host::RequestId;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// Como [`Register`], y devuelve la clase de cada etiqueta.
pub(crate) type ElementsRegister = fn(&Rc<Cx>, &mut Runtime, &mut Reg) -> Res<std::collections::HashMap<&'static str, sillar_js::ClassId>>;

/// Registro de clases de un area, en el punto del registro general donde estaba.
pub(crate) type Register = fn(&Rc<Cx>, &mut Runtime, &mut Reg) -> Res<()>;

/// Enganches de formularios (`sillar-webapi-forms`), dialogos y popover (`sillar-webapi-dialogs`).
#[derive(Clone, Copy)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Forms {
    /// Sus clases y los constructores con nombre (`Option`, `Image`, `Audio`).
    pub register: Register,
    pub install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// Lo que anaden a los elementos: popover a `HTMLElement` y a los botones que lo abren,
    /// `click()`, `img`, `dialog` y `details`, y los controles.
    pub popover_members: fn(Cls) -> Cls,
    pub click: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub image_members: fn(Cls) -> Cls,
    pub dialog_members: fn(&str, Cls) -> Cls,
    pub invoker_members: fn(Cls) -> Cls,
    pub control_members: fn(&str, Cls) -> Cls,
    /// `RadioNodeList.value` y lo que escribe en `HTMLOptionsCollection`.
    pub set_checked: fn(&Cx, &mut Runtime, NodeId, bool) -> Res<()>,
    pub set_length: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub selected_index: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub set_selected_index: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub add_option: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub remove_option: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub set_option: fn(&Cx, &mut Runtime, u64, u32, Value) -> Result<bool, Value>,
    /// La lista de entradas de un envio, con su evento `formdata`; y sus pares como texto.
    pub entries: fn(&Cx, &mut Runtime, NodeId, Option<NodeId>, &str) -> Res<Option<Vec<(String, crate::forms::Entry)>>>,
    pub entry_texts: fn(&Cx, NodeId, Option<NodeId>) -> Vec<(String, String)>,
    /// Pone al dia lo que el motor sabe de los controles que un script cambio.
    pub sync_controls: fn(&Cx),
    /// El estado de un control para los selectores (`:checked`, `:invalid`...).
    pub state_flags: fn(&Cx, &Document, &State, NodeId) -> u32,
    /// `:invalid`, aparte: solo cuando un selector lo pide, con lo ya visto en la consulta.
    pub invalid: fn(&Cx, &Document, &State, NodeId, &mut crate::forms::ValiditySeen) -> bool,
    /// La activacion de un `click` del usuario; el cierre ligero y por Escape de popovers.
    pub dispatch_click: fn(&Cx, &mut Runtime, NodeId, Value, Value, u64) -> Res<bool>,
    pub light_dismiss: fn(&Cx, &mut Runtime, &str, Option<NodeId>, Option<(f64, f64)>) -> Res<()>,
    pub close_request: fn(&Cx, &mut Runtime) -> Res<bool>,
    /// Popover: al quitar nodos, al cambiar su atributo y antes de la pantalla completa.
    pub popover_removed: fn(&Cx, &mut Runtime) -> Res<()>,
    pub popover_attribute: fn(&Cx, &mut Runtime, NodeId) -> Res<()>,
    /// Se puso o se quito el `open` de un `<dialog>`, con `show()` o sin el.
    pub dialog_open: fn(&Cx, &mut Runtime, NodeId) -> Res<()>,
    pub hide_for_fullscreen: fn(&Cx, &mut Runtime, NodeId) -> Res<()>,
    /// El `change` de un campo de texto que el usuario deja cambiado.
    pub commit_value: fn(&Cx, &mut Runtime, NodeId) -> Res<()>,
    /// Lo que los formularios piden a `sillar-webapi-dialogs`: el tipo y los miembros de un boton, lo
    /// que hace al pulsarlo y el cierre de un dialogo al enviar su formulario.
    pub button_type: fn(&Document, NodeId) -> &'static str,
    pub button_members: fn(Cls) -> Cls,
    pub activate_command: fn(&Cx, &mut Runtime, NodeId) -> Res<()>,
    pub invoke_popover: fn(&Cx, &mut Runtime, NodeId) -> Res<bool>,
    pub close_dialog: fn(&Cx, &mut Runtime, NodeId, Option<String>, Option<NodeId>) -> Res<()>,
}

impl Forms {
    pub const NONE: Forms = Forms {
        register: |_, _, _| Ok(()),
        install: |_, _| Ok(()),
        popover_members: |c| c,
        click: |_, _, _| Ok(Value::UNDEFINED),
        image_members: |c| c,
        dialog_members: |_, c| c,
        invoker_members: |c| c,
        control_members: |_, c| c,
        set_checked: |_, _, _, _| Ok(()),
        set_length: |_, _, _| Ok(Value::UNDEFINED),
        selected_index: |_, _, _| Ok(Value::UNDEFINED),
        set_selected_index: |_, _, _| Ok(Value::UNDEFINED),
        add_option: |_, _, _| Ok(Value::UNDEFINED),
        remove_option: |_, _, _| Ok(Value::UNDEFINED),
        set_option: |_, _, _, _, _| Ok(false),
        entries: |_, _, _, _, _| Ok(None),
        entry_texts: |_, _, _| Vec::new(),
        sync_controls: |_| {},
        state_flags: |_, _, _, _| 0,
        invalid: |_, _, _, _, _| false,
        dispatch_click: |_, _, _, _, _, _| Ok(true),
        light_dismiss: |_, _, _, _, _| Ok(()),
        close_request: |_, _| Ok(false),
        popover_removed: |_, _| Ok(()),
        popover_attribute: |_, _, _| Ok(()),
        dialog_open: |_, _, _| Ok(()),
        hide_for_fullscreen: |_, _, _| Ok(()),
        commit_value: |_, _, _| Ok(()),
        button_type: |_, _| "submit",
        button_members: |c| c,
        activate_command: |_, _, _| Ok(()),
        invoke_popover: |_, _, _| Ok(false),
        close_dialog: |_, _, _, _, _| Ok(()),
    };
}

/// Enganches de Pointer Lock (`sillar-webapi-fullscreen`): los metodos de `Element` y `Document`, lo
/// que sale del documento y `ShadowRoot.pointerLockElement`.
#[derive(Clone, Copy)]
#[doc(hidden)] // interno de sillar-webapi
pub struct PointerLock {
    pub element: fn(Cls) -> Cls,
    pub document: fn(Cls) -> Cls,
    pub after_remove: fn(&Cx),
    pub shadow_element: fn(&Cx, &mut Runtime, NodeId) -> HostResult,
}

impl PointerLock {
    const NONE: PointerLock = PointerLock { element: |c| c, document: |c| c, after_remove: |_| {}, shadow_element: |_, _, _| Ok(Value::NULL) };
}

/// Enganches de los scripts de la pagina y de los workers (`sillar-webapi-scripts`).
#[derive(Clone, Copy)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Scripts {
    /// `Worker`, `SharedWorker` y los globales de los workers, en su punto del registro.
    pub worker_register: Register,
    /// Atiende en el realm activo `import()` e `import.meta`.
    pub modules_install: fn(&Cx, &mut Runtime),
    /// Un `<script>` quedo conectado o recibio `src` o texto.
    pub on_connected: fn(&Cx, &mut Runtime, NodeId) -> Res<()>,
    /// `document.currentScript`, `write`, `writeln`, `open` y `close`.
    pub document_members: fn(Cls) -> Cls,
    /// Lo propio de `HTMLScriptElement`.
    pub element_members: fn(Cls) -> Cls,
    /// Lo escrito en un documento abierto, el script bloqueante y los diferidos.
    pub pump_written: fn(&Cx, &mut Runtime) -> Res<()>,
    pub run_blocking: fn(&Cx, &mut Runtime) -> Res<()>,
    pub try_finish_defer: fn(&Cx, &mut Runtime) -> Res<()>,
    /// Los modulos de `addModule` de un worklet.
    pub start_worklet_module: fn(&Cx, &mut Runtime, &str, &str, Option<Option<&[u8]>>, u32),
    pub run_worklet_modules: fn(&Cx, &mut Runtime) -> Res<Vec<crate::modules::WorkletLoad>>,
}

impl Scripts {
    const NONE: Scripts = Scripts {
        worker_register: |_, _, _| Ok(()),
        modules_install: |_, _| {},
        on_connected: |_, _, _| Ok(()),
        document_members: |c| c,
        element_members: |c| c,
        pump_written: |_, _| Ok(()),
        run_blocking: |_, _| Ok(()),
        try_finish_defer: |_, _| Ok(()),
        start_worklet_module: |_, _, _, _, _, _| {},
        run_worklet_modules: |_, _| Ok(Vec::new()),
    };
}

/// Enganches de las interfaces de `Window` (`sillar-webapi-window`).
#[derive(Clone, Copy)]
#[doc(hidden)] // interno de sillar-webapi
pub struct WindowApi {
    /// `Window`, `Location`, `Navigator`, `Screen`, `MediaQueryList`, `Console`..., en su punto del registro.
    pub register: Register,
    /// Al terminar de registrar un realm: quita lo que aquel no ofrece.
    pub finish_realm: fn(&Cx, &mut Runtime) -> Res<()>,
    /// Las `MediaQueryList` con oyentes de `change`, sujetas mientras los tengan.
    pub release_mqls: fn(&Cx, &mut Runtime) -> Res<()>,
    pub hold_mql: fn(&Cx, &mut Runtime, Value, u64) -> Res<()>,
    pub print_after_load: fn(&Cx, &mut Runtime) -> Res<()>,
}

impl WindowApi {
    const NONE: WindowApi = WindowApi {
        register: |_, _, _| Ok(()),
        finish_realm: |_, _| Ok(()),
        release_mqls: |_, _| Ok(()),
        hold_mql: |_, _, _, _| Ok(()),
        print_after_load: |_, _| Ok(()),
    };
}

/// Tabla de enganches del nucleo hacia las areas.
///
/// Contrato de los enganches que reciben un `&ObjData` (`is_media_source`, `cites_node`): se
/// llaman con `cx.s` prestado, asi que no pueden tocar `cx.s` (ni nada que lo pida prestado) ni
/// volver a entrar en JavaScript; solo miran el estado que reciben.
#[derive(Clone, Copy)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Areas {
    pub scripts: Scripts,
    pub window_api: WindowApi,
    pub forms: Forms,
    pub pointer_lock: PointerLock,
    /// `HTMLElement` y sus subclases, las de SVG y MathML. Devuelve etiqueta -> clase.
    pub elements_register: ElementsRegister,
    pub media_register: Register,
    pub mse_register: Register,
    /// `Blob`, `File`, `FileReader`, `URL`, `FormData`, `TextDecoder` y `Storage`.
    pub data_register: Register,
    pub webgl_register: Register,
    /// Contexto 2D, `Path2D`, gradientes, patrones, `ImageData`, `ImageBitmap` y `OffscreenCanvas`.
    pub canvas_register: Register,
    /// Metodos de `HTMLCanvasElement`, `createImageBitmap` y los ayudantes JS de `ImageData`.
    pub canvas_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    pub crypto_register: Register,
    /// Quita del global lo que esta ventana no puede ofrecer (tambien en un marco en blanco).
    pub hide_unsupported: fn(&Cx, &mut Runtime) -> Res<()>,
    /// El foco entre documentos en blanco (`sillar-webapi-frames`, `focus`).
    pub focus_moves: fn(&Cx, &mut Runtime, Option<NodeId>) -> Res<bool>,
    /// `PluginArray`, `MimeTypeArray`, `Plugin` y `MimeType` (los del visor de PDF).
    pub plugins_register: Register,
    /// `FileList` (area de archivos elegidos), y lo que anade a `HTMLInputElement`.
    pub files_register: Register,
    pub files_input: fn(Cls) -> Cls,
    /// Activar un `input type=file`: pide el selector.
    pub files_choose: fn(&Cx, &mut Runtime, sillar_dom::NodeId) -> Res<()>,
    /// `WebAssembly` (area de WebAssembly).
    pub wasm_register: Register,
    /// `NavigatorUAData`, si el proceso anuncia Client Hints.
    pub uadata_register: Register,
    /// `Permissions` y `PermissionStatus` (`navigator.permissions`).
    pub permissions_register: Register,
    /// La pagina escucha en la ventana a un sensor de movimiento u orientacion.
    pub device_listen: fn(&Cx, &mut Runtime, &str) -> Res<()>,
    /// La ventana perdio oyentes, quiza el ultimo de movimiento u orientacion.
    pub device_unlisten: fn(&Cx),
    /// `document.createEvent` de un suceso de un aparato; `None`, no existe aqui.
    pub device_event: fn(&Cx, &mut Runtime, &str) -> Res<Option<Value>>,
    /// `navigator.credentials` y `PublicKeyCredential`, si el integrador ofrece claves de acceso.
    pub credentials_register: Register,
    /// `navigator.mediaDevices`, si el integrador ofrece camara y microfono.
    pub capture_register: Register,
    /// Datos de WebCodecs: clase para el serializador (0, no lo es), lo que viaja, el objeto que
    /// llega y la imagen de un `VideoFrame`.
    pub codec_kind: fn(&Cx, &Runtime, Value) -> i32,
    pub codec_export: fn(&Cx, &mut Runtime, Value, bool) -> Res<Option<Arc<dyn std::any::Any + Send + Sync>>>,
    pub codec_import: fn(&Cx, &mut Runtime, Arc<dyn std::any::Any + Send + Sync>) -> Res<Value>,
    pub codec_image: fn(&Cx, &mut Runtime, Value, &str) -> Res<Option<crate::canvas::Source>>,
    /// Un `ImageBitmap` suelta sus pixeles (`close()`, recogido, o se va su documento): quien cuenta
    /// datos compartidos con el lo mira en el acto.
    pub bitmap_released: fn(Arc<[u8]>),
    /// Lo que hace sonar un `MediaStream` en un elemento multimedia (ver `webapi-audio`).
    pub stream_play: fn(&Cx, &mut Runtime, Value) -> Res<Option<Value>>,
    /// La pista de audio de un valor que puede ser un `MediaStream`.
    pub stream_audio: fn(&Cx, &mut Runtime, Value) -> Res<sillar_webapi_host::capture::StreamAudio>,
    /// Un `MediaStream` cuyo audio sale de `feed`, con la etiqueta dada; `None` si no hay flujos.
    pub stream_from_audio: fn(&Cx, &mut Runtime, Arc<dyn sillar_webapi_host::capture::AudioFeed>, &str) -> Res<Option<Value>>,
    /// Trusted Types: sus clases y el getter `trustedTypes` de la ventana.
    pub trusted_register: Register,
    /// Lo que un sumidero hace con un valor (ver [`crate::csp::trusted_text`]).
    pub trusted_value: fn(&Cx, &mut Runtime, Value, crate::csp::TrustedUse) -> Res<Option<String>>,
    pub trusted_types: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    /// Lo que Chrome tiene y el nucleo no: `Notification`, `performance.memory` y lo que falta en
    /// `window.chrome` (las clases, y despues su instalacion en el realm; `true` en un worker).
    pub compat_register: Register,
    pub compat_install: fn(&Rc<Cx>, &mut Runtime, bool) -> Res<()>,
    /// La forma de WebIDL para las interfaces de `clases`, escritas en JavaScript.
    pub idl_apply: fn(&Cx, &mut Runtime, Value) -> Res<()>,
    /// `getContext('webgl' | 'webgl2')` de un `<canvas>` (con su nodo) o de un `OffscreenCanvas`.
    pub webgl_context: fn(&Cx, &mut Runtime, Option<NodeId>, Value, Value, bool) -> HostResult,
    /// Imagen actual de un lienzo con contexto WebGL, si lo tiene.
    pub webgl_snapshot: fn(&Cx, &mut Runtime, Value) -> Res<Option<crate::Bitmap>>,
    pub webgl_is_global: fn(&str) -> bool,
    /// Un `<canvas>` transferido deja la capa que lo mostraba y pinta lo que se veia en ella.
    pub placeholder_unlayer: fn(&Cx, NodeId, &crate::canvas::Placeholder),
    /// Antes de imprimir: los `<canvas>` que van como capa entregan su imagen.
    pub layer_print: fn(&Cx),
    /// `MediaSourceHandle` (area multimedia): si lo es, sacarlo para transferirlo y
    /// reconstruirlo al llegar.
    pub media_handle_is: fn(&Cx, &Runtime, Value) -> bool,
    pub media_handle_export: fn(&Cx, &mut Runtime, Value) -> Res<u64>,
    pub media_handle_import: fn(&Cx, &mut Runtime, u64) -> Res<Value>,
    /// Un elemento multimedia recibio otro `src`: su `MediaSource` se suelta.
    pub media_unload: fn(&Cx, &mut Runtime, sillar_dom::NodeId),
    /// Un `MediaSourceHandle` recogido sin usar: su numero.
    pub media_handle_dropped: fn(&crate::obj::ObjData) -> Option<u64>,
    /// Lo que el `MediaSource` de un worker manda, y aviso de que ese worker ya no esta.
    pub media_up: fn(&Cx, u32, crate::worker::MediaUp),
    pub media_gone: fn(&Cx, u32),
    /// Un marco dentro de un documento en blanco (`None`: los que se acaban de escribir) da su `load`.
    pub inner_frame: fn(&Cx, &mut Runtime, Option<sillar_dom::NodeId>) -> Res<()>,
    /// APIs que se instalan la primera vez que se tocan (IndexedDB, `BroadcastChannel`, Web
    /// Locks): sus nombres globales (que tambien existen en los workers) y la instalacion.
    pub lazy_is_global: fn(&str) -> bool,
    pub lazy_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// `caches` y las interfaces de Cache Storage (solo en contexto seguro).
    pub cache_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// Archivos del origen: `getDirectory()` (con origen opaco o no), y lo que un mensaje lleva de un
    /// manejador y el objeto que sale de ello.
    pub fs_directory: fn(&Rc<Cx>, &mut Runtime, bool) -> Res<Value>,
    pub fs_export: fn(&Cx, &mut Runtime, Value) -> Res<Option<Vec<u8>>>,
    pub fs_import: fn(&Rc<Cx>, &mut Runtime, &[u8]) -> Res<Value>,
    /// Se ha soltado memoria de medios: los decodificadores que la esperaban vuelven a intentarlo.
    pub media_freed: fn(&Cx, &mut Runtime) -> Res<()>,
    /// Llamadas de Cache Storage del worker `ctx`, que la ventana reenvia; y su final.
    pub cache_relay: fn(&Cx, u32, Vec<u8>),
    pub cache_relay_gone: fn(&Cx, u32),
    /// Un documento en blanco salio de su marco: el navegador suelta sus caches.
    pub cache_retired: fn(&Cx),
    /// `navigator.serviceWorker` en la ventana (si el integrador lo ofrece).
    pub service_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// El hilo de un service worker: su global y el mensaje `START` del navegador.
    pub service_scope: fn(&Rc<Cx>, &mut Runtime, &[u8]) -> Res<()>,
    /// Corriente de los service workers para este contexto.
    pub service_receive: fn(&Cx, &mut Runtime, &[u8]) -> Res<()>,
    /// El hilo de un service worker ya ejecuto su script principal (bien o mal).
    pub service_evaluated: fn(&Cx, &mut Runtime, bool),
    /// El hilo `ctx` de un service worker termino por su cuenta.
    pub service_exited: fn(&Cx, u32),
    /// De un `AudioWorklet` (`None`: su hilo acabo).
    pub audio_up: fn(&Cx, u32, Option<crate::worker::Payload>),
    pub media_element: fn(Cls) -> Cls,
    pub media_video: fn(Cls) -> Cls,
    /// Los miembros de Picture in Picture de `Document` y de `ShadowRoot`.
    pub media_document: fn(Cls) -> Cls,
    pub media_shadow_root: fn(Cls) -> Cls,
    pub media_track_element: fn(Cls) -> Cls,
    /// Un script metio un `<track>` en `parent` o lo saco de el.
    pub media_track_moved: fn(&Cx, &mut Runtime, NodeId, NodeId) -> Res<()>,
    /// `navigator.mediaSession`.
    pub media_session: fn(&Cx, &mut Runtime, Value) -> HostResult,
    pub media_audio_ctor: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    /// El estado es el de un `MediaSource`.
    pub is_media_source: fn(&ObjData) -> bool,
    /// El estado de area cita el nodo (para `transplant`).
    pub cites_node: fn(&ObjData, &dyn Fn(&NodeId) -> bool) -> bool,
    /// Cuerpo del hilo de un worker dedicado (crea su ventana; lo pone la fachada).
    pub worker_main: fn(crate::worker::Init),
    /// Clave de un `CryptoKey` de este realm.
    pub crypto_key_of: fn(&Cx, &Runtime, Value) -> Option<Arc<sillar_crypto::Key>>,
    /// `CryptoKey` de este realm para una clave.
    pub crypto_wrap_key: fn(&Cx, &mut Runtime, Arc<sillar_crypto::Key>) -> Res<Value>,
    /// Linea de tiempo de rendimiento: `performance` y sus entradas; `PerformanceObserver` y las
    /// entradas de navegacion (cada uno en su punto del registro); sus ayudantes en la ventana.
    pub perf_register: Register,
    pub perf_register_observers: Register,
    pub perf_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// `ReadableStream`, `WritableStream`, `TransformStream` y los suyos, en ventanas y workers.
    pub streams_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// `navigation` y sus interfaces (Navigation API), que se cargan al primer uso.
    pub navigation_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// `history`, en su punto del registro.
    pub navigation_register: Register,
    /// Navegacion de la pagina en su propia ventana (URL, reemplaza, el enlace): falso si ya esta
    /// hecha (fragmento, interceptada) o cancelada y no hay nada que pedir al navegador.
    pub navigation_to: fn(&Cx, &mut Runtime, &sillar_url::Url, bool, Option<sillar_dom::NodeId>) -> Res<bool>,
    /// Navegar a una URL `javascript:` (la URL, el destino, quien lo pide si es otra ventana): la
    /// ejecuta esa ventana, si es del agente.
    pub javascript_navigation: fn(&Cx, &mut Runtime, &str, &str, Option<&Cx>) -> Res<()>,
    /// `navigation_to` para el envio de un formulario (con sus pares si es `POST`).
    pub navigation_form: fn(&Cx, &mut Runtime, sillar_url::Url, sillar_dom::NodeId, Option<&[(String, String)]>) -> Res<bool>,
    /// `location.reload()` e `history.go(0)`.
    pub navigation_reload: fn(&Cx, &mut Runtime) -> Res<()>,
    /// `location.ancestorOrigins` del `Location` dado.
    pub ancestor_origins: fn(&Cx, &mut Runtime, Value) -> HostResult,
    /// El marco del documento sale del arbol: sus navegaciones pendientes se abandonan.
    pub navigation_detached: fn(&Cx, &Cx, &mut Runtime),
    /// `window.stop()`.
    pub window_stop: fn(&Cx, &mut Runtime) -> Res<()>,
    /// Empieza una peticion que tendra su entrada de Resource Timing (URL y `initiatorType`).
    pub perf_request: fn(&Cx, &mut Runtime, crate::host::RequestId, &str, &'static str) -> Res<()>,
    pub perf_render_blocking: fn(&Cx, &mut Runtime, crate::host::RequestId) -> Res<()>,
    /// La de una peticion que el hilo espero bloqueado: todo su recorrido y su entrada de una vez.
    pub perf_waited: fn(&Cx, &mut Runtime, crate::host::RequestId, &crate::host::BlockingResponse) -> Res<()>,
    /// `securitypolicyviolation`: directiva, lo negado, la politica, la muestra y si es de solo aviso.
    pub csp_violation: fn(&Cx, &mut Runtime, &crate::csp::Violation) -> Res<()>,
    /// CSSOM: sus clases (`CSS`, estilos, hojas, reglas) y lo que se ajusta tras registrarlas.
    pub cssom_register: Register,
    pub cssom_install: fn(&mut Runtime) -> Result<(), sillar_js::JsError>,
    /// `element.style`, y `sheet` de `<style>` y `<link>`.
    pub style_mixin: fn(Cls) -> Cls,
    pub sheet_owner_mixin: fn(Cls) -> Cls,
    /// `document.styleSheets` y `getComputedStyle`.
    pub style_sheets: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub computed_style: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    /// El id de una `CSSStyleSheet`; y, si el estado es el de una construida, el suyo.
    pub sheet_id: fn(&Cx, &Runtime, Value) -> Option<u64>,
    pub constructed_sheet: fn(&ObjData) -> Option<u64>,
    /// `document.fonts` y `FontFace` en la ventana.
    pub fonts_install: fn(&Rc<Cx>, &mut Runtime, bool) -> Res<()>,
    /// Empezo o termino una carga de fuentes, o cargo el documento: sucesos y promesas de
    /// `document.fonts` y `FontFace`.
    pub fonts_changed: fn(&Cx, &mut Runtime) -> Res<()>,
    /// Web Audio (`AudioContext` y los suyos), solo en ventanas.
    pub audio_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// DOM de SVG: los miembros de `SVGGraphicsElement`, `SVGGeometryElement` y
    /// `SVGTextContentElement`, y los valores animables de cada elemento.
    pub svg_graphics: fn(Cls) -> Cls,
    pub svg_geometry: fn(Cls) -> Cls,
    pub svg_text_content: fn(Cls) -> Cls,
    /// Interfaces de elemento de SVG que declara esa area: sus clases y la de cada nombre.
    pub svg_elements: Register,
    pub svg_tag: fn(&str) -> Option<&'static str>,
    pub svg_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// Otras ventanas: lo que hace falta en cada realm para crear sus objetos.
    pub frames_register: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// `document.open()` en el documento de la ventana: `true` si ahora se puede escribir en el.
    pub document_open: fn(&Cx, &mut Runtime) -> Res<bool>,
    pub document_close: fn(&Cx, &mut Runtime) -> Res<()>,
    /// Lo que inserto el parser de un documento abierto por script.
    pub written_nodes: fn(&Cx, Vec<sillar_html::Notification>),
    /// `contentWindow` y `contentDocument` de un marco.
    pub content_window: fn(&Cx, &mut Runtime, NodeId) -> HostResult,
    pub content_document: fn(&Cx, &mut Runtime, NodeId) -> Res<Value>,
    /// El valor es el objeto de otra ventana o su `location`.
    pub is_window_proxy: fn(&Cx, &mut Runtime, Value) -> bool,
    /// `window.top`, `parent`, `opener`, `closed`, `close()` y `open()`.
    pub window_top: fn(&Cx, &mut Runtime) -> HostResult,
    pub window_parent: fn(&Cx, &mut Runtime) -> HostResult,
    pub window_opener: fn(&Cx, &mut Runtime) -> HostResult,
    pub set_window_opener: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub window_closing: fn(&Cx) -> bool,
    /// Con la pagina de la ventana y quien la cierra o pide su foco, si es otro del agente.
    pub window_close: fn(&Cx, Option<(u32, Rc<Cx>)>),
    pub window_focus: fn(&Cx, &mut Runtime, Option<(u32, Rc<Cx>)>) -> Res<()>,
    pub may_navigate: fn(&Cx, &mut Runtime, &Cx, u32) -> Res<()>,
    pub window_open: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    /// Pantalla completa: los metodos de `Element`, `HTMLVideoElement` y `Document`, lo que sale
    /// del documento, los eventos pendientes y `ShadowRoot.fullscreenElement`.
    pub fullscreen_element: fn(Cls) -> Cls,
    pub fullscreen_video: fn(Cls) -> Cls,
    pub fullscreen_document: fn(Cls) -> Cls,
    pub fullscreen_after_remove: fn(&Cx),
    pub fullscreen_run_events: fn(&Cx, &mut Runtime) -> Res<()>,
    pub fullscreen_shadow_element: fn(&Cx, &mut Runtime, NodeId) -> HostResult,
    /// DOM suelto. Recorrido del arbol: sus clases, los metodos de `document` y el ajuste de los
    /// iteradores al quitar un nodo.
    pub traversal_register: Register,
    /// `Range`, `StaticRange` y `Selection`.
    pub range_register: Register,
    pub create_tree_walker: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub create_node_iterator: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    pub traversal_on_remove: fn(&Cx, &mut Runtime, NodeId) -> Res<()>,
    /// Marcado: `DOMParser` y `XMLSerializer`, los getters `innerHTML` y `outerHTML` y el fragmento XML.
    pub markup_register: Register,
    pub serialize_children: fn(&Cx, NodeId) -> String,
    pub serialize_outer: fn(&Cx, NodeId) -> String,
    pub parse_xml_fragment: fn(&Cx, &mut Runtime, NodeId, &str) -> Res<NodeId>,
    /// El reflejo de ARIA y la captura del puntero en `Element`; el reflejo, en `ElementInternals`.
    pub dom_element: fn(Cls) -> Cls,
    pub aria_internals: fn(Cls) -> Cls,
    /// Clases del DOM suelto que van tras las de eventos (`TouchEvent`, XPath...), y los miembros
    /// que anade a otra clase (las de eventos, `Document`...).
    pub dom_register: Register,
    pub dom_members: fn(&str, Cls) -> Cls,
    /// `ResizeObserver` e `IntersectionObserver`.
    pub observers_register: Register,
    /// `DataTransfer` (solo en ventanas).
    pub datatransfer_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    pub websocket_register: Register,
    /// Red (`sillar-webapi-net`): `fetch`, `Request`, `Response`, `Headers` y `XMLHttpRequest`, sus
    /// clases y lo que se instala en el global, y `navigator.sendBeacon`.
    pub net_register: Register,
    pub net_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    pub send_beacon: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    /// Un documento en blanco salio de su marco: se corta lo que estaba pidiendo.
    pub net_retired: fn(&Cx, &mut Runtime),
    /// Cache Storage lee y pide como `fetch`, con la respuesta en una caja.
    pub net_read_boxed: fn(&Cx, &mut Runtime, Value) -> HostResult,
    pub net_fetch_boxed: fn(&Cx, &mut Runtime, &CallInfo) -> HostResult,
    /// `EventSource`, despues de `fetch`.
    pub eventsource_install: fn(&Rc<Cx>, &mut Runtime) -> Res<()>,
    /// Web Animations, y la entrega de los globales de la ventana ya todos puestos.
    pub animation_register: Register,
    pub animation_bind_globals: fn(&Cx, &mut Runtime) -> Res<()>,
}

static AREAS: OnceLock<Areas> = OnceLock::new();

/// Pone la tabla si aun no esta puesta; si ya lo esta, no cambia nada.
#[doc(hidden)] // interno de sillar-webapi
pub fn install(a: Areas) {
    poner_una_vez(&AREAS, a);
}

/// La primera tabla que llega se queda; las siguientes se descartan.
fn poner_una_vez(celda: &OnceLock<Areas>, a: Areas) {
    let _ = celda.set(a);
}

/// La tabla. Antes de crear la primera ventana no hay areas: se comportan como si faltaran.
#[doc(hidden)] // interno de sillar-webapi
pub fn areas() -> &'static Areas {
    AREAS.get().unwrap_or(&SIN_AREAS)
}

static SIN_AREAS: Areas = Areas {
    scripts: Scripts::NONE,
    window_api: WindowApi::NONE,
    forms: Forms::NONE,
    pointer_lock: PointerLock::NONE,
    elements_register: |_, _, _| Ok(Default::default()),
    media_register: |_, _, _| Ok(()),
    mse_register: |_, _, _| Ok(()),
    data_register: |_, _, _| Ok(()),
    webgl_register: |_, _, _| Ok(()),
    canvas_register: |_, _, _| Ok(()),
    canvas_install: |_, _| Ok(()),
    crypto_register: |_, _, _| Ok(()),
    hide_unsupported: |_, _| Ok(()),
    focus_moves: |_, _, _| Ok(false),
    plugins_register: |_, _, _| Ok(()),
    files_register: |_, _, _| Ok(()),
    files_input: |c| c,
    files_choose: |_, _, _| Ok(()),
    wasm_register: |_, _, _| Ok(()),
    uadata_register: |_, _, _| Ok(()),
    permissions_register: |_, _, _| Ok(()),
    device_listen: |_, _, _| Ok(()),
    device_unlisten: |_| {},
    device_event: |_, _, _| Ok(None),
    credentials_register: |_, _, _| Ok(()),
    capture_register: |_, _, _| Ok(()),
    codec_kind: |_, _, _| 0,
    codec_export: |_, _, _, _| Ok(None),
    codec_import: |_, _, _| Ok(Value::UNDEFINED),
    codec_image: |_, _, _, _| Ok(None),
    bitmap_released: |_| {},
    stream_play: |_, _, _| Ok(None),
    stream_audio: |_, _, _| Ok(sillar_webapi_host::capture::StreamAudio::NotAStream),
    stream_from_audio: |_, _, _, _| Ok(None),
    trusted_register: |_, _, _| Ok(()),
    trusted_value: |_, _, _, _| Ok(None),
    trusted_types: |_, _, _| Ok(Value::UNDEFINED),
    compat_register: |_, _, _| Ok(()),
    compat_install: |_, _, _| Ok(()),
    idl_apply: |_, _, _| Ok(()),
    webgl_context: |_, _, _, _, _, _| Ok(Value::NULL),
    webgl_snapshot: |_, _, _| Ok(None),
    placeholder_unlayer: |_, _, _| {},
    layer_print: |_| {},
    media_handle_is: |_, _, _| false,
    media_handle_export: |_, _, _| Ok(0),
    media_handle_import: |_, _, _| Ok(Value::NULL),
    media_handle_dropped: |_| None,
    media_unload: |_, _, _| {},
    media_up: |_, _, _| {},
    media_gone: |_, _| {},
    webgl_is_global: |_| false,
    inner_frame: |_, _, _| Ok(()),
    lazy_is_global: |_| false,
    lazy_install: |_, _| Ok(()),
    cache_install: |_, _| Ok(()),
    fs_directory: |_, _, _| Ok(Value::UNDEFINED),
    fs_export: |_, _, _| Ok(None),
    fs_import: |cx, rt, _| Err(cx.type_error(rt, "Illegal invocation")),
    media_freed: |_, _| Ok(()),
    cache_relay: |_, _, _| {},
    cache_relay_gone: |_, _| {},
    cache_retired: |_| {},
    service_install: |_, _| Ok(()),
    service_scope: |_, _, _| Ok(()),
    service_receive: |_, _, _| Ok(()),
    service_evaluated: |_, _, _| {},
    service_exited: |_, _| {},
    audio_up: |_, _, _| {},
    media_element: |c| c,
    media_video: |c| c,
    media_document: |c| c,
    media_shadow_root: |c| c,
    media_track_element: |c| c,
    media_track_moved: |_, _, _, _| Ok(()),
    media_session: |_, _, _| Ok(Value::UNDEFINED),
    media_audio_ctor: |cx, rt, _| Err(cx.type_error(rt, "Illegal constructor")),
    is_media_source: |_| false,
    cites_node: |_, _| false,
    worker_main: |_| {},
    crypto_key_of: |_, _, _| None,
    crypto_wrap_key: |cx, rt, _| Err(cx.type_error(rt, "Illegal invocation")),
    perf_register: |_, _, _| Ok(()),
    perf_register_observers: |_, _, _| Ok(()),
    perf_install: |_, _| Ok(()),
    streams_install: |_, _| Ok(()),
    navigation_install: |_, _| Ok(()),
    navigation_register: |_, _, _| Ok(()),
    navigation_to: |_, _, _, _, _| Ok(true),
    javascript_navigation: |_, _, _, _, _| Ok(()),
    navigation_form: |_, _, _, _, _| Ok(true),
    window_stop: |_, _| Ok(()),
    navigation_detached: |_, _, _| {},
    ancestor_origins: |_, _, _| Ok(Value::UNDEFINED),
    navigation_reload: |cx, _| {
        cx.host().reload();
        Ok(())
    },
    perf_request: |_, _, _, _, _| Ok(()),
    perf_render_blocking: |_, _, _| Ok(()),
    perf_waited: |_, _, _, _| Ok(()),
    csp_violation: |_, _, _| Ok(()),
    fonts_install: |_, _, _| Ok(()),
    fonts_changed: |_, _| Ok(()),
    audio_install: |_, _| Ok(()),
    svg_graphics: |c| c,
    svg_geometry: |c| c,
    svg_text_content: |c| c,
    svg_elements: |_, _, _| Ok(()),
    svg_tag: |_| None,
    svg_install: |_, _| Ok(()),
    frames_register: |_, _| Ok(()),
    document_open: |_, _| Ok(false),
    document_close: |_, _| Ok(()),
    written_nodes: |_, _| (),
    content_window: |_, _, _| Ok(Value::NULL),
    content_document: |_, _, _| Ok(Value::NULL),
    is_window_proxy: |_, _, _| false,
    window_top: |_, rt| Ok(rt.window_object()),
    window_parent: |_, rt| Ok(rt.window_object()),
    window_opener: |_, _| Ok(Value::NULL),
    set_window_opener: |_, _, _| Ok(Value::UNDEFINED),
    window_closing: |_| false,
    window_close: |_, _| {},
    window_focus: |_, _, _| Ok(()),
    may_navigate: |_, _, _, _| Ok(()),
    window_open: |_, _, _| Ok(Value::NULL),
    fullscreen_element: |c| c,
    fullscreen_video: |c| c,
    fullscreen_document: |c| c,
    fullscreen_after_remove: |_| {},
    fullscreen_run_events: |_, _| Ok(()),
    fullscreen_shadow_element: |_, _, _| Ok(Value::NULL),
    traversal_register: |_, _, _| Ok(()),
    range_register: |_, _, _| Ok(()),
    create_tree_walker: |cx, rt, _| Err(cx.type_error(rt, "Illegal invocation")),
    create_node_iterator: |cx, rt, _| Err(cx.type_error(rt, "Illegal invocation")),
    traversal_on_remove: |_, _, _| Ok(()),
    markup_register: |_, _, _| Ok(()),
    serialize_children: |_, _| String::new(),
    serialize_outer: |_, _| String::new(),
    parse_xml_fragment: |cx, rt, _, _| Err(cx.type_error(rt, "Illegal invocation")),
    dom_element: |c| c,
    aria_internals: |c| c,
    dom_register: |_, _, _| Ok(()),
    dom_members: |_, c| c,
    observers_register: |_, _, _| Ok(()),
    datatransfer_install: |_, _| Ok(()),
    websocket_register: |_, _, _| Ok(()),
    eventsource_install: |_, _| Ok(()),
    net_register: |_, _, _| Ok(()),
    net_install: |_, _| Ok(()),
    send_beacon: |_, _, _| Ok(Value::UNDEFINED),
    net_retired: |_, _| {},
    net_read_boxed: |_, _, _| Ok(Value::UNDEFINED),
    net_fetch_boxed: |_, _, _| Ok(Value::UNDEFINED),
    animation_register: |_, _, _| Ok(()),
    animation_bind_globals: |_, _| Ok(()),
    cssom_register: |_, _, _| Ok(()),
    cssom_install: |_| Ok(()),
    style_mixin: |c| c,
    sheet_owner_mixin: |c| c,
    style_sheets: |_, _, _| Ok(Value::NULL),
    computed_style: |_, _, _| Ok(Value::NULL),
    sheet_id: |_, _, _| None,
    constructed_sheet: |_| None,
};

// ---- estado de las areas que guarda el nucleo ----

/// Sujeta el envoltorio de un elemento de medios, y con el su nodo, su arbol si esta suelto y sus
/// oyentes. Se suelta cuando el motor dice que ya no tiene nada en marcha.
#[doc(hidden)] // interno de sillar-webapi
pub fn hold_media(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<()> {
    // El documento en blanco de un marco no lo repasa el motor: sujetarlo seria para siempre.
    if !crate::blank::is_blank_frame(cx) && !cx.page.borrow().media.held.contains_key(&n) {
        let w = cx.wrap(rt, n)?;
        let root = rt.root(w);
        cx.page.borrow_mut().media.held.insert(n, root);
    }
    Ok(())
}

/// Promesas de `play()` sin resolver y elementos con algo en marcha (los usa `media`).
#[derive(Default)]
pub struct Pending {
    pub promises: HashMap<u32, Rooted>,
    pub next: u32,
    /// Elementos con algo en marcha (sonando, cargando, en la ventana flotante...): no se recogen
    /// aunque ningun script los recuerde (ver [`hold_media`]).
    pub held: HashMap<NodeId, Rooted>,
    /// Eventos de elementos en cola, aun sin entregar a los scripts.
    pub undelivered: u32,
    /// Entradas de subtitulos metidas en alguna pista (para su orden).
    pub cue_serial: u64,
    /// Posicion de cada elemento en el ultimo repaso de sus pistas de texto.
    pub last_time: HashMap<NodeId, f64>,
    /// Archivos de `<track>` en camino.
    pub track_fetches: HashMap<RequestId, TrackFetch>,
    pub session: Session,
    /// `requestVideoFrameCallback` pendientes: elemento, numero y funcion.
    pub video_callbacks: Vec<(NodeId, u32, Rooted)>,
    /// El video de este documento que esta en la ventana flotante.
    pub pip: Option<PictureInPicture>,
    /// Las ventanas pedidas y sin contestar (el video y la promesa de `requestPictureInPicture`;
    /// sin ella, el menu contextual) y `exitPictureInPicture`.
    pub pip_asked: Vec<(NodeId, Option<Rooted>)>,
    pub pip_exits: Vec<Rooted>,
}

/// Un video en la ventana flotante.
pub struct PictureInPicture {
    pub node: NodeId,
    /// Su `PictureInPictureWindow`, con su numero y su tamano.
    pub window: Rooted,
    pub serial: u32,
    pub size: (u32, u32),
}

/// El archivo WebVTT de un `<track>` mientras llega.
pub struct TrackFetch {
    /// Su `TextTrack`.
    pub track: Rooted,
    pub bytes: Vec<u8>,
    pub status: u16,
}

/// Lo de `navigator.mediaSession`.
#[derive(Default)]
pub struct Session {
    /// Accion y funcion que la atiende.
    pub handlers: Vec<(&'static str, Rooted)>,
    /// `playbackState`; vacio, `none`.
    pub playback: &'static str,
}

/// Estado de IndexedDB de un contexto (lo usa `idb`).
#[derive(Default)]
pub struct IdbState {
    /// Corriente de salida pendiente de entregar al integrador.
    pub out: RefCell<Vec<u8>>,
    pub stream: RefCell<Stream>,
    pub inbox: RefCell<VecDeque<Item>>,
    /// Hay una tarea encolada que atiende `inbox` y los pasos del JavaScript.
    pub queued: Cell<bool>,
    /// El JavaScript pidio despertar (tiene pasos pendientes).
    pub woken: Cell<bool>,
    /// Hay transacciones que desactivar al final de la tarea.
    pub cleanup: Cell<bool>,
    pub installed: Cell<bool>,
    /// Tiene conexiones abiertas o peticiones en curso (al final de la ultima tarea).
    pub busy: Cell<bool>,
    /// Tiene peticiones o transacciones que acabaran solas (una conexion abierta sin mas no cuenta).
    pub owed: Cell<bool>,
    /// En esta tarea el JavaScript de IndexedDB mando algo, pidio despertar o recibio respuestas:
    /// solo entonces puede cambiar `busy` (mirarlo tras cada tarea costaba una llamada a JS).
    pub activity: Cell<bool>,
    /// La corriente de entrada se rompio: el navegador no habla bien; se deja de escuchar.
    pub broken: Cell<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_tabla_solo_se_pone_una_vez() {
        fn otra(_: &str) -> bool {
            true
        }
        // Una celda propia: la global del proceso no se toca (otras pruebas crean ventanas).
        let celda = OnceLock::new();
        poner_una_vez(&celda, Areas { webgl_is_global: |_| false, ..SIN_AREAS });
        let primera = celda.get().map(|a| a.webgl_is_global as usize);
        poner_una_vez(&celda, Areas { webgl_is_global: otra, ..SIN_AREAS });
        assert_eq!(celda.get().map(|a| a.webgl_is_global as usize), primera, "una segunda tabla no sustituye a la primera");
        assert_ne!(primera, Some(otra as fn(&str) -> bool as usize));
    }
}
