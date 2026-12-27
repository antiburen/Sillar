//! Las imagenes del documento: cada una se escribe una vez aunque salga en muchas hojas.

use crate::Error;
use crate::object::Pdf;
use sillar_gfx::Image;
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::{Arc, Weak};

/// Ancho, alto, suavizado y resumen de los pixeles.
type Key = (u32, u32, bool, u64);

#[derive(Default)]
pub(crate) struct Images {
    written: BTreeMap<Key, Vec<(Arc<Image>, u32)>>,
    /// El objeto de cada imagen ya dibujada, por su direccion y suavizado: resumir y comparar los
    /// pixeles es solo para la primera vez. La referencia debil impide que la direccion pase a
    /// otra imagen sin retener los pixeles.
    seen: BTreeMap<(usize, bool), (Weak<Image>, u32)>,
    /// Imagenes resumidas, para medir el trabajo en las pruebas.
    #[cfg(test)]
    digests: usize,
    /// Los JPEG de los que salieron algunas, por la direccion de la imagen.
    originals: BTreeMap<usize, (Arc<Image>, Arc<[u8]>)>,
    /// Bytes de pixeles escritos, y cuantos caben.
    pub used: u64,
    pub max: u64,
}

/// Resumen FNV-1a: solo para buscar, la igualdad se comprueba despues.
fn digest(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3))
}

impl Images {
    pub fn new(max: u64) -> Self {
        Images { max, ..Default::default() }
    }

    pub fn original(&mut self, image: &Arc<Image>, jpeg: Arc<[u8]>) {
        self.originals.insert(Arc::as_ptr(image) as usize, (image.clone(), jpeg));
    }

    /// El objeto de `image`, escribiendolo si es la primera vez.
    pub fn add<W: Write>(&mut self, pdf: &mut Pdf<W>, image: &Arc<Image>, smooth: bool) -> Result<u32, Error> {
        let address = (Arc::as_ptr(image) as usize, smooth);
        if let Some(&(_, id)) = self.seen.get(&address) {
            return Ok(id);
        }
        #[cfg(test)]
        {
            self.digests += 1;
        }
        let key = (image.width, image.height, smooth, digest(&image.data));
        if let Some(&(_, id)) = self.written.get(&key).and_then(|v| v.iter().find(|(i, _)| i.data == image.data)) {
            self.seen.insert(address, (Arc::downgrade(image), id));
            return Ok(id);
        }
        self.used += image.data.len() as u64;
        if self.used > self.max {
            return Err(Error::TooLarge);
        }
        let id = pdf.id();
        let head = format!(
            "/Type /XObject /Subtype /Image /Width {} /Height {} /BitsPerComponent 8{}",
            image.width,
            image.height,
            if smooth { " /Interpolate true" } else { "" }
        );
        let pixels = image.data.as_chunks::<4>().0;
        let opaque = pixels.iter().all(|p| p[3] == 255);
        let original = self.originals.get(&(Arc::as_ptr(image) as usize)).and_then(|(_, jpeg)| crate::jpeg::clean(jpeg));
        match original.filter(|o| opaque && (o.1, o.2) == (image.width, image.height)) {
            Some((bytes, _, _, components)) => {
                let space = if components == 1 { "/DeviceGray" } else { "/DeviceRGB" };
                pdf.packed(id, &format!("{head} /ColorSpace {space} /Filter /DCTDecode"), &bytes)?;
            }
            None => {
                // Los pixeles vienen multiplicados por su alfa, y en PDF van sin multiplicar.
                let plain = |c: u8, a: u8| if a == 0 { 0 } else { ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8 };
                let mut color = Vec::with_capacity(pixels.len() * 3);
                let mut alpha = Vec::with_capacity(if opaque { 0 } else { pixels.len() });
                for p in pixels {
                    color.extend_from_slice(&[plain(p[2], p[3]), plain(p[1], p[3]), plain(p[0], p[3])]);
                    if !opaque {
                        alpha.push(p[3]);
                    }
                }
                let mut mask = String::new();
                if !opaque {
                    let soft = pdf.id();
                    pdf.stream(soft, &format!("{head} /ColorSpace /DeviceGray"), &alpha)?;
                    mask = format!(" /SMask {soft} 0 R");
                }
                pdf.stream(id, &format!("{head} /ColorSpace /DeviceRGB{mask}"), &color)?;
            }
        }
        self.written.entry(key).or_default().push((image.clone(), id));
        self.seen.insert(address, (Arc::downgrade(image), id));
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_drawn_many_times_is_read_once() {
        let mut pdf = Pdf::new(Vec::new(), 1 << 20).unwrap();
        let mut images = Images::new(1 << 20);
        let image = || Image::new(16, 16, vec![255; 1024]).unwrap();
        let first = image();
        let id = images.add(&mut pdf, &first, true).unwrap();
        for _ in 0..5000 {
            assert_eq!(images.add(&mut pdf, &first, true).unwrap(), id);
        }
        assert_eq!(images.digests, 1);
        // Otra con los mismos pixeles se lee una vez y es el mismo objeto, aunque la anterior ya
        // no exista: nada toma su direccion.
        for copy in [image(), image()] {
            assert_eq!(images.add(&mut pdf, &copy, true).unwrap(), id);
            assert_eq!(images.add(&mut pdf, &copy, true).unwrap(), id);
        }
        assert_eq!(images.digests, 3);
        assert_eq!(images.used, 1024);
    }
}
