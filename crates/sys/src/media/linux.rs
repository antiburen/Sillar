//! En Linux todavia no hay medios del sistema: nada se abre ni se decodifica, y esos tipos no
//! pueden tener un valor. La excepcion es [`Packet`], que solo son bytes y tiempos.

use super::{AudioChunk, ByteSource, Codec, Container, Demuxed, StreamInfo, VideoFormat};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Bytes maximos de una muestra.
const MAX_SAMPLE_BYTES: usize = 256 << 20;

/// Sin valores: lo que lo contiene no existe.
#[derive(Clone)]
enum Never {}

/// Con `Drop`, como lo que sustituye: soltar a mano uno de estos tipos vale en todos los sistemas.
impl Drop for Never {
    fn drop(&mut self) {
        match *self {}
    }
}

fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "sin medios del sistema en Linux")
}

pub fn start_media_foundation() -> io::Result<()> {
    Err(missing())
}

impl Container {
    pub fn available(self) -> bool {
        false
    }
}

impl Codec {
    /// El PCM no necesita decodificador; los demas, ninguno hay.
    pub fn probe(self) -> io::Result<()> {
        match self {
            Codec::Pcm | Codec::PcmFloat => Ok(()),
            _ => Err(missing()),
        }
    }

    pub fn available(self) -> bool {
        self.probe().is_ok()
    }
}

/// Muestra comprimida de un flujo: aqui son los bytes y sus tiempos, sin nada del sistema, para
/// los decodificadores propios.
pub struct Packet {
    pub stream: u32,
    /// Tiempo de presentacion en unidades de 100 ns.
    pub time: i64,
    pub keyframe: bool,
    /// Lo que sobra al final de la muestra decodificada, en unidades de 100 ns.
    pub discard: i64,
    data: Vec<u8>,
    duration: i64,
}

impl Packet {
    pub fn new(stream: u32, data: &[u8], time: i64, duration: i64, keyframe: bool) -> io::Result<Packet> {
        // El mismo tope que en Windows.
        if data.len() > MAX_SAMPLE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "muestra demasiado grande"));
        }
        Ok(Packet { stream, time, keyframe, discard: 0, data: data.to_vec(), duration: duration.max(0) })
    }

    pub fn to_vec(&self) -> io::Result<Vec<u8>> {
        Ok(self.data.clone())
    }

    pub fn duration(&self) -> i64 {
        self.duration
    }

    pub fn size(&self) -> usize {
        self.data.len()
    }
}

/// Demultiplexador con busqueda sobre una fuente de bytes.
pub struct Demuxer {
    never: Never,
}

impl Demuxer {
    pub fn open(_source: Arc<dyn ByteSource>, _container: Container, _timeout: Duration) -> io::Result<Demuxer> {
        Err(missing())
    }

    pub fn streams(&self) -> &[StreamInfo] {
        match self.never {}
    }

    pub fn duration(&self) -> Option<i64> {
        match self.never {}
    }

    pub fn select(&self, _index: u32, _on: bool) -> io::Result<()> {
        match self.never {}
    }

    pub fn read(&self) -> io::Result<Demuxed> {
        match self.never {}
    }

    pub fn seek(&self, _ticks: i64) -> io::Result<()> {
        match self.never {}
    }

    pub fn video_config(&self, _index: u32) -> io::Result<(Codec, u32, u32, Vec<u8>)> {
        match self.never {}
    }

    pub fn video_par(&self, _index: u32) -> (u32, u32) {
        match self.never {}
    }

    pub fn video_decoder(&self, _index: u32) -> io::Result<VideoDecoder> {
        match self.never {}
    }

    pub fn video_decoder_with(&self, _index: u32, _threads: u32, _low_latency: bool) -> io::Result<VideoDecoder> {
        match self.never {}
    }

    pub fn audio_decoder(&self, _index: u32) -> io::Result<AudioDecoder> {
        match self.never {}
    }
}

/// Fotograma decodificado.
pub struct VideoFrame {
    pub time: i64,
    pub duration: i64,
    pub format: VideoFormat,
    never: Never,
}

impl VideoFrame {
    pub fn on_gpu(&self) -> bool {
        match self.never {}
    }

    pub fn with_data<R>(&self, _f: impl FnOnce(&[u8]) -> R) -> io::Result<R> {
        match self.never {}
    }
}

pub struct VideoDecoder {
    never: Never,
}

impl VideoDecoder {
    pub fn h264(_width: u32, _height: u32, _sequence_header: &[u8], _low_latency: bool) -> io::Result<VideoDecoder> {
        Err(missing())
    }

    pub fn push(&mut self, _p: &Packet) -> io::Result<bool> {
        match self.never {}
    }

    pub fn drain(&mut self) {
        match self.never {}
    }

    pub fn flush(&mut self) {
        match self.never {}
    }

    pub fn format(&self) -> Option<VideoFormat> {
        match self.never {}
    }

