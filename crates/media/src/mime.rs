//! Contenedores y codecs: nombres, deteccion por contenido y `canPlayType`.
//!
//! Lo que se puede reproducir no esta escrito aqui: lo dice el proceso de medios despues de
//! crear de verdad cada manejador y cada decodificador del sistema ([`Formats`]).

/// Contenedores que el sistema puede abrir. El valor numerico viaja en el protocolo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Container {
    Mp4 = 1,
    Mp3 = 2,
    Adts = 3,
    Wav = 4,
    WebM = 5,
    Flac = 6,
}

impl Container {
    pub const ALL: [Container; 6] = [Container::Mp4, Container::Mp3, Container::Adts, Container::Wav, Container::WebM, Container::Flac];

    pub fn from_code(c: u8) -> Option<Container> {
        Container::ALL.into_iter().find(|k| *k as u8 == c)
    }

    pub fn name(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Mp3 => "mp3file",
            Container::Adts => "adts",
            Container::Wav => "wav",
            Container::WebM => "webm",
            Container::Flac => "flacfile",
        }
    }

    /// Los medios de este contenedor necesitan codecs de extension (los que Windows instala
    /// como paquete aparte), que solo carga el proceso de medios de ese perfil.
    pub fn needs_extensions(self) -> bool {
        self == Container::WebM
    }

    /// Contenedor segun el tipo MIME declarado (sin parametros).
    pub fn from_mime(essence: &str) -> Option<Container> {
        Some(match essence {
            "video/mp4" | "audio/mp4" | "video/x-m4v" | "audio/x-m4a" | "audio/m4a" | "video/quicktime" | "video/3gpp" | "audio/3gpp" => Container::Mp4,
            "audio/mpeg" | "audio/mp3" | "audio/x-mp3" | "audio/x-mpeg" => Container::Mp3,
            "audio/aac" | "audio/aacp" | "audio/x-aac" => Container::Adts,
            "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => Container::Wav,
            "video/webm" | "audio/webm" | "video/x-matroska" | "audio/x-matroska" => Container::WebM,
            "audio/flac" | "audio/x-flac" => Container::Flac,
            _ => return None,
        })
    }

    /// Contenedor segun los primeros bytes del recurso.
    pub fn sniff(head: &[u8]) -> Option<Container> {
        if head.len() >= 12 && &head[4..8] == b"ftyp" {
            return Some(Container::Mp4);
        }
        if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
            return Some(Container::WebM);
        }
        if head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WAVE" {
            return Some(Container::Wav);
        }
        if head.starts_with(b"fLaC") {
            return Some(Container::Flac);
        }
        if head.starts_with(b"ID3") {
            return Some(Container::Mp3);
        }
        if head.len() >= 2 && head[0] == 0xFF && head[1] & 0xE0 == 0xE0 {
            // Sincronia MPEG: la capa 0 es ADTS (AAC); las demas, audio MPEG.
            return Some(if head[1] & 0x06 == 0 { Container::Adts } else { Container::Mp3 });
        }
        // MP4 cuyo primer atomo no es `ftyp`.
        if head.len() >= 8 && matches!(&head[4..8], b"moov" | b"mdat" | b"free" | b"skip" | b"wide" | b"styp" | b"moof") {
            return Some(Container::Mp4);
        }
        None
    }

    /// Decide el contenedor: manda el contenido; el tipo declarado solo desempata.
    pub fn detect(head: &[u8], content_type: &str, hint: &str) -> Option<Container> {
        Container::sniff(head).or_else(|| Container::from_mime(&essence(content_type))).or_else(|| Container::from_mime(&essence(hint)))
    }
}

/// Codecs por su nombre en [`Formats`].
pub mod codec {
    pub const H264: &str = "h264";
    pub const HEVC: &str = "hevc";
    pub const VP8: &str = "vp8";
    pub const VP9: &str = "vp9";
    pub const AV1: &str = "av1";
    pub const AAC: &str = "aac";
    pub const MP3: &str = "mp3";
    pub const OPUS: &str = "opus";
    pub const VORBIS: &str = "vorbis";
    pub const FLAC: &str = "flac";
    pub const PCM: &str = "pcm";
}

