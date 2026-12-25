//! Los fotogramas que ya estan enteros en unos bytes, que pueden ser el principio de un archivo,
//! sin descomprimir nada ni comprobar sumas: solo se saltan los bloques.

use crate::common::{be32, le16, le32};
use crate::{Format, detect, read_info};

/// Como en los decodificadores.
const MAX_FRAMES: usize = 100_000;

/// Lo que se sabe de una imagen sin decodificarla.
#[derive(Debug, PartialEq, Eq)]
pub struct Timeline {
    pub format: Format,
    /// 0 mientras no se sepan.
    pub width: u32,
    pub height: u32,
    pub animated: bool,
    /// Veces que se muestra, como [`crate::Animation::loop_count`].
    pub loops: u32,
    /// La duracion en milisegundos, tal cual esta escrita, de cada fotograma entero. Vacia en los
    /// formatos de un solo fotograma, que no se sabe que esta entero hasta tener el archivo.
    pub delays_ms: Vec<u32>,
}

/// `None` si ni siquiera se reconoce el formato o no llega a la cabecera.
pub fn timeline(data: &[u8]) -> Option<Timeline> {
    let format = detect(data)?;
    let empty = Timeline { format, width: 0, height: 0, animated: false, loops: 1, delays_ms: Vec::new() };
    match format {
        Format::Gif => gif(data, empty),
        Format::Png => png(data, empty),
        Format::WebP => webp(data, empty),
        _ => {
            let i = read_info(data).ok()?;
            Some(Timeline { width: i.width, height: i.height, ..empty })
        }
    }
}

/// Donde acaba la cadena de sub-bloques que empieza en `p`, si esta entera.
fn skip(d: &[u8], mut p: usize) -> Option<usize> {
    loop {
        let n = usize::from(*d.get(p)?);
        p += 1 + n;
        if n == 0 {
            return Some(p);
        }
    }
}

/// Lo que ocupa la tabla de colores que anuncian esas marcas.
fn palette(flags: u8) -> usize {
    if flags & 0x80 == 0 { 0 } else { (2usize << (flags & 7)) * 3 }
}

fn gif(d: &[u8], mut t: Timeline) -> Option<Timeline> {
    (t.width, t.height, t.animated) = (le16(d, 6)?, le16(d, 8)?, true);
    let mut p = 13 + palette(*d.get(10)?);
    let mut delay = 0;
    while t.delays_ms.len() < MAX_FRAMES {
        match d.get(p) {
            Some(0x21) => {
                let Some(end) = skip(d, p + 2) else { break };
                let first = p + 2;
                if d.get(p + 1) == Some(&0xf9) && d.get(first) == Some(&4) {
                    delay = le16(d, first + 2).unwrap_or(0) * 10;
                } else if d.get(p + 1) == Some(&0xff) && d.get(first..first + 12) == Some(b"\x0bNETSCAPE2.0") && d.get(first + 12..first + 14) == Some(&[3, 1])
                {
                    let n = le16(d, first + 14).unwrap_or(0);
                    t.loops = if n == 0 { 0 } else { n + 1 };
                }
                p = end;
            }
            Some(0x2c) => {
                let Some(&flags) = d.get(p + 9) else { break };
                // Sin tamano de pantalla, el del primer fotograma.
                if t.width == 0 || t.height == 0 {
                    t.width = le16(d, p + 1)? + le16(d, p + 5)?;
                    t.height = le16(d, p + 3)? + le16(d, p + 7)?;
                }
                let Some(end) = skip(d, p + 10 + palette(flags) + 1) else { break };
                t.delays_ms.push(delay);
                (delay, p) = (0, end);
            }
            _ => break,
        }
    }
    Some(t)
}

fn png(d: &[u8], mut t: Timeline) -> Option<Timeline> {
    let mut p = 8;
    let (mut apng, mut image) = (false, false);
    // El fotograma abierto: su duracion y si ya tiene datos.
    let mut open: Option<(u32, bool)> = None;
    while let (Some(len), Some(ty)) = (be32(d, p), d.get(p + 4..p + 8)) {
        let start = p + 8;
        let Some(body) = start.checked_add(len as usize).filter(|e| e.saturating_add(4) <= d.len()).map(|e| &d[start..e]) else { break };
        match ty {
            b"IHDR" => (t.width, t.height) = (be32(body, 0)?, be32(body, 4)?),
            b"acTL" if !image && body.len() >= 8 => (apng, t.loops) = (true, be32(body, 4)?),
            b"fcTL" if apng && body.len() >= 26 => {
                if let Some((delay, true)) = open {
                    t.delays_ms.push(delay);
                }
                let num = u32::from(u16::from_be_bytes([body[20], body[21]]));
                let den = u32::from(u16::from_be_bytes([body[22], body[23]]));
                let den = if den == 0 { 100 } else { den };
                open = Some(((num * 1000 + den / 2) / den, false));
            }
            b"IDAT" | b"fdAT" => {
                // La imagen de `IDAT` sin `fcTL` delante no es de la animacion.
                if (ty == b"IDAT" || image)
                    && let Some(f) = &mut open
                {
                    f.1 = true;
                }
                image |= ty == b"IDAT";
            }
            b"IEND" => {
                match open {
                    Some((delay, true)) => t.delays_ms.push(delay),
                    _ if t.delays_ms.is_empty() && image => t.delays_ms.push(0),
                    _ => {}
                }
                break;
            }
            _ => {}
        }
        if t.delays_ms.len() >= MAX_FRAMES {
            break;
        }
        p = start + len as usize + 4;
    }
    t.animated = apng;
    (t.width > 0).then_some(t)
}

fn webp(d: &[u8], mut t: Timeline) -> Option<Timeline> {
    let anim = d.get(12..16) == Some(b"VP8X") && d.get(20).is_some_and(|f| f & 2 != 0);
    if !anim {
        let i = read_info(d).ok()?;
        (t.width, t.height) = (i.width, i.height);
    }
    let mut p = 12;
    while let (Some(tag), Some(size)) = (d.get(p..p + 4), le32(d, p + 4)) {
        let Some(body) = (p + 8).checked_add(size as usize).and_then(|e| d.get(p + 8..e)) else { break };
        let le24 = |at: usize| body.get(at..at + 3).map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0]));
        match tag {
            b"VP8X" if anim => {
                (t.width, t.height, t.animated) = (le24(4)? + 1, le24(7)? + 1, true);
            }
            b"ANIM" if anim && body.len() >= 6 => t.loops = le16(body, 4)?,
            b"ANMF" if anim && body.len() > 16 => t.delays_ms.push(le24(12)?),
            b"VP8 " | b"VP8L" if !anim => t.delays_ms.push(0),
            _ => {}
        }
        if t.delays_ms.len() >= MAX_FRAMES {
            break;
        }
        p += 8 + size as usize + (size as usize & 1);
    }
    Some(t)
}
