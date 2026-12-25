//! Dispositivos del equipo: lo que la API web pide al integrador ([`crate::host::Host::device_send`])
//! y lo que este contesta (`Window::device_event`). La pagina solo dice lo que quiere: quien puede
//! tenerlo lo decide el navegador.

/// Una posicion, en grados, metros, metros por segundo y milisegundos desde 1970.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fix {
    pub latitude: f64,
    pub longitude: f64,
    pub accuracy: f64,
    pub altitude: Option<f64>,
    pub altitude_accuracy: Option<f64>,
    pub heading: Option<f64>,
    pub speed: Option<f64>,
    pub timestamp_ms: u64,
}

/// Por que no hay posicion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationError {
    Denied,
    Insecure,
    Policy,
    Unavailable,
}

/// Lo que hay en un puesto de mando, como lo da XInput.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadState {
    pub slot: u8,
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub left_x: i32,
    pub left_y: i32,
    pub right_x: i32,
    pub right_y: i32,
}

/// Una voz instalada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceInfo {
    pub name: String,
    pub lang: String,
    pub default: bool,
}

/// Por donde va una frase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechMark {
    Start,
    Word,
    Sentence,
    End,
    Pause,
    Resume,
}

/// Por que no se dijo (o no se acabo de decir) una frase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechError {
    NotAllowed,
    Canceled,
    Interrupted,
    VoiceUnavailable,
    LanguageUnavailable,
    TextTooLong,
    SynthesisFailed,
}

/// Lo que la politica de permisos de un documento le deja usar de los dispositivos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Gamepad,
    Accelerometer,
    Gyroscope,
    Magnetometer,
    ScreenWakeLock,
}

/// `id` lo elige la API web, unico en su documento.
#[derive(Clone, Debug, PartialEq)]
pub enum DeviceOp {
    /// Una posicion (`watch` falso) o todas hasta `StopLocating`. Vale una ya conocida de hace
    /// `maximum_age_ms` como mucho.
    Locate {
        id: u32,
        high_accuracy: bool,
        watch: bool,
        maximum_age_ms: u32,
    },
    StopLocating {
        id: u32,
    },
    /// El documento quiere (o deja de querer) la pantalla encendida (`navigator.wakeLock`).
    WakeLock {
        held: bool,
    },
    /// El documento quiere saber de los mandos de juego.
    WatchPads {},
    /// Vibrar el mando del puesto `slot`: a los `delay_ms`, durante `duration_ms`.
    Rumble {
        slot: u8,
        delay_ms: u32,
        duration_ms: u32,
        strong: u16,
        weak: u16,
    },
    /// El documento quiere el sensor `kind` cada `interval_ms`; 0, deja de quererlo.
    Sense {
        kind: u8,
        interval_ms: u32,
    },
    /// Decir una frase; `voice` y `lang` pueden ir vacios.
    Speak {
        id: u32,
        text: String,
        voice: String,
        lang: String,
        rate: f64,
        pitch: f64,
        volume: f64,
    },
    CancelSpeech {},
    PauseSpeech {
        paused: bool,
    },
    ListVoices {},
}

#[derive(Clone, Debug, PartialEq)]
pub enum DeviceEvent {
    /// La peticion `id` esta concedida: desde ahora corre su plazo.
    Locating {
        id: u32,
    },
    Position {
        id: u32,
        fix: Fix,
    },
    LocationFailed {
        id: u32,
        error: LocationError,
    },
    /// Los mandos conectados, cuando algo cambia en ellos.
    Pads {
        pads: Vec<PadState>,
    },
    /// Una lectura de un sensor; sin `available`, el equipo no lo tiene.
    Sensed {
        kind: u8,
        available: bool,
        x: f64,
        y: f64,
        z: f64,
        w: f64,
    },
    Voices {
        voices: Vec<VoiceInfo>,
    },
    /// La frase `id` va por aqui; las posiciones son unidades UTF-16 de su texto.
    Spoke {
        id: u32,
        mark: SpeechMark,
        index: u32,
        length: u32,
    },
    SpeechFailed {
        id: u32,
        error: SpeechError,
    },
}
