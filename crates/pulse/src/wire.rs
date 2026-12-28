//! Paquetes y campos con etiqueta del protocolo. Cada paquete lleva delante cinco enteros de 32 bits
//! en orden de red (largo, canal, posicion alta, posicion baja y marcas); los de control van por el
//! canal [`CONTROL`] y su cuerpo es una lista de campos, cada uno con su letra de tipo.

use crate::Error;

/// Bytes de la cabecera de un paquete.
pub(crate) const DESCRIPTOR: usize = 20;
/// Canal de los paquetes de control; los demas llevan muestras del flujo de ese numero.
pub(crate) const CONTROL: u32 = u32::MAX;

/// Cabecera de un paquete de `len` bytes.
pub(crate) fn descriptor(len: usize, channel: u32) -> [u8; DESCRIPTOR] {
    let mut d = [0; DESCRIPTOR];
    d[..4].copy_from_slice(&u32::try_from(len).unwrap_or(u32::MAX).to_be_bytes());
    d[4..8].copy_from_slice(&channel.to_be_bytes());
    d
}

/// El cuerpo de un paquete de control que se esta escribiendo.
#[derive(Default)]
pub(crate) struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u32(&mut self, v: u32) {
        self.0.push(b'L');
        self.0.extend_from_slice(&v.to_be_bytes());
    }

    /// Una cadena; sus ceros se quitan, que la cortarian.
    pub fn string(&mut self, v: &str) {
        self.0.push(b't');
        self.0.extend(v.bytes().filter(|&b| b != 0));
        self.0.push(0);
    }

    pub fn null_string(&mut self) {
        self.0.push(b'N');
    }

    pub fn boolean(&mut self, v: bool) {
        self.0.push(if v { b'1' } else { b'0' });
    }

    pub fn arbitrary(&mut self, v: &[u8]) {
        self.0.push(b'x');
        self.0.extend_from_slice(&u32::try_from(v.len()).unwrap_or(u32::MAX).to_be_bytes());
        self.0.extend_from_slice(v);
    }

    pub fn sample_spec(&mut self, format: u8, channels: u8, rate: u32) {
        self.0.extend_from_slice(&[b'a', format, channels]);
        self.0.extend_from_slice(&rate.to_be_bytes());
    }

    pub fn channel_map(&mut self, positions: &[u8]) {
        self.0.extend_from_slice(&[b'm', positions.len() as u8]);
        self.0.extend_from_slice(positions);
    }

    pub fn volume(&mut self, channels: u8, value: u32) {
        self.0.extend_from_slice(&[b'v', channels]);
        for _ in 0..channels {
            self.0.extend_from_slice(&value.to_be_bytes());
        }
    }

    pub fn timeval(&mut self, seconds: u32, micros: u32) {
        self.0.push(b'T');
        self.0.extend_from_slice(&seconds.to_be_bytes());
        self.0.extend_from_slice(&micros.to_be_bytes());
    }

    /// Una lista de propiedades de texto.
    pub fn properties(&mut self, list: &[(&str, &str)]) {
        self.0.push(b'P');
        for (key, value) in list {
            // El valor va con su cero final, contado.
            let mut bytes: Vec<u8> = value.bytes().filter(|&b| b != 0).collect();
            bytes.push(0);
            self.string(key);
            self.u32(bytes.len() as u32);
            self.arbitrary(&bytes);
        }
        self.null_string();
    }
}

/// Lee los campos de un paquete de control. Todo es dato ajeno.
pub(crate) struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (head, rest) = self.0.split_at_checked(n).ok_or(Error::Malformed("paquete corto"))?;
        self.0 = rest;
        Ok(head)
    }

    fn tag(&mut self, expected: u8) -> Result<(), Error> {
        if self.take(1)?[0] != expected {
            return Err(Error::Malformed("campo de otro tipo"));
        }
        Ok(())
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut a = [0; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        self.tag(b'L')?;
        Ok(u32::from_be_bytes(self.array()?))
    }

    pub fn usec(&mut self) -> Result<u64, Error> {
        self.tag(b'U')?;
        Ok(u64::from_be_bytes(self.array()?))
    }

    pub fn s64(&mut self) -> Result<i64, Error> {
        self.tag(b'r')?;
        Ok(i64::from_be_bytes(self.array()?))
    }

    pub fn boolean(&mut self) -> Result<bool, Error> {
        match self.take(1)?[0] {
            b'1' => Ok(true),
            b'0' => Ok(false),
            _ => Err(Error::Malformed("campo de otro tipo")),
        }
    }

    pub fn timeval(&mut self) -> Result<(u32, u32), Error> {
        self.tag(b'T')?;
        Ok((u32::from_be_bytes(self.array()?), u32::from_be_bytes(self.array()?)))
    }
}
