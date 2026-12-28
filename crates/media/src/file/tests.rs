//! Con archivos hechos aqui, caja a caja y trama a trama.

// Una `Source` sin tamano (`[u8]`) no se puede pasar como `&dyn Source`: van `&Vec<u8>`.
#![allow(clippy::ptr_arg)]

use super::*;

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// Elige todo y lee hasta el final.
fn all(src: &Vec<u8>, file: &mut File) -> Vec<Sample> {
    let mut out = Vec::new();
    let mut ended = 0;
    loop {
        match file.read(src).unwrap() {
            Step::Sample(s) => out.push(s),
            Step::End(_) => ended += 1,
            Step::Done => break,
        }
        assert!(out.len() < 100_000);
    }
    assert_eq!(ended, file.selected.iter().filter(|&&s| s).count());
    out
}

fn open(data: &Vec<u8>, container: Container) -> File {
    let mut f = File::open(data, container).unwrap();
    for i in 0..f.streams.len() {
        f.select(i, true);
    }
    f
}

const MS: i64 = TICKS / 1000;

// ---------------------------------------------------------------------------------------------
// WebM

fn el(id: u32, body: &[u8]) -> Vec<u8> {
    let id = id.to_be_bytes();
    let id = &id[id.iter().position(|&b| b != 0).unwrap_or(3)..];
    let size = (body.len() as u64 | 1 << 56).to_be_bytes();
    cat(&[id, &size, body])
}

fn uel(id: u32, v: u64) -> Vec<u8> {
    el(id, &v.to_be_bytes())
}

fn simple(track: u8, rel: i16, key: bool, data: &[u8]) -> Vec<u8> {
    el(0xA3, &cat(&[&[0x80 | track], &rel.to_be_bytes(), &[if key { 0x80 } else { 0 }], data]))
}

/// VP9 (pista 1) a 25 fps y Opus (pista 2) cada 20 ms, en clusteres de 200 ms que empiezan por
/// un fotograma clave si `keys`.
fn webm(clusters: u16, keys: impl Fn(u16) -> bool) -> Vec<u8> {
    let video = el(
        0xAE,
        &cat(&[&uel(0xD7, 1), &uel(0x83, 1), &el(0x86, b"V_VP9"), &el(0xE0, &cat(&[&uel(0xB0, 320), &uel(0xBA, 180), &uel(0x54B0, 640), &uel(0x54BA, 180)]))]),
    );
    let head = b"OpusHead\x01\x02\x38\x01\x80\xbb\x00\x00\x00\x00\x00";
    let audio = el(0xAE, &cat(&[&uel(0xD7, 2), &uel(0x83, 2), &el(0x86, b"A_OPUS"), &el(0x63A2, head), &el(0xE1, &el(0x9F, &[2]))]));
    let mut body = cat(&[&el(0x1549_A966, &el(0x4489, &(f64::from(clusters) * 200.0).to_be_bytes())), &el(0x1654_AE6B, &cat(&[&video, &audio]))]);
    for c in 0..clusters {
        let mut blocks = uel(0xE7, u64::from(c) * 200);
        for i in 0..10i16 {
            if i % 2 == 0 {
                blocks.extend(simple(1, i * 20, i == 0 && keys(c), &[c as u8, i as u8]));
            }
            // TOC 0xF8: 20 ms.
            blocks.extend(simple(2, i * 20, true, &[0xF8, c as u8]));
        }
        body.extend(el(0x1F43_B675, &blocks));
    }
    cat(&[&el(0x1A45_DFA3, &el(0x4282, b"webm")), &el(0x1853_8067, &body)])
}