/// Tipo MIME sin parametros, en minusculas.
pub fn essence(mime: &str) -> String {
    mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// Valor del parametro `codecs` de un tipo MIME, separado por comas y con sus mayusculas: como
/// en Chrome, `opus` y `Opus` valen y `OPUS` no. Un hueco entre comas no es ningun codec.
pub fn codecs_param(mime: &str) -> Option<Vec<String>> {
    for p in mime.split(';').skip(1) {
        let Some((k, v)) = p.split_once('=') else { continue };
        if k.trim().eq_ignore_ascii_case("codecs") {
            let v = v.trim().trim_matches('"').trim();
            return Some(if v.is_empty() { Vec::new() } else { v.split(',').map(|c| c.trim().to_string()).collect() });
        }
    }
    None
}

/// Cadenas que no dicen que perfil piden: Chrome contesta "maybe" en `canPlayType` (salvo con
/// `vp9`), y que no en `MediaCapabilities`.
pub fn ambiguous(codec: &str) -> bool {
    matches!(codec, "avc1" | "avc3" | "mp4a.40" | "vp9" | "vp9.0" | "av01")
}

/// Nombre interno del codec que designa una cadena RFC 6381 dentro de `container`.
fn codec_name(container: Container, c: &str) -> Option<&'static str> {
    let head = c.split('.').next().unwrap_or("");
    Some(match (container, head) {
        (Container::Mp4, "avc1" | "avc3") if avc_profile_decodes(c) => codec::H264,
        (Container::Mp4, "hev1" | "hvc1") => codec::HEVC,
        (Container::Mp4, "mp4a") => return mp4a_codec(c),
        (Container::Mp4, "mp3") => codec::MP3,
        // En MP4, como Chrome, solo la cadena completa (`vp09.PP.LL.DD`), no `vp9`.
        (Container::Mp4, "vp09") if vp9_profile(c).is_some() => codec::VP9,
        (Container::Mp4, "opus" | "Opus") => codec::OPUS,
        (Container::Mp4, "flac" | "fLaC") => codec::FLAC,
        (Container::WebM, "vp8") if c == "vp8" || c == "vp8.0" => codec::VP8,
        (Container::WebM, "vp9" | "vp09") if vp9_profile(c).is_some() => codec::VP9,
        (Container::WebM, "av01") if av1_plays(c) => codec::AV1,
        (Container::WebM, "opus" | "Opus") => codec::OPUS,
        (Container::WebM, "vorbis") => codec::VORBIS,
        (Container::Mp3, "mp3" | "mp4a") => codec::MP3,
        (Container::Adts, "aac" | "mp4a") => codec::AAC,
        (Container::Wav, "1") => codec::PCM,
        (Container::Flac, "flac" | "fLaC") => codec::FLAC,
        _ => return None,
    })
}

/// Si el perfil que dice `avc1.PPCCLL` (seis cifras hexadecimales, RFC 6381) es de los que
/// decodifica el sistema: Baseline, Main y High. Sin perfil no hay nada que rechazar.
fn avc_profile_decodes(c: &str) -> bool {
    let Some((_, rest)) = c.split_once('.') else { return true };
    let profile = (rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u8::from_str_radix(&rest[..2], 16).ok()).flatten();
    matches!(profile, Some(66 | 77 | 100))
}

/// Si `c` pide HE-AAC (SBR) o HE-AACv2 (PS): `mp4a.40.5` o `mp4a.40.29`.
fn he_aac(c: &str) -> bool {
    c.strip_prefix("mp4a.40.").is_some_and(|a| matches!(a.parse(), Ok(5u8 | 29)))
}

/// El codec de `mp4a.OO[.A]` (RFC 6381): el tipo de objeto de MP4 en dos cifras hexadecimales y,
/// con `40` (MPEG-4), el de audio en decimal: AAC LC, HE-AAC y HE-AACv2. `mp4a.40` no dice cual.
pub fn mp4a_codec(c: &str) -> Option<&'static str> {
    let rest = c.strip_prefix("mp4a.")?;
    let (object, audio) = rest.split_once('.').map_or((rest, None), |(o, a)| (o, Some(a)));
    Some(match (object.to_ascii_lowercase().as_str(), audio) {
        ("40", None) | ("67", None) => codec::AAC,
        ("40", Some(a)) if a.bytes().all(|b| b.is_ascii_digit()) && matches!(a.parse(), Ok(2u8 | 5 | 29)) => codec::AAC,
        ("69" | "6b", None) => codec::MP3,
        _ => return None,
    })
}

/// Lo que el sistema decodifica de verdad: nombres de contenedor ([`Container::name`]) y de
/// codec ([`codec`]), tal como los anuncio el proceso de medios.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Formats(Vec<String>);

impl Formats {
    pub fn new(names: Vec<String>) -> Formats {
        Formats(names)
    }

    pub fn names(&self) -> &[String] {
        &self.0
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.iter().any(|n| n == name)
    }

    pub fn container(&self, c: Container) -> bool {
        self.has(c.name())
    }

    /// Codecs que este contenedor suele llevar y que el sistema tiene.
    fn usual(&self, c: Container) -> bool {
        let any = |names: &[&str]| names.iter().any(|n| self.has(n));
        match c {
            Container::Mp4 => any(&[codec::H264, codec::AAC]),
            Container::WebM => any(&[codec::VP8, codec::VP9, codec::OPUS]),
            Container::Mp3 => self.has(codec::MP3),
            Container::Adts => self.has(codec::AAC),
            Container::Wav => true,
            Container::Flac => self.has(codec::FLAC),
        }
    }

