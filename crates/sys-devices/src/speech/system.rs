//! SAPI con las voces "OneCore" (las que tambien ensena Chrome). Cada frase habla en un hilo
//! propio, que recoge sus sucesos y obedece las ordenes; solo habla una a la vez.
//!
//! SAPI no toca el altavoz: sintetiza a un flujo nuestro ([`super::stream`]) y lo que suena lo
//! manda [`super::player`] por la misma salida que el resto del sonido. Con la salida de SAPI,
//! silenciar solo afectaba a lo que aun no habia puesto en su cola y la pausa esperaba al final
//! de una palabra.

use super::player::{Output, Player, RATE};
use super::stream::{Pcm, stream};
use super::{Closing, Event, Failure, Playing, Report, Speech, Utterance, Voice};
use sillar_sys::media::audio::AudioOutput;
use sillar_sys_ffi::com::{ComPtr, Combase, GUID, guid, hr_check};
use sillar_sys_ffi::com_call;
use sillar_sys_ffi::dll_api;
use sillar_sys_ffi::w32::HRESULT;
use std::ffi::c_void;
use std::io;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

dll_api! { struct Ole from "combase.dll" {
    fn CoTaskMemFree(p: *mut c_void);
}}

dll_api! { struct Kernel from "kernel32.dll" {
    fn LCIDToLocaleName(lcid: u32, name: *mut u16, length: i32, flags: u32) -> i32;
}}

/// Las voces que instala Windows para leer en voz alta.
const CATEGORY: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Speech_OneCore\\Voices";

/// `CLSCTX_ALL`.
const CLSCTX_ALL: u32 = 23;

const CLSID_SP_VOICE: GUID = guid(0x96749377, 0x3391, 0x11d2, [0x9e, 0xe3, 0x00, 0xc0, 0x4f, 0x79, 0x73, 0x96]);
const CLSID_SP_CATEGORY: GUID = guid(0xa910187f, 0x0c7a, 0x45ac, [0x92, 0xcc, 0x59, 0xed, 0xaf, 0xb7, 0x7b, 0x53]);
const IID_SP_VOICE: GUID = guid(0x6c44df74, 0x72b9, 0x4992, [0xa1, 0xec, 0xef, 0x99, 0x6e, 0x04, 0x22, 0xd4]);
const IID_SP_CATEGORY: GUID = guid(0x2d3d3845, 0x39af, 0x4850, [0xbb, 0xf9, 0x40, 0xb4, 0x97, 0x80, 0x01, 0x1d]);
const CLSID_SP_STREAM: GUID = guid(0x715d9c59, 0x4442, 0x11d2, [0x96, 0x05, 0x00, 0xc0, 0x4f, 0x8e, 0xe6, 0x28]);
const IID_SP_STREAM: GUID = guid(0x12e3cca9, 0x7518, 0x44c5, [0xa5, 0xe7, 0xba, 0x5a, 0x79, 0xcb, 0x92, 0x9e]);
/// El formato de un flujo descrito con un `WAVEFORMATEX`.
const SPDFID_WAVE_FORMAT_EX: GUID = guid(0xc31adbae, 0x527f, 0x4ff5, [0xa2, 0x30, 0xf6, 0x2b, 0xb6, 0x1f, 0xf7, 0x0c]);

/// Cada cuanto se repone la salida y se recogen los sucesos.
const STEP: Duration = Duration::from_millis(10);
/// Lo ya recogido de la cola por el motor de sonido aun tarda esto en sonar: pararla antes
/// cortaria el final.
const TAIL: Duration = Duration::from_millis(50);
/// Lo que cabe en la salida de sonido.
const DEVICE_BUFFER_MS: u32 = 300;
/// Lo sintetizado sin recoger a partir de lo cual SAPI espera: medio minuto.
const BUFFERED: usize = RATE as usize * 2 * 30;
/// Salidas de sonido seguidas que pueden fallar antes de dar la frase por perdida.
const LOST_OUTPUTS: u32 = 3;