#[test]
fn webm_streams_durations_and_order() {
    let data = webm(3, |_| true);
    let mut f = open(&data, Container::WebM);
    let [v, a] = &f.streams[..] else { panic!("dos pistas") };
    assert_eq!((v.kind, v.codec, v.width, v.height, v.par), (Kind::Video, Codec::Vp9, 320, 180, (2, 1)));
    assert_eq!((a.kind, a.codec, a.sample_rate, a.channels), (Kind::Audio, Codec::Opus, 48_000, 2));
    assert!(a.config.starts_with(b"OpusHead"));
    assert_eq!(f.duration, Some(600 * MS));
    let samples = all(&data, &mut f);
    let video: Vec<_> = samples.iter().filter(|s| s.stream == 0).collect();
    assert_eq!(video.len(), 15);
    assert!(video.iter().enumerate().all(|(i, s)| s.time == i as i64 * 40 * MS && s.duration == 40 * MS && s.keyframe == (i % 5 == 0)));
    assert_eq!(samples.iter().filter(|s| s.stream == 1 && s.duration == 20 * MS).count(), 30);
    // Solo lo elegido.
    let mut f = open(&data, Container::WebM);
    f.select(0, false);
    assert!(all(&data, &mut f).iter().all(|s| s.stream == 1));
}

#[test]
fn webm_seek_starts_video_at_a_keyframe_and_audio_before_the_target() {
    for keys in [|_: u16| true, |c: u16| c.is_multiple_of(4)] {
        let data = webm(12, keys);
        let mut f = open(&data, Container::WebM);
        f.seek(&data, 1500 * MS).unwrap();
        let samples = all(&data, &mut f);
        let video = samples.iter().find(|s| s.stream == 0).unwrap();
        assert!(video.keyframe && video.time <= 1500 * MS, "{video:?}");
        let audio = samples.iter().find(|s| s.stream == 1).unwrap();
        assert!(audio.time <= 1420 * MS, "{audio:?}");
        // Se llega al final igual.
        assert_eq!(samples.iter().filter(|s| s.stream == 0).map(|s| s.time).max(), Some(2360 * MS));
        f.seek(&data, 0).unwrap();
        assert_eq!(all(&data, &mut f).iter().filter(|s| s.stream == 0).count(), 60);
    }
}

// ---------------------------------------------------------------------------------------------
// MP4

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    cat(&[&(body.len() as u32 + 8).to_be_bytes(), kind, body])
}

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_be_bytes()).collect()
}

#[allow(clippy::too_many_arguments)]
/// Una pista con `n` muestras de `size` bytes y `delta` unidades, todas en un bloque en `offset`.
fn trak(handler: &[u8; 4], entry: &[u8], scale: u32, n: u32, size: u32, delta: u32, offset: u32, extra: &[u8], edit: Option<i32>) -> Vec<u8> {
    let stbl = cat(&[
        &atom(b"stsd", &cat(&[&words(&[0, 1]), entry])),
        &atom(b"stts", &words(&[0, 1, n, delta])),
        &atom(b"stsc", &words(&[0, 1, 1, n, 1])),
        &atom(b"stsz", &words(&[0, size, n])),
        &atom(b"stco", &words(&[0, 1, offset])),
        extra,
    ]);
    let mdia = cat(&[
        &atom(b"mdhd", &words(&[0, 0, 0, scale, n * delta, 0])),
        &atom(b"hdlr", &cat(&[&words(&[0, 0]), handler, &[0; 13]])),
        &atom(b"minf", &atom(b"stbl", &stbl)),
    ]);
    let edts = edit.map(|t| atom(b"edts", &atom(b"elst", &words(&[0, 1, 10_000, t as u32, 0x1_0000])))).unwrap_or_default();
    atom(b"trak", &cat(&[&edts, &atom(b"mdia", &mdia)]))
}

fn video_entry(kind: &[u8; 4]) -> Vec<u8> {
    let mut b = vec![0; 78];
    b[24..28].copy_from_slice(&[1, 64, 0, 180]);
    atom(kind, &b)
}

fn audio_entry(kind: &[u8; 4], child: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 28];
    b[17] = 2;
    b[24..26].copy_from_slice(&48_000u16.to_be_bytes());
    b.extend_from_slice(child);
    atom(kind, &b)
}

fn esds_aac() -> Vec<u8> {
    // ES_Descriptor > DecoderConfig (AAC) > AudioSpecificConfig (LC, 48 kHz, estereo).
    let dsi = [0x05, 2, 0x11, 0x90];
    let dc = cat(&[&[0x04, 13 + 4, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], &dsi]);
    let es = cat(&[&[0x03, 3 + dc.len() as u8, 0, 1, 0], &dc]);
    atom(b"esds", &cat(&[&[0; 4], &es]))
}