    /// `HTMLMediaElement.canPlayType`: `""`, `"maybe"` o `"probably"`.
    pub fn can_play_type(&self, mime: &str) -> &'static str {
        if mime.len() > 512 {
            return "";
        }
        let Some(c) = Container::from_mime(&essence(mime)) else { return "" };
        if !self.container(c) || !self.usual(c) {
            return "";
        }
        match codecs_param(mime) {
            Some(list) if !list.is_empty() => {
                // En MP4, FLAC y VP9 los decodifican los propios: VP9 de 8 bits siempre (por
                // software o en la GPU). El de 10, en cualquier contenedor, solo con la GPU.
                let ten_bit = |x: &str| vp9_profile(x) == Some(true);
                let ours = |x: &str, n: &str| c == Container::Mp4 && (n == codec::FLAC || (n == codec::VP9 && !ten_bit(x)));
                // Un tipo `audio/*` no lleva video.
                let audio = essence(mime).starts_with("audio/");
                let video = |n: &str| [codec::H264, codec::HEVC, codec::VP8, codec::VP9, codec::AV1].contains(&n);
                let played = |x: &String| {
                    codec_name(c, x).is_some_and(|n| {
                        let decoded = n == codec::PCM || ours(x, n) || self.has(n) || (ten_bit(x) && c == Container::Mp4);
                        let too_much = n == codec::AAC && he_aac(x) && self.has(AAC_LC_ONLY);
                        !(audio && video(n)) && decoded && !too_much && (!ten_bit(x) || self.vp9_hardware(true).is_some())
                    })
                };
                match list.iter().all(played) {
                    false => "",
                    // `vp9` suelto es la excepcion de Chrome.
                    true if list.iter().any(|x| ambiguous(x) && !x.starts_with("vp9")) => "maybe",
                    true => "probably",
                }
            }
            // El tipo ya dice el codec.
            _ if matches!(c, Container::Mp3 | Container::Adts | Container::Flac) => "probably",
            _ => "maybe",
        }
    }

    /// Si merece la pena intentar una fuente con este tipo declarado (vacio = no se sabe).
    pub fn worth_trying(&self, mime: &str) -> bool {
        mime.trim().is_empty() || !self.can_play_type(mime).is_empty()
    }
    /// El navegador ya sabe que decodifica el proceso de GPU (arranco, no hay o no puede): lo que
    /// dicen estos formatos de HEVC y VP9 es definitivo. Mientras no, se espera (ver
    /// [`depends_on_gpu`]).
    pub fn gpu_decided(&self) -> bool {
        self.has(GPU_DECIDED)
    }
    /// El proceso de GPU ya no esta arrancando ([`GPU_READY`]).
    pub fn gpu_ready(&self) -> bool {
        self.has(GPU_READY)
    }

    /// Mayor tamano de VP9 que decodifica el proceso de GPU (perfil 2 si `ten_bit`), segun
    /// los nombres de [`mse_vp9_name`].
    pub fn vp9_hardware(&self, ten_bit: bool) -> Option<(u32, u32)> {
        let prefix = if ten_bit { "mse-vp9-10:" } else { "mse-vp9:" };
        self.0.iter().find_map(|n| {
            let (w, h) = n.strip_prefix(prefix)?.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?)).filter(|s: &(u32, u32)| s.0 > 0 && s.1 > 0)
        })
    }

    /// `MediaSource.isTypeSupported` para WebM: VP9 (`vp9` o `vp09.PP.LL.DD...`, lo que dice
    /// [`vp9_profile`]) solo si el proceso de GPU decodifica ese perfil, y VP8 (`vp8`; como en
    /// Chrome, no `vp8.0`), Opus y Vorbis (con los decodificadores propios) siempre. `audio/webm` solo con audio. Sin codecs no se promete
    /// nada.
    pub fn mse_webm(&self, mime: &str) -> bool {
        let e = essence(mime);
        if mime.len() > 512 || (e != "video/webm" && e != "audio/webm") {
            return false;
        }
        let Some(list) = codecs_param(mime).filter(|l| !l.is_empty()) else { return false };
        let (mut vp9, mut ten_bit) = (false, false);
        for c in &list {
            // `vp9.0` lo admite `canPlayType`, pero no `MediaSource` (como Chrome).
            match vp9_profile(c).filter(|_| c != "vp9.0") {
                Some(_) if e == "audio/webm" => return false,
                Some(t) => {
                    vp9 = true;
                    ten_bit |= t;
                }
                None if matches!(c.as_str(), "opus" | "Opus" | "vorbis") || (c == "vp8" && e == "video/webm") => {}
                None => return false,
            }
        }
        // Como Chrome, de los parametros solo cuenta `codecs`: con `width` y `height` la pagina
        // averiguaria el tamano maximo del hardware (una huella).
        !vp9 || self.vp9_hardware(ten_bit).is_some()
    }
}