/// Posiciones en las tablas virtuales.
mod slot {
    // ISpDataKey (tras IUnknown), del que heredan la categoria y la voz instalada.
    pub const GET_STRING: usize = 6;
    pub const OPEN_KEY: usize = 9;
    // ISpObjectTokenCategory.
    pub const SET_ID: usize = 15;
    pub const ENUM_TOKENS: usize = 18;
    pub const GET_DEFAULT_ID: usize = 20;
    // IEnumSpObjectTokens.
    pub const NEXT: usize = 3;
    // ISpObjectToken.
    pub const TOKEN_ID: usize = 16;
    // ISpEventSource e ISpVoice.
    pub const SET_INTEREST: usize = 10;
    pub const GET_EVENTS: usize = 11;
    pub const SET_OUTPUT: usize = 13;
    pub const SET_VOICE: usize = 18;
    pub const SPEAK: usize = 20;
    pub const SET_RATE: usize = 28;
    pub const SET_VOLUME: usize = 30;
    pub const WAIT_UNTIL_DONE: usize = 32;
    // ISpStream.
    pub const SET_BASE_STREAM: usize = 15;
}

// SPEVENTENUM.
const SPEI_WORD_BOUNDARY: u32 = 5;
const SPEI_SENTENCE_BOUNDARY: u32 = 7;
/// Los dos bits que SAPI exige en una mascara de sucesos.
const SPFEI_FLAGCHECK: u64 = (1 << 30) | (1 << 33);
// SPEAKFLAGS.
const SPF_ASYNC: u32 = 1;
const SPF_PURGEBEFORESPEAK: u32 = 2;
const SPF_IS_XML: u32 = 8;
const SPF_IS_NOT_XML: u32 = 16;

/// `WAVEFORMATEX` de PCM de 16 bits en un canal.
#[repr(C)]
struct WaveFormat {
    tag: u16,
    channels: u16,
    samples_per_sec: u32,
    avg_bytes_per_sec: u32,
    block_align: u16,
    bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct SpEvent {
    /// `eEventId` en los 16 bits bajos.
    id: u32,
    stream: u32,
    offset: u64,
    wparam: usize,
    lparam: isize,
}

#[derive(Debug)]
pub(super) struct Windows;

enum Order {
    Pause,
    Resume,
    Mute(bool),
}

struct Handle(Sender<Order>);

impl Playing for Handle {
    fn pause(&self) {
        let _ = self.0.send(Order::Pause);
    }

    fn resume(&self) {
        let _ = self.0.send(Order::Resume);
    }