/// 1 s de VP9 a 25 fps (clave cada 10) y 1 s de AAC, con `moov` al final.
fn mp4_file() -> Vec<u8> {
    let video: Vec<u8> = (0..25u8).flat_map(|i| [i; 6]).collect();
    let audio: Vec<u8> = (0..48u8).flat_map(|i| [i; 4]).collect();
    let ftyp = atom(b"ftyp", b"isom\0\0\0\0");
    let mdat = atom(b"mdat", &cat(&[&video, &audio]));
    let at = (ftyp.len() + 8) as u32;
    let stss = atom(b"stss", &words(&[0, 3, 1, 11, 21]));
    let moov = atom(
        b"moov",
        &cat(&[
            &atom(b"mvhd", &words(&[0, 0, 0, 10_000, 10_000])),
            &trak(b"vide", &video_entry(b"vp09"), 25_000, 25, 6, 1000, at, &stss, None),
            &trak(b"soun", &audio_entry(b"mp4a", &esds_aac()), 48_000, 48, 4, 1000, at + video.len() as u32, &[], Some(1024)),
        ]),
    );
    cat(&[&ftyp, &mdat, &moov])
}

#[test]
fn mp4_tables_edit_list_and_seek() {
    let data = mp4_file();
    let mut f = open(&data, Container::Mp4);
    let [v, a] = &f.streams[..] else { panic!("dos pistas") };
    assert_eq!((v.codec, v.width, v.height), (Codec::Vp9, 320, 180));
    assert_eq!((a.codec, a.sample_rate, a.channels, &a.config[..]), (Codec::Aac, 48_000, 2, &[0x11, 0x90][..]));
    assert_eq!(f.duration, Some(TICKS));
    let samples = all(&data, &mut f);
    assert_eq!(samples.len(), 73);
    assert!(samples.iter().all(|s| s.data.iter().all(|&b| b == s.data[0])), "cada muestra con sus bytes");
    let video: Vec<_> = samples.iter().filter(|s| s.stream == 0).collect();
    assert!(video.iter().enumerate().all(|(i, s)| s.data == [i as u8; 6] && s.time == i as i64 * 40 * MS && s.keyframe == (i % 10 == 0)));
    // La edicion adelanta el sonido las 1024 muestras del arranque.
    let audio: Vec<_> = samples.iter().filter(|s| s.stream == 1).collect();
    assert_eq!(audio[0].time, -(1024 * TICKS / 48_000));

    f.seek(&data, 700 * MS).unwrap();
    let samples = all(&data, &mut f);
    let video = samples.iter().find(|s| s.stream == 0).unwrap();
    assert_eq!((video.time, video.keyframe), (400 * MS, true));
    let audio = samples.iter().find(|s| s.stream == 1).unwrap();
    assert!(audio.time <= 620 * MS && audio.time > 580 * MS, "{}", audio.time);
}

#[test]
fn mp4_with_flac_and_what_is_not_supported() {
    let mut info = vec![0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0];
    info.extend_from_slice(&((48_000u64 << 44) | (1 << 41) | (15 << 36)).to_be_bytes());
    info.resize(34, 0);
    let dfla = atom(b"dfLa", &cat(&[&[0, 0, 0, 0, 0x80, 0, 0, 34], &info]));
    let mvhd = atom(b"mvhd", &words(&[0, 0, 0, 1000, 0]));
    let entry = audio_entry(b"fLaC", &dfla);
    let data = atom(b"moov", &cat(&[&mvhd, &trak(b"soun", &entry, 48_000, 0, 0, 1, 0, &[], None)]));
    let f = File::open(&data, Container::Mp4).unwrap();
    assert_eq!((f.streams[0].codec, &f.streams[0].config, f.duration), (Codec::Flac, &info, None));
    for (bad, why) in [
        (atom(b"moov", &cat(&[&mvhd, &atom(b"mvex", &[])])), "fragmentado"),
        (cat(&[&atom(b"ftyp", b"isom"), &atom(b"moof", &[])]), "fragmentado"),
        (atom(b"ftyp", b"isom"), "moov"),
        (atom(b"moov", &mvhd), "pistas"),
    ] {
        let e = io::Error::from(File::open(&bad, Container::Mp4).err().unwrap());
        assert!(e.to_string().contains(why), "{e}");
    }
}

