//! Un JPEG sin nada mas que la imagen, para meter sus bytes en el documento sin lo que la camara o
//! el programa que la hizo dejaron dentro (lugar, fecha, miniatura, comentarios) ni lo que venga
//! detras de su final.

/// Los bytes limpios, el tamano y los componentes; `None` si no es un JPEG que se pueda pasar tal
/// cual: otro proceso o profundidad, CMYK, o girado segun EXIF (la imagen en pantalla no es esa).
pub(crate) fn clean(jpeg: &[u8]) -> Option<(Vec<u8>, u32, u32, u8)> {
    let mut out = vec![0xFF, 0xD8];
    let mut at = jpeg.strip_prefix(&[0xFF, 0xD8]).map(|_| 2)?;
    let mut frame = None;
    loop {
        while *jpeg.get(at)? == 0xFF && *jpeg.get(at + 1)? == 0xFF {
            at += 1;
        }
        if *jpeg.get(at)? != 0xFF {
            return None;
        }
        let marker = *jpeg.get(at + 1)?;
        if marker == 0xD9 {
            break;
        }
        let length = usize::from(u16::from_be_bytes([*jpeg.get(at + 2)?, *jpeg.get(at + 3)?]));
        let body = jpeg.get(at + 4..at + 2 + length)?;
        let segment = jpeg.get(at..at + 2 + length)?;
        at += 2 + length;
        match marker {
            // Cuadro de 8 bits, base, extendido o progresivo.
            0xC0..=0xC2 => {
                let (precision, height, width, components) = (*body.first()?, be(body, 1)?, be(body, 3)?, *body.get(5)?);
                if precision != 8 || !matches!(components, 1 | 3) || frame.is_some() {
                    return None;
                }
                // Componentes llamados R, G y B: cada lector decide a su manera.
                if components == 3 && [body.get(6), body.get(9), body.get(12)] == [Some(&b'R'), Some(&b'G'), Some(&b'B')] {
                    return None;
                }
                frame = Some((u32::from(width), u32::from(height), components));
                out.extend_from_slice(segment);
            }
            // Tablas y reinicios.
            0xC4 | 0xDB | 0xDD => out.extend_from_slice(segment),
            // Adobe dice como van los colores: su cabecera, y nada mas.
            0xEE if body.len() >= 12 && body.starts_with(b"Adobe") => {
                out.extend_from_slice(&[0xFF, 0xEE, 0, 14]);
                out.extend_from_slice(&body[..12]);
            }
            0xE1 if body.starts_with(b"Exif\0\0") => {
                if orientation(&body[6..]).is_some_and(|o| o > 1) {
                    return None;
                }
            }
            // El resto de marcas de aplicacion y los comentarios se quitan.
            0xE0..=0xEF | 0xFE => {}
            0xDA => {
                frame?;
                out.extend_from_slice(segment);
                // Los datos comprimidos llegan hasta la primera marca que no sea de reinicio.
                let data = jpeg.get(at..)?;
                let end = data.windows(2).position(|w| w[0] == 0xFF && !matches!(w[1], 0 | 0xD0..=0xD7 | 0xFF))?;
                out.extend_from_slice(&data[..end]);
                at += end;
            }
            _ => return None,
        }
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    let (width, height, components) = frame?;
    Some((out, width, height, components))
}

fn be(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]))
}

/// La orientacion (etiqueta 0x0112) del primer directorio de un bloque TIFF.
fn orientation(tiff: &[u8]) -> Option<u16> {
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let b = [*tiff.get(at)?, *tiff.get(at.checked_add(1)?)?];
        Some(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    };
    let (first, second) = (short(4)?, short(6)?);
    let directory = if little { u32::from(second) << 16 | u32::from(first) } else { u32::from(first) << 16 | u32::from(second) } as usize;
    let entries = short(directory)?;
    (0..usize::from(entries)).map(|i| directory + 2 + i * 12).find(|&e| short(e) == Some(0x0112)).and_then(|e| short(e + 8))
}
