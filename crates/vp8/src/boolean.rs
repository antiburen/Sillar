//! Decodificador booleano (RFC 6386, seccion 7). Pasado el final de los datos sigue con ceros,
//! como si el fichero estuviera relleno; `eof` dice si eso llego a pasar.

#[derive(Clone, Copy)]
pub(crate) struct Bool<'a> {
    d: &'a [u8],
    pos: usize,
    value: u64,
    range: u32,
    bits: i32,
    over: u32,
}

impl<'a> Bool<'a> {
    pub(crate) fn new(d: &'a [u8]) -> Self {
        let mut b = Bool { d, pos: 0, value: 0, range: 254, bits: -8, over: 0 };
        b.load();
        b
    }

    fn load(&mut self) {
        // De siete en siete bytes mientras queden ocho: una sola lectura.
        if let Some(s) = self.d.get(self.pos..).and_then(|rest| rest.first_chunk::<8>()) {
            self.pos += 7;
            self.value = (self.value << 56) | (u64::from_be_bytes(*s) >> 8);
            self.bits += 56;
        } else if let Some(&x) = self.d.get(self.pos) {
            self.value = (self.value << 8) | x as u64;
            self.pos += 1;
            self.bits += 8;
        } else {
            self.value <<= 8;
            self.bits += 8;
            self.over = self.over.saturating_add(1);
        }
    }

    #[inline]
    pub(crate) fn bit(&mut self, prob: u8) -> u32 {
        if self.bits < 0 {
            self.load();
        }
        let pos = self.bits as u32;
        let split = (self.range * prob as u32) >> 8;
        let value = (self.value >> pos) as u32;
        let mut range;
        let bit;
        if value > split {
            range = self.range - split;
            self.value -= ((split + 1) as u64) << pos;
            bit = 1;
        } else {
            range = split + 1;
            bit = 0;
        }
        let shift = 7 ^ (31 - range.leading_zeros());
        range <<= shift;
        self.bits -= shift as i32;
        self.range = range - 1;
        bit
    }

    /// Un bit con probabilidad `prob` como condicion.
    #[inline]
    pub(crate) fn get(&mut self, prob: u8) -> bool {
        self.bit(prob) != 0
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.bit(128) != 0
    }

    pub(crate) fn lit(&mut self, n: u32) -> u32 {
        let mut v = 0;
        for _ in 0..n {
            v = (v << 1) | self.bit(128);
        }
        v
    }

    pub(crate) fn signed(&mut self, n: u32) -> i32 {
        let v = self.lit(n) as i32;
        if self.flag() { -v } else { v }
    }

    pub(crate) fn optional_signed(&mut self, n: u32) -> i32 {
        if self.flag() { self.signed(n) } else { 0 }
    }

    /// Se leyeron bits mas alla del final.
    pub(crate) fn eof(&self) -> bool {
        self.over > 1
    }
}