    pub fn is_hardware(&self) -> bool {
        match self.never {}
    }

    pub fn pull(&mut self) -> io::Result<Option<VideoFrame>> {
        match self.never {}
    }
}

/// Decodificador de audio.
pub struct AudioDecoder {
    never: Never,
}

impl AudioDecoder {
    pub fn aac(_rate: u32, _channels: u32, _config: &[u8]) -> io::Result<AudioDecoder> {
        Err(missing())
    }

    pub fn sample_rate(&self) -> u32 {
        match self.never {}
    }

    pub fn channels(&self) -> u32 {
        match self.never {}
    }

    pub fn push(&mut self, _p: &Packet) -> io::Result<bool> {
        match self.never {}
    }

    pub fn drain(&mut self) {
        match self.never {}
    }

    pub fn flush(&mut self) {
        match self.never {}
    }

    pub fn pull(&mut self, _out: &mut Vec<f32>) -> io::Result<Option<AudioChunk>> {
        match self.never {}
    }
}

/// Escritor de un archivo.
pub struct MediaWriter {
    never: Never,
}

impl MediaWriter {
    pub fn create(_path: &Path) -> io::Result<MediaWriter> {
        Err(missing())
    }

    pub fn create_with_hardware(_path: &Path) -> io::Result<MediaWriter> {
        Err(missing())
    }

    pub fn create_fragmented(_path: &Path) -> io::Result<MediaWriter> {
        Err(missing())
    }

    pub fn add_h264(&mut self, _width: u32, _height: u32, _fps: u32, _bitrate: u32) -> io::Result<u32> {
        match self.never {}
    }

    pub fn add_h264_anamorphic(&mut self, _width: u32, _height: u32, _fps: u32, _bitrate: u32, _par: (u32, u32)) -> io::Result<u32> {
        match self.never {}
    }

    pub fn add_h264_high(&mut self, _width: u32, _height: u32, _fps: u32, _bitrate: u32) -> io::Result<u32> {
        match self.never {}
    }

    pub fn add_hevc(&mut self, _width: u32, _height: u32, _fps: u32, _bitrate: u32) -> io::Result<u32> {
        match self.never {}
    }

    pub fn add_aac(&mut self, _rate: u32, _channels: u32) -> io::Result<u32> {
        match self.never {}
    }

    pub fn add_mp3(&mut self, _rate: u32, _channels: u32) -> io::Result<u32> {
        match self.never {}
    }

    pub fn write(&mut self, _stream: u32, _data: &[u8], _time: i64, _duration: i64) -> io::Result<()> {
        match self.never {}
    }

    pub fn finish(self) -> io::Result<()> {
        match self.never {}
    }
}

/// Salida de audio.
pub mod audio {
    use super::{Never, missing};
    use std::io;

    pub struct AudioOutput {
        never: Never,
    }

    /// No hay dispositivo que pueda perderse.
    pub fn device_lost(_e: &io::Error) -> bool {
        false
    }

    impl AudioOutput {
        pub fn open(_rate: u32, _channels: u32, _buffer_ms: u32, _session: Option<[u8; 16]>) -> io::Result<AudioOutput> {
            Err(missing())
        }

        pub fn sample_rate(&self) -> u32 {
            match self.never {}
        }

        pub fn channels(&self) -> u32 {
            match self.never {}
        }

        pub fn buffer_frames(&self) -> u32 {
            match self.never {}
        }

        pub fn queued_frames(&self) -> io::Result<u32> {
            match self.never {}
        }

        pub fn write(&self, _samples: &[f32]) -> io::Result<usize> {
            match self.never {}
        }

        pub fn start(&self) -> io::Result<()> {
            match self.never {}
        }

        pub fn stop(&self) -> io::Result<()> {
            match self.never {}
        }

        pub fn reset(&self) -> io::Result<()> {
            match self.never {}
        }

        pub fn played_frames(&self) -> io::Result<u64> {
            match self.never {}
        }

        pub fn set_session_volume(&self, _v: f32) -> io::Result<()> {
            match self.never {}
        }

        pub fn session_volume(&self) -> io::Result<f32> {
            match self.never {}
        }

        pub fn set_session_mute(&self, _mute: bool) -> io::Result<()> {
            match self.never {}
        }

        pub fn session_muted(&self) -> io::Result<bool> {
            match self.never {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_keeps_what_it_was_given_and_nothing_else_opens() {
        let p = Packet::new(2, b"abc", 7, 5, true).unwrap();
        assert_eq!((p.stream, p.time, p.duration(), p.keyframe, p.discard, p.size()), (2, 7, 5, true, 0, 3));
        assert_eq!(p.to_vec().unwrap(), b"abc");
        assert_eq!(start_media_foundation().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(audio::AudioOutput::open(48_000, 2, 100, None).err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
        assert!(!Container::Mp4.available() && !Codec::H264.available() && Codec::Pcm.available());
    }
}
