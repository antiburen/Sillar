//! El proceso de medios sin decodificadores del sistema (Linux): los archivos se demultiplexan con
//! [`sillar_media::file`] y se decodifican con los propios. Aqui estan el demultiplexador con la
//! forma del de `sillar_sys::media` que usa el reproductor, el AAC-LC y el PCM, y lo que se anuncia.
//!
//! H.264, HEVC, HE-AAC y AV1 no tienen decodificador propio: no se anuncian ni se abren.

use crate::media::cache::Cache;
use crate::media::opus::{ADec, SoftFlac, SoftMp3, SoftOpus, SoftVorbis};
use sillar_codecs::aac;
use sillar_media::file::{Codec, File, Kind, Step};
use sillar_media::mime;
use sillar_media::webm::Source;
use sillar_sys::media::{AudioChunk, ByteSource, Container, Demuxed, Packet, StreamInfo, StreamKind, VideoDecoder};
use std::cell::RefCell;
use std::io;
use std::sync::Arc;
use std::time::Duration;

/// Lo que este proceso abre y decodifica.
pub(crate) fn formats() -> Vec<String> {
    mime::OWN_FORMATS.map(String::from).to_vec()
}

/// La cache como fuente de los demultiplexadores: leer espera a que lleguen los bytes.
struct Bytes(Arc<Cache>);

impl Source for Bytes {
    fn len(&self) -> Option<u64> {
        ByteSource::len(&*self.0)
    }
    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<usize> {
        ByteSource::read_at(&*self.0, pos, buf)
    }
}

pub(crate) struct Demuxer {
    file: RefCell<File>,
    bytes: Bytes,
    streams: Vec<StreamInfo>,
}

fn missing(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, why)
}

impl Demuxer {
    pub fn open(source: Arc<Cache>, container: Container, _timeout: Duration) -> io::Result<Demuxer> {
        let container = match container {
            Container::Mp4 => mime::Container::Mp4,
            Container::Mp3 => mime::Container::Mp3,
            Container::Adts => mime::Container::Adts,
            Container::Wav => mime::Container::Wav,
            Container::WebM => mime::Container::WebM,
            Container::Flac => mime::Container::Flac,
        };
        let bytes = Bytes(source);
        let file = File::open(&bytes, container)?;
        let streams = file
            .streams
            .iter()
            .enumerate()
            .map(|(i, s)| StreamInfo {
                index: i as u32,
                kind: match s.kind {
                    Kind::Video => StreamKind::Video,
                    Kind::Audio => StreamKind::Audio,
                    Kind::Other => StreamKind::Other,
                },
                codec: match s.codec {
                    Codec::H264 => sillar_sys::media::Codec::H264,
                    Codec::Vp8 => sillar_sys::media::Codec::Vp8,
                    Codec::Vp9 => sillar_sys::media::Codec::Vp9,
                    Codec::Av1 => sillar_sys::media::Codec::Av1,
                    Codec::Aac => sillar_sys::media::Codec::Aac,
                    Codec::Mp3 => sillar_sys::media::Codec::Mp3,
                    Codec::Opus => sillar_sys::media::Codec::Opus,
                    Codec::Vorbis => sillar_sys::media::Codec::Vorbis,
                    Codec::Flac => sillar_sys::media::Codec::Flac,
                    Codec::Pcm => sillar_sys::media::Codec::PcmFloat,
                    Codec::Unknown => sillar_sys::media::Codec::Unknown,
                },
                width: s.width,
                height: s.height,
                sample_rate: s.sample_rate,
                channels: s.channels,
            })
            .collect();
        Ok(Demuxer { file: RefCell::new(file), bytes, streams })
    }

    pub fn streams(&self) -> &[StreamInfo] {
        &self.streams
    }

    pub fn duration(&self) -> Option<i64> {
        self.file.borrow().duration
    }

    pub fn select(&self, index: u32, on: bool) -> io::Result<()> {
        self.file.borrow_mut().select(index as usize, on);
        Ok(())
    }

    pub fn read(&self) -> io::Result<Demuxed> {
        Ok(match self.file.borrow_mut().read(&self.bytes)? {
            Step::Sample(s) => {
                let mut p = Packet::new(s.stream as u32, &s.data, s.time, s.duration, s.keyframe)?;
                p.discard = s.discard;
                Demuxed::Packet(p)
            }
            Step::End(i) => Demuxed::StreamEnd(i as u32),
            Step::Done => Demuxed::Gap,
        })
    }

    pub fn seek(&self, ticks: i64) -> io::Result<()> {
        Ok(self.file.borrow_mut().seek(&self.bytes, ticks)?)
    }

    /// Nada se decodifica en el proceso de GPU.
    pub fn video_config(&self, _index: u32) -> io::Result<(sillar_sys::media::Codec, u32, u32, Vec<u8>)> {
        Err(missing("sin decodificacion por hardware"))
    }

    pub fn video_par(&self, index: u32) -> (u32, u32) {
        self.file.borrow().streams.get(index as usize).map_or((1, 1), |s| s.par)
    }

    /// Lo que no decodifica el propio (VP8 y VP9 hasta 1080p) no tiene con que.
    pub fn video_decoder(&self, _index: u32) -> io::Result<VideoDecoder> {
        Err(missing("video sin decodificador"))
    }

