//! Demultiplexadores de archivos enteros (lo que un `<video>` o `<audio>` carga por `src`) para los
//! decodificadores propios: WebM, MP4 sin fragmentar, MP3, ADTS, WAV y FLAC sobre una
//! [`Source`] con acceso aleatorio, con la lista de pistas, las muestras en orden y saltos.
//!
//! Los usa el proceso de medios donde no hay demultiplexadores del sistema. Toda entrada es hostil:
//! cada tamano se acota antes de reservar y cada vuelta avanza. No hay MP4 fragmentado ni Ogg.

mod flac;
mod matroska;
mod mp4;
mod mpeg;
mod wav;

#[cfg(test)]
mod tests;

use crate::TICKS;
use crate::mime::Container;
use crate::webm::Source;
use std::io;

/// Muestra mas grande (un fotograma).
const MAX_SAMPLE: u64 = 16 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
    Other,
}

/// Codec de una pista, se sepa decodificar o no.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Vp8,
    Vp9,
    Av1,
    Aac,
    Mp3,
    Opus,
    Vorbis,
    Flac,
    /// PCM: las muestras salen ya en coma flotante de 32 bits (byte bajo primero).
    Pcm,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Stream {
    pub kind: Kind,
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    /// Proporcion de los pixeles.
    pub par: (u32, u32),
    pub sample_rate: u32,
    pub channels: u32,
    /// Configuracion del decodificador: `OpusHead`, las tres cabeceras de Vorbis (encaje de Xiph),
    /// `STREAMINFO` de FLAC o `AudioSpecificConfig` de AAC.
    pub config: Vec<u8>,
}

impl Stream {
    fn new(kind: Kind, codec: Codec) -> Stream {
        Stream { kind, codec, width: 0, height: 0, par: (1, 1), sample_rate: 0, channels: 0, config: Vec::new() }
    }
}

/// Una muestra comprimida; los tiempos, en unidades de 100 ns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub stream: usize,
    /// Puede ser negativo: lo anterior a cero es el arranque del codificador.
    pub time: i64,
    pub duration: i64,
    pub keyframe: bool,
    /// Lo que sobra al final de la muestra decodificada.
    pub discard: i64,
    pub data: Vec<u8>,
}

/// Lo que da [`File::read`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Sample(Sample),
    /// Esa pista elegida no tiene mas muestras (se dice una vez).
    End(usize),
    /// No queda nada de ninguna.
    Done,
}

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Unsupported(&'static str),
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        Error::Io(e)
    }
}

impl From<Error> for io::Error {
    fn from(e: Error) -> io::Error {
        match e {
            Error::Invalid(m) => io::Error::new(io::ErrorKind::InvalidData, format!("archivo no valido: {m}")),
            Error::Unsupported(m) => io::Error::new(io::ErrorKind::Unsupported, format!("archivo no admitido: {m}")),
            Error::Io(e) => e,
        }
    }
}

/// Lee hasta llenar `buf` o acabarse; devuelve cuanto hay.
fn read_some(src: &dyn Source, pos: u64, buf: &mut [u8]) -> io::Result<usize> {
    let mut done = 0;
    while done < buf.len() {
        let n = src.read_at(pos.saturating_add(done as u64), &mut buf[done..])?;
        if n == 0 {
            break;
        }
        done += n;
    }
    Ok(done)
}

/// Los `len` bytes en `pos`, o error si no estan. `len` ya viene acotado por quien llama.
fn read_vec(src: &dyn Source, pos: u64, len: usize) -> Result<Vec<u8>, Error> {
    let mut v = vec![0; len];
    if read_some(src, pos, &mut v)? < len {
        return Err(Error::Invalid("truncado"));
    }
    Ok(v)
}

/// Unidades de 100 ns de `value` en una escala de `scale` por segundo.
fn ticks(value: i64, scale: u32) -> i64 {
    let t = i128::from(value) * i128::from(TICKS) / i128::from(scale.max(1));
    i64::try_from(t).unwrap_or(if value < 0 { i64::MIN } else { i64::MAX })
}

enum Inner {
    WebM(Box<matroska::WebM>),
    Mp4(Box<mp4::Mp4>),
    Mpeg(Box<mpeg::Mpeg>),
    Wav(wav::Wav),
    Flac(Box<flac::Flac>),
}

/// Un archivo abierto.
pub struct File {
    pub streams: Vec<Stream>,
    pub duration: Option<i64>,
    selected: Vec<bool>,
    /// Pistas cuyo final ya se dijo.
    ended: Vec<bool>,
    inner: Inner,
}

impl File {
    /// Lee las cabeceras. Ninguna pista queda elegida.
    pub fn open(src: &dyn Source, container: Container) -> Result<File, Error> {
        let (streams, duration, inner) = match container {
            Container::WebM => {
                let (s, d, i) = matroska::open(src)?;
                (s, d, Inner::WebM(Box::new(i)))
            }
            Container::Mp4 => {
                let (s, d, i) = mp4::open(src)?;
                (s, d, Inner::Mp4(Box::new(i)))
            }
            Container::Mp3 | Container::Adts => {
                let (s, d, i) = mpeg::open(src, container == Container::Adts)?;
                (s, d, Inner::Mpeg(Box::new(i)))
            }
            Container::Wav => {
                let (s, d, i) = wav::open(src)?;
                (s, d, Inner::Wav(i))
            }
            Container::Flac => {
                let (s, d, i) = flac::open(src)?;
                (s, d, Inner::Flac(Box::new(i)))
            }
        };
        let n = streams.len();
        Ok(File { streams, duration, selected: vec![false; n], ended: vec![false; n], inner })
    }

    pub fn select(&mut self, stream: usize, on: bool) {
        if let Some(s) = self.selected.get_mut(stream) {
            *s = on;
        }
    }

    /// La siguiente muestra de las pistas elegidas, en orden de decodificacion.
    pub fn read(&mut self, src: &dyn Source) -> Result<Step, Error> {
        let sample = match &mut self.inner {
            Inner::WebM(d) => d.read(src, &self.selected)?,
            Inner::Mp4(d) => d.read(src, &self.selected)?,
            Inner::Mpeg(d) => {
                if self.selected.first() == Some(&true) {
                    d.read(src)?
                } else {
                    None
                }
            }
            Inner::Wav(d) => {
                if self.selected.first() == Some(&true) {
                    d.read(src)?
                } else {
                    None
                }
            }
            Inner::Flac(d) => {
                if self.selected.first() == Some(&true) {
                    d.read(src)?
                } else {
                    None
                }
            }
        };
        if let Some(s) = sample {
            return Ok(Step::Sample(s));
        }
        match (0..self.streams.len()).find(|&i| self.selected[i] && !self.ended[i]) {
            Some(i) => {
                self.ended[i] = true;
                Ok(Step::End(i))
            }
            None => Ok(Step::Done),
        }
    }

    /// Se coloca para dar lo que se ve y oye en `time`: la imagen desde el fotograma clave
    /// anterior y el sonido desde un poco antes (quien decodifica descarta lo que sobra).
    pub fn seek(&mut self, src: &dyn Source, time: i64) -> Result<(), Error> {
        let time = time.max(0);
        self.ended.fill(false);
        match &mut self.inner {
            Inner::WebM(d) => d.seek(src, time, &self.selected),
            Inner::Mp4(d) => {
                d.seek(time);
                Ok(())
            }
            Inner::Mpeg(d) => d.seek(src, time),
            Inner::Wav(d) => {
                d.seek(time);
                Ok(())
            }
            Inner::Flac(d) => d.seek(src, time),
        }
    }
}