/// Si la respuesta de `isTypeSupported` para este WebM depende del proceso de GPU: lleva VP9.
pub fn webm_depends_on_gpu(mime: &str) -> bool {
    codecs_param(mime).is_some_and(|l| l.iter().any(|c| vp9_profile(c).is_some()))
}

/// Nombre de formato que marca que el AAC que se decodifica es solo LC (el propio): HE-AAC no.
pub const AAC_LC_ONLY: &str = "aaclc";
/// Lo que se decodifica con codigo propio: todo lo que hay en Linux. El VP9 de Media Source
/// Extensions lo anuncia el navegador aparte, con su tamano.
pub const OWN_FORMATS: [&str; 14] =
    ["mp4", "mp3file", "adts", "wav", "webm", "flacfile", codec::VP8, codec::VP9, codec::AAC, AAC_LC_ONLY, codec::MP3, codec::OPUS, codec::VORBIS, codec::FLAC];
/// Nombre de formato que marca que el navegador ya sabe que decodifica el proceso de GPU.
pub const GPU_DECIDED: &str = "gpu-decidida";
/// Nombre con que el navegador dice que el proceso de GPU ya no esta arrancando. Con
/// [`GPU_DECIDED`] sin este, lo anunciado es lo recordado de la sesion anterior.
pub const GPU_READY: &str = "gpu-lista";

/// Si la respuesta de `canPlayType` depende del proceso de GPU: HEVC (`hvc1`, `hev1`), que solo
/// se decodifica por hardware. Chrome espera a conocerlo antes de responder.
pub fn depends_on_gpu(mime: &str) -> bool {
    let lower = mime.to_ascii_lowercase();
    lower.split(';').skip(1).filter_map(|p| p.trim().strip_prefix("codecs=")).any(|c| {
        c.trim_matches(|c| c == '"' || c == '\'' || c == ' ').split(',').any(|x| {
            let x = x.trim();
            // Y VP9 de 10 bits, que tampoco.
            x.starts_with("hvc1") || x.starts_with("hev1") || x.starts_with("vp09.02")
        })
    })
}

/// Nombre de formato con el que el navegador anuncia el VP9 por hardware al renderer.
pub fn mse_vp9_name(ten_bit: bool, width: u32, height: u32) -> String {
    format!("{}:{width}x{height}", if ten_bit { "mse-vp9-10" } else { "mse-vp9" })
}

/// Un campo decimal de `n` cifras justas.
fn digits(field: &str, n: usize) -> Option<u8> {
    (field.len() == n && field.bytes().all(|b| b.is_ascii_digit())).then(|| field.parse().ok()).flatten()
}

/// Las primarias y la transferencia que existen (ISO/IEC 23091-4).
fn color_exists(primaries: u8, transfer: u8) -> bool {
    matches!(primaries, 1 | 2 | 4..=12 | 22) && matches!(transfer, 1 | 2 | 4..=18)
}

/// Lo que no se pinta bien: no hay mapeo de tonos para PQ (16) ni HLG (18), y de las matrices
/// solo las de BT.601, BT.709 y BT.2020 sin luminancia constante, y sus parientes.
fn color_painted(transfer: u8, matrix: u8) -> bool {
    !matches!(transfer, 16 | 18) && matches!(matrix, 1 | 2 | 4..=7 | 9)
}

/// Lo que se reproduce de una cadena de codec VP9: `Some(false)` 8 bits (perfil 0), `Some(true)`
/// 10 bits (perfil 2), `None` si no es VP9, esta mal escrita o pide algo que no se pinta bien
/// (perfiles 1 y 3, 12 bits y HDR).
///
/// `vp09.PP.LL.DD[.CC.cp.tc.mc.FF]`, como la define VP9 en ISO-BMFF: cada campo con dos cifras, y
/// los cinco ultimos o todos o ninguno.
fn vp9_profile(c: &str) -> Option<bool> {
    if c == "vp9" || c == "vp9.0" {
        return Some(false);
    }
    let mut values = [0, 0, 0, 1, 1, 1, 1, 0];
    let mut n = 0;
    for field in c.strip_prefix("vp09.")?.split('.') {
        *values.get_mut(n)? = digits(field, 2)?;
        n += 1;
    }
    if n != 3 && n != 8 {
        return None;
    }
    let [profile, level, depth, chroma, primaries, transfer, matrix, range] = values;
    const LEVELS: [u8; 14] = [10, 11, 20, 21, 30, 31, 40, 41, 50, 51, 52, 60, 61, 62];
    // El submuestreo y los bits los fija el perfil: con 0 y 2 es 4:2:0 (0 o 1). La matriz 0 (RGB)
    // pide 4:4:4, asi que aqui no cabe.
    if !LEVELS.contains(&level) || chroma > 1 || range > 1 || !color_exists(primaries, transfer) || !color_painted(transfer, matrix) {
        return None;
    }
    match (profile, depth) {
        (0, 8) => Some(false),
        (2, 10) => Some(true),
        _ => None,
    }
}

