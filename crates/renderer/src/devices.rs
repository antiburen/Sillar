//! Dispositivos del equipo entre la API web y el protocolo: aqui solo se traduce. Quien decide es
//! el navegador, que no se fia de este proceso.

use sillar_protocol::devices as p;
use sillar_webapi::devices as w;

pub(crate) fn to_browser(op: w::DeviceOp) -> p::DeviceOp {
    match op {
        w::DeviceOp::Locate { id, high_accuracy, watch, maximum_age_ms } => p::DeviceOp::Locate { id, high_accuracy, watch, maximum_age_ms },
        w::DeviceOp::StopLocating { id } => p::DeviceOp::StopLocating { id },
        w::DeviceOp::WatchPads {} => p::DeviceOp::WatchPads {},
        w::DeviceOp::WakeLock { held } => p::DeviceOp::WakeLock { held },
        w::DeviceOp::Sense { kind, interval_ms } => p::DeviceOp::Sense { kind, interval_ms },
        w::DeviceOp::Speak { id, text, voice, lang, rate, pitch, volume } => p::DeviceOp::Speak { id, text, voice, lang, rate, pitch, volume },
        w::DeviceOp::CancelSpeech {} => p::DeviceOp::CancelSpeech {},
        w::DeviceOp::PauseSpeech { paused } => p::DeviceOp::PauseSpeech { paused },
        w::DeviceOp::ListVoices {} => p::DeviceOp::ListVoices {},
        w::DeviceOp::Rumble { slot, delay_ms, duration_ms, strong, weak } => p::DeviceOp::Rumble { slot, delay_ms, duration_ms, strong, weak },
    }
}

pub(crate) fn to_page(ev: p::DeviceEvent) -> w::DeviceEvent {
    match ev {
        p::DeviceEvent::Locating { id } => w::DeviceEvent::Locating { id },
        p::DeviceEvent::Position { id, fix: f } => w::DeviceEvent::Position {
            id,
            fix: w::Fix {
                latitude: f.latitude,
                longitude: f.longitude,
                accuracy: f.accuracy,
                altitude: f.altitude,
                altitude_accuracy: f.altitude_accuracy,
                heading: f.heading,
                speed: f.speed,
                timestamp_ms: f.timestamp_ms,
            },
        },
        p::DeviceEvent::LocationFailed { id, error } => w::DeviceEvent::LocationFailed {
            id,
            error: match error {
                p::LocationError::Denied => w::LocationError::Denied,
                p::LocationError::Insecure => w::LocationError::Insecure,
                p::LocationError::Policy => w::LocationError::Policy,
                p::LocationError::Unavailable => w::LocationError::Unavailable,
            },
        },
        p::DeviceEvent::Sensed { kind, available, x, y, z, w } => w::DeviceEvent::Sensed { kind, available, x, y, z, w },
        p::DeviceEvent::Voices { voices } => {
            w::DeviceEvent::Voices { voices: voices.into_iter().map(|v| w::VoiceInfo { name: v.name, lang: v.lang, default: v.default }).collect() }
        }
        p::DeviceEvent::Spoke { id, mark, index, length } => w::DeviceEvent::Spoke {
            id,
            mark: match mark {
                p::SpeechMark::Start => w::SpeechMark::Start,
                p::SpeechMark::Word => w::SpeechMark::Word,
                p::SpeechMark::Sentence => w::SpeechMark::Sentence,
                p::SpeechMark::End => w::SpeechMark::End,
                p::SpeechMark::Pause => w::SpeechMark::Pause,
                p::SpeechMark::Resume => w::SpeechMark::Resume,
            },
            index,
            length,
        },
        p::DeviceEvent::SpeechFailed { id, error } => w::DeviceEvent::SpeechFailed {
            id,
            error: match error {
                p::SpeechError::NotAllowed => w::SpeechError::NotAllowed,
                p::SpeechError::Canceled => w::SpeechError::Canceled,
                p::SpeechError::Interrupted => w::SpeechError::Interrupted,
                p::SpeechError::VoiceUnavailable => w::SpeechError::VoiceUnavailable,
                p::SpeechError::LanguageUnavailable => w::SpeechError::LanguageUnavailable,
                p::SpeechError::TextTooLong => w::SpeechError::TextTooLong,
                p::SpeechError::SynthesisFailed => w::SpeechError::SynthesisFailed,
            },
        },
        p::DeviceEvent::Pads { pads } => w::DeviceEvent::Pads {
            pads: pads
                .into_iter()
                .take(4)
                .map(|p| w::PadState {
                    slot: p.slot,
                    buttons: p.buttons,
                    left_trigger: p.left_trigger,
                    right_trigger: p.right_trigger,
                    left_x: p.left_x,
                    left_y: p.left_y,
                    right_x: p.right_x,
                    right_y: p.right_y,
                })
                .collect(),
        },
    }
}
