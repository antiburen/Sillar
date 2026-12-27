//! `speechSynthesis` desde los scripts (`speech.js`), con el navegador de mentira: lo que sale de la
//! ventana y lo que se le dice a mano. La cola y quien puede hablar se prueban en `sillar-devices`; el
//! recorrido entero en `crates/browser/tests/speech.rs`. Nada suena.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::devices::*;
use sillar_webapi::*;
use std::cell::Cell;
use std::rc::Rc;

const HTML: &str = "<!DOCTYPE html><html><head></head><body></body></html>";

fn open(url: &str, devices: bool) -> (Window, Rc<Shared>) {
    let shared = Rc::new(Shared { seed: Cell::new(1), ..Default::default() });
    shared.devices.set(devices);
    window_with_shared(HTML, WindowOptions { url: url.into(), ..Default::default() }, shared)
}

fn page() -> (Window, Rc<Shared>) {
    let (mut w, sh) = open("https://example.test/page.html", true);
    js(
        &mut w,
        "self.log = []; self.thrown = f => { try { f(); return 'nada'; } catch (e) { return e.name + ': ' + e.message; } };
         self.said = text => { const u = new SpeechSynthesisUtterance(text);
           for (const t of ['start', 'end', 'pause', 'resume', 'boundary']) u.addEventListener(t, e => log.push([text, t, e.charIndex, e.charLength, e.name].join(' ')));
           u.onerror = e => log.push(text + ' ' + e.error);
           return u; };",
    );
    (w, sh)
}

fn take(sh: &Shared) -> Vec<DeviceOp> {
    std::mem::take(&mut *sh.device_ops.borrow_mut())
}

fn deliver(w: &mut Window, events: &[DeviceEvent]) {
    for ev in events {
        w.device_event(ev.clone());
    }
    w.run_tasks(100);
}

fn spoke(id: u32, mark: SpeechMark, index: u32, length: u32) -> DeviceEvent {
    DeviceEvent::Spoke { id, mark, index, length }
}

fn log(w: &mut Window) -> String {
    js(w, "{ const out = log.join('|'); log.length = 0; out }")
}

#[test]
fn speech_needs_an_embedder_with_devices_and_has_the_shape_of_chrome() {
    let names = "[typeof SpeechSynthesis, typeof SpeechSynthesisUtterance, typeof SpeechSynthesisVoice, 'speechSynthesis' in window].join()";
    let (mut w, _) = open("https://example.test/", false);
    assert_eq!(js(&mut w, names), "undefined,undefined,undefined,false");
    // Como Chrome, tambien en contextos inseguros.
    let (mut w, _) = open("http://example.test/", true);
    assert_eq!(js(&mut w, names), "function,function,function,true");
    let (mut w, _) = page();
    let script = "const members = C => Object.getOwnPropertyNames(C.prototype).filter(n => n !== 'constructor').sort().join(' ');
        [SpeechSynthesis, SpeechSynthesisUtterance, SpeechSynthesisVoice, SpeechSynthesisEvent, SpeechSynthesisErrorEvent]
        .map(C => C.name + ':' + C.length + ' ' + Object.getPrototypeOf(C.prototype).constructor.name + ' ' + members(C)).join('\\n')";
    assert_eq!(
        js(&mut w, script),
        "SpeechSynthesis:0 EventTarget cancel getVoices onvoiceschanged pause paused pending resume speak speaking\n\
         SpeechSynthesisUtterance:0 EventTarget lang onboundary onend onerror onmark onpause onresume onstart pitch rate text voice volume\n\
         SpeechSynthesisVoice:0 Object default lang localService name voiceURI\n\
         SpeechSynthesisEvent:2 Event charIndex charLength elapsedTime name utterance\n\
         SpeechSynthesisErrorEvent:2 SpeechSynthesisEvent error"
    );
    assert_eq!(
        js(
            &mut w,
            "const u = new SpeechSynthesisUtterance('a'); JSON.stringify([u.text, u.lang, u.voice, u.volume, u.rate, u.pitch, new SpeechSynthesisUtterance().text])"
        ),
        "[\"a\",\"\",null,1,1,1,\"\"]"
    );
    assert_eq!(js(&mut w, "u.rate = 100; u.volume = 5; u.pitch = -3; JSON.stringify([u.rate, u.volume, u.pitch])"), "[10,1,0]");
    assert_eq!(
        js(&mut w, "thrown(() => u.rate = 'x')"),
        "TypeError: Failed to set the 'rate' property on 'SpeechSynthesisUtterance': The provided float value is non-finite."
    );
    assert_eq!(
        js(&mut w, "thrown(() => u.voice = 1)"),
        "TypeError: Failed to set the 'voice' property on 'SpeechSynthesisUtterance': Failed to convert value to 'SpeechSynthesisVoice'."
    );
    assert_eq!(
        js(&mut w, "thrown(() => speechSynthesis.speak(1))"),
        "TypeError: Failed to execute 'speak' on 'SpeechSynthesis': parameter 1 is not of type 'SpeechSynthesisUtterance'."
    );
    assert_eq!(js(&mut w, "thrown(() => new SpeechSynthesis())"), "TypeError: Illegal constructor");
    assert_eq!(
        js(&mut w, "const get = Object.getOwnPropertyDescriptor(window, 'speechSynthesis').get; thrown(() => get.call({}))"),
        "TypeError: Illegal invocation"
    );
    assert_eq!(js(&mut w, "[speechSynthesis, window.speechSynthesis, get.call(window), get()].every(s => s instanceof SpeechSynthesis)"), "true");
    assert_eq!(
        js(
            &mut w,
            "const e = new SpeechSynthesisErrorEvent('error', { utterance: u, error: 'canceled' }); [e.error, e.utterance === u, e.charIndex, e.isTrusted].join()"
        ),
        "canceled,true,0,false"
    );
}

