//! Las primitivas de `speech.js`: `speechSynthesis`. La pagina solo pide; el navegador decide si se
//! puede hablar, lleva la cola y es quien habla.

use crate::{Lazy, Native, load, num, receive, send, trusted, with};
use sillar_js::{CallInfo, Runtime, Value};
use sillar_webapi_core::bind::{call, get, to_str};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_host::devices::{DeviceEvent, DeviceOp, SpeechError, SpeechMark, VoiceInfo};
use std::rc::Rc;

const SPEECH: Lazy = Lazy {
    names: &["SpeechSynthesis", "SpeechSynthesisUtterance", "SpeechSynthesisVoice", "SpeechSynthesisEvent", "SpeechSynthesisErrorEvent"],
    misc: "speechApi",
    script: include_str!("speech.js"),
    url: "sillar:speech",
    natives: &[
        ("speak", 7, speak as Native),
        ("list", 0, list),
        ("defer", 0, defer),
        ("cancel", 0, cancel),
        ("pause", 1, pause),
        ("busy", 1, set_busy),
        ("now", 0, now),
        ("trusted", 1, trusted),
        ("fire", 2, fire),
    ],
};

pub(crate) fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    SPEECH.install(cx, rt)?;
    let global = rt.global_object();
    let c = cx.clone();
    rt.define_getter(global, "speechSynthesis", move |rt, call| {
        let window = rt.global_object();
        if !call.this.is_nullish() && !rt.strict_equals(call.this, window) {
            return Err(c.type_error(rt, "Illegal invocation"));
        }
        let api = load(&c, rt, &SPEECH)?;
        // Como Chrome, se pide la lista al usar el sintetizador la primera vez: `voiceschanged` avisa.
        if !with(&c, |s| std::mem::replace(&mut s.used_synthesis, true)) {
            ask_voices(&c);
        }
        get(&c, rt, api, "synthesis")
    })
    .map_err(|e| cx.jerr(e))
}

/// El documento en blanco de un marco no tiene canal con el navegador.
fn silent(cx: &Cx) -> bool {
    sillar_webapi_core::blank::is_blank_frame(cx) || cx.dead.get()
}

/// Pide la lista, si no esta ya pedida.
fn ask_voices(cx: &Cx) {
    if !silent(cx) && !with(cx, |s| std::mem::replace(&mut s.listing, true)) {
        send(cx, DeviceOp::ListVoices {});
    }
}

fn list(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    ask_voices(cx);
    Ok(Value::UNDEFINED)
}

/// Llama a `flush` del guion en una tarea; `false`, no caben mas tareas.
fn defer(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    if cx.page.borrow().ev.tasks.len() >= sillar_webapi_core::limits::MAX_TASKS {
        return Ok(Value::boolean(false));
    }
    sillar_webapi_core::eventloop::queue_task(
        cx,
        Box::new(|cx, rt| {
            let api = cx.misc(rt, SPEECH.misc);
            if api.is_undefined() {
                return Ok(());
            }
            let f = get(cx, rt, api, "flush")?;
            let r = call(cx, rt, f, Value::UNDEFINED, &[]).map(|_| ());
            crate::settle(cx, rt, r)
        }),
    );
    Ok(Value::boolean(true))
}

