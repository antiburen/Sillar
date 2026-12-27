//! `VideoFrame` y el lienzo: crearlo de una imagen (`new VideoFrame(canvas)`) y dibujarlo
//! (`drawImage`, `createImageBitmap`, `createPattern`, `texImage2D`).
//!
//! Un fotograma nunca esta contaminado: de una fuente que la pagina no puede leer no se crea. Lo que
//! sale del lienzo se guarda tal cual y se lee como `getImageData`, con la misma perturbacion.

use crate::color::{ColorSpace, to_rgba};
use crate::frame::{Data, Frame, Init, Pixels};
use crate::layout::Rect;
use crate::memory::{Account, MAX_BUFFER};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::Bitmap;
use sillar_webapi_core::canvas::{Source, image_source};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use std::sync::Arc;

/// `new VideoFrame(image, init)`.
pub(crate) fn from_image(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let what = "construct 'VideoFrame'";
    let source = call.arg(0);
    if !source.is_object() {
        return Err(
            cx.type_error(rt, "Failed to construct 'VideoFrame': The provided value is not of type '(CanvasImageSource or ArrayBuffer or ArrayBufferView)'.")
        );
    }
    // Las opciones primero: sus getters pueden cambiar la fuente, y el origen se decide con los
    // pixeles que de verdad se toman.
    let init = Init::read(cx, rt, call.arg(1))?;
    let (map, clean) = match image_source(cx, rt, source, what)? {
        Source::Image(map, clean) => (map, clean),
        Source::Tainted => return Err(tainted(cx, rt)),
        Source::NotReady => {
            return Err(dom_err(cx, rt, "InvalidStateError", "Failed to construct 'VideoFrame': The image source is not usable yet."));
        }
    };
    if !clean {
        return Err(tainted(cx, rt));
    }
    let video = cx.node_of(rt, source).filter(|n| cx.doc().element(*n).is_some_and(|e| e.is_html("video")));
    let media = video.and_then(|n| cx.with_host(|h, d| h.media_state(d, n)));
    let timestamp = match (init.timestamp(), &media) {
        (Some(t), _) => t,
        (None, Some(m)) => (m.current_time * 1_000_000.0) as i64,
        (None, None) => return Err(cx.type_error(rt, "Failed to construct 'VideoFrame': VideoFrameInit.timestamp is required for this image source.")),
    };
    let display = media.filter(|m| m.width > 0 && m.height > 0).map_or((map.width, map.height), |m| (m.width, m.height));
    if map.data.len() > MAX_BUFFER {
        return Err(cx.type_error(rt, &format!("Failed to construct 'VideoFrame': Coded size {} x {} exceeds implementation limit.", map.width, map.height)));
    }
    // Los bytes cuentan mientras alguien los tenga: el fotograma, sus clones, un mensaje en camino o
    // el `ImageBitmap` que se haga de el.
    let account = Account::of(cx);
    account.hold(cx, rt, &map.data)?;
    let charge = account.charge(cx, rt, 0)?;
    let visible = Rect { x: 0, y: 0, w: map.width, h: map.height };
    let px = Pixels::canvas(map, charge);
    let format = px.format;
    let frame = Frame {
        pixels: Some(Arc::new(px)),
        format,
        visible,
        display,
        rotation: 0,
        flip: false,
        timestamp,
        duration: None,
        color: ColorSpace::default_for(format),
        drawn: None,
    };
    let frame = init.apply(cx, rt, frame)?;
    cx.new_obj_for(rt, call, cx.c().get("VideoFrame"), ObjData::area_new(frame))
}

fn tainted(cx: &Cx, rt: &mut Runtime) -> Value {
    dom_err(cx, rt, "SecurityError", "Failed to construct 'VideoFrame': VideoFrames can't be created from tainted sources.")
}

/// La imagen de `v` si es un `VideoFrame`, para quien dibuja una fuente de imagen: la de su
/// rectangulo visible, girada y del tamano de presentacion.
#[doc(hidden)] // interno de sillar-webapi
pub fn image_of(cx: &Cx, rt: &mut Runtime, v: Value, what: &str) -> Res<Option<Source>> {
    let Some(f) = crate::peek::<Frame>(cx, rt, v) else { return Ok(None) };
    let Some(px) = f.pixels.clone() else {
        return Err(dom_err(cx, rt, "InvalidStateError", &format!("{}The image source is detached or closed.", sillar_webapi_core::canvas::failed(what))));
    };
    if let Some(map) = &f.drawn {
        return Ok(Some(Source::Image(map.clone(), true)));
    }
    let as_drawn = f.visible == Rect { x: 0, y: 0, w: px.width, h: px.height } && f.display == (px.width, px.height) && f.rotation == 0 && !f.flip;
    let map = match &px.data {
        // Entero y tal cual: los mismos pixeles que el lienzo del que salio, sin copiarlos.
        Data::Canvas(map) if as_drawn && f.format.has_alpha() => map.clone(),
        _ => {
            let size = u64::from(f.display.0).saturating_mul(u64::from(f.display.1)).saturating_mul(4);
            let area = u64::from(f.visible.w) * u64::from(f.visible.h) * 4;
            let built = (size.max(area) <= MAX_BUFFER as u64).then(|| render(&f, &px)).flatten();
            let Some(map) = built else {
                return Err(dom_err(cx, rt, "InvalidStateError", &format!("{}The VideoFrame is too large to draw.", sillar_webapi_core::canvas::failed(what))));
            };
            Account::of(cx).hold(cx, rt, &map.data)?;
            map
        }
    };
    let kept = map.clone();
    crate::update::<Frame>(cx, rt, v, |f| f.drawn = Some(kept));
    Ok(Some(Source::Image(map, true)))
}

