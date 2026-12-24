//! Las imagenes del documento: cada una se escribe una vez aunque salga en muchas hojas.

use crate::Error;
use crate::object::Pdf;
use rsm_gfx::Image;
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;

/// Ancho, alto, suavizado y resumen de los pixeles.
type Key = (u32, u32, bool, u64);

#[derive(Default)]
pub(crate) struct Images {
    written: BTreeMap<Key, Vec<(Arc<Image>, u32)>>,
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
        let key = (image.width, image.height, smooth, digest(&image.data));
        if let Some((_, id)) = self.written.get(&key).and_then(|v| v.iter().find(|(i, _)| i.data == image.data)) {
            return Ok(*id);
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
        Ok(id)
    }
}
