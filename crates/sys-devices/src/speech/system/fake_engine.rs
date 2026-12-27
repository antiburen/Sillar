//! El camino entero por SAPI (voz, flujo, sucesos) con un motor de mentira puesto dentro del
//! proceso de la prueba: sin tocar el registro, sin voces del equipo y sin abrir el altavoz.

use super::super::player::Output;
use super::super::player::tests::Speaker;
use super::*;
use sillar_sys_ffi::com::{E_NOINTERFACE, E_NOTIMPL, IID_IUNKNOWN, S_OK};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const CLSID_ENGINE: GUID = guid(0x5a0e_71c2, 0x9d0b, 0x4a53, [0x9c, 0x1d, 0x3b, 0x7e, 0x52, 0x91, 0x0f, 0x44]);
const CLSID_OBJECT_TOKEN: GUID = guid(0xef41_1752, 0x3736, 0x4cb4, [0x9c, 0x8c, 0x8e, 0xf4, 0xcc, 0xb5, 0x8e, 0xfe]);
const IID_TOKEN_INIT: GUID = guid(0xb8aa_b0cf, 0x346f, 0x49d8, [0x94, 0x99, 0xc8, 0xb0, 0x3f, 0x16, 0x1d, 0x51]);
const IID_ENGINE: GUID = guid(0xa74d_7c8e, 0x4cc5, 0x4f2f, [0xa6, 0xeb, 0x80, 0x4d, 0xee, 0x18, 0x50, 0x0e]);
const IID_WITH_TOKEN: GUID = guid(0x5b55_9f40, 0xe952, 0x11d2, [0xbb, 0x91, 0x00, 0xc0, 0x4f, 0x8e, 0xe6, 0xc0]);
const IID_CLASS_FACTORY: GUID = guid(1, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const NOT_FOUND: HRESULT = 0x8004_503a_u32 as i32;

/// Muestras que dura cada palabra al sonar (0,2 s).
const PER_WORD: usize = RATE as usize / 5;
/// El motor sintetiza a la mitad de la frecuencia del flujo: SAPI tiene que convertir sus
/// muestras y las posiciones de sus sucesos.
const NATIVE: u32 = RATE / 2;

/// Cuantas veces ha pedido COM el motor.
static CREATED: AtomicUsize = AtomicUsize::new(0);
/// Cuantas veces ha empezado y acabado de sintetizar.
static STARTED: AtomicUsize = AtomicUsize::new(0);
/// Cuantas palabras ha empezado a escribir.
static WORDS: AtomicUsize = AtomicUsize::new(0);
static FINISHED: AtomicUsize = AtomicUsize::new(0);

dll_api! { struct Classes from "ole32.dll" {
    fn CoRegisterClassObject(clsid: *const GUID, object: *const c_void, context: u32, flags: u32, cookie: *mut u32) -> HRESULT;
    fn CoRevokeClassObject(cookie: u32) -> HRESULT;
}}

dll_api! { struct Memory from "ole32.dll" {
    fn CoTaskMemAlloc(size: usize) -> *mut c_void;
}}

dll_api! { struct Token from "advapi32.dll" {
    fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
    fn GetTokenInformation(token: *mut c_void, class: u32, out: *mut c_void, size: u32, needed: *mut u32) -> i32;
}}

/// Si el proceso corre como administrador (`TokenElevation`).
fn elevated() -> bool {
    let Ok(api) = Token::get() else { return false };
    let (mut token, mut value, mut needed) = (std::ptr::null_mut(), 0_u32, 0_u32);
    // SAFETY: -1 es el propio proceso; `token` recibe un manejador que se cierra al soltarlo, y
    // `value` tiene los cuatro bytes que se dicen.
    unsafe {
        if (api.OpenProcessToken)(std::ptr::without_provenance_mut(usize::MAX), 8, &mut token) == 0 {
            return false;
        }
        let token = std::os::windows::io::OwnedHandle::from_raw_handle(token);
        (api.GetTokenInformation)(token.as_raw_handle(), 20, (&raw mut value).cast(), 4, &mut needed) != 0 && value != 0
    }
}

type Query = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type Count = unsafe extern "system" fn(*mut c_void) -> u32;

/// Objetos fijos: no se cuentan las referencias.
unsafe extern "system" fn counted(_: *mut c_void) -> u32 {
    1
}

/// Un objeto COM fijo: la tabla y nada mas.
#[repr(C)]
struct Object<T: 'static> {
    vtbl: &'static T,
}

