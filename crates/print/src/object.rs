//! El archivo PDF: objetos numerados que salen segun llegan, su indice y el cierre.

use crate::Error;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write;

pub(crate) struct Pdf<W> {
    out: W,
    at: u64,
    max: u64,
    /// Donde empieza cada objeto; 0, el que no se ha escrito. El numero es el indice mas uno.
    offsets: Vec<u64>,
}

impl<W: Write> Pdf<W> {
    /// Los numeros 1 y 2 quedan para el catalogo y el arbol de paginas.
    pub fn new(out: W, max: u64) -> Result<Self, Error> {
        let mut pdf = Pdf { out, at: 0, max, offsets: vec![0, 0] };
        pdf.raw(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(pdf)
    }

    pub fn id(&mut self) -> u32 {
        self.offsets.push(0);
        self.offsets.len() as u32
    }

    fn raw(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.at += bytes.len() as u64;
        if self.at > self.max {
            return Err(Error::TooLarge);
        }
        self.out.write_all(bytes).map_err(Error::Sink)
    }

    fn begin(&mut self, id: u32) -> Result<(), Error> {
        self.offsets[id as usize - 1] = self.at;
        self.raw(format!("{id} 0 obj\n").as_bytes())
    }

    pub fn object(&mut self, id: u32, body: &str) -> Result<(), Error> {
        self.begin(id)?;
        self.raw(body.as_bytes())?;
        self.raw(b"\nendobj\n")
    }

    /// Un stream comprimido, con `entries` de mas en su diccionario.
    pub fn stream(&mut self, id: u32, entries: &str, data: &[u8]) -> Result<(), Error> {
        let packed = sillar_codec::deflate::zlib_compress(data);
        self.packed(id, &format!("{entries} /Filter /FlateDecode"), &packed)
    }

    /// Un stream cuyos bytes ya van como dice su diccionario.
    pub fn packed(&mut self, id: u32, entries: &str, data: &[u8]) -> Result<(), Error> {
        self.begin(id)?;
        self.raw(format!("<< {entries} /Length {} >>\nstream\n", data.len()).as_bytes())?;
        self.raw(data)?;
        self.raw(b"\nendstream\nendobj\n")
    }

    /// El indice y el cierre. Devuelve la salida y cuanto se escribio.
    pub fn finish(mut self, info: Option<u32>) -> Result<(W, u64), Error> {
        let start = self.at;
        let count = self.offsets.len() + 1;
        let mut table = format!("xref\n0 {count}\n0000000000 65535 f \n");
        for offset in &self.offsets {
            let kind = if *offset == 0 { "00000 f" } else { "00000 n" };
            let _ = writeln!(table, "{offset:010} {kind} ");
        }
        let info = info.map_or(String::new(), |id| format!(" /Info {id} 0 R"));
        let _ = write!(table, "trailer\n<< /Size {count} /Root 1 0 R{info} >>\nstartxref\n{start}\n%%EOF\n");
        self.raw(table.as_bytes())?;
        self.out.flush().map_err(Error::Sink)?;
        Ok((self.out, self.at))
    }
}

/// Los recursos que nombra el contenido de una hoja: cada nombre lleva el numero de su objeto.
#[derive(Default)]
pub(crate) struct Resources {
    /// `/F{n}`.
    pub fonts: BTreeSet<u32>,
    /// `/X{n}`.
    pub xobjects: BTreeSet<u32>,
    /// `/G{n}`.
    pub states: BTreeSet<u32>,
    /// `/S{n}`.
    pub shadings: BTreeSet<u32>,
}

impl Resources {
    pub fn dictionary(&self) -> String {
        let mut out = String::from("<<");
        let kinds = [("Font", 'F', &self.fonts), ("XObject", 'X', &self.xobjects), ("ExtGState", 'G', &self.states), ("Shading", 'S', &self.shadings)];
        for (key, letter, ids) in kinds {
            let _ = write!(out, " /{key} <<");
            for id in ids {
                let _ = write!(out, " /{letter}{id} {id} 0 R");
            }
            out.push_str(" >>");
        }
        out.push_str(" >>");
        out
    }
}

/// Anade un numero con hasta cuatro decimales; lo que no sea finito es 0.
pub(crate) fn num(out: &mut String, v: f32) {
    let v = if v.is_finite() { v.clamp(-1e7, 1e7) } else { 0.0 };
    if v == v.trunc() {
        let _ = write!(out, "{}", v as i64);
        return;
    }
    let from = out.len();
    let _ = write!(out, "{v:.4}");
    let keep = out[from..].trim_end_matches('0').trim_end_matches('.').len();
    out.truncate(from + keep);
    if &out[from..] == "-0" {
        out.truncate(from);
        out.push('0');
    }
}

/// Numeros separados por espacios, y el operador.
pub(crate) fn op(out: &mut String, numbers: &[f32], name: &str) {
    for &v in numbers {
        num(out, v);
        out.push(' ');
    }
    out.push_str(name);
    out.push('\n');
}

/// Una cadena de texto en UTF-16 con marca, escrita en hexadecimal: no hay nada que escapar.
pub(crate) fn text_string(text: &str) -> String {
    let mut out = String::from("<FEFF");
    for unit in text.encode_utf16() {
        let _ = write!(out, "{unit:04X}");
    }
    out.push('>');
    out
}
