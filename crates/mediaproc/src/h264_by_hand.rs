//! Flujos H.264 escritos a mano para las pruebas: las del decodificador suelto y las del navegador.
//!
//! Imagenes enteras de macrobloques I_PCM (muestras sin comprimir) de un solo tono, con el orden de
//! presentacion que se pida (POC de tipo 0) y sin `bitstream_restriction`: asi se ve que sale cada
//! una, en su sitio, con una piramide de B o sin ella.

#[derive(Default)]
pub struct Bits {
    out: Vec<u8>,
    used: u32,
}

impl Bits {
    fn u(&mut self, n: u32, v: u32) {
        for i in (0..n).rev() {
            if self.used == 0 {
                self.out.push(0);
            }
            if let Some(last) = self.out.last_mut() {
                *last |= (((v >> i) & 1) as u8) << (7 - self.used);
            }
            self.used = (self.used + 1) % 8;
        }
    }
    fn ue(&mut self, v: u32) {
        let n = 32 - (v + 1).leading_zeros();
        self.u(n - 1, 0);
        self.u(n, v + 1);
    }
    fn align(&mut self) {
        self.used = 0;
    }
    fn end(mut self) -> Vec<u8> {
        self.u(1, 1);
        self.out
    }
}

pub fn nal(header: u8, rbsp: Vec<u8>) -> Vec<u8> {
    let mut out = vec![header];
    let mut zeros = 0;
    for b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

pub fn sps(mb_width: u32, mb_height: u32) -> Vec<u8> {
    sps_of(mb_width, mb_height, 0)
}

/// `order_type`: 0, el orden de presentacion va en cada rodaja; 2, es el de decodificacion.
pub fn sps_of(mb_width: u32, mb_height: u32, order_type: u32) -> Vec<u8> {
    let mut b = Bits::default();
    b.u(8, 77); // Main
    b.u(8, 0);
    b.u(8, 30);
    b.ue(0); // sps
    b.ue(0); // log2 de frame_num
    b.ue(order_type);
    if order_type == 0 {
        b.ue(4); // log2 de POC
    }
    b.ue(1); // imagenes de referencia
    b.u(1, 0);
    b.ue(mb_width - 1);
    b.ue(mb_height - 1);
    b.u(4, 0b1100); // solo fotogramas, direct 8x8, sin recorte, sin VUI
    nal(0x67, b.end())
}

pub fn pps() -> Vec<u8> {
    let mut b = Bits::default();
    b.ue(0);
    b.ue(0);
    b.u(2, 0);
    for v in [0, 0, 0] {
        b.ue(v);
    }
    b.u(3, 0);
    for v in [0, 0, 0] {
        b.ue(v); // qp, qs y desplazamiento de croma: cero se escribe igual con signo
    }
    b.u(3, 0b100); // con control del filtro
    nal(0x68, b.end())
}

pub fn slice(idr: bool, frame_num: u32, poc: Option<u32>, macroblocks: u32, luma: u8) -> Vec<u8> {
    let mut b = Bits::default();
    b.ue(0);
    b.ue(7); // I
    b.ue(0);
    b.u(4, frame_num % 16);
    if idr {
        b.ue(0);
    }
    if let Some(poc) = poc {
        b.u(8, poc % 256);
    }
    b.u(if idr { 2 } else { 1 }, 0); // marcado de referencias
    b.ue(0); // qp
    b.ue(1); // sin filtro
    for _ in 0..macroblocks {
        b.ue(25); // I_PCM
        b.align();
        b.out.extend(std::iter::repeat_n(luma, 256));
        b.out.extend(std::iter::repeat_n(128, 128));
    }
    nal(if idr { 0x65 } else { 0x41 }, b.end())
}

/// El tono de la imagen que se presenta en el puesto `n`.
pub fn tone(n: u32) -> u8 {
    (32 + 18 * n) as u8
}

/// Las rodajas de las imagenes en orden de decodificacion; `order`: el puesto en que se presenta
/// cada una. La primera es IDR.
pub fn pictures(mb_width: u32, mb_height: u32, order: &[u32]) -> Vec<Vec<u8>> {
    order.iter().enumerate().map(|(i, &at)| slice(i == 0, i as u32, Some(2 * at), mb_width * mb_height, tone(at))).collect()
}

pub fn annexb(nals: &[&[u8]]) -> Vec<u8> {
    nals.iter().flat_map(|n| [&[0, 0, 0, 1][..], n].concat()).collect()
}

/// Los trozos Annex B de un flujo: el primero con sus conjuntos de parametros.
pub fn chunks(mb_width: u32, mb_height: u32, order: &[u32]) -> Vec<(bool, Vec<u8>)> {
    let (s, p) = (sps(mb_width, mb_height), pps());
    let slices = pictures(mb_width, mb_height, order);
    slices.iter().enumerate().map(|(i, x)| if i == 0 { (true, annexb(&[&s, &p, x])) } else { (false, annexb(&[x])) }).collect()
}

pub fn avcc(mb_width: u32, mb_height: u32) -> Vec<u8> {
    let (s, p) = (sps(mb_width, mb_height), pps());
    let mut v = vec![1, 77, 0, 30, 0xff, 0xe1];
    v.extend((s.len() as u16).to_be_bytes());
    v.extend(&s);
    v.push(1);
    v.extend((p.len() as u16).to_be_bytes());
    v.extend(&p);
    v
}

pub fn with_length(x: &[u8]) -> Vec<u8> {
    [&(x.len() as u32).to_be_bytes()[..], x].concat()
}
