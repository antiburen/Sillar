//! Un codificador VP8 minimo para las pruebas, las de este crate y las de quien reproduce lo que
//! decodifica: fotogramas clave de un solo color y fotogramas que repiten el anterior.

use crate::tables::{COEFF_UPDATE_PROBS, DC_Q, DEFAULT_COEFF_PROBS, MODE_CONTEXTS, MV_UPDATE_PROBS};

/// Codificador aritmetico minimo (seccion 7 del RFC 6386).
pub struct Writer {
    bits: Vec<u8>,
    low: u32,
    range: u32,
}

impl Default for Writer {
    fn default() -> Writer {
        Writer::new()
    }
}

impl Writer {
    pub fn new() -> Writer {
        Writer { bits: Vec::new(), low: 0, range: 255 }
    }

    /// Un bit cuya probabilidad de ser cero es `prob` / 256.
    pub fn put(&mut self, bit: bool, prob: u32) {
        let split = 1 + (((self.range - 1) * prob) >> 8);
        if bit {
            self.low += split;
            self.range -= split;
        } else {
            self.range = split;
        }
        if self.low > 255 {
            self.low -= 256;
            for b in self.bits.iter_mut().rev() {
                *b ^= 1;
                if *b == 1 {
                    break;
                }
            }
        }
        while self.range < 128 {
            self.bits.push((self.low >> 7) as u8);
            self.low = (self.low << 1) & 255;
            self.range <<= 1;
        }
    }

    pub fn flag(&mut self, bit: bool) {
        self.put(bit, 128);
    }

    pub fn literal(&mut self, n: u32, v: u64) {
        for i in (0..n).rev() {
            self.flag(v >> i & 1 != 0);
        }
    }

    /// Lo que sigue a estos bytes se decodifica a partir de lo que se les anada.
    pub fn finish(mut self) -> Vec<u8> {
        self.bits.extend((0..8).rev().map(|i| (self.low >> i) as u8 & 1));
        self.bits.resize(self.bits.len().next_multiple_of(8), 0);
        self.bits.chunks(8).map(|c| c.iter().fold(0, |a, b| a << 1 | b)).collect()
    }
}

/// Ceros tras cada particion, que nadie lee: hay decodificadores (FFmpeg) que dan por roto un
/// fotograma cuyas particiones se agotan antes que sus filas de macrobloques.
const PADDING: [u8; 32] = [0; 32];

/// La cabecera comun: sin segmentos ni filtro, una particion y el cuantizador mas fino.
fn header(w: &mut Writer) {
    w.flag(false); // segmentos
    w.flag(false); // filtro normal
    w.literal(6, 0); // nivel del filtro
    w.literal(3, 0); // nitidez
    w.flag(false); // ajustes del filtro
    w.literal(2, 0); // una particion
    w.literal(7, 0); // cuantizador
    for _ in 0..5 {
        w.flag(false);
    }
}

/// Lo que sigue a las referencias: probabilidades sin cambios y macrobloques que se pueden saltar.
fn coefficient_probs(w: &mut Writer) {
    for p in COEFF_UPDATE_PROBS {
        w.put(false, u32::from(p));
    }
    w.flag(true);
    w.literal(8, 128); // probabilidad de no saltar
}

/// Un coeficiente solo, el primero del bloque, de valor `level` (o ninguno si es 0). `ty` es la
/// clase de bloque (0 luma sin DC, 1 los DC, 2 color) y `first` su primera posicion.
fn block(w: &mut Writer, ty: usize, first: usize, ctx: usize, level: i32) -> u8 {
    let set = |band: usize, ctx: usize| &DEFAULT_COEFF_PROBS[((ty * 8 + band) * 3 + ctx) * 11..][..11];
    // Las bandas de las posiciones 0 y 1 son la 0 y la 1.
    let p = set(first, ctx);
    let mut put = |bit: bool, prob: u8| w.put(bit, u32::from(prob));
    if level == 0 {
        put(false, p[0]);
        return 0;
    }
    put(true, p[0]);
    put(true, p[1]);
    let v = level.unsigned_abs();
    if v == 1 {
        put(false, p[2]);
    } else {
        put(true, p[2]);
        if v <= 4 {
            put(false, p[3]);
            put(v > 2, p[4]);
            if v > 2 {
                put(v == 4, p[5]);
            }
        } else if v <= 10 {
            put(true, p[3]);
            put(false, p[6]);
            put(v > 6, p[7]);
            if v > 6 {
                put((v - 7) & 2 != 0, 165);
                put((v - 7) & 1 != 0, 145);
            } else {
                put(v == 6, 159);
            }
        } else {
            put(true, p[3]);
            put(true, p[6]);
            let (cat, base, extra): (usize, u32, &[u8]) = match v {
                11..19 => (0, 11, &[173, 148, 140]),
                19..35 => (1, 19, &[176, 155, 140, 135]),
                35..67 => (2, 35, &[180, 157, 141, 134, 130]),
                _ => (3, 67, &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129]),
            };
            put(cat >= 2, p[8]);
            put(cat & 1 != 0, p[9 + (cat >> 1)]);
            for (i, &prob) in extra.iter().enumerate() {
                put((v - base) >> (extra.len() - 1 - i) & 1 != 0, prob);
            }
        }
    }
    put(level < 0, 128);
    // Y el bloque acaba.
    let p = set(1, if v == 1 { 1 } else { 2 });
    put(false, p[0]);
    1
}

