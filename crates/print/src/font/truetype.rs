//! Un TrueType con solo los glifos usados, renumerados para que el codigo `c` del texto sea el
//! glifo `c`. Los componentes de los compuestos van detras.

use sillar_text::Font;
use sillar_text::font::Tag;
use std::collections::BTreeMap;

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes(d.get(o..o.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

fn set_u16(d: &mut [u8], o: usize, v: u16) -> Option<()> {
    d.get_mut(o..o + 2)?.copy_from_slice(&v.to_be_bytes());
    Some(())
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut word = [0u8; 4];
        word[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// El archivo de la fuente con los glifos `used`, a los que corresponden los codigos 1, 2...
/// `None` si no tiene contornos TrueType o sus tablas no cuadran.
pub(crate) fn subset(font: &Font, used: &[u16]) -> Option<Vec<u8>> {
    let table = |tag: &[u8; 4]| font.table(Tag(*tag));
    let (mut head, mut hhea, mut maxp) = (table(b"head")?.to_vec(), table(b"hhea")?.to_vec(), table(b"maxp")?.to_vec());
    let (loca, glyf) = (table(b"loca")?, table(b"glyf")?);
    let long = u16_at(&head, 50)? != 0;
    let glyph = |gid: u16| -> &[u8] {
        let at = |i: usize| if long { u32_at(loca, i * 4).map(|v| v as usize) } else { u16_at(loca, i * 2).map(|v| usize::from(v) * 2) };
        let bounds = at(usize::from(gid)).zip(at(usize::from(gid) + 1));
        bounds.and_then(|(from, to)| glyf.get(from..to)).unwrap_or_default()
    };

    let mut order: Vec<u16> = std::iter::once(0).chain(used.iter().copied()).collect();
    let mut renumbered = BTreeMap::new();
    for (new, &old) in order.iter().enumerate() {
        renumbered.entry(old).or_insert(new as u16);
    }
    let (mut outlines, mut offsets) = (Vec::new(), vec![0u32]);
    let mut next = 0;
    while let Some(&old) = order.get(next) {
        next += 1;
        let mut data = glyph(old).to_vec();
        // Compuesto: sus componentes pasan tambien, con su numero nuevo.
        if u16_at(&data, 0).is_some_and(|contours| contours & 0x8000 != 0) {
            let mut at = 10;
            loop {
                let flags = u16_at(&data, at)?;
                let part = u16_at(&data, at + 2)?;
                if !renumbered.contains_key(&part) && order.len() < usize::from(u16::MAX) {
                    renumbered.insert(part, order.len() as u16);
                    order.push(part);
                }
                set_u16(&mut data, at + 2, renumbered.get(&part).copied().unwrap_or(0))?;
                at += 4 + if flags & 1 != 0 { 4 } else { 2 };
                at += if flags & 8 != 0 {
                    2
                } else if flags & 0x40 != 0 {
                    4
                } else if flags & 0x80 != 0 {
                    8
                } else {
                    0
                };
                if flags & 0x20 == 0 {
                    break;
                }
            }
        }
        outlines.extend_from_slice(&data);
        outlines.resize(outlines.len().next_multiple_of(4), 0);
        offsets.push(u32::try_from(outlines.len()).ok()?);
    }

    let count = order.len() as u16;
    let metrics: Vec<u8> = order
        .iter()
        .flat_map(|&g| {
            let (advance, bearing) = font.hmtx(g);
            advance.to_be_bytes().into_iter().chain(bearing.to_be_bytes())
        })
        .collect();
    set_u16(&mut head, 50, 1)?;
    head.get_mut(8..12)?.fill(0);
    set_u16(&mut hhea, 34, count)?;
    set_u16(&mut maxp, 4, count)?;
    // `cmap` (3,0): los codigos F001... son los glifos 1...
    let last = 0xF000 + used.len().min(255) as u16;
    let words = [0, 1, 3, 0, 0, 12, 4, 32, 0, 4, 4, 1, 0, last, 0xFFFF, 0, 0xF001, 0xFFFF, 0x1000, 1, 0, 0];
    let cmap: Vec<u8> = words.iter().flat_map(|w: &u16| w.to_be_bytes()).collect();
    let mut post = vec![0u8; 32];
    post[1] = 3;

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"glyf", outlines),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", metrics),
        (b"loca", offsets.iter().flat_map(|o| o.to_be_bytes()).collect()),
        (b"maxp", maxp),
        (b"post", post),
    ];
    // Las instrucciones de los glifos usan estas.
    for tag in [b"cvt ", b"fpgm", b"prep"] {
        if let Some(data) = table(tag) {
            tables.push((tag, data.to_vec()));
        }
    }
    tables.sort_by_key(|t| *t.0);
    let n = tables.len() as u16;
    let power = 1u16 << n.ilog2();
    let mut file = vec![0, 1, 0, 0];
    for w in [n, power * 16, n.ilog2() as u16, (n - power) * 16] {
        file.extend_from_slice(&w.to_be_bytes());
    }
    let mut at = file.len() + tables.len() * 16;
    let mut adjustment = 0;
    for (tag, data) in &tables {
        if *tag == b"head" {
            adjustment = at + 8;
        }
        file.extend_from_slice(*tag);
        for v in [checksum(data), at as u32, data.len() as u32] {
            file.extend_from_slice(&v.to_be_bytes());
        }
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        file.extend_from_slice(data);
        file.resize(file.len().next_multiple_of(4), 0);
    }
    let sum = 0xB1B0_AFBAu32.wrapping_sub(checksum(&file));
    file.get_mut(adjustment..adjustment + 4)?.copy_from_slice(&sum.to_be_bytes());
    Some(file)
}