// ---------------------------------------------------------------------------------------------
// MP3, ADTS, WAV y FLAC

/// MPEG-1 capa III, 128 kb/s, 48 kHz, estereo: 384 bytes y 1152 muestras (24 ms).
/// Dieciseis pistas que dicen tener el maximo de muestras en `stsz` y en `stts` solo una: lo
/// que se guarda es lo que hay, no lo que se declara.
#[test]
fn mp4_declared_sample_counts_do_not_keep_memory() {
    const DECLARED: u32 = 1 << 21;
    // Cada una declara una menos: lo que queda del tope tras las anteriores.
    let one = |i| {
        let stbl = cat(&[
            &atom(b"stsd", &cat(&[&words(&[0, 1]), &video_entry(b"vp09")])),
            &atom(b"stts", &words(&[0, 1, 1, 1000])),
            &atom(b"stsc", &words(&[0, 1, 1, 1, 1])),
            &atom(b"stsz", &words(&[0, 6, DECLARED - i])),
            &atom(b"stco", &words(&[0, 1, 0])),
        ]);
        let mdia = cat(&[
            &atom(b"mdhd", &words(&[0, 0, 0, 1000, 1000, 0])),
            &atom(b"hdlr", &cat(&[&words(&[0, 0]), b"vide", &[0; 13]])),
            &atom(b"minf", &atom(b"stbl", &stbl)),
        ]);
        atom(b"trak", &atom(b"mdia", &mdia))
    };
    let traks: Vec<u8> = (0..16).flat_map(one).collect();
    let data = atom(b"moov", &cat(&[&atom(b"mvhd", &words(&[0, 0, 0, 1000, 1000])), &traks]));
    let f = File::open(&data, Container::Mp4).unwrap();
    assert_eq!(f.streams.len(), 16);
    let Inner::Mp4(mp4) = &f.inner else { panic!("MP4") };
    assert!(mp4.reserved() <= 16, "{} entradas reservadas con un archivo de {} bytes", mp4.reserved(), data.len());
}

fn mp3_frame(mark: u16) -> Vec<u8> {
    let mut f = vec![0xFF, 0xFB, 0x94, 0x00];
    f.resize(384, 0);
    f[382..].copy_from_slice(&mark.to_be_bytes());
    f
}

#[test]
fn mp3_with_tags_times_and_seek() {
    // Una etiqueta grande (una caratula) delante.
    let mut data = cat(&[b"ID3\x04\x00\x00\x00\x06\x00\x00", &vec![0xAA; 6 << 14]]);
    data.extend((0..500).flat_map(mp3_frame));
    let mut f = open(&data, Container::Mp3);
    assert_eq!((f.streams[0].codec, f.streams[0].sample_rate, f.streams[0].channels), (Codec::Mp3, 48_000, 2));
    assert_eq!(f.duration, Some(500 * 24 * MS));
    let samples = all(&data, &mut f);
    assert_eq!(samples.len(), 500);
    assert!(samples.iter().enumerate().all(|(i, s)| s.time == i as i64 * 24 * MS && s.data == mp3_frame(i as u16)));
    for at in [6000, 30, 11_000] {
        f.seek(&data, at * MS).unwrap();
        let first = &all(&data, &mut f)[0];
        let number = i64::from(u16::from_be_bytes([first.data[382], first.data[383]]));
        assert!(first.time <= at * MS && first.time > (at - 150) * MS, "{at}: {}", first.time);
        assert_eq!(first.time, number * 24 * MS);
    }
    // Sin recorrerlo antes, a ojo: el ritmo es fijo, asi que casi exacto.
    let mut f = open(&data, Container::Mp3);
    f.seek(&data, 9000 * MS).unwrap();
    let first = &all(&data, &mut f)[0];
    let number = i64::from(u16::from_be_bytes([first.data[382], first.data[383]]));
    assert!((first.time - number * 24 * MS).abs() <= 48 * MS, "{} {number}", first.time);
}

