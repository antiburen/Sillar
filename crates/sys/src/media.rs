//! Medios del sistema: demultiplexado, decodificacion y salida de audio. No hay codecs propios.
//!
//! En Windows, Media Foundation y WASAPI en modo compartido. En Linux todavia no hay: todo lo que
//! abre, crea o comprueba un medio contesta «no disponible».
//!
//! Los decodificadores del sistema son codigo nativo que procesa datos hostiles: este modulo esta
//! pensado para usarse dentro de un proceso aislado ([`crate::sandbox`]).

use std::io;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

pub use os::{AudioDecoder, Demuxer, MediaWriter, Packet, VideoDecoder, VideoFrame, audio, start_media_foundation};
#[cfg(windows)]
pub(crate) use windows::com;
#[cfg(windows)]
pub use windows::{error_code, startup_steps};

/// Unidades de tiempo de Media Foundation por segundo (100 ns).
pub const TICKS_PER_SECOND: i64 = 10_000_000;
/// Lado maximo de un fotograma que se acepta decodificar.
pub const MAX_VIDEO_SIDE: u32 = 8192;
/// Pixeles maximos de un fotograma (8K).
pub const MAX_VIDEO_PIXELS: u64 = 7680 * 4320;
/// Canales de audio maximos de un flujo.
pub const MAX_AUDIO_CHANNELS: u32 = 8;

/// Contenedores que el sistema sabe abrir.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Container {
    Mp4,
    Mp3,
    Adts,
    Wav,
    WebM,
    Flac,
}

impl Container {
    pub const ALL: [Container; 6] = [Container::Mp4, Container::Mp3, Container::Adts, Container::Wav, Container::WebM, Container::Flac];
}

/// Codecs que se reconocen en un flujo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    Hevc,
    Vp8,
    Vp9,
    Av1,
    Aac,
    Mp3,
    Opus,
    Vorbis,
    Flac,
    /// PCM entero sin comprimir.
    Pcm,
    /// PCM en coma flotante.
    PcmFloat,
    Unknown,
}

impl Codec {
    pub const DECODED: [Codec; 10] =
        [Codec::H264, Codec::Hevc, Codec::Vp8, Codec::Vp9, Codec::Av1, Codec::Aac, Codec::Mp3, Codec::Opus, Codec::Vorbis, Codec::Flac];

    pub fn is_video(self) -> bool {
        matches!(self, Codec::H264 | Codec::Hevc | Codec::Vp8 | Codec::Vp9 | Codec::Av1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    Video,
    Audio,
    Other,
}

/// Lo que el contenedor declara de un flujo.
#[derive(Clone, Debug)]
pub struct StreamInfo {
    pub index: u32,
    pub kind: StreamKind,
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub sample_rate: u32,
    pub channels: u32,
}

/// Lo que devuelve una lectura del demultiplexador.
pub enum Demuxed {
    Packet(Packet),
    /// Ese flujo no tiene mas muestras.
    StreamEnd(u32),
    /// Hueco o aviso sin datos: se sigue leyendo.
    Gap,
    /// El formato del flujo cambio: hay que recrear su decodificador.
    FormatChanged(u32),
}

/// Orden de los planos de un fotograma 4:2:0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelLayout {
    /// Y seguido de UV entrelazado.
    Nv12,
    /// Y, U, V.
    I420,
    /// Y, V, U.
    Yv12,
}

/// Matriz de conversion de color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMatrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// Geometria y color de los fotogramas que entrega el decodificador.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoFormat {
    /// Tamano codificado (el del buffer).
    pub coded_width: u32,
    pub coded_height: u32,
    /// Bytes por fila del plano de luminancia.
    pub stride: u32,
    /// Zona visible dentro del buffer.
    pub crop_x: u32,
    pub crop_y: u32,
    pub width: u32,
    pub height: u32,
    pub layout: PixelLayout,
    pub matrix: ColorMatrix,
    pub full_range: bool,
}

impl VideoFormat {
    /// Bytes minimos del buffer para este formato.
    pub fn min_len(&self) -> usize {
        self.stride as usize * self.coded_height as usize * 3 / 2
    }
}

/// Trozo de audio decodificado que se anadio al vector de salida.
#[derive(Clone, Copy, Debug)]
pub struct AudioChunk {
    pub time: i64,
    pub frames: usize,
}

/// Fuente de bytes con acceso aleatorio. Las lecturas pueden bloquear hasta que haya datos.
pub trait ByteSource: Send + Sync + 'static {
    /// Longitud total, si se conoce.
    fn len(&self) -> Option<u64>;
    /// `true` si la longitud es cero.
    fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }
    /// Lee en `pos`. `Ok(0)` es el final; un error aborta la reproduccion.
    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<usize>;
    /// Como [`Self::read_at`] pero sin esperar: llena `buf` entero (o hasta el final) con lo que
    /// ya se tiene, o devuelve `None`.
    fn read_ready(&self, pos: u64, buf: &mut [u8]) -> Option<usize> {
        let _ = (pos, buf);
        None
    }
    /// Si admite saltos (peticiones de rango).
    fn seekable(&self) -> bool {
        true
    }
}
