//! VP8 en WebM, con el sonido que lleve, por `src`, `blob:` y `MediaSource`: reproducir, saltar,
//! cambiar de tamano a mitad, con alfa, cortado y hostil. Los videos se generan aqui.

use super::{Run, gpu_off, mutate, open, open_site};
use sillar_mediaproc::vp8_by_hand as encoder;
use std::time::{Duration, Instant};

/// Colores (Y, U, V) de cada segundo y como se ven en pantalla: rojo, azul y blanco.
const COLORS: [[u8; 3]; 3] = [[81, 90, 240], [41, 240, 110], [235, 128, 128]];
const RGB: [[u8; 3]; 3] = [[255, 0, 0], [0, 0, 255], [255, 255, 255]];
/// El tercer segundo es de otro tamano.
const SIZES: [(u16, u16); 3] = [(320, 180), (320, 180), (160, 90)];
/// Fotogramas por segundo; el primero de cada segundo es clave.
const FPS: u32 = 10;

#[derive(Clone, Copy, PartialEq)]
enum Sound {
    None,
    Opus,
    Vorbis,
}

/// Lo que se le cambia a un video.
#[derive(Clone, Copy, PartialEq)]
enum Twist {
    None,
    /// Cada fotograma lleva aparte su canal alfa (a media transparencia).
    Alpha,
    /// La pista dice medir lo maximo que admite VP8.
    HugeTrack,
    /// El fotograma clave del segundo segundo dice medir eso.
    HugeFrame,
}

fn element(id: &[u8], body: &[u8]) -> Vec<u8> {
    let mut size = (body.len() as u64 | (1 << 56)).to_be_bytes();
    size[0] = 0x01;
    [id, &size, body].concat()
}

fn number(id: &[u8], n: u64) -> Vec<u8> {
    element(id, &n.to_be_bytes())
}

/// Un bloque de la pista `track`, `ms` despues del comienzo de su cluster.
fn block(track: u8, ms: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    [&[0x80 | track], (ms as i16).to_be_bytes().as_slice(), &[flags], data].concat()
}

struct Lsb {
    out: Vec<u8>,
    bit: usize,
}

impl Lsb {
    fn put(&mut self, v: u64, n: u32) {
        for i in 0..n {
            if self.bit.is_multiple_of(8) {
                self.out.push(0);
            }
            if (v >> i) & 1 == 1 {
                *self.out.last_mut().unwrap() |= 1 << (self.bit % 8);
            }
            self.bit += 1;
        }
    }
}

/// Cabeceras de un Vorbis sencillo de dos canales a 8 kHz con bloques de 64 muestras (como las de
/// las pruebas de `decodeAudioData`): libros de dos entradas (-1 y 1), suelo 1 de dos puntos,
/// residuo 1 de una particion y un modo.
fn vorbis_headers() -> [Vec<u8>; 3] {
    let mut id = b"\x01vorbis\0\0\0\0\x02".to_vec();
    id.extend(8_000u32.to_le_bytes());
    id.extend([0; 12]);
    id.extend([0x66, 1]);
    let comment = b"\x03vorbis\0\0\0\0\0\0\0\0\x01".to_vec();
    let mut w = Lsb { out: Vec::new(), bit: 0 };
    for &b in b"\x05vorbis" {
        w.put(u64::from(b), 8);
    }
    // Cada par es un valor y sus bits. Dos libros iguales: el primero para las clases y el segundo
    // para los residuos (hay decodificadores que no admiten ahi el 0).
    let book: &[(u64, u32)] = &[
        (0x56_4342, 24),
        (1, 16),
        (2, 24),
        (0, 1),
        (0, 1),
        (0, 5),
        (0, 5),
        (1, 4),
        (0x8000_0000 | 788 << 21 | 1, 32),
        (789 << 21 | 1, 32),
        (0, 4),
        (0, 1),
        (0, 1),
        (1, 1),
    ];
    let rest: &[(u64, u32)] = &[
        // Transformadas de tiempo: una, a cero.
        (0, 6),
        (0, 16),
        // Suelo 1 sin particiones, multiplicador 1, X de 6 bits.
        (0, 6),
        (1, 16),
        (0, 5),
        (0, 2),
        (6, 4),
        // Residuo 1: de 0 a 32, particion de 32, una clase, libro de clases 0, pasada 0 con el 1.
        (0, 6),
        (1, 16),
        (0, 24),
        (32, 24),
        (31, 24),
        (0, 6),
        (0, 8),
        (1, 3),
        (0, 1),
        (1, 8),
        // Un mapeo sin acoplar, un submapa; un modo corto.
        (0, 6),
        (0, 16),
        (0, 1),
        (0, 1),
        (0, 2),
        (0, 8),
        (0, 8),
        (0, 8),
        (0, 6),
        (0, 1),
        (0, 16),
        (0, 16),
        (0, 8),
        (1, 1),
    ];
    for &(v, n) in [&[(1, 8)], book, book, rest].into_iter().flatten() {
        w.put(v, n);
    }
    [id, comment, w.out]
}