// ---- la clave de datos de la ficha ----

#[repr(C)]
struct KeyVtbl {
    query: Query,
    add_ref: Count,
    release: Count,
    set_data: unsafe extern "system" fn() -> HRESULT,
    get_data: unsafe extern "system" fn() -> HRESULT,
    set_string: unsafe extern "system" fn() -> HRESULT,
    get_string: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut u16) -> HRESULT,
    set_dword: unsafe extern "system" fn() -> HRESULT,
    get_dword: unsafe extern "system" fn() -> HRESULT,
    open_key: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT,
    create_key: unsafe extern "system" fn() -> HRESULT,
    delete_key: unsafe extern "system" fn() -> HRESULT,
    delete_value: unsafe extern "system" fn() -> HRESULT,
    enum_keys: unsafe extern "system" fn() -> HRESULT,
    enum_values: unsafe extern "system" fn() -> HRESULT,
}

unsafe extern "system" fn no() -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn missing() -> HRESULT {
    NOT_FOUND
}

unsafe extern "system" fn key_query(this: *mut c_void, _: *const GUID, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: `out` recibe el propio objeto, que es fijo.
    unsafe { *out = this };
    S_OK
}

/// Una copia de `s` que libera quien la recibe.
fn given(s: &str) -> *mut u16 {
    let w = wide(s);
    let Ok(api) = Memory::get() else { return std::ptr::null_mut() };
    // SAFETY: se reserva lo que se copia.
    unsafe {
        let p = (api.CoTaskMemAlloc)(w.len() * 2).cast::<u16>();
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
        }
        p
    }
}

/// Toda subclave (`Attributes`) es la propia clave.
unsafe extern "system" fn key_open(this: *mut c_void, _: *const u16, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: `out` recibe el propio objeto, que es fijo.
    unsafe { *out = this };
    S_OK
}

/// El texto acabado en cero de `name`, o vacio si es nulo.
fn read_wide(name: *const u16) -> String {
    let mut n = 0;
    // SAFETY: `name` es nulo o acaba en cero.
    while !name.is_null() && unsafe { *name.add(n) } != 0 {
        n += 1;
    }
    // SAFETY: las `n` unidades anteriores son del nombre.
    if name.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name, n) }) }
}

unsafe extern "system" fn key_string(_: *mut c_void, name: *const u16, out: *mut *mut u16) -> HRESULT {
    let name = read_wide(name);
    let value = match name.as_str() {
        "" => "Voz de prueba".to_string(),
        "Language" => "409".to_string(),
        "CLSID" => format!("{{{}}}", crate::winrt::sdk::text(&CLSID_ENGINE)),
        _ => return NOT_FOUND,
    };
    // SAFETY: `out` recibe el texto nuevo.
    unsafe { *out = given(&value) };
    S_OK
}

static KEY_VTBL: KeyVtbl = KeyVtbl {
    query: key_query,
    add_ref: counted,
    release: counted,
    set_data: no,
    get_data: missing,
    set_string: no,
    get_string: key_string,
    set_dword: no,
    get_dword: missing,
    open_key: key_open,
    create_key: no,
    delete_key: no,
    delete_value: no,
    enum_keys: missing,
    enum_values: missing,
};
static KEY: Object<KeyVtbl> = Object { vtbl: &KEY_VTBL };

// ---- el motor ----

#[repr(C)]
struct EngineVtbl {
    query: Query,
    add_ref: Count,
    release: Count,
    speak: unsafe extern "system" fn(*mut c_void, u32, *const GUID, *const WaveFormat, *const Fragment, *mut c_void) -> HRESULT,
    output_format: unsafe extern "system" fn(*mut c_void, *const GUID, *const WaveFormat, *mut GUID, *mut *mut WaveFormat) -> HRESULT,
}

#[repr(C)]
struct WithTokenVtbl {
    query: Query,
    add_ref: Count,
    release: Count,
    set_token: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
    get_token: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
}

/// `SPVTEXTFRAG`.
#[repr(C)]
struct Fragment {
    next: *const Fragment,
    state: [u64; 9],
    text: *const u16,
    length: u32,
    source: u32,
}

#[repr(C)]
struct Engine {
    engine: &'static EngineVtbl,
    with_token: &'static WithTokenVtbl,
}