/// Lo visible de `f` como lo guarda el lienzo, girado, reflejado y escalado.
fn render(f: &Frame, px: &Pixels) -> Option<Bitmap> {
    let r = f.visible;
    let rgba = match &px.data {
        Data::Packed(data) => to_rgba(f.format_of(px), px.width, px.height, data, r, &f.color),
        Data::Canvas(map) => {
            let mut rgba = map.read_rgba(r.x as i32, r.y as i32, r.w, r.h);
            if !f.format.has_alpha() {
                rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
            }
            rgba
        }
    };
    let flat = Bitmap::from_rgba(r.w, r.h, &rgba)?;
    let turned = orient(flat, f.rotation, f.flip)?;
    if (turned.width, turned.height) == f.display {
        return Some(turned);
    }
    scale(&turned, f.display.0, f.display.1)
}

/// Gira `map` en el sentido de las agujas `rotation` grados (multiplo de 90) y despues lo refleja en
/// horizontal si `flip`.
fn orient(map: Bitmap, rotation: u16, flip: bool) -> Option<Bitmap> {
    if rotation == 0 && !flip {
        return Some(map);
    }
    let (w, h) = (map.width as usize, map.height as usize);
    let (dw, dh) = if rotation % 180 == 90 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        for x in 0..dw {
            let rx = if flip { dw - 1 - x } else { x };
            let (sx, sy) = match rotation {
                90 => (y, h - 1 - rx),
                180 => (w - 1 - rx, h - 1 - y),
                270 => (w - 1 - y, rx),
                _ => (rx, y),
            };
            let (s, d) = ((sy * w + sx) * 4, (y * dw + x) * 4);
            out[d..d + 4].copy_from_slice(&map.data[s..s + 4]);
        }
    }
    Bitmap::new(dw as u32, dh as u32, out.into())
}

/// Escalado bilineal, sobre pixeles premultiplicados.
fn scale(map: &Bitmap, dw: u32, dh: u32) -> Option<Bitmap> {
    let (w, h) = (map.width as usize, map.height as usize);
    // Coordenada de origen en coma fija de 8 bits, con los centros de los pixeles alineados.
    let at = |i: usize, src: usize, dst: u32| {
        let c = ((2 * i as i64 + 1) * src as i64 * 128 / i64::from(dst.max(1)) - 128).clamp(0, (src as i64 - 1) * 256);
        let low = (c >> 8) as usize;
        (low, (low + 1).min(src - 1), (c & 255) as u32)
    };
    let mut out = Vec::with_capacity(dw as usize * dh as usize * 4);
    for y in 0..dh as usize {
        let (y0, y1, fy) = at(y, h, dh);
        for x in 0..dw as usize {
            let (x0, x1, fx) = at(x, w, dw);
            for c in 0..4 {
                let p = |x: usize, y: usize| u32::from(map.data[(y * w + x) * 4 + c]);
                let top = p(x0, y0) * (256 - fx) + p(x1, y0) * fx;
                let bottom = p(x0, y1) * (256 - fx) + p(x1, y1) * fx;
                out.push(((top * (256 - fy) + bottom * fy + 32768) >> 16) as u8);
            }
        }
    }
    Bitmap::new(dw, dh, out.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un mapa de 3x2 con los numeros 0..6 en el primer canal.
    fn map() -> Bitmap {
        let px: Vec<u8> = (0..6).flat_map(|i| [i, 0, 0, 255]).collect();
        Bitmap::new(3, 2, px.into()).expect("mapa")
    }

    fn first(m: &Bitmap) -> (u32, u32, Vec<u8>) {
        (m.width, m.height, m.data.as_chunks::<4>().0.iter().map(|p| p[0]).collect())
    }

    #[test]
    fn rotation_then_flip() {
        let o = |r, f| first(&orient(map(), r, f).expect("girado"));
        assert_eq!(o(90, false), (2, 3, vec![3, 0, 4, 1, 5, 2]));
        assert_eq!(o(180, false), (3, 2, vec![5, 4, 3, 2, 1, 0]));
        assert_eq!(o(270, false), (2, 3, vec![2, 5, 1, 4, 0, 3]));
        assert_eq!(o(0, true), (3, 2, vec![2, 1, 0, 5, 4, 3]));
        assert_eq!(o(90, true), (2, 3, vec![0, 3, 1, 4, 2, 5]));
    }

    #[test]
    fn scaling_keeps_flat_colors() {
        let flat = Bitmap::new(2, 2, [9u8, 8, 7, 255].repeat(4).into()).expect("mapa");
        let big = scale(&flat, 5, 3).expect("escalado");
        assert_eq!((big.width, big.height), (5, 3));
        assert!(big.data.as_chunks::<4>().0.iter().all(|p| *p == [9, 8, 7, 255]));
    }
}
