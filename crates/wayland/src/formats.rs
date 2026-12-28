//! Lo que viaja por el portapapeles y el arrastre: que tipos se piden y se ofrecen, el texto de otra
//! aplicacion, la lista de archivos soltados y el PNG de una imagen propia.

/// Archivos que se admiten de una vez.
pub const MAX_PATHS: usize = 4096;
/// Bytes de una ruta, sin su NUL (`PATH_MAX`).
pub const MAX_PATH: usize = 4095;
/// Lado maximo de una imagen que se copia.
pub const MAX_IMAGE_SIDE: u32 = 16_384;
/// Bytes maximos de los pixeles de una imagen que se copia.
pub const MAX_IMAGE_BYTES: usize = 256 << 20;

/// Los tipos de texto, del preferido al que menos; los dos ultimos, de los clientes de X11.
pub(crate) const TEXT: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];
pub(crate) const HTML: [&str; 2] = ["text/html", "text/html;charset=utf-8"];
pub(crate) const PNG: &str = "image/png";
pub(crate) const URI_LIST: &str = "text/uri-list";
/// Con este tipo y `secret`, los gestores del portapapeles que lo conocen no guardan lo copiado.
pub(crate) const SECRET: &str = "x-kde-passwordManagerHint";
/// Delante del HTML propio, para que quien lo lea no tenga que adivinar su codificacion.
pub(crate) const META: &str = "<meta charset=\"utf-8\">";

/// El texto de otra aplicacion: UTF-16 si trae su marca, Latin-1 para `STRING` y si no UTF-8. Lo que no se
/// entienda sale como U+FFFD; los NUL del final, fuera.
pub(crate) fn decode(bytes: &[u8], latin1: bool) -> String {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = rest.as_chunks::<2>().0.iter().map(|&c| unit(c));
        char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect::<String>()
    };
    let mut text = match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ if latin1 => bytes.iter().map(|&b| char::from(b)).collect(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    text.truncate(text.trim_end_matches('\0').len());
    text
}

fn hex(b: u8) -> Option<u8> {
    char::from(b).to_digit(16).map(|d| d as u8)
}

/// La ruta local de una linea de `text/uri-list`. Solo `file:` sin equipo o de `localhost`: la de otro equipo
/// no es un archivo de aqui. Sin consulta ni fragmento, sin NUL y sin `/` escondidas.
fn path(line: &[u8]) -> Option<Vec<u8>> {
    let (scheme, mut rest) = line.split_at_checked(5)?;
    if !scheme.eq_ignore_ascii_case(b"file:") {
        return None;
    }
    if let Some(after) = rest.strip_prefix(b"//") {
        let slash = after.iter().position(|&b| b == b'/')?;
        let (host, tail) = after.split_at(slash);
        if !(host.is_empty() || host.eq_ignore_ascii_case(b"localhost")) {
            return None;
        }
        rest = tail;
    }
    if rest.first() != Some(&b'/') || rest.len() > MAX_PATH * 3 {
        return None;
    }
    let mut out = Vec::with_capacity(rest.len());
    let mut bytes = rest.iter();
    while let Some(&b) = bytes.next() {
        let b = match b {
            b'?' | b'#' | 0..0x20 => return None,
            b'%' => {
                let decoded = hex(*bytes.next()?)? * 16 + hex(*bytes.next()?)?;
                if decoded == 0 || decoded == b'/' {
                    return None;
                }
                decoded
            }
            b => b,
        };
        out.push(b);
    }
    (out.len() <= MAX_PATH).then_some(out)
}

/// Las rutas de una `text/uri-list` (RFC 2483): las que no valen y los comentarios se saltan.
pub fn paths(list: &[u8]) -> Vec<Vec<u8>> {
    let lines = list.split(|&b| b == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line));
    lines.filter_map(path).take(MAX_PATHS).collect()
}

fn crc(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut n = 0;
        while n < 256 {
            let mut c = n as u32;
            let mut bit = 0;
            while bit < 8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                bit += 1;
            }
            table[n] = c;
            n += 1;
        }
        table
    };
    !bytes.iter().fold(!0, |c, &b| TABLE[usize::from(c as u8 ^ b)] ^ (c >> 8))
}

fn adler(bytes: &[u8]) -> u32 {
    // Cada 5552 bytes como mucho, para que las sumas no desborden.
    let (a, b) = bytes.chunks(5552).fold((1u32, 0u32), |(mut a, mut b), chunk| {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        (a % 65_521, b % 65_521)
    });
    b << 16 | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let from = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let sum = crc(&out[from..]);
    out.extend_from_slice(&sum.to_be_bytes());
}

/// Un PNG RGBA sin comprimir de `pixels` (`0xAARRGGBB`, alfa sin premultiplicar, filas seguidas); `None` si
/// las medidas no cuadran o pasan los topes.
pub fn png(width: u32, height: u32, pixels: &[u32]) -> Option<Vec<u8>> {
    let side = 1..=MAX_IMAGE_SIDE;
    let count = u64::from(width) * u64::from(height);
    if !side.contains(&width) || !side.contains(&height) || count * 4 > MAX_IMAGE_BYTES as u64 || pixels.len() as u64 != count {
        return None;
    }
    let mut raw = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
    for row in pixels.chunks_exact(width as usize) {
        // Sin filtro.
        raw.push(0);
        raw.extend(row.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]));
    }
    // Zlib con bloques guardados de 65535 bytes como mucho.
    let mut zlib = Vec::with_capacity(raw.len() + raw.len() / 65_535 * 5 + 16);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let blocks = raw.len().div_ceil(65_535);
    for (i, block) in raw.chunks(65_535).enumerate() {
        let len = block.len() as u16;
        zlib.push(u8::from(i + 1 == blocks));
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler(&raw).to_be_bytes());
    let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}