static ENGINE: Engine = Engine { engine: &ENGINE_VTBL, with_token: &WITH_TOKEN_VTBL };

fn engine_interface(iid: &GUID) -> Option<*mut c_void> {
    if *iid == IID_IUNKNOWN || *iid == IID_ENGINE {
        Some((&raw const ENGINE.engine).cast_mut().cast())
    } else if *iid == IID_WITH_TOKEN {
        Some((&raw const ENGINE.with_token).cast_mut().cast())
    } else {
        None
    }
}

unsafe extern "system" fn engine_query(_: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: COM da punteros validos durante la llamada.
    unsafe {
        let found = engine_interface(&*iid);
        *out = found.unwrap_or(std::ptr::null_mut());
        if found.is_some() { S_OK } else { E_NOINTERFACE }
    }
}

/// La ficha con la que SAPI monto el motor, que luego le pide. No se suelta: es de la prueba.
static TOKEN: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

/// Otra referencia a `token`.
///
/// # Safety
/// `token` es nulo o un objeto COM vivo.
unsafe fn add_ref(token: *mut c_void) {
    if !token.is_null() {
        // SAFETY: `AddRef` es la posicion 1.
        unsafe { com_call!(token, 1, fn() -> u32,) };
    }
}

unsafe extern "system" fn set_token(_: *mut c_void, token: *mut c_void) -> HRESULT {
    // SAFETY: SAPI pasa su ficha, viva durante la llamada.
    unsafe { add_ref(token) };
    TOKEN.store(token, Ordering::SeqCst);
    S_OK
}

unsafe extern "system" fn get_token(_: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let token = TOKEN.load(Ordering::SeqCst);
    // SAFETY: la ficha guardada tiene su referencia; `out` recibe otra.
    unsafe {
        add_ref(token);
        *out = token;
    }
    S_OK
}

/// Una palabra: su suceso y 0,2 s de muestras, que no son cero para poder ver si se callan.
unsafe extern "system" fn engine_speak(_: *mut c_void, _: u32, _: *const GUID, _: *const WaveFormat, fragments: *const Fragment, site: *mut c_void) -> HRESULT {
    STARTED.fetch_add(1, Ordering::SeqCst);
    let mut offset = 0_u64;
    let mut at = fragments;
    let samples = [1000_i16; PER_WORD / 2];
    // SAFETY: la lista de trozos y sus textos valen durante la llamada; `site` es el
    // `ISpTTSEngineSite` al que se le piden las posiciones 3 (`AddEvents`), 5 (`GetActions`) y 6
    // (`Write`) con sus firmas.
    unsafe {
        while let Some(f) = at.as_ref() {
            let text = std::slice::from_raw_parts(f.text, f.length as usize);
            let mut start = 0;
            for word in text.split(|&c| c == u16::from(b' ')) {
                // `SPVES_ABORT`.
                if com_call!(site, 5, fn() -> u32,) & 1 != 0 {
                    break;
                }
                if !word.is_empty() {
                    let event = SpEvent { id: SPEI_WORD_BOUNDARY, stream: 0, offset, wparam: word.len(), lparam: (f.source as usize + start) as isize };
                    com_call!(site, 3, fn(*const SpEvent, u32) -> HRESULT, &event, 1);
                    let mut written = 0_u32;
                    let bytes = size_of_val(&samples) as u32;
                    WORDS.fetch_add(1, Ordering::SeqCst);
                    if com_call!(site, 6, fn(*const c_void, u32, *mut u32) -> HRESULT, samples.as_ptr().cast(), bytes, &mut written) < 0 {
                        break;
                    }
                    offset += u64::from(bytes);
                }
                start += word.len() + 1;
            }
            at = f.next;
        }
    }
    FINISHED.fetch_add(1, Ordering::SeqCst);
    S_OK
}

unsafe extern "system" fn engine_format(_: *mut c_void, _: *const GUID, _: *const WaveFormat, format: *mut GUID, wave: *mut *mut WaveFormat) -> HRESULT {
    let Ok(api) = Memory::get() else { return E_NOTIMPL };
    // SAFETY: se reserva un `WAVEFORMATEX` que libera quien lo pide.
    unsafe {
        let p = (api.CoTaskMemAlloc)(size_of::<WaveFormat>()).cast::<WaveFormat>();
        if p.is_null() {
            return E_NOTIMPL;
        }
        p.write(WaveFormat { tag: 1, channels: 1, samples_per_sec: NATIVE, avg_bytes_per_sec: NATIVE * 2, block_align: 2, bits_per_sample: 16, cb_size: 0 });
        *wave = p;
        *format = SPDFID_WAVE_FORMAT_EX;
    }
    S_OK
}