#[test]
fn adts_frames_and_config() {
    let frame = |mark: u8| {
        let len = 100usize;
        let mut f = vec![0xFF, 0xF1, 0x4C, 0x80, (len >> 3) as u8, (len as u8) << 5 | 0x1F, 0xFC];
        f.resize(len, mark);
        f
    };
    let data: Vec<u8> = (0..100).flat_map(frame).collect();
    let mut f = open(&data, Container::Adts);
    assert_eq!((f.streams[0].codec, f.streams[0].sample_rate, &f.streams[0].config[..]), (Codec::Aac, 48_000, &[0x11, 0x90][..]));
    let samples = all(&data, &mut f);
    assert_eq!(samples.len(), 100);
    assert!(samples.iter().enumerate().all(|(i, s)| s.data == vec![i as u8; 93] && s.time == i as i64 * 1024 * TICKS / 48_000));
    assert!(File::open(&vec![0u8; 5000], Container::Adts).is_err());
    assert!(File::open(&vec![0u8; 5000], Container::Mp3).is_err());
}

fn wav_file(tag: u16, bits: u16, rate: u32, channels: u16, data: &[u8]) -> Vec<u8> {
    let block = channels * bits / 8;
    let fmt = cat(&[
        &tag.to_le_bytes(),
        &channels.to_le_bytes(),
        &rate.to_le_bytes(),
        &(rate * u32::from(block)).to_le_bytes(),
        &block.to_le_bytes(),
        &bits.to_le_bytes(),
    ]);
    let body = cat(&[b"WAVE", b"JUNK\x03\0\0\0abc\0", b"fmt \x10\0\0\0", &fmt, b"data", &(data.len() as u32).to_le_bytes(), data]);
    cat(&[b"RIFF", &(body.len() as u32).to_le_bytes(), &body])
}

fn floats(samples: &[Sample]) -> Vec<f32> {
    samples.iter().flat_map(|s| s.data.as_chunks::<4>().0.iter().map(|&c| f32::from_le_bytes(c))).collect()
}

#[test]
fn wav_formats_become_float_and_seek_is_exact() {
    let pcm: Vec<u8> = (0..8000i16).flat_map(|i| i.to_le_bytes()).collect();
    let data = wav_file(1, 16, 8000, 1, &pcm);
    let mut f = open(&data, Container::Wav);
    assert_eq!((f.streams[0].codec, f.streams[0].sample_rate, f.duration), (Codec::Pcm, 8000, Some(TICKS)));
    let out = floats(&all(&data, &mut f));
    assert_eq!(out.len(), 8000);
    assert_eq!(out[100], 100.0 / 32_767.0);
    f.seek(&data, 500 * MS).unwrap();
    let samples = all(&data, &mut f);
    assert_eq!((samples[0].time, floats(&samples)[0]), (500 * MS, 4000.0 / 32_767.0));
    for (tag, bits, bytes, want) in [
        (1u16, 8u16, vec![255u8], 1.0f32),
        (1, 24, vec![0, 0, 0x80], -1.0),
        (3, 32, 0.25f32.to_le_bytes().to_vec(), 0.25),
        (6, 8, vec![0x55], -8.0 / 32_768.0),
        (7, 8, vec![0xFF], 0.0),
    ] {
        let data = wav_file(tag, bits, 8000, 1, &bytes);
        let mut f = open(&data, Container::Wav);
        assert_eq!(floats(&all(&data, &mut f)), [want], "{tag} {bits}");
    }
    assert!(File::open(&wav_file(2, 4, 8000, 1, &[0; 8]), Container::Wav).is_err());
    assert!(File::open(&wav_file(1, 16, 1, 1, &[0; 8]), Container::Wav).is_err());
}

fn crc(data: &[u8], width: u32, poly: u32) -> u32 {
    let top = 1 << (width - 1);
    data.iter().fold(0, |c, &b| (0..8).fold(c ^ (u32::from(b) << (width - 8)), |c, _| if c & top != 0 { ((c << 1) ^ poly) & ((top << 1) - 1) } else { c << 1 }))
}