#[test]
fn voices_arrive_after_asking() {
    let (mut w, sh) = page();
    assert!(take(&sh).is_empty());
    js(&mut w, "speechSynthesis.onvoiceschanged = () => log.push('voces ' + speechSynthesis.getVoices().length)");
    assert_eq!(take(&sh), [DeviceOp::ListVoices {}]);
    assert_eq!(js(&mut w, "speechSynthesis.getVoices().length"), "0");
    // Si no se pudo leer no hay cambio que contar, y `getVoices` la vuelve a pedir, una vez.
    deliver(&mut w, &[DeviceEvent::Voices { voices: vec![] }]);
    assert_eq!(log(&mut w), "");
    assert_eq!(js(&mut w, "speechSynthesis.getVoices().length + speechSynthesis.getVoices().length"), "0");
    assert_eq!(take(&sh), [DeviceOp::ListVoices {}]);
    let voice = |name: &str, lang: &str, default| VoiceInfo { name: name.into(), lang: lang.into(), default };
    deliver(&mut w, &[DeviceEvent::Voices { voices: vec![voice("Uno", "es-ES", false), voice("Two", "en-US", true)] }]);
    assert_eq!(log(&mut w), "voces 2");
    let script = "const [a, b] = speechSynthesis.getVoices();
        [a.name, a.voiceURI, a.lang, a.localService, a.default, b.default, a === speechSynthesis.getVoices()[0], speechSynthesis.getVoices() !== speechSynthesis.getVoices()].join()";
    assert_eq!(js(&mut w, script), "Uno,Uno,es-ES,true,false,true,true,true");
    js(&mut w, "const u = new SpeechSynthesisUtterance('hola'); u.voice = b; u.lang = 'en'; u.rate = 2; speechSynthesis.speak(u)");
    assert_eq!(take(&sh), [DeviceOp::Speak { id: 1, text: "hola".into(), voice: "Two".into(), lang: "en".into(), rate: 2.0, pitch: 1.0, volume: 1.0 }]);
}

#[test]
fn utterances_report_their_progress_and_order() {
    let (mut w, sh) = page();
    js(&mut w, "self.s = speechSynthesis; s.speak(said('uno dos')); s.speak(said('tres'))");
    assert_eq!(js(&mut w, "[s.speaking, s.pending, s.paused].join()"), "true,true,false");
    assert_eq!(take(&sh).len(), 3);
    deliver(&mut w, &[spoke(1, SpeechMark::Start, 0, 0), spoke(1, SpeechMark::Word, 4, 3), spoke(1, SpeechMark::End, 7, 0)]);
    assert_eq!(log(&mut w), "uno dos start 0 0 |uno dos boundary 4 3 word|uno dos end 7 0 ");
    assert_eq!(js(&mut w, "[s.speaking, s.pending].join()"), "true,false");
    js(&mut w, "s.pause()");
    w.run_tasks(100);
    assert_eq!(take(&sh), [DeviceOp::PauseSpeech { paused: true }]);
    deliver(&mut w, &[spoke(2, SpeechMark::Pause, 0, 0)]);
    assert_eq!(js(&mut w, "s.paused"), "true");
    js(&mut w, "s.resume()");
    deliver(&mut w, &[spoke(2, SpeechMark::Resume, 0, 0)]);
    assert_eq!(js(&mut w, "s.paused"), "false");
    // Cancelar vacia la cola al momento; cada frase se entera despues.
    log(&mut w);
    js(&mut w, "s.speak(said('cuatro')); s.cancel()");
    assert_eq!(js(&mut w, "[s.speaking, s.pending].join()"), "false,false");
    deliver(&mut w, &[DeviceEvent::SpeechFailed { id: 2, error: SpeechError::Interrupted }, DeviceEvent::SpeechFailed { id: 3, error: SpeechError::Canceled }]);
    assert_eq!(log(&mut w), "tres interrupted|cuatro canceled");
    // Lo que no se dejo decir.
    js(&mut w, "s.speak(said('cinco'))");
    deliver(&mut w, &[DeviceEvent::SpeechFailed { id: 4, error: SpeechError::NotAllowed }]);
    assert_eq!(log(&mut w), "cinco not-allowed");
    assert_eq!(js(&mut w, "s.speaking"), "false");
}