fn speak(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> Res<Value> {
    let id = num(c.arg(0));
    let (text, voice, lang) = (to_str(cx, rt, c.arg(1))?, to_str(cx, rt, c.arg(2))?, to_str(cx, rt, c.arg(3))?);
    let number = |v: Value| v.as_number().unwrap_or(1.0);
    let (rate, pitch, volume) = (number(c.arg(4)), number(c.arg(5)), number(c.arg(6)));
    if silent(cx) {
        receive(cx, DeviceEvent::SpeechFailed { id, error: SpeechError::SynthesisFailed });
    } else {
        send(cx, DeviceOp::Speak { id, text: text.into(), voice: voice.into(), lang: lang.into(), rate, pitch, volume });
    }
    Ok(Value::UNDEFINED)
}

fn cancel(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    if !silent(cx) {
        send(cx, DeviceOp::CancelSpeech {});
    }
    Ok(Value::UNDEFINED)
}

fn pause(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> Res<Value> {
    let paused = rt.to_boolean(c.arg(0));
    if !silent(cx) {
        send(cx, DeviceOp::PauseSpeech { paused });
    }
    Ok(Value::UNDEFINED)
}

fn set_busy(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> Res<Value> {
    let speaking = rt.to_boolean(c.arg(0));
    with(cx, |s| s.speaking = speaking);
    Ok(Value::UNDEFINED)
}

fn now(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    Ok(Value::number(sillar_webapi_core::window_api::coarse_now(cx)))
}

fn fire(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> Res<Value> {
    crate::dispatch_on(cx, rt, c.arg(0), c.arg(1))
}

fn mark_name(mark: SpeechMark) -> &'static str {
    match mark {
        SpeechMark::Start => "start",
        SpeechMark::Word => "word",
        SpeechMark::Sentence => "sentence",
        SpeechMark::End => "end",
        SpeechMark::Pause => "pause",
        SpeechMark::Resume => "resume",
    }
}

fn error_name(error: SpeechError) -> &'static str {
    match error {
        SpeechError::NotAllowed => "not-allowed",
        SpeechError::Canceled => "canceled",
        SpeechError::Interrupted => "interrupted",
        SpeechError::VoiceUnavailable => "voice-unavailable",
        SpeechError::LanguageUnavailable => "language-unavailable",
        SpeechError::TextTooLong => "text-too-long",
        SpeechError::SynthesisFailed => "synthesis-failed",
    }
}

/// Las voces o algo de una frase; sin la API cargada no hay a quien decirselo.
pub(crate) fn deliver(cx: &Cx, rt: &mut Runtime, ev: DeviceEvent) -> Res<()> {
    let api = cx.misc(rt, SPEECH.misc);
    if api.is_undefined() {
        return Ok(());
    }
    let (name, args) = match ev {
        DeviceEvent::Voices { voices } => {
            with(cx, |s| s.listing = false);
            ("voices", voice_lists(cx, rt, &voices)?)
        }
        DeviceEvent::Spoke { id, mark, index, length } => ("spoke", spoke_args(cx, rt, id, mark_name(mark), index, length)?),
        DeviceEvent::SpeechFailed { id, error } => ("spoke", spoke_args(cx, rt, id, error_name(error), 0, 0)?),
        _ => return Ok(()),
    };
    let f = get(cx, rt, api, name)?;
    call(cx, rt, f, Value::UNDEFINED, &args)?;
    Ok(())
}

fn spoke_args(cx: &Cx, rt: &mut Runtime, id: u32, mark: &str, index: u32, length: u32) -> Res<Vec<Value>> {
    let mark = rt.string(mark).map_err(|e| cx.jerr(e))?;
    Ok(vec![Value::number(f64::from(id)), mark, Value::number(f64::from(index)), Value::number(f64::from(length))])
}

/// Tres cosas: los nombres, los idiomas y el puesto de la voz de siempre.
fn voice_lists(cx: &Cx, rt: &mut Runtime, voices: &[VoiceInfo]) -> Res<Vec<Value>> {
    let mut lists = Vec::new();
    let mut keep = Vec::new();
    for field in [|v: &VoiceInfo| v.name.clone(), |v: &VoiceInfo| v.lang.clone()] {
        let mut values = Vec::with_capacity(voices.len());
        for v in voices {
            let s = rt.string(&field(v)).map_err(|e| cx.jerr(e))?;
            keep.push(rt.root(s));
            values.push(s);
        }
        let list = rt.array(&values).map_err(|e| cx.jerr(e))?;
        keep.push(rt.root(list));
        lists.push(list);
    }
    let default = voices.iter().position(|v| v.default).map_or(-1.0, |i| i as f64);
    lists.push(Value::number(default));
    drop(keep);
    Ok(lists)
}
