//! El cliente de UI Automation del sistema preguntando a una ventana nunca ensenada. Solo mira su
//! ventana y lo que cuelga de ella.
//!
//! No puede quitar el foco a nadie: corre en un proceso aparte dentro de un escritorio propio, al
//! que no se cambia, con `AutoSetFocus` apagado y sin llamar a `SetFocus` desde el cliente.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use sillar_sys_ffi::com::{self, Combase, IID_IUNKNOWN, guid};

use super::desktop::{PREFIX, current_desktop, run_on_own_desktop};
use super::*;
use crate::win::bstr;

/// Holgado: solo para que un fallo no cuelgue la prueba.
const PATIENCE: Duration = Duration::from_secs(60);

enum Step {
    Build,
    Pressed,
    Change,
    Close,
}

#[derive(Debug)]
enum Seen {
    Invoked(String),
    Structure(String),
    Property(String, i32, Got),
}

// ----- quien escucha los sucesos -----

#[repr(C)]
struct Table<F> {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    handle: F,
}

use std::ffi::c_void;

#[repr(C)]
struct Listener {
    table: *const c_void,
    iid: GUID,
    refs: AtomicU32,
    seen: Mutex<Sender<Seen>>,
}

unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: `this` es un `Listener` y los punteros son de COM.
    unsafe {
        let me = &*this.cast::<Listener>();
        if *iid != me.iid && *iid != IID_IUNKNOWN {
            *out = std::ptr::null_mut();
            return E_NOINTERFACE;
        }
        me.refs.fetch_add(1, Ordering::Relaxed);
        *out = this;
    }
    0
}

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` es un `Listener` vivo.
    unsafe { &*this.cast::<Listener>() }.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    // SAFETY: `this` es un `Listener` vivo.
    let left = unsafe { &*this.cast::<Listener>() }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: la ultima referencia de un `Box`.
        drop(unsafe { Box::from_raw(this.cast::<Listener>()) });
    }
    left
}

/// El nombre del elemento que manda un suceso y la forma de contarlo.
///
/// # Safety
/// `this` es un `Listener` y `sender` un `IUIAutomationElement` vivo o nulo.
unsafe fn tell(this: *mut c_void, sender: *mut c_void, what: impl FnOnce(String) -> Seen) {
    let name = if sender.is_null() {
        String::new()
    } else {
        let mut s = std::ptr::null_mut();
        // SAFETY: `get_CurrentName` es el 23 de `IUIAutomationElement`.
        let hr = unsafe { com_call!(sender, 23, fn(*mut *mut u16) -> HRESULT, &mut s) };
        if hr < 0 { String::new() } else { take_bstr(s) }
    };
    // SAFETY: `this` es un `Listener`.
    let me = unsafe { &*this.cast::<Listener>() };
    let _ = me.seen.lock().unwrap().send(what(name));
}

type OnEvent = unsafe extern "system" fn(*mut c_void, *mut c_void, i32) -> HRESULT;
type OnProperty = unsafe extern "system" fn(*mut c_void, *mut c_void, i32, Variant) -> HRESULT;
type OnStructure = unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut c_void) -> HRESULT;

unsafe extern "system" fn on_event(this: *mut c_void, sender: *mut c_void, _event: i32) -> HRESULT {
    // SAFETY: contrato del manejador.
    unsafe { tell(this, sender, Seen::Invoked) };
    0
}

unsafe extern "system" fn on_property(this: *mut c_void, sender: *mut c_void, id: i32, value: Variant) -> HRESULT {
    // El valor es de quien llama: se lee una copia de la cadena sin liberarla.
    let got = match value.vt {
        VT_BSTR => {
            let s = value.data[0] as usize as *const u16;
            let api = OleAut::get().unwrap();
            // SAFETY: un `BSTR` que vive mientras dura la llamada.
            Got::Str(unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(s, (api.SysStringLen)(s.cast_mut()) as usize)) })
        }
        _ => read_variant(value),
    };
    // SAFETY: contrato del manejador.
    unsafe { tell(this, sender, |name| Seen::Property(name, id, got)) };
    0
}

unsafe extern "system" fn on_structure(this: *mut c_void, sender: *mut c_void, _change: i32, _id: *mut c_void) -> HRESULT {
    // SAFETY: contrato del manejador.
    unsafe { tell(this, sender, Seen::Structure) };
    0
}

static EVENTS: Table<OnEvent> = Table { query, add_ref, release, handle: on_event };
static PROPERTIES: Table<OnProperty> = Table { query, add_ref, release, handle: on_property };
static STRUCTURE: Table<OnStructure> = Table { query, add_ref, release, handle: on_structure };

fn listener<F>(table: &'static Table<F>, iid: GUID, seen: &Sender<Seen>) -> ComPtr {
    let object = Box::new(Listener { table: std::ptr::from_ref(table).cast(), iid, refs: AtomicU32::new(1), seen: Mutex::new(seen.clone()) });
    // SAFETY: un objeto COM nuevo con una referencia, que se cede.
    unsafe { ComPtr::from_raw(Box::into_raw(object).cast()) }.unwrap()
}

// ----- el cliente -----

struct Client {
    automation: ComPtr,
    walker: ComPtr,
}

/// Un metodo con un puntero COM de entrada y otro de salida.
fn next(p: &ComPtr, slot: usize, from: &ComPtr) -> Option<ComPtr> {
    let mut out = std::ptr::null_mut();
    // SAFETY: `slot` es un metodo (elemento, salida) de la interfaz de `p`.
    unsafe {
        let hr = com_call!(p.as_ptr(), slot, fn(*mut c_void, *mut *mut c_void) -> HRESULT, from.as_ptr(), &mut out);
        assert!(hr >= 0, "{hr:#x}");
        ComPtr::from_raw(out)
    }
}

fn text_of(element: &ComPtr, slot: usize) -> Result<String, HRESULT> {
    let mut s = std::ptr::null_mut();
    // SAFETY: `slot` es un `get_Current*` de `BSTR`.
    let hr = unsafe { com_call!(element.as_ptr(), slot, fn(*mut *mut u16) -> HRESULT, &mut s) };
    if hr < 0 { Err(hr) } else { Ok(take_bstr(s)) }
}

const CONTROL: usize = 21;
const NAME_SLOT: usize = 23;
const PASSWORD: usize = 35;
const FRAMEWORK: usize = 40;

impl Client {
    fn new() -> Client {
        com::init_thread().unwrap();
        // `CUIAutomation8`, que es quien deja apagar `AutoSetFocus`.
        let clsid = guid(0xe22ad333, 0xb25f, 0x460c, [0x83, 0xd0, 0x05, 0x81, 0x10, 0x73, 0x95, 0xc9]);
        let iid = guid(0x30cbe57d, 0xd9d0, 0x452a, [0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48, 0x25, 0xee]);
        let api = Combase::get().unwrap();
        let mut out = std::ptr::null_mut();
        // SAFETY: GUID legibles y salida escribible; 1 es `CLSCTX_INPROC_SERVER`.
        let automation = unsafe {
            let hr = (api.CoCreateInstance)(&clsid, std::ptr::null_mut(), 1, &iid, &mut out);
            ComPtr::from_out(hr, out).unwrap()
        };
        // Antes de pedir nada: que el sistema no ponga el foco por su cuenta antes de cada accion.
        let second = automation.query(&guid(0x34723aff, 0x0c9d, 0x49d0, [0x98, 0x96, 0x7a, 0xb5, 0x2d, 0xf8, 0xcd, 0x8a])).unwrap();
        let mut on = -1;
        // SAFETY: `put_AutoSetFocus` es el 59 de `IUIAutomation2` y `get_AutoSetFocus` el 58.
        unsafe {
            assert_eq!(com_call!(second.as_ptr(), 59, fn(i32) -> HRESULT, 0), 0);
            assert_eq!(com_call!(second.as_ptr(), 58, fn(*mut i32) -> HRESULT, &mut on), 0);
        }
        assert_eq!(on, 0);
        // `get_RawViewWalker`.
        let walker = out_pointer(&automation, 16).unwrap().unwrap();
        Client { automation, walker }
    }

    fn window(&self, hwnd: usize) -> ComPtr {
        let mut out = std::ptr::null_mut();
        // SAFETY: `ElementFromHandle` es el 6 de `IUIAutomation`.
        unsafe {
            let hr = com_call!(self.automation.as_ptr(), 6, fn(*mut c_void, *mut *mut c_void) -> HRESULT, hwnd as *mut c_void, &mut out);
            ComPtr::from_out(hr, out).unwrap()
        }
    }

    /// Todo lo que cuelga de `top`, sin salir de el.
    fn below(&self, top: &ComPtr) -> Vec<ComPtr> {
        let mut all = Vec::new();
        let mut stack = vec![top.clone()];
        while let Some(p) = stack.pop() {
            let mut child = next(&self.walker, 4, &p);
            while let Some(c) = child {
                child = next(&self.walker, 6, &c);
                all.push(c.clone());
                stack.push(c);
                assert!(all.len() < 200);
            }
        }
        all
    }

    fn named(all: &[ComPtr], name: &str) -> ComPtr {
        all.iter().find(|e| text_of(e, NAME_SLOT).as_deref() == Ok(name)).unwrap_or_else(|| panic!("falta {name}")).clone()
    }

    fn pattern(element: &ComPtr, id: i32, iid: &GUID) -> ComPtr {
        let mut out = std::ptr::null_mut();
        // SAFETY: `GetCurrentPattern` es el 16 de `IUIAutomationElement`.
        let unknown = unsafe {
            let hr = com_call!(element.as_ptr(), 16, fn(i32, *mut *mut c_void) -> HRESULT, id, &mut out);
            ComPtr::from_out(hr, out).unwrap()
        };
        unknown.query(iid).unwrap()
    }

    fn listen(&self, top: &ComPtr, seen: &Sender<Seen>) {
        const SUBTREE: i32 = 7;
        let nothing: *mut c_void = std::ptr::null_mut();
        let events = listener(&EVENTS, guid(0x146c3c17, 0xf12e, 0x4e22, [0x8c, 0x27, 0xf8, 0x94, 0xb9, 0xb7, 0x9c, 0x69]), seen);
        let properties = listener(&PROPERTIES, guid(0x40cd37d4, 0xc756, 0x4b0c, [0x8c, 0x6f, 0xbd, 0xdf, 0xee, 0xb1, 0x3b, 0x50]), seen);
        let structure = listener(&STRUCTURE, guid(0xe81d1b4e, 0x11c5, 0x42f8, [0x97, 0x54, 0xe7, 0x03, 0x6c, 0x79, 0xf0, 0x54]), seen);
        let watched = [NAME, TOGGLE_STATE];
        let api = self.automation.as_ptr();
        // SAFETY: los tres metodos de `IUIAutomation` con sus firmas; los manejadores viven por su contador.
        unsafe {
            let hr = com_call!(
                api,
                32,
                fn(i32, *mut c_void, i32, *mut c_void, *mut c_void) -> HRESULT,
                EVENT_INVOKED,
                top.as_ptr(),
                SUBTREE,
                nothing,
                events.as_ptr()
            );
            assert_eq!(hr, 0);
            let hr = com_call!(
                api,
                34,
                fn(*mut c_void, i32, *mut c_void, *mut c_void, *const i32, i32) -> HRESULT,
                top.as_ptr(),
                SUBTREE,
                nothing,
                properties.as_ptr(),
                watched.as_ptr(),
                watched.len() as i32
            );
            assert_eq!(hr, 0);
            let hr = com_call!(api, 37, fn(*mut c_void, i32, *mut c_void, *mut c_void) -> HRESULT, top.as_ptr(), SUBTREE, nothing, structure.as_ptr());
            assert_eq!(hr, 0);
        }
    }
}

/// Recoge sucesos hasta que `done` los ve todos.
fn wait_for(seen: &Receiver<Seen>, done: impl Fn(&[Seen]) -> bool) -> Vec<Seen> {
    let mut all = Vec::new();
    let start = Instant::now();
    while !done(&all) {
        let left = PATIENCE.saturating_sub(start.elapsed());
        all.push(seen.recv_timeout(left).unwrap_or_else(|_| panic!("faltan sucesos: {all:?}")));
    }
    all
}

fn client(hwnd: usize, ask: Sender<Step>, done: Receiver<()>) {
    assert!(current_desktop().starts_with(PREFIX));
    let step = |s: Step| {
        ask.send(s).unwrap();
        done.recv_timeout(PATIENCE).unwrap();
    };
    let client = Client::new();
    let top = client.window(hwnd);
    step(Step::Build);
    let all = client.below(&top);

    // La ventana y la interfaz son Sillar; la pagina, lo que el lector espera.
    assert_eq!(text_of(&top, NAME_SLOT).unwrap(), "prueba", "el titulo lo pone el sistema");
    assert_eq!(text_of(&top, FRAMEWORK).unwrap(), PROGRAM_NAME);
    let page = Client::named(&all, "Pagina");
    assert_eq!(text_of(&page, FRAMEWORK).unwrap(), WEB_FRAMEWORK_ID);
    assert_eq!(number(&page, CONTROL).unwrap(), DOCUMENT);
    let back = Client::named(&all, "Atras");
    assert_eq!(text_of(&back, FRAMEWORK).unwrap(), PROGRAM_NAME);
    assert_eq!(number(&back, CONTROL).unwrap(), BUTTON);
    assert_eq!(text_of(&Client::named(&all, "Titulo"), FRAMEWORK).unwrap(), WEB_FRAMEWORK_ID);

    let (tell, seen) = channel();
    client.listen(&top, &tell);

    // Con quien escucha ya apuntado, `Invoke` vuelve: el suceso sale despues, de quien pulsa.
    let invoke = Client::pattern(&back, PATTERN_INVOKE, &guid(0xfb377fbe, 0x8ea6, 0x46d5, [0x9c, 0x73, 0x64, 0x99, 0x64, 0x2d, 0x30, 0x59]));
    assert_eq!(call(&invoke, 3), 0);
    step(Step::Pressed);
    wait_for(&seen, |s| s.iter().any(|e| matches!(e, Seen::Invoked(n) if n == "Atras")));

    let toggle_iid = guid(0x94cf8058, 0x9b8d, 0x4ab9, [0x8b, 0xfd, 0x4c, 0xd0, 0xa3, 0x3c, 0x8c, 0x70]);
    let check = Client::named(&all, "Acepto");
    let toggle = Client::pattern(&check, PATTERN_TOGGLE, &toggle_iid);
    assert_eq!(call(&toggle, 3), 0);
    assert_eq!(number(&toggle, 4).unwrap(), 1);

    let value_iid = guid(0xa94cd8b1, 0x0844, 0x4cd6, [0x9d, 0x2d, 0x64, 0x05, 0x37, 0xab, 0x39, 0xe9]);
    let password = Client::named(&all, "Clave");
    assert_eq!(number(&password, PASSWORD).unwrap(), 1);
    let secret = Client::pattern(&password, PATTERN_VALUE, &value_iid);
    let mut s = std::ptr::null_mut();
    // SAFETY: `get_CurrentValue` es el 4 de `IUIAutomationValuePattern`.
    assert_eq!(unsafe { com_call!(secret.as_ptr(), 4, fn(*mut *mut u16) -> HRESULT, &mut s) }, 0);
    assert_eq!(take_bstr(s), "\u{2022}".repeat(PASSWORD_CHARS as usize));

    let address = Client::pattern(&Client::named(&all, "Direccion"), PATTERN_VALUE, &value_iid);
    let written = bstr("sillar.dev");
    // SAFETY: `SetValue` es el 3, con un `BSTR` que se libera despues.
    unsafe {
        assert_eq!(com_call!(address.as_ptr(), 3, fn(*mut u16) -> HRESULT, written), 0);
        win::bstr_free(written);
    }
    step(Step::Change);
    let changes = wait_for(&seen, |s| {
        let has = |f: &dyn Fn(&Seen) -> bool| s.iter().any(f);
        has(&|e| matches!(e, Seen::Structure(n) if n == "Barra"))
            && has(&|e| matches!(e, Seen::Property(n, NAME, Got::Str(v)) if n == "Adelante" && v == "Adelante"))
            && has(&|e| matches!(e, Seen::Property(n, TOGGLE_STATE, Got::I4(0)) if n == "Acepto"))
    });
    assert!(!changes.is_empty());
    assert_eq!(text_of(&back, NAME_SLOT).unwrap(), "Adelante", "el mismo elemento ve lo nuevo");
    assert_eq!(number(&toggle, 4).unwrap(), 0);

    // SAFETY: `RemoveAllEventHandlers` es el 41.
    assert_eq!(call(&client.automation, 41), 0);
    step(Step::Close);
    // Con la ventana destruida, los elementos que se guardan fallan sin mas.
    assert!(text_of(&back, NAME_SLOT).is_err());
    assert!(call(&invoke, 3) < 0);
}

const TEST: &str = "tests::client::the_system_client_reads_and_drives_a_window_never_shown";

/// El proceso de las pruebas solo crea un escritorio propio y se lanza dentro; es ahi donde hay
/// ventana y cliente. Ademas, aparte de las otras pruebas, crear el cliente no falla (`E_FAIL`
/// alguna vez si usan UI Automation a la vez en el mismo proceso).
#[test]
fn the_system_client_reads_and_drives_a_window_never_shown() {
    if current_desktop().starts_with(PREFIX) {
        return drive_a_hidden_window();
    }
    run_on_own_desktop(TEST);
}

fn drive_a_hidden_window() {
    let (el, window) = hidden_window();
    let asked = Rc::new(Cell::new(0));
    let count = asked.clone();
    let mut uia = Uia::new(&window, Box::new(move || count.set(count.get() + 1)));
    let actions = Actions::default();
    let sink = actions.clone();
    uia.set_actions(Box::new(move |a| sink.lock().unwrap().push(a)));
    uia.set_web_document(PAGE);
    let hwnd = window.raw_hwnd() as usize;
    let mut tree = tab();
    let mut window = Some(window);

    let (ask, asks) = channel();
    let (reply, done) = channel();
    let other = std::thread::spawn(move || client(hwnd, ask, done));
    let start = Instant::now();
    loop {
        el.pump();
        match asks.recv_timeout(Duration::from_millis(1)) {
            Ok(Step::Build) => {
                assert_eq!(asked.get(), 1, "la primera pregunta se avisa una vez");
                assert!(uia.is_active());
                uia.update(&tree, UI, &Default::default());
            }
            Ok(Step::Pressed) => uia.invoked(at(UI, 3)),
            Ok(Step::Change) => {
                let toolbar = element(Role::Toolbar, (0.0, 0.0, 400.0, 40.0), &[3, 4, 5]).name("Barra");
                let press = States::FOCUSABLE | States::CLICKABLE;
                let back = element(Role::Button, (0.0, 0.0, 40.0, 40.0), &[]).name("Adelante").state(press);
                let changes = tree.apply(UI, [node(2, toolbar), node(3, back)], 0).unwrap();
                uia.update(&tree, UI, &changes);
                let check = element(Role::Checkbox, (10.0, 40.0, 20.0, 20.0), &[]).name("Acepto").state(States::CHECKABLE | States::FOCUSABLE);
                let changes = tree.apply(PAGE, [node(4, check)], 0).unwrap();
                uia.update(&tree, PAGE, &changes);
            }
            Ok(Step::Close) => {
                drop(window.take());
                el.pump();
            }
            Err(RecvTimeoutError::Timeout) => {
                assert!(start.elapsed() < PATIENCE, "el cliente no acaba");
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
        reply.send(()).unwrap();
    }
    other.join().unwrap();
    let got = actions.lock().unwrap();
    // Ni una peticion de foco: el cliente no las hace por su cuenta.
    let done: Vec<(NodeRef, &Action)> = got.iter().map(|a| (a.target, &a.action)).collect();
    let text = Action::SetValue("sillar.dev".into());
    assert_eq!(done, [(at(UI, 3), &Action::Press), (at(PAGE, 4), &Action::Press), (at(UI, 5), &text)]);
}