/// Un paquete de audio al azar: suena a ruido.
fn sound_packet(sound: Sound, next: &mut impl FnMut() -> u32) -> Vec<u8> {
    if sound == Sound::Opus {
        // Trama CELT de 20 ms estereo: el decodificador de rango acepta cualquier byte.
        let mut p = vec![(31 << 3) | (1 << 2)];
        p.extend((0..80).map(|_| next() as u8));
        return p;
    }
    let mut w = Lsb { out: Vec::new(), bit: 0 };
    w.put(0, 1);
    for _ in 0..2 {
        w.put(1, 1);
        w.put(u64::from(150 + next() % 100), 8);
        w.put(u64::from(150 + next() % 100), 8);
    }
    for _ in 0..2 {
        w.put(0, 1);
        w.put(u64::from(next()), 32);
    }
    w.out
}

/// Tres segundos de VP8 con el sonido que se pida.
fn video(sound: Sound, twist: Twist) -> Vec<u8> {
    let huge = (1u16 << 14) - 1;
    let (width, height) = if twist == Twist::HugeTrack { (huge, huge) } else { (320, 180) };
    let mut picture = [number(&[0xB0], u64::from(width)), number(&[0xBA], u64::from(height))].concat();
    if twist == Twist::Alpha {
        picture.extend(number(&[0x53, 0xC0], 1));
    }
    let track = |n: u64, kind: u64, codec: &str, rest: Vec<u8>| {
        element(&[0xAE], &[number(&[0xD7], n), number(&[0x73, 0xC5], n), number(&[0x83], kind), element(&[0x86], codec.as_bytes()), rest].concat())
    };
    let mut tracks = track(1, 1, "V_VP8", [number(&[0x23, 0xE3, 0x83], 1_000_000_000 / u64::from(FPS)), element(&[0xE0], &picture)].concat());
    let audio = |rate: f64| element(&[0xE1], &[number(&[0x9F], 2), element(&[0xB5], &rate.to_be_bytes())].concat());
    // Milisegundos de cada paquete de sonido.
    let step = match sound {
        Sound::None => None,
        Sound::Opus => {
            let head = [b"OpusHead".as_slice(), &[1, 2], &312u16.to_le_bytes(), &48_000u32.to_le_bytes(), &[0, 0, 0]].concat();
            tracks.extend(track(2, 2, "A_OPUS", [element(&[0x63, 0xA2], &head), audio(48_000.0)].concat()));
            Some(20)
        }
        Sound::Vorbis => {
            let h = vorbis_headers();
            // Las dos primeras cabeceras, cortas, con su largo delante (como Xiph en Matroska).
            let private = [&[2, h[0].len() as u8, h[1].len() as u8], h[0].as_slice(), &h[1], &h[2]].concat();
            tracks.extend(track(2, 2, "A_VORBIS", [element(&[0x63, 0xA2], &private), audio(8_000.0)].concat()));
            Some(4)
        }
    };
    let info = element(&[0x15, 0x49, 0xA9, 0x66], &[number(&[0x2A, 0xD7, 0xB1], 1_000_000), element(&[0x44, 0x89], &3000f64.to_be_bytes())].concat());
    let mut body = [info, element(&[0x16, 0x54, 0xAE, 0x6B], &tracks)].concat();
    let mut clusters = Vec::new();
    let mut x = 0x9E37_79B9_u32;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    };
    for (second, (yuv, (w, h))) in COLORS.into_iter().zip(SIZES).enumerate() {
        let mut cluster = number(&[0xE7], second as u64 * 1000);
        for ms in 0..1000 {
            if ms % (1000 / FPS) == 0 {
                let key = ms == 0;
                let mut frame = if key { encoder::key_frame(w, h, yuv) } else { encoder::repeat_frame(w, h) };
                if twist == Twist::HugeFrame && key && second == 1 {
                    frame = encoder::key_frame(16, 16, yuv);
                    frame[6..10].copy_from_slice(&[0xFF, 0x3F, 0xFF, 0x3F]);
                }
                if twist == Twist::Alpha {
                    let alpha = if key { encoder::key_frame(w, h, [128, 128, 128]) } else { encoder::repeat_frame(w, h) };
                    let more = element(&[0xA6], &[number(&[0xEE], 1), element(&[0xA5], &alpha)].concat());
                    let mut group = [element(&[0xA1], &block(1, ms, 0, &frame)), element(&[0x75, 0xA1], &more)].concat();
                    if !key {
                        group.extend(element(&[0xFB], &(-100i16).to_be_bytes()));
                    }
                    cluster.extend(element(&[0xA0], &group));
                } else {
                    cluster.extend(element(&[0xA3], &block(1, ms, u8::from(key) << 7, &frame)));
                }
            }
            if step.is_some_and(|s| ms % s == 0) {
                cluster.extend(element(&[0xA3], &block(2, ms, 0x80, &sound_packet(sound, &mut next))));
            }
        }
        clusters.push((second as u64 * 1000, element(&[0x1F, 0x43, 0xB6, 0x75], &cluster)));
    }
    // Con su indice (`Cues`) y donde esta (`SeekHead`), como los archivos que escribe un
    // codificador: Media Foundation no salta sin el.
    const CUES: [u8; 4] = [0x1C, 0x53, 0xBB, 0x6B];
    let seek_head = |at: u64| element(&[0x11, 0x4D, 0x9B, 0x74], &element(&[0x4D, 0xBB], &[element(&[0x53, 0xAB], &CUES), number(&[0x53, 0xAC], at)].concat()));
    // Las posiciones cuentan desde el comienzo de lo que lleva el segmento.
    let start = seek_head(0).len() as u64;
    let mut points = Vec::new();
    for (time, cluster) in clusters {
        let at = number(&[0xF1], start + body.len() as u64);
        points.extend(element(&[0xBB], &[number(&[0xB3], time), element(&[0xB7], &[number(&[0xF7], 1), at].concat())].concat()));
        body.extend(cluster);
    }
    let cues_at = start + body.len() as u64;
    body.extend(element(&CUES, &points));
    let body = [seek_head(cues_at), body].concat();
    [element(&[0x1A, 0x45, 0xDF, 0xA3], &element(&[0x42, 0x82], b"webm")), element(&[0x18, 0x53, 0x80, 0x67], &body)].concat()
}