static ENGINE_VTBL: EngineVtbl = EngineVtbl { query: engine_query, add_ref: counted, release: counted, speak: engine_speak, output_format: engine_format };
static WITH_TOKEN_VTBL: WithTokenVtbl = WithTokenVtbl { query: engine_query, add_ref: counted, release: counted, set_token, get_token };

// ---- la fabrica ----

#[repr(C)]
struct FactoryVtbl {
    query: Query,
    add_ref: Count,
    release: Count,
    create: unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    lock: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT,
}

unsafe extern "system" fn factory_query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: COM da punteros validos durante la llamada.
    unsafe {
        let ours = *iid == IID_IUNKNOWN || *iid == IID_CLASS_FACTORY;
        *out = if ours { this } else { std::ptr::null_mut() };
        if ours { S_OK } else { E_NOINTERFACE }
    }
}

unsafe extern "system" fn factory_create(_: *mut c_void, _: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    CREATED.fetch_add(1, Ordering::SeqCst);
    // SAFETY: como arriba.
    unsafe { engine_query(std::ptr::null_mut(), iid, out) }
}

unsafe extern "system" fn factory_lock(_: *mut c_void, _: i32) -> HRESULT {
    S_OK
}

static FACTORY_VTBL: FactoryVtbl = FactoryVtbl { query: factory_query, add_ref: counted, release: counted, create: factory_create, lock: factory_lock };
static FACTORY: Object<FactoryVtbl> = Object { vtbl: &FACTORY_VTBL };

/// La ficha de la voz de mentira.
fn token() -> io::Result<ComPtr> {
    let token = create(&CLSID_OBJECT_TOKEN, &IID_TOKEN_INIT)?;
    let id = wide("SILLAR_PRUEBA");
    // SAFETY: `InitFromDataKey` (posicion 25) recibe la categoria, el nombre y la clave.
    hr_check(unsafe {
        com_call!(token.as_ptr(), 25, fn(*const u16, *const u16, *const c_void) -> HRESULT, id.as_ptr(), id.as_ptr(), (&raw const KEY).cast())
    })?;
    Ok(token)
}

/// Una salida que no suena y que va diez veces mas deprisa de lo real.
struct Fake(Arc<Mutex<Speaker>>);

impl Output for Fake {
    fn write(&mut self, samples: &[f32]) -> io::Result<usize> {
        self.0.lock().unwrap().write(samples)
    }
    fn queued(&mut self) -> io::Result<usize> {
        let mut speaker = self.0.lock().unwrap();
        speaker.play(RATE as usize / 10);
        speaker.queued()
    }
    fn start(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().start()
    }
    fn stop(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().stop()
    }
    fn reset(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().reset()
    }
}

/// Lo que se avisa y lo que habria sonado al decir una frase.
struct Spoken {
    events: Vec<Event>,
    /// Con cuantas muestras sonadas llego cada aviso.
    at: Vec<usize>,
    played: Vec<f32>,
}

/// Dice `text` con la voz de mentira obedeciendo `orders`. Con sitio para pocas palabras, el motor
/// tiene que ir esperando a que suenen.
fn spoken(text: &str, muted: bool, orders: Receiver<Order>) -> io::Result<Spoken> {
    let speaker = Arc::new(Mutex::new(Speaker::default()));
    let events = Arc::new(Mutex::new(Vec::new()));
    let (told, heard) = (events.clone(), speaker.clone());
    let report = Closing { report: Box::new(move |e| told.lock().unwrap().push((e, heard.lock().unwrap().played.len()))), closed: Default::default() };
    let u = Utterance { text: text.into(), voice: String::new(), lang: String::new(), rate: 1.0, pitch: 1.0, volume: 1.0 };
    let out = speaker.clone();
    let mut open = move || Ok(Box::new(Fake(out.clone())) as Box<dyn Output>);
    let token = token().expect("ficha");
    say(&u, Some(&token), muted, &orders, &report, &mut open, PER_WORD * 3)?;
    let played = speaker.lock().unwrap().played.clone();
    let (events, at) = events.lock().unwrap().iter().copied().unzip();
    Ok(Spoken { events, at, played })
}

