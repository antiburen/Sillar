//! El formato del cable: cabecera de dos palabras (objeto; tamano en la mitad alta y codigo en la baja) y
//! argumentos de 32 bits en el orden de bytes de la maquina. Nada de lo que llega se da por bueno: las
//! longitudes caben en el mensaje, las cadenas traen su NUL y son UTF-8, y no sobra ni un byte.

use crate::Error;

/// Bytes de la cabecera.
pub const HEADER: usize = 8;
/// Lo mas que mide un mensaje: el campo de tamano es de 16 bits y todo va en palabras de 4.
pub const MAX_MESSAGE: usize = 0xFFFC;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub object: u32,
    pub opcode: u16,
    /// Con la cabecera.
    pub size: usize,
}

/// La cabecera al principio de `bytes`; `None` si aun no ha llegado entera.
pub fn header(bytes: &[u8]) -> Result<Option<Header>, Error> {
    let Some((object, rest)) = bytes.split_first_chunk::<4>() else { return Ok(None) };
    let Some((word, _)) = rest.split_first_chunk::<4>() else { return Ok(None) };
    let word = u32::from_ne_bytes(*word);
    let size = (word >> 16) as usize;
    if size < HEADER || !size.is_multiple_of(4) {
        return Err(Error::Protocol("tamano de mensaje imposible"));
    }
    Ok(Some(Header { object: u32::from_ne_bytes(*object), opcode: (word & 0xFFFF) as u16, size }))
}

/// Los argumentos de un mensaje, en orden.
pub struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data }
    }

    pub fn uint(&mut self) -> Result<u32, Error> {
        let (word, rest) = self.data.split_first_chunk::<4>().ok_or(Error::Protocol("mensaje corto"))?;
        self.data = rest;
        Ok(u32::from_ne_bytes(*word))
    }

    pub fn int(&mut self) -> Result<i32, Error> {
        self.uint().map(|v| v as i32)
    }

    /// Coma fija 24.8.
    pub fn fixed(&mut self) -> Result<f64, Error> {
        self.int().map(|v| f64::from(v) / 256.0)
    }

    /// Longitud, bytes y relleno hasta 4.
    pub fn array(&mut self) -> Result<&'a [u8], Error> {
        let len = self.uint()? as usize;
        // Antes de redondear: asi no desborda.
        if len > self.data.len() {
            return Err(Error::Protocol("longitud fuera del mensaje"));
        }
        let padded = len.next_multiple_of(4);
        if padded > self.data.len() {
            return Err(Error::Protocol("relleno fuera del mensaje"));
        }
        let (all, rest) = self.data.split_at(padded);
        self.data = rest;
        Ok(&all[..len])
    }

    /// Una cadena que no puede ser nula: su longitud cuenta el NUL.
    pub fn string(&mut self) -> Result<&'a str, Error> {
        let bytes = self.array()?;
        let Some((&0, text)) = bytes.split_last() else { return Err(Error::Protocol("cadena sin NUL")) };
        if text.contains(&0) {
            return Err(Error::Protocol("cadena con un NUL dentro"));
        }
        std::str::from_utf8(text).map_err(|_| Error::Protocol("cadena que no es UTF-8"))
    }

    /// Una cadena que puede ser nula: entonces su longitud es cero.
    pub fn nullable_string(&mut self) -> Result<Option<&'a str>, Error> {
        if self.data.starts_with(&[0; 4]) {
            return self.array().map(|_| None);
        }
        self.string().map(Some)
    }

    /// Los bytes de una cadena que escribe otra aplicacion (el compositor la reenvia sin mirarla): sin el NUL
    /// final si lo trae, y sin exigir que sea UTF-8.
    pub fn foreign_string(&mut self) -> Result<&'a [u8], Error> {
        let bytes = self.array()?;
        Ok(bytes.strip_suffix(&[0]).unwrap_or(bytes))
    }

    pub fn end(&self) -> Result<(), Error> {
        if self.data.is_empty() { Ok(()) } else { Err(Error::Protocol("sobran bytes en el mensaje")) }
    }
}

/// Un argumento que se escribe.
#[derive(Clone, Copy, Debug)]
pub enum Arg<'a> {
    Uint(u32),
    Int(i32),
    /// Sin NUL dentro (quien llama los quita) y corta.
    Str(&'a str),
    Array(&'a [u8]),
}

/// Anade un mensaje a `out`. `Err` si no cabe en uno.
pub fn write(out: &mut Vec<u8>, object: u32, opcode: u16, args: &[Arg<'_>]) -> Result<(), Error> {
    let start = out.len();
    out.extend_from_slice(&object.to_ne_bytes());
    out.extend_from_slice(&[0; 4]);
    for arg in args {
        match *arg {
            Arg::Uint(v) => out.extend_from_slice(&v.to_ne_bytes()),
            Arg::Int(v) => out.extend_from_slice(&v.to_ne_bytes()),
            Arg::Str(s) => {
                out.extend_from_slice(&(s.len() as u32 + 1).to_ne_bytes());
                out.extend_from_slice(s.as_bytes());
                out.push(0);
            }
            Arg::Array(a) => {
                out.extend_from_slice(&(a.len() as u32).to_ne_bytes());
                out.extend_from_slice(a);
            }
        }
        out.resize(start + (out.len() - start).next_multiple_of(4), 0);
    }
    let size = out.len() - start;
    if size > MAX_MESSAGE {
        out.truncate(start);
        return Err(Error::Protocol("peticion demasiado larga"));
    }
    out[start + 4..start + 8].copy_from_slice(&((size as u32) << 16 | u32::from(opcode)).to_ne_bytes());
    Ok(())
}