    fn set_muted(&self, muted: bool) {
        let _ = self.0.send(Order::Mute(muted));
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn init_thread() -> io::Result<()> {
    crate::winrt::init_thread()
}

fn create(clsid: &GUID, iid: &GUID) -> io::Result<ComPtr> {
    let api = Combase::get()?;
    let mut out = std::ptr::null_mut();
    // SAFETY: `out` recibe una referencia a la interfaz pedida.
    hr_check(unsafe { (api.CoCreateInstance)(clsid, std::ptr::null_mut(), CLSCTX_ALL, iid, &mut out) })?;
    // SAFETY: con exito es un puntero con su referencia.
    unsafe { ComPtr::from_raw(out) }.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
}

/// El texto que escribe `call`, que se libera despues.
fn taken(call: impl FnOnce(*mut *mut u16) -> HRESULT) -> io::Result<String> {
    let ole = Ole::get()?;
    let mut p: *mut u16 = std::ptr::null_mut();
    hr_check(call(&mut p))?;
    if p.is_null() {
        return Ok(String::new());
    }
    // SAFETY: SAPI devuelve un texto acabado en cero, reservado con `CoTaskMemAlloc`.
    unsafe {
        let mut n = 0;
        while n < 4096 && *p.add(n) != 0 {
            n += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        (ole.CoTaskMemFree)(p.cast());
        Ok(s)
    }
}

/// Un valor de texto de una clave de datos; `None`, el de la propia clave.
fn string(key: &ComPtr, name: Option<&str>) -> io::Result<String> {
    let name = name.map(wide);
    let name = name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr());
    // SAFETY: `GetStringValue` recibe un nombre (o nulo) y escribe un texto nuevo.
    taken(|out| unsafe { com_call!(key.as_ptr(), slot::GET_STRING, fn(*const u16, *mut *mut u16) -> HRESULT, name, out) })
}

/// La etiqueta BCP 47 de un atributo `Language` (LCID en hexadecimal, quiza varios).
pub(super) fn lcid(attribute: &str) -> Option<u32> {
    u32::from_str_radix(attribute.split(';').next()?.trim(), 16).ok()
}

fn locale(id: u32) -> String {
    let Ok(api) = Kernel::get() else { return String::new() };
    let mut name = [0_u16; 85];
    // SAFETY: `name` tiene las unidades que se dicen.
    let n = unsafe { (api.LCIDToLocaleName)(id, name.as_mut_ptr(), name.len() as i32, 0) };
    String::from_utf16_lossy(&name[..usize::try_from(n - 1).unwrap_or(0)])
}

/// Las voces instaladas: su ficha, lo que se ensena y si es la de siempre.
fn installed() -> io::Result<Vec<(ComPtr, Voice)>> {
    init_thread()?;
    let category = create(&CLSID_SP_CATEGORY, &IID_SP_CATEGORY)?;
    let id = wide(CATEGORY);
    // SAFETY: `SetId` recibe el nombre y si crear la clave (no).
    hr_check(unsafe { com_call!(category.as_ptr(), slot::SET_ID, fn(*const u16, i32) -> HRESULT, id.as_ptr(), 0) })?;
    // SAFETY: `GetDefaultTokenId` escribe un texto nuevo.
    let default = taken(|out| unsafe { com_call!(category.as_ptr(), slot::GET_DEFAULT_ID, fn(*mut *mut u16) -> HRESULT, out) }).unwrap_or_default();
    let mut list = std::ptr::null_mut();
    // SAFETY: sin filtros; `list` recibe la enumeracion.
    hr_check(unsafe {
        com_call!(category.as_ptr(), slot::ENUM_TOKENS, fn(*const u16, *const u16, *mut *mut c_void) -> HRESULT, std::ptr::null(), std::ptr::null(), &mut list)
    })?;
    // SAFETY: con exito es un puntero con su referencia.
    let list = unsafe { ComPtr::from_raw(list) }.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    let mut out = Vec::new();
    while out.len() < 256 {
        let mut token = std::ptr::null_mut();
        let mut fetched = 0_u32;
        // SAFETY: se pide una ficha: `token` y `fetched` la reciben.
        let hr = unsafe { com_call!(list.as_ptr(), slot::NEXT, fn(u32, *mut *mut c_void, *mut u32) -> HRESULT, 1, &mut token, &mut fetched) };
        // SAFETY: si devolvio una, es un puntero con su referencia.
        let Some(token) = (unsafe { ComPtr::from_raw(token) }).filter(|_| hr == 0 && fetched == 1) else { break };
        let name = string(&token, None)?;
        let mut attributes = std::ptr::null_mut();
        let key = wide("Attributes");
        // SAFETY: `OpenKey` recibe el nombre y escribe la subclave.
        let opened = unsafe { com_call!(token.as_ptr(), slot::OPEN_KEY, fn(*const u16, *mut *mut c_void) -> HRESULT, key.as_ptr(), &mut attributes) };
        // SAFETY: si la abrio, es un puntero con su referencia.
        let language = unsafe { ComPtr::from_raw(attributes) }.filter(|_| opened >= 0).and_then(|a| string(&a, Some("Language")).ok());
        let lang = language.as_deref().and_then(lcid).map(locale).unwrap_or_default();
        // SAFETY: `GetId` escribe un texto nuevo.
        let own = taken(|p| unsafe { com_call!(token.as_ptr(), slot::TOKEN_ID, fn(*mut *mut u16) -> HRESULT, p) }).unwrap_or_default();
        if !name.is_empty() {
            out.push((token, Voice { name, lang, default: !default.is_empty() && own.eq_ignore_ascii_case(&default) }));
        }
    }
    Ok(out)
}

/// Como Chrome: la de siempre va la primera y es la unica marcada.
fn ordered(mut voices: Vec<Voice>) -> Vec<Voice> {
    voices.sort_by_key(|v| !v.default);
    for (i, v) in voices.iter_mut().enumerate() {
        v.default = i == 0;
    }
    voices
}

/// El XML con el que se pide otro tono y, por cada unidad de la entrada, su posicion en el texto.
pub(super) fn pitched(text: &str, pitch: f32) -> (Vec<u16>, Vec<u32>) {
    let shift = ((pitch - 1.0) * 10.0).round().clamp(-10.0, 10.0) as i32;
    let open = format!("<pitch absmiddle=\"{shift}\">");
    let mut xml: Vec<u16> = open.encode_utf16().collect();
    let mut at = vec![0_u32; xml.len()];
    let mut index = 0_u32;
    for c in text.chars() {
        let mut buf = [0_u8; 4];
        let piece: &str = match c {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            _ => c.encode_utf8(&mut buf),
        };
        for (i, unit) in piece.encode_utf16().enumerate() {
            xml.push(unit);
            // Un par suplente conserva sus dos posiciones.
            at.push(index + if c.len_utf16() == 2 { i as u32 } else { 0 });
        }
        index += c.len_utf16() as u32;
    }
    for unit in "</pitch>".encode_utf16() {
        xml.push(unit);
        at.push(index);
    }
    xml.push(0);
    (xml, at)
}

/// Como Chrome: de 0,1 a 10 veces en la escala de -10 a 10, donde cada 10 es triplicar.
pub(super) fn sapi_rate(rate: f32) -> i32 {
    (10.0 * f64::from(rate.max(0.01)).ln() / 3.0_f64.ln()).clamp(-10.0, 10.0) as i32
}

fn chosen(u: &Utterance, voices: Vec<(ComPtr, Voice)>) -> Result<Option<ComPtr>, Failure> {
    if !u.voice.is_empty() {
        return voices.into_iter().find(|(_, v)| v.name == u.voice).map(|(t, _)| Some(t)).ok_or(Failure::VoiceUnavailable);
    }
    if u.lang.is_empty() {
        // La de siempre de la lista, no la de la SAPI clasica.
        let at = voices.iter().position(|(_, v)| v.default).unwrap_or(0);
        return Ok(voices.into_iter().nth(at).map(|(t, _)| t));
    }
    let want = u.lang.to_ascii_lowercase();
    let primary = want.split('-').next().unwrap_or_default().to_string();
    let found = voices
        .iter()
        .position(|(_, v)| v.lang.eq_ignore_ascii_case(&want))
        .or_else(|| voices.iter().position(|(_, v)| v.lang.split('-').next().is_some_and(|p| p.eq_ignore_ascii_case(&primary))));
    let mut voices = voices;
    found.map(|i| Some(voices.swap_remove(i).0)).ok_or(Failure::LanguageUnavailable)
}

/// El `ISpStream` por el que SAPI escribe en `pcm`.
fn sink(pcm: std::sync::Arc<Pcm>) -> io::Result<ComPtr> {
    // SAFETY: `stream` entrega un `IStream` con su referencia.
    let base = unsafe { ComPtr::from_raw(stream(pcm)) }.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    let out = create(&CLSID_SP_STREAM, &IID_SP_STREAM)?;
    let format = WaveFormat { tag: 1, channels: 1, samples_per_sec: RATE, avg_bytes_per_sec: RATE * 2, block_align: 2, bits_per_sample: 16, cb_size: 0 };
    // SAFETY: `SetBaseStream` toma su referencia del flujo y copia el formato.
    hr_check(unsafe {
        com_call!(
            out.as_ptr(),
            slot::SET_BASE_STREAM,
            fn(*mut c_void, *const GUID, *const WaveFormat) -> HRESULT,
            base.as_ptr(),
            &SPDFID_WAVE_FORMAT_EX,
            &format
        )
    })?;
    Ok(out)
}

/// El siguiente suceso de `voice`.
fn event(voice: &ComPtr) -> Option<SpEvent> {
    let mut event = SpEvent { id: 0, stream: 0, offset: 0, wparam: 0, lparam: 0 };
    let mut fetched = 0_u32;
    // SAFETY: se pide un suceso: `event` tiene la disposicion de `SPEVENT`. Los de la mascara que
    // se pide no traen memoria que liberar.
    let hr = unsafe { com_call!(voice.as_ptr(), slot::GET_EVENTS, fn(u32, *mut SpEvent, *mut u32) -> HRESULT, 1, &mut event, &mut fetched) };
    (hr >= 0 && fetched == 1).then_some(event)
}

/// Abre la salida de sonido de una frase.
type Open<'a> = &'a mut dyn FnMut() -> io::Result<Box<dyn Output>>;

impl Output for AudioOutput {
    fn write(&mut self, samples: &[f32]) -> io::Result<usize> {
        AudioOutput::write(self, samples)
    }
    fn queued(&mut self) -> io::Result<usize> {
        self.queued_frames().map(|n| n as usize)
    }
    fn start(&mut self) -> io::Result<()> {
        AudioOutput::start(self)
    }
    fn stop(&mut self) -> io::Result<()> {
        AudioOutput::stop(self)
    }
    fn reset(&mut self) -> io::Result<()> {
        AudioOutput::reset(self)
    }
}

/// Habla hasta acabar o hasta que se suelte el `Handle`.
fn run(u: &Utterance, muted: bool, orders: &Receiver<Order>, report: &Closing) -> Result<(), Failure> {
    let token = chosen(u, installed().map_err(|_| Failure::Synthesis)?)?;
    let mut open = || AudioOutput::open(RATE, 1, DEVICE_BUFFER_MS, None).map(|o| Box::new(o) as Box<dyn Output>);
    say(u, token.as_ref(), muted, orders, report, &mut open, BUFFERED).map_err(|_| Failure::Synthesis)
}

/// Anade a un error en que paso de decir una frase salio.
fn at_step(step: &'static str) -> impl Fn(io::Error) -> io::Error {
    move |e| io::Error::new(e.kind(), format!("{step}: {e}"))
}

/// Dice `u` con la voz de `token` (la de siempre de SAPI si no hay) por la salida que da `open`,
/// con `buffered` bytes sintetizados por delante como mucho.
fn say(u: &Utterance, token: Option<&ComPtr>, muted: bool, orders: &Receiver<Order>, report: &Closing, open: Open, buffered: usize) -> io::Result<()> {
    let voice = create(&CLSID_SP_VOICE, &IID_SP_VOICE).map_err(at_step("crear la voz"))?;
    let v = voice.as_ptr();
    let pcm = Pcm::new(buffered);
    let stream = sink(pcm.clone()).map_err(at_step("crear el flujo"))?;
    let mut out = open().map_err(at_step("abrir la salida"))?;
    let interest = SPFEI_FLAGCHECK | (1 << SPEI_WORD_BOUNDARY) | (1 << SPEI_SENTENCE_BOUNDARY);
    let loud = (u.volume.clamp(0.0, 1.0) * 100.0).round() as u16;
    // SAFETY: cada llamada usa la firma de su posicion en `ISpVoice`; los punteros viven la llamada.
    unsafe {
        // Antes que nada, para que nada salga por la salida de SAPI; con su formato (sin cambios).
        hr_check(com_call!(v, slot::SET_OUTPUT, fn(*mut c_void, i32) -> HRESULT, stream.as_ptr(), 0)).map_err(at_step("poner la salida"))?;
        if let Some(t) = token {
            hr_check(com_call!(v, slot::SET_VOICE, fn(*mut c_void) -> HRESULT, t.as_ptr())).map_err(at_step("poner la voz"))?;
        }
        hr_check(com_call!(v, slot::SET_INTEREST, fn(u64, u64) -> HRESULT, interest, interest)).map_err(at_step("pedir los avisos"))?;
        hr_check(com_call!(v, slot::SET_RATE, fn(i32) -> HRESULT, sapi_rate(u.rate))).map_err(at_step("poner la velocidad"))?;
        hr_check(com_call!(v, slot::SET_VOLUME, fn(u16) -> HRESULT, loud)).map_err(at_step("poner el volumen"))?;
    }
    let (input, at, flags) = if u.pitch == 1.0 {
        (wide(&u.text), None, SPF_IS_NOT_XML)
    } else {
        let (xml, at) = pitched(&u.text, u.pitch);
        (xml, Some(at), SPF_IS_XML)
    };
    let speak = |text: *const u16, flags: u32| {
        // SAFETY: `text` es nulo o acaba en cero; con `SPF_ASYNC` SAPI copia lo que necesita.
        unsafe { com_call!(v, slot::SPEAK, fn(*const u16, u32, *mut u32) -> HRESULT, text, flags, std::ptr::null_mut()) }
    };
    hr_check(speak(input.as_ptr(), flags | SPF_ASYNC)).map_err(at_step("hablar"))?;
    report.say(Event::Start);
    let position = |p: isize| {
        let p = usize::try_from(p).unwrap_or(0);
        at.as_ref().map_or(p as u32, |at| at.get(p).copied().unwrap_or(0))
    };
    let mut player = Player::new(muted);
    let mut lost = 0;
    let mut tell = |event| report.say(event);
    let result = loop {
        let order = match orders.recv_timeout(STEP) {
            Ok(Order::Pause) => player.pause(out.as_mut(), &mut tell),
            Ok(Order::Resume) => {
                player.resume();
                Ok(())
            }
            Ok(Order::Mute(muted)) => player.mute(muted, out.as_mut(), &mut tell),
            Err(RecvTimeoutError::Timeout) => Ok(()),
            Err(RecvTimeoutError::Disconnected) => break Ok(()),
        };
        // Se mira antes que los sucesos: acabada la sintesis, ya estan todos.
        // SAFETY: `WaitUntilDone` recibe los milisegundos.
        let done = unsafe { com_call!(v, slot::WAIT_UNTIL_DONE, fn(u32) -> HRESULT, 0) } == 0;
        while let Some(e) = self::event(&voice) {
            let length = u32::try_from(e.wparam).unwrap_or(0);
            // La posicion en el flujo viene en bytes.
            match e.id & 0xffff {
                SPEI_WORD_BOUNDARY => player.mark(e.offset / 2, Event::Word { index: position(e.lparam), length }),
                SPEI_SENTENCE_BOUNDARY => player.mark(e.offset / 2, Event::Sentence { index: position(e.lparam), length }),
                _ => {}
            }
        }
        player.push(pcm.take(player.wanted()));
        match order.and_then(|()| player.step(out.as_mut(), &mut tell)) {
            Ok(()) => lost = 0,
            // La salida ha desaparecido (se ha quitado el altavoz): se sigue por la que haya.
            Err(e) => {
                lost += 1;
                player.lost();
                match open() {
                    Ok(other) if lost < LOST_OUTPUTS => out = other,
                    _ => break Err(at_step("escribir en la salida")(e)),
                }
            }
        }
        if done && pcm.is_empty() && player.drained() {
            player.finish(&mut tell);
            std::thread::sleep(TAIL);
            tell(Event::End);
            break Ok(());
        }
    };
    // Callar ya; despues se suelta a SAPI, que quiza este esperando sitio, y se vacia su cola.
    let _ = out.stop();
    pcm.cancel();
    let _ = speak(std::ptr::null(), SPF_PURGEBEFORESPEAK);
    result
}

impl Speech for Windows {
    fn voices(&self) -> Vec<Voice> {
        ordered(installed().map(|v| v.into_iter().map(|(_, voice)| voice).collect()).unwrap_or_default())
    }

    fn speak(&self, u: &Utterance, muted: bool, report: Report) -> Box<dyn Playing> {
        let (send, orders) = channel();
        let u = u.clone();
        super::on_thread(std::thread::Builder::new().name("sillar-voz".into()), report, move |report| run(&u, muted, &orders, report));
        Box::new(Handle(send))
    }
}

#[cfg(test)]
mod fake_engine;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::winrt::sdk;

    /// Solo lee las cabeceras: no usa ninguna voz.
    #[test]
    fn the_layout_matches_the_sdk() {
        let Some(h) = sdk::header("um\\sapi.h") else {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "OMITIDA the_layout_matches_the_sdk: no hay SDK de Windows");
            return;
        };
        sdk::check(&h, "ISpDataKey", None, 3, &[("GetStringValue", slot::GET_STRING), ("OpenKey", slot::OPEN_KEY)]);
        sdk::check(
            &h,
            "ISpObjectTokenCategory",
            Some(&IID_SP_CATEGORY),
            15,
            &[("SetId", slot::SET_ID), ("EnumTokens", slot::ENUM_TOKENS), ("GetDefaultTokenId", slot::GET_DEFAULT_ID)],
        );
        sdk::check(&h, "IEnumSpObjectTokens", None, 3, &[("Next", slot::NEXT)]);
        sdk::check(&h, "ISpObjectToken", None, 15, &[("GetId", slot::TOKEN_ID)]);
        sdk::check(&h, "ISpEventSource", None, 10, &[("SetInterest", slot::SET_INTEREST), ("GetEvents", slot::GET_EVENTS)]);
        let voice = [
            ("SetOutput", slot::SET_OUTPUT),
            ("SetVoice", slot::SET_VOICE),
            ("Speak", slot::SPEAK),
            ("SetRate", slot::SET_RATE),
            ("SetVolume", slot::SET_VOLUME),
            ("WaitUntilDone", slot::WAIT_UNTIL_DONE),
        ];
        sdk::check(&h, "ISpVoice", Some(&IID_SP_VOICE), 13, &voice);
        sdk::check(&h, "ISpStream", Some(&IID_SP_STREAM), 15, &[("SetBaseStream", slot::SET_BASE_STREAM)]);
        for clsid in [&CLSID_SP_VOICE, &CLSID_SP_CATEGORY, &CLSID_SP_STREAM] {
            let uuid = sdk::text(clsid).to_ascii_uppercase();
            assert!(h.contains(&format!("DECLSPEC_UUID(\"{uuid}\")")), "{uuid}");
        }
        assert_eq!(std::mem::size_of::<SpEvent>(), 32);
    }

    #[test]
    fn positions_of_a_changed_pitch_are_those_of_the_text() {
        let (xml, at) = pitched("a<b", 1.5);
        let s = String::from_utf16_lossy(&xml[..xml.len() - 1]);
        assert_eq!(s, "<pitch absmiddle=\"5\">a&lt;b</pitch>");
        let b = s.rfind('b').unwrap();
        assert_eq!(at[b], 2);
        assert_eq!(sapi_rate(1.0), 0);
        assert_eq!(sapi_rate(3.0), 10);
        assert_eq!(sapi_rate(0.1), -10);
        assert_eq!(lcid("409;9"), Some(0x409));
        let voice = |name: &str, default| Voice { name: name.into(), lang: String::new(), default };
        assert_eq!(ordered(vec![voice("a", false), voice("b", true)]), [voice("b", true), voice("a", false)]);
        assert_eq!(ordered(vec![voice("a", false)]), [voice("a", true)]);
    }
}