/// Los coeficientes del primer macrobloque, que dan a la imagen entera el color `yuv`: sin vecinos
/// predice 128, y los demas macrobloques copian a sus vecinos.
fn first_macroblock(yuv: [u8; 3]) -> Vec<u8> {
    assert_eq!(DC_Q[0], 4, "los niveles suponen este cuantizador");
    let [y, u, v] = yuv.map(|c| i32::from(c) - 128);
    let mut w = Writer::new();
    // Los DC de la luma van aparte, con el doble de cuantizador y una transformada mas.
    let mut luma = block(&mut w, 1, 0, 0, 8 * y);
    for _ in 0..16 {
        luma = block(&mut w, 0, 1, 0, 0);
    }
    assert_eq!(luma, 0);
    for level in [2 * u, 2 * v] {
        let (mut above, mut left) = ([0u8; 2], [0u8; 2]);
        for i in 0..4 {
            let ctx = usize::from(above[i % 2] + left[i / 2]);
            let n = block(&mut w, 2, 0, ctx, level);
            (above[i % 2], left[i / 2]) = (n, n);
        }
    }
    w.finish()
}

/// Un fotograma clave de `width` x `height` de un solo color (Y, U y V).
pub fn key_frame(width: u16, height: u16, yuv: [u8; 3]) -> Vec<u8> {
    let mut w = Writer::new();
    w.literal(2, 0); // espacio de color y recorte
    header(&mut w);
    w.flag(true); // las probabilidades se quedan
    coefficient_probs(&mut w);
    for i in 0..usize::from(width).div_ceil(16) * usize::from(height).div_ceil(16) {
        w.put(i > 0, 128); // solo el primero lleva coeficientes
        // DC en luma y en color.
        w.put(true, 145);
        w.put(false, 156);
        w.put(false, 163);
        w.put(false, 142);
    }
    let first = [w.finish(), PADDING.to_vec()].concat();
    let tag = 1u32 << 4 | (first.len() as u32) << 5;
    let mut d = tag.to_le_bytes()[..3].to_vec();
    d.extend([0x9d, 0x01, 0x2a]);
    d.extend(width.to_le_bytes());
    d.extend(height.to_le_bytes());
    d.extend(first);
    d.extend(first_macroblock(yuv));
    d.extend(PADDING);
    d
}

/// Un fotograma inter que deja la imagen de `width` x `height` como estaba: cada macrobloque
/// copia el anterior sin moverlo ni corregirlo.
pub fn repeat_frame(width: u16, height: u16) -> Vec<u8> {
    let mut w = Writer::new();
    header(&mut w);
    w.flag(false); // la dorada no cambia
    w.flag(false); // ni la alternativa
    w.literal(2, 0);
    w.literal(2, 0);
    w.flag(false); // signos
    w.flag(false);
    w.flag(true); // las probabilidades se quedan
    w.flag(true); // y este es el anterior para el siguiente
    for p in COEFF_UPDATE_PROBS {
        w.put(false, u32::from(p));
    }
    w.flag(true);
    w.literal(8, 128);
    for _ in 0..3 {
        w.literal(8, 128); // intra, anterior, dorada
    }
    w.flag(false); // modos de luma
    w.flag(false); // y de color
    for p in MV_UPDATE_PROBS.iter().flatten() {
        w.put(false, u32::from(*p));
    }
    let (columns, rows) = (usize::from(width).div_ceil(16), usize::from(height).div_ceil(16));
    for y in 0..rows {
        for x in 0..columns {
            w.put(true, 128); // sin coeficientes
            w.put(true, 128); // inter
            w.put(false, 128); // de la anterior
            // Vector cero. Su probabilidad la dan los vecinos que tampoco se mueven.
            let still = 2 * usize::from(y > 0) + 2 * usize::from(x > 0) + usize::from(y > 0 && x > 0);
            w.put(false, u32::from(MODE_CONTEXTS[still][0]));
        }
    }
    let first = [w.finish(), PADDING.to_vec()].concat();
    // No clave, version 0, a mostrar.
    let tag = 1u32 | 1 << 4 | (first.len() as u32) << 5;
    let mut d = tag.to_le_bytes()[..3].to_vec();
    d.extend(first);
    d.extend(PADDING);
    d
}