/// Una trama de bloque fijo de 4096 muestras mono de 16 bits, todas con el valor `v`.
fn flac_frame(number: u8, v: i16) -> Vec<u8> {
    let mut f = vec![0xFF, 0xF8, 0xCA, 0x08, number];
    f.push(crc(&f, 8, 7) as u8);
    // Subtrama constante.
    f.push(0);
    f.extend_from_slice(&v.to_be_bytes());
    let sum = crc(&f, 16, 0x8005) as u16;
    f.extend_from_slice(&sum.to_be_bytes());
    f
}

fn flac_file(frames: u8) -> Vec<u8> {
    let mut info = vec![0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0];
    info.extend_from_slice(&((48_000u64 << 44) | (15 << 36) | (u64::from(frames) * 4096)).to_be_bytes());
    info.resize(34, 0);
    let mut data = cat(&[b"fLaC", &[0, 0, 0, 34], &info, &[0x81, 0, 0, 5, 0, 0, 0, 0, 0]]);
    data.extend((0..frames).flat_map(|i| flac_frame(i, i16::from(i))));
    data
}

#[test]
fn flac_frames_are_split_and_found_again_after_a_seek() {
    let data = flac_file(100);
    let mut f = open(&data, Container::Flac);
    assert_eq!((f.streams[0].codec, f.streams[0].sample_rate, f.streams[0].channels, f.streams[0].config.len()), (Codec::Flac, 48_000, 1, 34));
    assert_eq!(f.duration, Some(100 * 4096 * TICKS / 48_000));
    let samples = all(&data, &mut f);
    assert_eq!(samples.len(), 100);
    assert!(samples.iter().enumerate().all(|(i, s)| s.data == flac_frame(i as u8, i as i16) && s.time == i as i64 * 4096 * TICKS / 48_000));
    for (at, frame) in [(0, 0), (4000, 46), (8000, 93), (1000, 11)] {
        f.seek(&data, at * MS).unwrap();
        assert_eq!(all(&data, &mut f)[0].data, flac_frame(frame, i16::from(frame)), "{at}");
    }
}

/// Basura de 0xFF entre tramas: buscar la siguiente cuesta en proporcion a lo que hay, no a lo
/// que hay por el tamano del buffer.
#[test]
fn flac_junk_is_skipped_in_linear_time() {
    const JUNK: usize = 1 << 20;
    let mut data = flac_file(1);
    let tail = data.split_off(data.len() - flac_frame(0, 0).len());
    data.resize(data.len() + JUNK, 0xFF);
    data.extend(tail);
    super::flac::MOVED.set(0);
    let mut f = open(&data, Container::Flac);
    assert_eq!(all(&data, &mut f)[0].data, flac_frame(0, 0));
    let moved = super::flac::MOVED.get();
    assert!(moved < 4 * JUNK as u64, "{moved} bytes movidos");
}

#[test]
fn broken_files_end_with_an_error_or_short() {
    let files = [
        (Container::WebM, webm(2, |_| true)),
        (Container::Mp4, mp4_file()),
        (Container::Mp3, (0..20).flat_map(mp3_frame).collect()),
        (Container::Wav, wav_file(1, 16, 8000, 2, &[1; 4000])),
        (Container::Flac, flac_file(20)),
    ];
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 8) as usize % n.max(1)
    };
    for (container, good) in &files {
        for round in 0..1500 {
            let mut data = good.clone();
            for _ in 0..1 + round % 8 {
                let at = random(data.len());
                data[at] = if round % 2 == 0 { random(256) as u8 } else { 0xFF };
            }
            if round % 5 == 0 {
                data.truncate(random(data.len()));
            }
            let Ok(mut f) = File::open(&data, *container) else { continue };
            for i in 0..f.streams.len() {
                f.select(i, true);
            }
            let mut steps = 0;
            let mut drain = |f: &mut File| {
                while let Ok(s) = f.read(&data) {
                    steps += 1;
                    assert!(steps < 20_000, "{container:?} no acaba");
                    if s == Step::Done {
                        break;
                    }
                }
            };
            drain(&mut f);
            if f.seek(&data, random(3000) as i64 * MS).is_ok() {
                drain(&mut f);
            }
        }
    }
}