    pub fn audio_decoder(&self, index: u32) -> io::Result<ADec> {
        let file = self.file.borrow();
        let s = file.streams.get(index as usize).ok_or_else(|| missing("pista inexistente"))?;
        Ok(match s.codec {
            Codec::Aac => ADec::Own(Box::new(OwnAudio::aac(&s.config)?)),
            Codec::Pcm => ADec::Own(Box::new(OwnAudio::pcm(s.sample_rate, s.channels)?)),
            Codec::Mp3 => ADec::Mp3(Box::new(SoftMp3::new(s.sample_rate, s.channels)?)),
            Codec::Opus => ADec::Opus(Box::new(SoftOpus::new(&s.config)?)),
            Codec::Vorbis => ADec::Vorbis(Box::new(SoftVorbis::new(&s.config)?)),
            Codec::Flac => ADec::Flac(Box::new(SoftFlac::new(&s.config)?)),
            _ => return Err(missing("audio sin decodificador")),
        })
    }
}

enum Own {
    Aac {
        dec: Box<aac::Decoder>,
        config: aac::Config,
    },
    /// Ya en coma flotante.
    Pcm,
}

/// AAC-LC y PCM: lo que en otros sistemas da el decodificador del sistema.
pub(crate) struct OwnAudio {
    kind: Own,
    rate: u32,
    channels: u32,
    ready: Option<(AudioChunk, Vec<f32>)>,
}

impl OwnAudio {
    /// `config`: el `AudioSpecificConfig`. HE-AAC declarado se rechaza.
    pub fn aac(config: &[u8]) -> io::Result<OwnAudio> {
        let config = aac::Config::parse(config).map_err(|_| missing("solo AAC-LC"))?;
        // Sin disposicion en la configuracion habria que ver la primera trama antes de anunciar.
        let channels = config.channels().ok_or_else(|| missing("AAC sin disposicion de canales"))? as u32;
        let rate = config.sample_rate();
        let dec = Box::new(aac::Decoder::new(config.clone()));
        Ok(OwnAudio { kind: Own::Aac { dec, config }, rate, channels, ready: None })
    }

    pub fn pcm(rate: u32, channels: u32) -> io::Result<OwnAudio> {
        if rate == 0 || !(1..=8).contains(&channels) {
            return Err(missing("formato de PCM invalido"));
        }
        Ok(OwnAudio { kind: Own::Pcm, rate, channels, ready: None })
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> u32 {
        self.channels
    }

    pub fn push(&mut self, data: &[u8], time: i64) -> io::Result<bool> {
        if self.ready.is_some() {
            return Ok(false);
        }
        let channels = self.channels as usize;
        let pcm = match &mut self.kind {
            Own::Pcm => data.as_chunks::<4>().0.iter().map(|&c| f32::from_le_bytes(c)).collect::<Vec<f32>>(),
            Own::Aac { dec, .. } => match dec.decode(data) {
                Ok(_) => {
                    let mut pcm = vec![0.0; dec.samples() * channels];
                    for c in 0..channels {
                        for (out, &s) in pcm[c..].iter_mut().step_by(channels).zip(dec.channel(c)) {
                            *out = s;
                        }
                    }
                    pcm
                }
                // Una trama rota sale como silencio, para no mover el tiempo.
                Err(aac::Error::Invalid) => vec![0.0; aac::FRAME * channels],
                Err(_) => return Err(missing("solo AAC-LC")),
            },
        };
        let frames = pcm.len() / channels;
        if frames > 0 {
            self.ready = Some((AudioChunk { time, frames }, pcm));
        }
        Ok(true)
    }

    pub fn flush(&mut self) {
        self.ready = None;
        if let Own::Aac { dec, config } = &mut self.kind {
            **dec = aac::Decoder::new(config.clone());
        }
    }

    pub fn pull(&mut self, out: &mut Vec<f32>) -> Option<AudioChunk> {
        self.ready.take().map(|(chunk, pcm)| {
            out.extend_from_slice(&pcm);
            chunk
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_passes_through_and_aac_rejects_what_it_cannot_do() {
        let mut d = OwnAudio::pcm(8000, 2).unwrap();
        let data: Vec<u8> = [0.5f32, -0.5].iter().flat_map(|s| s.to_le_bytes()).collect();
        assert!(d.push(&data, 7).unwrap());
        assert!(!d.push(&data, 8).unwrap(), "antes hay que sacar lo decodificado");
        let mut out = Vec::new();
        assert_eq!(d.pull(&mut out).map(|c| (c.time, c.frames)), Some((7, 1)));
        assert_eq!(out, [0.5, -0.5]);
        assert!(OwnAudio::pcm(8000, 9).is_err());
        // Una trama mono sin bandas (silencio) escrita a mano: se decodifica.
        let silence = [0x00, 0xC8, 0x00, 0x07];
        assert!(aac::Decoder::new(aac::Config::parse(&[0x11, 0x88]).unwrap()).decode(&silence).is_ok());
        let mut mono = OwnAudio::aac(&[0x11, 0x88]).unwrap();
        assert!(mono.push(&silence, 3).unwrap());
        out.clear();
        assert_eq!(mono.pull(&mut out).map(|c| c.frames), Some(1024));
        assert!(out.iter().all(|&s| s == 0.0));
        // LC a 48 kHz estereo si; HE-AAC (SBR declarado) no.
        let lc = OwnAudio::aac(&[0x11, 0x90]).unwrap();
        assert_eq!((lc.sample_rate(), lc.channels()), (48_000, 2));
        assert!(OwnAudio::aac(&[0x2B, 0x92, 0x08, 0x00]).is_err());
    }

    #[test]
    fn what_is_announced_has_its_own_decoder() {
        let f = formats();
        for no in ["h264", "hevc", "av1", "mse-vp9-10:1920x1088"] {
            assert!(!f.iter().any(|x| x.starts_with(no)), "{no}");
        }
        for yes in ["webm", "mp4", "vp9", "opus", "aac", "aaclc"] {
            assert!(f.iter().any(|x| x == yes), "{yes}");
        }
        // El mensaje que los lleva solo admite letras y cifras.
        assert!(sillar_protocol::media::FromMedia::Formats { formats: f }.validate().is_ok());
    }
}