/// Hasta que `done`, con un tope para que un atasco no cuelgue la prueba.
fn until(what: &str, done: impl Fn() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(std::time::Instant::now() < end, "{what}");
        std::thread::yield_now();
    }
}

#[test]
fn a_made_up_voice_goes_through_sapi_to_our_output() {
    init_thread().unwrap();
    let Ok(api) = Classes::get() else { return };
    let mut cookie = 0_u32;
    // SAFETY: la fabrica es fija; `CLSCTX_INPROC_SERVER` y para varios usos.
    let registered = unsafe { (api.CoRegisterClassObject)(&CLSID_ENGINE, (&raw const FACTORY).cast(), 1, 1, &mut cookie) };
    assert_eq!(registered, 0);
    if create(&CLSID_SP_VOICE, &IID_SP_VOICE).is_err() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "OMITIDA a_made_up_voice_goes_through_sapi_to_our_output: no hay SAPI");
        return;
    }
    let word = |index| Event::Word { index, length: 3 };

    // Con quien da las ordenes vivo y sin ninguna: hasta el final.
    let whole = |text, muted| {
        let (_held, orders) = channel();
        spoken(text, muted, orders)
    };
    let first = whole("uno dos una mas fin", false);
    // A un administrador, SAPI no le deja usar una voz que no esta instalada en el equipo: se niega
    // sin llegar a pedir el motor.
    if let Err(e) = &first
        && e.to_string().contains("-2147024891")
        && CREATED.load(Ordering::SeqCst) == 0
        && elevated()
    {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "OMITIDA a_made_up_voice_goes_through_sapi_to_our_output: como administrador, SAPI no admite la voz de prueba");
        return;
    }
    let whole = |text, muted| {
        whole(text, muted).unwrap_or_else(|e| {
            panic!("no la dice: {e}; motores pedidos {}, frases empezadas {}", CREATED.load(Ordering::SeqCst), STARTED.load(Ordering::SeqCst))
        })
    };

    // Las muestras de `words` palabras, con lo que la conversion de frecuencia deje de holgura.
    let lasts = |played: &[f32], words: usize| played.len().abs_diff(PER_WORD * words) <= 256;

    let all = first.expect("la primera frase");
    assert_eq!(all.events, [Event::Start, word(0), word(4), word(8), word(12), word(16), Event::End]);
    assert!(lasts(&all.played, 5), "{}", all.played.len());
    assert!(all.played.iter().filter(|&&s| s != 0.0).count() > all.played.len() * 9 / 10);
    // Cada palabra se avisa cuando empieza a sonar: ni antes, ni ya pasada.
    for (k, &at) in all.at[1..=5].iter().enumerate() {
        assert!(at + 256 >= k * PER_WORD && at < k * PER_WORD + PER_WORD / 2 + 256, "palabra {k} con {at} muestras");
    }

    let quiet = whole("uno dos", true);
    assert_eq!(quiet.events, [Event::Start, word(0), word(4), Event::End]);
    assert!(lasts(&quiet.played, 2), "{}", quiet.played.len());
    assert!(quiet.played.iter().all(|&s| s == 0.0));

    // En pausa desde el principio y soltada con el motor esperando sitio: calla y SAPI queda libre.
    let (send, orders) = channel();
    send.send(Order::Pause).unwrap();
    let words = WORDS.load(Ordering::SeqCst);
    let speaking = std::thread::spawn(move || {
        init_thread().unwrap();
        spoken(&"uno ".repeat(20), false, orders).expect("la frase larga")
    });
    // En pausa se recogen cinco palabras (un segundo); con la septima ya no cabe mas.
    until("el motor no llego a la septima palabra", || WORDS.load(Ordering::SeqCst) >= words + 7);
    assert!(FINISHED.load(Ordering::SeqCst) < STARTED.load(Ordering::SeqCst));
    drop(send);
    until("soltar la frase no la acaba", || speaking.is_finished());
    let dropped = speaking.join().unwrap();
    assert_eq!((dropped.events, dropped.played), (vec![Event::Start], Vec::new()));
    until("el motor sigue dentro", || FINISHED.load(Ordering::SeqCst) == STARTED.load(Ordering::SeqCst));
    // Y puede volver a hablar.
    assert_eq!(whole("uno", false).events, [Event::Start, word(0), Event::End]);
    // SAFETY: se retira lo registrado.
    unsafe { (api.CoRevokeClassObject)(cookie) };
}