/// El video que sirve `/vp8/<name>.webm`.
pub(super) fn file(path: &str) -> Option<Vec<u8>> {
    let name = path.strip_prefix("/vp8/")?.strip_suffix(".webm")?;
    let plain = || video(Sound::Opus, Twist::None);
    Some(match name {
        "opus" => plain(),
        "vorbis" => video(Sound::Vorbis, Twist::None),
        "mudo" => video(Sound::None, Twist::None),
        "alfa" => video(Sound::Opus, Twist::Alpha),
        "cortado" => {
            let mut d = plain();
            d.truncate(d.len() * 55 / 100);
            d
        }
        "pista-gigante" => video(Sound::Opus, Twist::HugeTrack),
        "fotograma-gigante" => video(Sound::Opus, Twist::HugeFrame),
        _ => {
            let n: u64 = name.strip_prefix("hostil-")?.parse().ok()?;
            mutate(&plain(), n, 30 + n as usize * 40)
        }
    })
}

/// La pagina de las pruebas: `modo=recorre` salta y reproduce un video entero; `modo=sin` espera el
/// error de uno que no se puede abrir; `modo=tipo` solo pregunta; `modo=aguanta` mete
/// uno tras otro los videos de `f` (separados por comas) y despues uno bueno.
pub(super) const PAGE: &str = "<video width=320 height=180></video><script>
const v = document.querySelector('video'), q = new URLSearchParams(location.search);
const say = t => console.log('R:' + t), via = q.get('via'), codecs = q.get('codecs');
const sleep = ms => new Promise(r => setTimeout(r, ms));
const once = (t, n) => new Promise(r => t.addEventListener(n, r, { once: true }));
const color = () => { const c = document.createElement('canvas'); c.width = 16; c.height = 9; const x = c.getContext('2d'); x.drawImage(v, 0, 0, 16, 9); return x.getImageData(8, 4, 1, 1).data.join(); };
const size = () => v.videoWidth + 'x' + v.videoHeight;
// Reproducir con sonido pide un gesto: lo da la prueba con un clic.
const click = () => { const c = new Promise(r => document.addEventListener('click', r, { once: true })); say('LISTO'); return c; };
const load = async name => {
  const url = '/vp8/' + name + '.webm';
  if (via === 'src') v.src = url;
  else if (via === 'blob') v.src = URL.createObjectURL(await (await fetch(url)).blob());
  else {
    const data = await (await fetch(url)).arrayBuffer();
    const ms = new MediaSource(); v.src = URL.createObjectURL(ms); await once(ms, 'sourceopen');
    const sb = ms.addSourceBuffer('video/webm; codecs=\"' + codecs + '\"');
    sb.appendBuffer(data); await once(sb, 'updateend');
    if (ms.readyState === 'open') ms.endOfStream();
  }
};
(async () => { try {
  const type = 'video/webm; codecs=\"' + codecs + '\"';
  if (q.get('modo') !== 'aguanta') say('tipo ' + [v.canPlayType(type), MediaSource.isTypeSupported(type)].join());
  if (q.get('modo') === 'capacidades') {
    const ask = async (type, width, height) => (await navigator.mediaCapabilities.decodingInfo({ type, video: { contentType: 'video/webm; codecs=\"vp8\"', width, height, bitrate: 1000000, framerate: 30 } })).supported;
    say('capacidades ' + [await ask('media-source', 640, 360), await ask('media-source', 3840, 2160), await ask('file', 1920, 1080), await ask('file', 1921, 1080)].join());
  } else if (q.get('modo') === 'sin') {
    const failed = once(v, 'error'); await load(q.get('f')); await failed; say('error ' + v.error.code);
  } else if (q.get('modo') === 'recorre') {
    const ready = once(v, 'canplaythrough'); await load(q.get('f')); await ready;
    say('inicio ' + size() + ' ' + color());
    for (const t of [1.5, 0.5, 2.5, 0]) {
      const seeked = once(v, 'seeked'); v.currentTime = t; await seeked; say('salto ' + t + ' ' + size() + ' ' + color());
    }
    const sizes = [], seen = []; v.onresize = () => sizes.push(size());
    const note = () => { const s = size() + ' ' + color(); if (seen[seen.length - 1] !== s) seen.push(s); if (!v.ended) setTimeout(note, 30); };
    await click();
    const ended = once(v, 'ended'); await v.play(); note(); await ended; note();
    say('fin ' + v.currentTime.toFixed(1) + ' ' + v.getVideoPlaybackQuality().totalVideoFrames + ' ' + sizes.join() + ' | ' + seen.join(' | '));
  } else if (q.get('modo') === 'aguanta') {
    await click();
    for (const name of q.get('f').split(',')) {
      await load(name);
      v.play().catch(e => say('play ' + e.name));
      // Acaba, da error o se queda quieto: lo que no puede es llevarse por delante al que sigue.
      let at = -1, still = 0;
      while (!v.ended && !v.error && still < 100) { await sleep(100); still = v.currentTime === at ? still + 1 : 0; at = v.currentTime; }
      say('caso ' + name + ' ' + (v.error ? 'error ' + v.error.code : v.ended ? 'fin' : 'quieto') + ' ' + size());
    }
    const ready = once(v, 'canplaythrough'); await load('opus'); await ready;
    say('despues ' + size() + ' ' + color());
  }
  say('FIN');
} catch (e) { say('excepcion ' + e + ' ' + (v.error && v.error.message)); say('FIN'); } })();
</script>";

