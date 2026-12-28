//! El MP4 por fragmentos del escritor del sistema (posiciones contadas desde el principio del
//! archivo y sin `tfdt`) como lo pide Media Source Extensions: posiciones desde su `moof` y
//! `tfdt`. Sigue valiendo como archivo.

fn boxes(d: &[u8]) -> Vec<(&[u8], &[u8])> {
    let (mut out, mut at) = (Vec::new(), 0);
    while at + 8 <= d.len() {
        let size = (word(d, at) as usize).clamp(8, d.len() - at);
        out.push((&d[at + 4..at + 8], &d[at..at + size]));
        at += size;
    }
    out
}

fn boxed(kind: &[u8], body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
}

fn word(d: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(d[at..at + 4].try_into().unwrap())
}

/// Un `traf` reescrito, con cuanto hay que sumar a los desplazamientos de sus `trun` (lo que
/// crezca el `moof` se suma despues). `moof_at`: donde estaba su `moof`.
fn traf(old: &[u8], moof_at: usize, times: &mut Vec<(u32, u64)>) -> Vec<u8> {
    let inner = boxes(&old[8..]);
    let tfhd = inner.iter().find(|b| b.0 == b"tfhd").expect("tfhd").1;
    let flags = word(tfhd, 8) & 0xFF_FFFF;
    assert_eq!(flags & 1, 1, "sin base-data-offset");
    let id = word(tfhd, 12);
    let base = u64::from_be_bytes(tfhd[16..24].try_into().unwrap());
    // Delante de la duracion por defecto solo puede ir el indice de descripcion.
    let skip = if flags & 0x2 != 0 { 4 } else { 0 };
    let default_duration = (flags & 0x8 != 0).then(|| word(tfhd, 24 + skip));
    let at = match times.iter().position(|t| t.0 == id) {
        Some(i) => i,
        None => {
            times.push((id, 0));
            times.len() - 1
        }
    };
    let new_tfhd = boxed(b"tfhd", &[&(0x02_0000 | (flags & !1)).to_be_bytes()[..], &tfhd[12..16], &tfhd[24..]].concat());
    let mut body = new_tfhd;
    body.extend(boxed(b"tfdt", &[&0x0100_0000u32.to_be_bytes()[..], &times[at].1.to_be_bytes()].concat()));
    for (_, trun) in inner.iter().filter(|b| b.0 == b"trun") {
        let flags = word(trun, 8) & 0xFF_FFFF;
        assert_eq!(flags & 1, 1, "trun sin data-offset");
        let count = word(trun, 12) as usize;
        let first = 20 + if flags & 0x4 != 0 { 4 } else { 0 };
        let each = [0x100, 0x200, 0x400, 0x800].iter().filter(|f| flags & **f != 0).count() * 4;
        for i in 0..count {
            times[at].1 += u64::from(if flags & 0x100 != 0 { word(trun, first + i * each) } else { default_duration.expect("duracion") });
        }
        let from_moof = (base as i64 + i64::from(word(trun, 16) as i32) - moof_at as i64) as i32;
        let mut trun = trun.to_vec();
        trun[16..20].copy_from_slice(&from_moof.to_be_bytes());
        body.extend(trun);
    }
    boxed(b"traf", &body)
}

pub fn mse_form(d: &[u8]) -> Vec<u8> {
    let (mut out, mut times, mut at) = (Vec::new(), Vec::new(), 0);
    for (kind, b) in boxes(d) {
        if kind == b"moof" {
            let mut body = Vec::new();
            for (kind, child) in boxes(&b[8..]) {
                if kind == b"traf" {
                    body.extend(traf(child, at, &mut times));
                } else {
                    body.extend_from_slice(child);
                }
            }
            let mut moof = boxed(b"moof", &body);
            let grown = moof.len() as i32 - b.len() as i32;
            // Las posiciones de los `trun` se cuentan desde el `moof`: suben lo que el crezca.
            let mut pos = 8;
            while pos + 8 <= moof.len() {
                let size = word(&moof, pos) as usize;
                if &moof[pos + 4..pos + 8] == b"traf" {
                    let mut inside = pos + 8;
                    while inside < pos + size {
                        if &moof[inside + 4..inside + 8] == b"trun" {
                            let offset = word(&moof, inside + 16) as i32 + grown;
                            moof[inside + 16..inside + 20].copy_from_slice(&offset.to_be_bytes());
                        }
                        inside += word(&moof, inside) as usize;
                    }
                }
                pos += size;
            }
            out.extend(moof);
        } else if kind != b"mfra" {
            // `mfra` apunta a posiciones que han cambiado.
            out.extend_from_slice(b);
        }
        at += b.len();
    }
    out
}