/// Si la cadena de codec AV1 esta bien escrita (AV1 en ISO-BMFF:
/// `av01.P.LLT.DD[.M.CCC.cp.tc.mc.F]`, los seis ultimos o todos o ninguno) y no pide HDR. Quien
/// decodifica es el del sistema; `av01` solo no dice el perfil.
fn av1_plays(c: &str) -> bool {
    if c == "av01" {
        return true;
    }
    let Some(rest) = c.strip_prefix("av01.") else { return false };
    let fields: Vec<&str> = rest.split('.').take(10).collect();
    if fields.len() != 3 && fields.len() != 9 {
        return false;
    }
    let profile = digits(fields[0], 1).filter(|p| *p <= 2);
    let level = fields[1].strip_suffix(['M', 'H']).and_then(|l| digits(l, 2)).filter(|l| *l <= 31);
    let depth = digits(fields[2], 2).filter(|d| matches!(d, 8 | 10) || (*d == 12 && profile == Some(2)));
    let color = fields.len() == 3 || {
        let chroma = matches!(fields[4].as_bytes(), [b'0' | b'1', b'0' | b'1', b'0'] | [b'1', b'1', b'1'..=b'3']);
        let pair = digits(fields[5], 2).zip(digits(fields[6], 2));
        digits(fields[3], 1).is_some_and(|m| m <= 1)
            && chroma
            && pair.is_some_and(|(p, t)| color_exists(p, t))
            && pair.zip(digits(fields[7], 2)).is_some_and(|((_, t), m)| m == 0 || color_painted(t, m))
            && digits(fields[8], 1).is_some_and(|f| f <= 1)
    };
    profile.is_some() && level.is_some() && depth.is_some() && color
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Formats {
        Formats::new(["mp4", "mp3file", "adts", "wav", "webm", "flacfile", "h264", "aac", "mp3", "opus", "flac"].iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn what_waits_for_the_gpu() {
        assert!(depends_on_gpu("video/mp4; codecs=\"hvc1.1.6.L93.B0\""));
        assert!(depends_on_gpu("video/mp4; codecs=\"mp4a.40.2, HEV1.1.6.L93.B0\""));
        assert!(!depends_on_gpu("video/mp4; codecs=\"avc1.42E01E\""));
        assert!(!depends_on_gpu("video/mp4"));
        assert!(!depends_on_gpu("video/hvc1"));
        assert!(!all().gpu_decided());
        assert!(Formats::new(vec![GPU_DECIDED.into()]).gpu_decided());
    }

    #[test]
    fn mse_webm_vp9_with_hardware_opus_always() {
        let none = all();
        assert!(!none.mse_webm("video/webm; codecs=\"vp9\""));
        let mut names = all().names().to_vec();
        names.push(mse_vp9_name(false, 8192, 4352));
        let p0 = Formats::new(names.clone());
        assert_eq!(p0.vp9_hardware(false), Some((8192, 4352)));
        // Opus no necesita la GPU; VP9 si, tambien junto a Opus.
        for opus in ["audio/webm; codecs=\"opus\"", "video/webm; codecs=\"opus\"", "audio/webm; codecs=opus"] {
            assert!(none.mse_webm(opus), "{opus}");
            assert!(!webm_depends_on_gpu(opus));
        }
        for yes in ["audio/webm; codecs=\"vorbis\"", "video/webm; codecs=\"vorbis\"", "audio/webm; codecs=\"opus, vorbis\""] {
            assert!(none.mse_webm(yes), "{yes}");
            assert!(!webm_depends_on_gpu(yes));
        }
        for no in ["audio/webm; codecs=\"vp9\"", "audio/webm; codecs=\"vp9, vorbis\"", "audio/webm", "audio/webm; codecs=\"opus, vp8\""] {
            assert!(!none.mse_webm(no), "{no}");
        }
        assert!(!none.mse_webm("video/webm; codecs=\"vp9, opus\""));
        assert!(webm_depends_on_gpu("video/webm; codecs=\"vp9, opus\""));
        for yes in [
            "video/webm; codecs=\"vp9, opus\"",
            "video/webm; codecs=\"vp9\"",
            "video/webm; codecs=vp9",
            "VIDEO/WEBM; codecs=\"vp09.00.51.08\"",
            "video/webm; codecs=\"vp09.00.10.08.01.01.01.01.00\"",
            "video/webm; codecs=\"vp9\"; width=3840; height=2160",
            "video/webm; codecs=\"vp9\"; width=4352; height=8192",
        ] {
            assert!(p0.mse_webm(yes), "{yes}");
        }
        for no in [
            "video/webm",
            "video/webm; codecs=\"\"",
            "audio/webm; codecs=\"vp9\"",
            "video/mp4; codecs=\"vp09.00.10.08\"",
            "video/webm; codecs=\"vp8.0\"",
            "video/webm; codecs=\"vp09.02.10.10\"",
            "video/webm; codecs=\"vp09.01.10.08\"",
            "video/webm; codecs=\"vp09.00.10.10\"",
            "video/webm; codecs=\"vp09.00.12.08\"",
            "video/webm; codecs=\"vp09.00.1.08\"",
            "video/webm; codecs=\"vp09.00.10.08.02\"",
        ] {
            assert!(!p0.mse_webm(no), "{no}");
        }
        names.push(mse_vp9_name(true, 4096, 2304));
        let p2 = Formats::new(names);
        assert!(p2.mse_webm("video/webm; codecs=\"vp09.02.10.10\""));
        // El tamano no se mira (como Chrome): no delata el maximo del hardware.
        assert!(p2.mse_webm("video/webm; codecs=\"vp09.02.10.10\"; width=8192; height=4352"));
        assert!(p0.mse_webm("video/webm; codecs=\"vp9\"; width=16384; height=2160"));
        assert!(p2.mse_webm("video/webm; codecs=\"vp09.00.10.08\"; width=8192; height=4352"));
        // Un nombre de formato mal escrito no anuncia nada.
        assert_eq!(Formats::new(vec!["mse-vp9:0x10".into(), "mse-vp9:x".into()]).vp9_hardware(false), None);
    }

    /// VP8 lo decodifica el propio: sin GPU ni decodificador del sistema. Como Chrome, MSE quiere
    /// `vp8` tal cual y `canPlayType` admite tambien `vp8.0`; en `audio/webm` no cabe.
    #[test]
    fn webm_vp8_like_chrome() {
        let mut names = all().names().to_vec();
        names.push(codec::VP8.to_string());
        let f = Formats::new(names);
        // Con Vorbis solo MSE: los archivos los abre el sistema, que no lo tiene.
        for (yes, plays) in
            [("video/webm; codecs=\"vp8\"", "probably"), ("video/webm; codecs=\"vp8, vorbis\"", ""), ("video/webm; codecs=\"vp8,opus\"", "probably")]
        {
            assert!(f.mse_webm(yes), "{yes}");
            assert_eq!(f.can_play_type(yes), plays, "{yes}");
            assert!(!webm_depends_on_gpu(yes), "{yes}");
        }
        for (mime, plays) in [
            ("video/webm; codecs=\"vp8.0\"", "probably"),
            ("audio/webm; codecs=\"vp8\"", ""),
            ("video/webm; codecs=\"vp8.1\"", ""),
            ("video/webm; codecs=\"VP8\"", ""),
            ("video/webm", "maybe"),
        ] {
            assert!(!f.mse_webm(mime), "{mime}");
            assert_eq!(f.can_play_type(mime), plays, "{mime}");
        }
    }

    #[test]
    fn the_own_formats_promise_nothing_from_the_system() {
        let own = Formats::new(OWN_FORMATS.map(String::from).to_vec());
        for c in Container::ALL {
            assert!(own.has(c.name()), "{}", c.name());
        }
        for mime in [r#"video/mp4; codecs="avc1.42E01E""#, r#"video/mp4; codecs="hvc1.1.6.L93.B0""#, r#"audio/mp4; codecs="mp4a.40.5""#] {
            assert_eq!(own.can_play_type(mime), "", "{mime}");
        }
        assert_eq!(own.can_play_type(r#"video/webm; codecs="vp9,opus""#), "probably");
    }

    #[test]
    fn he_aac_is_not_promised_where_only_lc_is_decoded() {
        let lc = Formats::new(vec!["mp4".into(), "adts".into(), codec::AAC.into(), AAC_LC_ONLY.into()]);
        let both = Formats::new(vec!["mp4".into(), "adts".into(), codec::AAC.into()]);
        for c in ["mp4a.40.5", "mp4a.40.29", "mp4a.40.05"] {
            let mime = format!("audio/mp4; codecs=\"{c}\"");
            assert_eq!((lc.can_play_type(&mime), both.can_play_type(&mime)), ("", "probably"), "{c}");
        }
        assert_eq!(lc.can_play_type("audio/mp4; codecs=\"mp4a.40.2\""), "probably");
        assert_eq!(lc.can_play_type("audio/mp4; codecs=\"mp4a.40\""), "maybe");
        assert_eq!(lc.can_play_type("audio/aac; codecs=\"mp4a.40.5\""), "");
    }

    #[test]
    fn can_play_type_is_honest() {
        let f = all();
        assert_eq!(f.can_play_type("video/mp4"), "maybe");
        assert_eq!(f.can_play_type("video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\""), "probably");
        assert_eq!(f.can_play_type("video/mp4; codecs=\"hev1.1.6.L93.B0\""), "");
        assert_eq!(f.can_play_type("video/mp4; codecs=\"av01.0.05M.08\""), "");
        for (codec, said) in [("avc1", "maybe"), ("avc1.4d401f", "probably"), ("avc3.640028", "probably"), ("avc1.42e01e", "probably")] {
            assert_eq!(f.can_play_type(&format!("video/mp4; codecs={codec}")), said, "{codec}");
        }
        // Perfiles que no existen o que el sistema no decodifica (High 10), y cadenas rotas.
        for codec in ["avc1.999999", "avc1.6e001f", "avc1.42E0", "avc1.zzzzzz", "avc1.", "avc1.66.30", "AVC1.42E01E", "avc1.42E01E,"] {
            assert_eq!(f.can_play_type(&format!("video/mp4; codecs={codec}")), "", "{codec}");
        }
        assert_eq!(f.can_play_type("audio/mpeg"), "probably");
        assert_eq!(f.can_play_type("AUDIO/MPEG"), "probably");
        assert_eq!(f.can_play_type("audio/ogg"), "");
        assert_eq!(f.can_play_type("video/ogg; codecs=theora"), "");
        assert_eq!(f.can_play_type("application/vnd.apple.mpegurl"), "");
        assert_eq!(f.can_play_type("video/webm; codecs=\"vp9, opus\""), "");
        assert_eq!(f.can_play_type("audio/webm; codecs=opus"), "probably");
        assert_eq!(f.can_play_type("audio/wav"), "maybe");
        assert_eq!(f.can_play_type(""), "");
        assert_eq!(f.can_play_type("text/html"), "");
        // Sin nada instalado no se promete nada.
        let none = Formats::default();
        for t in ["video/mp4", "audio/mpeg", "video/webm", "audio/wav"] {
            assert_eq!(none.can_play_type(t), "");
        }
        // En MP4, Opus con el del sistema o el propio, FLAC y VP9 de 8 bits siempre con los
        // propios, y el de 10 solo con la GPU. Como Chrome, `vp9` suelto no vale en MP4, ni video
        // en `audio/mp4`.
        for (mime, played) in [
            ("audio/mp4; codecs=\"opus\"", "probably"),
            ("audio/mp4; codecs=\"Opus\"", "probably"),
            ("audio/mp4; codecs=\"fLaC\"", "probably"),
            ("video/mp4; codecs=\"vp09.00.10.08, flac\"", "probably"),
            ("video/mp4; codecs=\"vp09.02.10.10\"", ""),
            ("video/mp4; codecs=\"vp9\"", ""),
            ("video/mp4; codecs=\"vp09\"", ""),
            ("audio/mp4; codecs=\"vp09.00.10.08\"", ""),
            ("audio/mp4; codecs=\"avc1.42E01E\"", ""),
        ] {
            assert_eq!(f.can_play_type(mime), played, "{mime}");
        }
        let mut names = all().names().to_vec();
        names.push(mse_vp9_name(true, 4096, 2304));
        assert_eq!(Formats::new(names).can_play_type("video/mp4; codecs=\"vp09.02.10.10\""), "probably");
        assert!(depends_on_gpu("video/mp4; codecs=\"vp09.02.10.10\""));
        assert!(!depends_on_gpu("video/mp4; codecs=\"vp09.00.10.08\""));
        // Con VP9 instalado, si.
        let mut names = all().names().to_vec();
        names.push("vp9".into());
        assert_eq!(Formats::new(names).can_play_type("video/webm; codecs=\"vp09.00.10.08, opus\""), "probably");
    }

    /// Las cadenas que dicen las normas de cada codec, y de ellas las que se reproducen.
    #[test]
    fn codec_strings_follow_their_specifications() {
        let mut names = all().names().to_vec();
        names.extend([mse_vp9_name(false, 8192, 4352), mse_vp9_name(true, 4096, 2304)]);
        let f = Formats::new(names.clone());
        for (codec, said) in [
            ("vp09.00.10.08", true),
            ("vp09.02.10.10", true),
            ("vp09.00.10.08.00.01.01.01.00", true),
            ("vp09.00.10.08.01.22.01.01.00", true),
            ("vp09.00.10.08.01.09.14.09.00", true),
            ("vp09.02.51.10.01.09.01.09.00", true),
            // Mal escritas: dos cifras, los cinco campos de color o ninguno, sin huecos.
            ("vp09.0.10.08", false),
            ("vp09.000.10.08", false),
            ("vp09.00.10.8", false),
            ("vp09.00.10.08.1", false),
            ("vp09.00.10.08.01", false),
            ("vp09.00.10.08.01.01.01.01", false),
            ("vp09.00.10.08.01.01.01.01.00.00", false),
            ("vp09.00.10.08.", false),
            ("vp09.00..08", false),
            ("VP09.00.10.08", false),
            // Valores que no existen.
            ("vp09.02.51.10.01.09.99.99.00", false),
            ("vp09.00.63.08", false),
            ("vp09.04.10.08", false),
            ("vp09.00.10.10", false),
            ("vp09.02.10.08", false),
            ("vp09.00.10.08.02.01.01.01.00", false),
            ("vp09.00.10.08.04.01.01.01.00", false),
            ("vp09.00.10.08.01.03.01.01.00", false),
            ("vp09.00.10.08.01.01.03.01.00", false),
            ("vp09.00.10.08.01.01.19.01.00", false),
            ("vp09.00.10.08.01.01.01.00.00", false),
            ("vp09.00.10.08.01.01.01.15.00", false),
            ("vp09.00.10.08.01.01.01.01.02", false),
            // Existen, pero no se pintan: 4:4:4, 12 bits, HDR y otras matrices.
            ("vp09.01.10.08", false),
            ("vp09.02.10.12", false),
            ("vp09.02.51.10.01.09.16.09.00", false),
            ("vp09.02.51.10.01.09.18.09.00", false),
            ("vp09.00.10.08.01.01.01.14.00", false),
        ] {
            assert_eq!(f.mse_webm(&format!("video/webm; codecs=\"{codec}\"")), said, "{codec}");
            assert_eq!(f.can_play_type(&format!("video/mp4; codecs=\"{codec}\"")) == "probably", said, "{codec}");
        }
        assert!(f.mse_webm("audio/webm; codecs=\"Opus\""));
        for no in ["video/webm; codecs=\"VP9\"", "video/webm; codecs=\"vp9.0\"", "audio/webm; codecs=\"OPUS\"", "audio/webm; codecs=\"VORBIS\""] {
            assert!(!f.mse_webm(no), "{no}");
        }
        for (mime, said) in [
            ("audio/mp4; codecs=\"mp4a.40\"", "maybe"),
            ("audio/mp4; codecs=\"mp4a\"", ""),
            ("audio/mp4; codecs=\"mp4a.40.02\"", "probably"),
            ("audio/mp4; codecs=\"mp4a.40.34\"", ""),
            ("audio/mp4; codecs=\"mp4a.40.+2\"", ""),
            ("audio/mp4; codecs=\"MP4A.40.2\"", ""),
            ("audio/mp4; codecs=\"mp4a.6B\"", "probably"),
            ("audio/mp4; codecs=\"mp4a.6b\"", "probably"),
            ("audio/mp4; codecs=\"mp4a.67.3\"", ""),
            ("audio/mp4; codecs=\"FLAC\"", ""),
            ("Video/MP4; CODECS=\"avc1.42E01E\"", "probably"),
            ("video/mp4; codecs=\"avc1.42E01E,\"", ""),
            ("video/mp4; codecs=\"\"", "maybe"),
        ] {
            assert_eq!(f.can_play_type(mime), said, "{mime}");
        }
        // AV1, con un decodificador en el sistema.
        names.push("av1".into());
        let av1 = Formats::new(names);
        for (codec, said) in [
            ("av01", "maybe"),
            ("av01.0.05M.08", "probably"),
            ("av01.0.05M.10.0.110.01.01.01.0", "probably"),
            ("av01.2.19H.12", "probably"),
            ("av01.0.05M.12", ""),
            ("av01.3.05M.08", ""),
            ("av01.0.5M.08", ""),
            ("av01.0.32M.08", ""),
            ("av01.0.05X.08", ""),
            ("av01.0.05M.08.0.110", ""),
            ("av01.0.05M.08.0.112.01.01.01.2", ""),
            ("av01.0.05M.10.0.110.09.16.09.0", ""),
            ("av01.9.99X.99", ""),
        ] {
            assert_eq!(av1.can_play_type(&format!("video/webm; codecs=\"{codec}\"")), said, "{codec}");
        }
    }

    #[test]
    fn sniffing() {
        assert_eq!(Container::sniff(b"\0\0\0\x18ftypmp42\0\0\0\0"), Some(Container::Mp4));
        assert_eq!(Container::sniff(&[0x1A, 0x45, 0xDF, 0xA3, 1]), Some(Container::WebM));
        assert_eq!(Container::sniff(b"RIFF\x24\0\0\0WAVEfmt "), Some(Container::Wav));
        assert_eq!(Container::sniff(b"ID3\x04\0"), Some(Container::Mp3));
        assert_eq!(Container::sniff(&[0xFF, 0xFB, 0x90, 0]), Some(Container::Mp3));
        assert_eq!(Container::sniff(&[0xFF, 0xF1, 0x50, 0x80]), Some(Container::Adts));
        assert_eq!(Container::sniff(b"fLaC\0\0\0\x22"), Some(Container::Flac));
        assert_eq!(Container::sniff(b"OggS\0\x02"), None);
        assert_eq!(Container::sniff(b"<!doctype html>"), None);
        assert_eq!(Container::detect(b"<html>", "video/mp4", ""), Some(Container::Mp4));
        assert_eq!(Container::detect(b"\0\0\0\x18ftypisom\0\0\0\0", "application/octet-stream", ""), Some(Container::Mp4));
        assert_eq!(Container::detect(b"", "", "audio/mpeg"), Some(Container::Mp3));
        for c in Container::ALL {
            assert_eq!(Container::from_code(c as u8), Some(c));
        }
        assert_eq!(Container::from_code(0), None);
    }
}