/// `text` es `tamano r,g,b,a` y es el color y el tamano del segundo `second`, opaco.
fn assert_shows(text: &str, second: usize, all: &[String]) {
    let (size, color) = text.split_once(' ').unwrap_or((text, ""));
    let (w, h) = SIZES[second];
    let color: Vec<i32> = color.split(',').filter_map(|c| c.parse().ok()).collect();
    let near = color.len() == 4 && color[3] == 255 && color.iter().zip(RGB[second]).all(|(&a, b)| (a - i32::from(b)).abs() <= 10);
    assert!(size == format!("{w}x{h}") && near, "«{text}» en vez del segundo {second}: {all:?}");
}

fn find<'a>(said: &'a [String], start: &str) -> &'a str {
    said.iter().find_map(|l| l.strip_prefix(start)).unwrap_or_else(|| panic!("falta «{start}»: {said:?}"))
}

fn page(mode: &str, files: &str, via: &str, codecs: &str) -> String {
    format!("/vp8?modo={mode}&f={files}&via={via}&codecs={}", codecs.replace(", ", ",%20"))
}

/// Con las extensiones, los formatos de archivo llegan despues de los propios: se esperan antes
/// de cargar la pagina para que `canPlayType` ya responda.
fn open_vp8(path: &str, files: bool) -> Run {
    open_site(path, files, true, gpu_off(), |p| {
        let end = Instant::now() + Duration::from_secs(30);
        while files && p.media.formats().is_some_and(|f| f.can_play_type("video/webm").is_empty()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
    })
}

/// Reproduce `file` por `via` y comprueba saltos, cambio de tamano, final y, si lleva, sonido.
///
/// Los archivos (`src` y `blob:`) los abre Media Foundation con las extensiones permitidas; sin
/// ellas no se anuncian. `MediaSource` va como viene, por el proceso de medios estricto. En Linux no
/// hay extensiones: el propio lo decodifica todo y todo se anuncia.
fn walk(file: &str, via: &str, codecs: &str, sound: bool) -> Run {
    walk_with(file, via, codecs, sound, via != "mse")
}

/// [`walk`] diciendo si las extensiones estan permitidas.
fn walk_with(file: &str, via: &str, codecs: &str, sound: bool, files: bool) -> Run {
    let mut r = open_vp8(&page("recorre", file, via, codecs), files);
    r.until("LISTO");
    r.click(500, 300);
    let said = r.until("FIN");
    let all = &said[..];
    assert_eq!(find(all, "tipo "), if files || cfg!(target_os = "linux") { "probably,true" } else { ",true" }, "{all:?}");
    assert_shows(find(all, "inicio "), 0, all);
    for (t, second) in [("1.5", 1), ("0.5", 0), ("2.5", 2), ("0", 0)] {
        assert_shows(find(all, &format!("salto {t} ")), second, all);
    }
    let (head, seen) = find(all, "fin ").split_once(" | ").unwrap();
    let head: Vec<&str> = head.split(' ').collect();
    assert_eq!(head[0], "3.0", "{all:?}");
    assert!(head[1].parse::<u32>().unwrap() > 0, "{all:?}");
    assert!(head[2].split(',').any(|s| s == "160x90"), "no llego el cambio de tamano: {all:?}");
    // Lo que se vio al reproducir son los tres colores en su orden y acaba en el ultimo (un equipo
    // cargado puede saltarse alguno).
    let mut at = 0;
    // Ni un momento sin imagen, ni un fotograma de un tamano que `videoWidth` aun no dice.
    for shot in seen.split(" | ") {
        let second = (at..3).find(|&s| {
            let color: Vec<i32> = shot.split_once(' ').unwrap().1.split(',').filter_map(|c| c.parse().ok()).collect();
            color.iter().zip(RGB[s]).all(|(&a, b)| (a - i32::from(b)).abs() <= 10)
        });
        at = second.unwrap_or_else(|| panic!("«{shot}» no toca: {all:?}"));
        assert_shows(shot, at, all);
    }
    assert_eq!(at, 2, "{all:?}");
    let m = r.p.media.meters(r.page);
    if sound {
        // Las muestras van a la frecuencia de la pista, en estereo: tres segundos son 48 000 a 8 kHz.
        assert!(m.iter().any(|m| m.samples > 40_000 && m.mean_energy > 1e-4), "el audio no sono: {m:?}");
    }
    r
}

#[test]
fn vp8_with_opus_plays_by_src_blob_and_media_source() {
    for via in ["src", "blob", "mse"] {
        walk("opus", via, "vp8, opus", true);
    }
}

#[test]
fn vp8_with_vorbis_or_without_sound_plays() {
    walk("vorbis", "mse", "vp8, vorbis", true);
    for via in ["src", "mse"] {
        walk("mudo", via, "vp8", false);
    }
}

/// Media Foundation no tiene Vorbis: un archivo con el no se anuncia (MediaSource y Web Audio si
/// lo decodifican). En Linux el Vorbis es el propio: el archivo se anuncia y, entonces, se reproduce.
#[test]
fn vp8_with_vorbis_in_a_file_is_not_announced() {
    if cfg!(target_os = "linux") {
        walk("vorbis", "src", "vp8, vorbis", true);
        return;
    }
    let mut r = open_vp8(&page("tipo", "vorbis", "src", "vp8, vorbis"), true);
    assert_eq!(find(&r.until("FIN"), "tipo "), ",true");
}

/// El canal alfa (`BlockAdditional`) no se decodifica: la imagen sale opaca, con sus colores. Chrome
/// si lo compone.
#[test]
fn vp8_with_alpha_plays_opaque() {
    for via in ["src", "mse"] {
        walk("alfa", via, "vp8, opus", true);
    }
}

/// Sin las extensiones (como viene) un WebM suelto no se abre, y `canPlayType` no lo anuncia. En Linux
/// no hay nada que permitir: sin ello se anuncia y se reproduce entero, sin proceso aparte.
#[test]
fn vp8_files_without_extensions_are_not_announced() {
    for via in ["src", "blob"] {
        if cfg!(target_os = "linux") {
            let r = walk_with("opus", via, "vp8, opus", true, false);
            assert!(!r.p.media.extensions() && r.p.media.extension_processes() == 0);
        } else {
            let said = open(&page("sin", "opus", via, "vp8, opus")).until("FIN");
            assert_eq!((find(&said, "tipo "), find(&said, "error ")), (",true", "4"), "{said:?}");
        }
    }
}

/// `MediaCapabilities` dice lo mismo que `isTypeSupported` y `canPlayType`, y que no por encima
/// de lo que sostiene el decodificador de VP8.
#[test]
fn vp8_media_capabilities_say_what_plays() {
    // En Linux no hay extensiones que permitir: el archivo se anuncia igual.
    let without = if cfg!(target_os = "linux") { "true,false,true,false" } else { "true,false,false,false" };
    for (files, want) in [(true, "true,false,true,false"), (false, without)] {
        let said = open_vp8(&page("capacidades", "opus", "mse", "vp8, opus"), files).until("FIN");
        assert_eq!(find(&said, "capacidades "), want, "{said:?}");
    }
}

/// Videos cortados, mutados o que dicen medir 16383x16383: acaban, dan error o se paran, y el
/// mismo proceso de medios reproduce despues uno bueno.
#[test]
fn broken_vp8_files_do_not_take_the_media_process_down() {
    let names = "cortado,fotograma-gigante,pista-gigante,hostil-1,hostil-2,hostil-3,hostil-4";
    for via in ["src", "mse"] {
        let mut r = open_vp8(&page("aguanta", names, via, "vp8, opus"), via == "src");
        r.until("LISTO");
        r.click(500, 300);
        r.until("caso ");
        let before: Vec<u32> = r.p.media.processes().iter().map(|p| p.0).collect();
        let said = r.until("FIN");
        assert_shows(find(&said, "despues "), 0, &said);
        for name in names.split(',') {
            find(&said, &format!("caso {name} "));
        }
        // Lo que dicen medir de mas es un error, no una reserva.
        for name in ["fotograma-gigante", "pista-gigante"] {
            assert!(find(&said, &format!("caso {name} ")).starts_with("error "), "{said:?}");
        }
        let after: Vec<u32> = r.p.media.processes().iter().map(|p| p.0).collect();
        assert!(!before.is_empty() && before == after, "el proceso de medios cambio: {before:?} {after:?} {said:?}");
    }
}