#[test]
fn huge_texts_fail_here_without_being_sent() {
    let (mut w, sh) = page();
    js(
        &mut w,
        "const u = new SpeechSynthesisUtterance('a'.repeat(32767)), v = new SpeechSynthesisUtterance('b'.repeat(32768)), l = new SpeechSynthesisUtterance('c');
         l.lang = 'x'.repeat(257); v.onerror = e => log.push('texto ' + e.error); l.onerror = e => log.push('idioma ' + e.error);
         speechSynthesis.speak(u); speechSynthesis.speak(v); speechSynthesis.speak(l)",
    );
    let ops = take(&sh);
    assert!(matches!(ops.as_slice(), [DeviceOp::ListVoices {}, DeviceOp::Speak { text, .. }] if text.len() == 32767), "{}", ops.len());
    assert_eq!(log(&mut w), "");
    w.run_tasks(100);
    assert_eq!(log(&mut w), "texto text-too-long|idioma language-unavailable");
    assert!(take(&sh).is_empty());
}

#[test]
fn loops_do_not_flood_the_browser() {
    let speaks = |ops: &[DeviceOp]| ops.iter().filter(|o| matches!(o, DeviceOp::Speak { .. })).count();
    let (mut w, sh) = page();
    js(
        &mut w,
        "self.s = speechSynthesis; self.failed = 0; self.u = () => new SpeechSynthesisUtterance('x');
         for (let i = 0; i < 1000; i++) { const x = u(); x.onerror = e => { if (e.error === 'synthesis-failed') failed++; }; s.speak(x); }",
    );
    // La lista de voces y 256 frases; las demas fallan aqui.
    let ops = take(&sh);
    assert_eq!((ops.len(), speaks(&ops)), (257, 256));
    w.run_tasks(100);
    assert_eq!(js(&mut w, "failed"), "744");
    let mut run = |script: &str| {
        js(&mut w, script);
        w.run_tasks(100);
        take(&sh)
    };
    assert_eq!(run("for (let i = 0; i < 1000; i++) { s.pause(); s.resume(); s.pause(); }"), [DeviceOp::PauseSpeech { paused: true }]);
    assert_eq!(run("for (let i = 0; i < 1000; i++) { s.resume(); s.cancel(); }"), [DeviceOp::CancelSpeech {}]);
    // Hablar y cancelar en bucle: lo cancelado cuenta hasta que el navegador conteste.
    let (mut w, sh) = page();
    js(&mut w, "const s = speechSynthesis; for (let i = 0; i < 1000; i++) { s.speak(new SpeechSynthesisUtterance('y')); s.cancel(); }");
    w.run_tasks(100);
    let ops = take(&sh);
    assert_eq!((ops.len(), speaks(&ops)), (513, 256));
    // La pausa pedida va antes que la frase que la sigue.
    let (mut w, sh) = page();
    js(&mut w, "speechSynthesis.pause(); speechSynthesis.speak(new SpeechSynthesisUtterance('z'))");
    assert!(matches!(take(&sh).as_slice(), [DeviceOp::ListVoices {}, DeviceOp::PauseSpeech { paused: true }, DeviceOp::Speak { .. }]));
}

/// El guion se carga cuando la pagina ya ha cambiado todo lo de fabrica, y no usa nada suyo.
#[test]
fn the_speech_script_uses_nothing_of_the_page() {
    let traps = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/common/traps.js")).unwrap();
    let (mut w, _) = open("https://example.com/", true);
    js(&mut w, &traps);
    js(
        &mut w,
        "var out = '';
        spy(['SpeechSynthesis', 'SpeechSynthesisUtterance', 'SpeechSynthesisVoice', 'SpeechSynthesisEvent', 'SpeechSynthesisErrorEvent']);
        const s = speechSynthesis, a = new SpeechSynthesisUtterance('uno'), b = new SpeechSynthesisUtterance();
        s.onvoiceschanged = () => { const v = s.getVoices(); out += 'v' + v.length + ' '; a.voice = v[0]; s.speak(a); s.speak(b); };
        a.onstart = () => { out += 'start '; }; a.onboundary = e => { out += e.name + ' '; }; a.onend = () => { out += 'end '; s.cancel(); };
        b.onerror = e => { out += e.error + ' '; }; ''",
    );
    deliver(&mut w, &[DeviceEvent::Voices { voices: vec![VoiceInfo { name: "Uno".into(), lang: "es-ES".into(), default: true }] }]);
    deliver(&mut w, &[spoke(1, SpeechMark::Start, 0, 0), spoke(1, SpeechMark::Word, 0, 3), spoke(1, SpeechMark::End, 3, 0)]);
    deliver(&mut w, &[DeviceEvent::SpeechFailed { id: 2, error: SpeechError::Canceled }]);
    assert_eq!(js(&mut w, "on = false; out"), "v1 start word end canceled ");
    assert_eq!(js(&mut w, "String(seen)"), "");
}
