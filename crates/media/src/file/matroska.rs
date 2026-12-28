//! WebM por `src`, sobre [`crate::webm::Demuxer`]. Cada pista retiene un fotograma para saber su
//! duracion por el siguiente cuando el archivo no la dice.

use super::{Codec, Error, Kind, Sample, Stream, ticks};
use crate::webm::{self, Demuxer, Source, TrackKind};

/// Lo que se retrocede de mas al saltar para que Opus y Vorbis lleguen a tono.
const PREROLL: i64 = 800_000;
/// Fotogramas que se miran buscando el primero de video tras un salto.
const MAX_PROBE: usize = 4096;

impl From<webm::Error> for Error {
    fn from(e: webm::Error) -> Error {
        match e {
            webm::Error::Truncated => Error::Invalid("WebM truncado"),
            webm::Error::Invalid(m) => Error::Invalid(m),
            webm::Error::Unsupported(m) => Error::Unsupported(m),
            webm::Error::Io(e) => Error::Io(e),
        }
    }
}

pub(super) struct WebM {
    demux: Demuxer,
    /// Numero de cada pista, en el orden de las que se anuncian.
    numbers: Vec<u64>,
    video: Vec<bool>,
    held: Vec<Option<Sample>>,
    /// La ultima duracion de cada pista.
    last: Vec<i64>,
    /// Pistas de video que aun no han dado un fotograma clave desde el principio o un salto.
    waiting: Vec<bool>,
    done: bool,
}

/// El `STREAMINFO` de un `CodecPrivate` de FLAC (`fLaC` y sus bloques).
fn streaminfo(private: &[u8]) -> Option<Vec<u8>> {
    private.strip_prefix(b"fLaC")?.get(4..38).map(<[u8]>::to_vec)
}

pub(super) fn open(src: &dyn Source) -> Result<(Vec<Stream>, Option<i64>, WebM), Error> {
    let demux = Demuxer::open(src)?;
    let mut streams = Vec::new();
    for t in &demux.tracks {
        let kind = match t.kind {
            TrackKind::Video => Kind::Video,
            TrackKind::Audio => Kind::Audio,
            TrackKind::Other => Kind::Other,
        };
        let codec = match t.codec {
            _ if t.encoded => Codec::Unknown,
            webm::Codec::Vp8 => Codec::Vp8,
            webm::Codec::Vp9 => Codec::Vp9,
            webm::Codec::Av1 => Codec::Av1,
            webm::Codec::Opus => Codec::Opus,
            webm::Codec::Vorbis => Codec::Vorbis,
            webm::Codec::Other if t.codec_id == "A_FLAC" && streaminfo(&t.codec_private).is_some() => Codec::Flac,
            webm::Codec::Other => Codec::Unknown,
        };
        let mut s = Stream::new(kind, codec);
        (s.width, s.height) = (t.width, t.height);
        s.par = crate::pixel_aspect_for_display(t.width, t.height, t.display_width, t.display_height);
        // Opus sale a 48 kHz diga lo que diga la pista.
        s.sample_rate = if codec == Codec::Opus { 48_000 } else { t.sample_rate.clamp(0.0, 768_000.0) as u32 };
        s.channels = t.channels;
        s.config = if codec == Codec::Flac { streaminfo(&t.codec_private).unwrap_or_default() } else { t.codec_private.clone() };
        streams.push(s);
    }
    let n = streams.len();
    let duration = demux.duration_ns.map(|d| i64::try_from(d / 100).unwrap_or(i64::MAX));
    let video: Vec<bool> = streams.iter().map(|s| s.kind == Kind::Video).collect();
    let numbers = demux.tracks.iter().map(|t| t.number).collect();
    let d = WebM { demux, numbers, waiting: video.clone(), video, held: (0..n).map(|_| None).collect(), last: vec![0; n], done: false };
    Ok((streams, duration, d))
}

impl WebM {
    pub(super) fn read(&mut self, src: &dyn Source, selected: &[bool]) -> Result<Option<Sample>, Error> {
        while !self.done {
            // Un archivo cortado a medias se reproduce hasta donde llega.
            let next = match self.demux.next(src) {
                Ok(f) => f,
                Err(webm::Error::Truncated) => None,
                Err(e) => return Err(e.into()),
            };
            let Some(f) = next else {
                self.done = true;
                break;
            };
            let Some(i) = self.numbers.iter().position(|&n| n == f.track).filter(|&i| selected[i]) else { continue };
            if self.waiting[i] {
                if !f.keyframe {
                    continue;
                }
                self.waiting[i] = false;
            }
            let sample = Sample {
                stream: i,
                time: f.time_ns / 100,
                duration: f.duration_ns.map_or(0, |d| i64::try_from(d / 100).unwrap_or(i64::MAX)),
                keyframe: f.keyframe || !self.video[i],
                discard: ticks(f.discard_padding_ns.max(0), 1_000_000_000),
                data: f.data,
            };
            if let Some(mut held) = self.held[i].replace(sample) {
                if held.duration == 0 {
                    held.duration = self.held[i].as_ref().map_or(0, |n| n.time.saturating_sub(held.time)).max(0);
                }
                self.last[i] = held.duration;
                return Ok(Some(held));
            }
        }
        // Lo retenido, la de antes primero.
        let oldest = (0..self.held.len()).filter(|&i| self.held[i].is_some()).min_by_key(|&i| self.held[i].as_ref().map(|s| s.time));
        Ok(oldest.and_then(|i| {
            let mut s = self.held[i].take()?;
            if s.duration == 0 {
                s.duration = self.last[i];
            }
            Some(s)
        }))
    }

    /// Si el primer fotograma de la pista `video` desde donde se esta es clave.
    fn starts_with_key(&mut self, src: &dyn Source, video: u64) -> Result<bool, Error> {
        for _ in 0..MAX_PROBE {
            match self.demux.next(src) {
                Ok(Some(f)) if f.track == video => return Ok(f.keyframe),
                Ok(Some(_)) => {}
                Ok(None) | Err(webm::Error::Truncated) => break,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(true)
    }

    pub(super) fn seek(&mut self, src: &dyn Source, time: i64, selected: &[bool]) -> Result<(), Error> {
        let video = (0..self.video.len()).find(|&i| self.video[i] && selected[i]).map(|i| self.numbers[i]);
        let mut at = time.saturating_sub(PREROLL).max(0);
        let mut back = 2 * crate::TICKS;
        loop {
            self.demux.seek(src, at.saturating_mul(100))?;
            // Sin `Cues` se puede caer en un cluster que no empieza por un fotograma clave: se
            // retrocede hasta uno que si.
            let Some(number) = video else { break };
            if self.starts_with_key(src, number)? || at == 0 {
                self.demux.seek(src, at.saturating_mul(100))?;
                break;
            }
            at = at.saturating_sub(back).max(0);
            back = back.saturating_mul(2);
        }
        self.held.iter_mut().for_each(|h| *h = None);
        self.waiting.clone_from(&self.video);
        self.done = false;
        Ok(())
    }
}
