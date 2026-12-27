//! `VideoFrame`: una referencia a unos pixeles que no cambian, con su rectangulo visible, su
//! tamano de presentacion, su marca de tiempo, su color, su giro y su espejo.

use crate::color::{ColorSpace, order_channels, srgb_to_p3, to_rgba, yuv_into};
use crate::layout::{Format, Kind, Layout, PlaneLayout, Rect, compute, copy_planes};
use crate::memory::{Account, Charge, MAX_BUFFER};
use crate::{MAX_SAFE, detach, dictionary, enforce, missing, needs_argument, transfer_list};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::Bitmap;
use sillar_webapi_core::bind::*;
use sillar_webapi_core::canvas::noise_key;
use sillar_webapi_core::canvas_style::perturb;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use std::rc::Rc;
use std::sync::Arc;

/// Lado mayor de un fotograma (Chrome admite 16384 y rechaza 32768).
pub const MAX_SIDE: u32 = 16384;

/// Donde estan los pixeles.
pub enum Data {
    /// Planos sin huecos del tamano codificado, puestos por la pagina en un bufer.
    Packed(Vec<u8>),
    /// Los de un lienzo, una imagen, un `ImageBitmap` o un video, como los guarda el lienzo (BGRA
    /// premultiplicado), sin copiarlos. Leerlos lleva la perturbacion de huella de `getImageData`.
    Canvas(Bitmap),
}

/// Los pixeles de un fotograma. Se cuentan mientras alguien los tenga.
pub struct Pixels {
    pub format: &'static Format,
    pub width: u32,
    pub height: u32,
    pub data: Data,
    _charge: Charge,
}

impl Pixels {
    pub fn canvas(map: Bitmap, charge: Charge) -> Pixels {
        let format = Format::by_name("BGRA").unwrap_or(&crate::layout::FORMATS[0]);
        Pixels { format, width: map.width, height: map.height, data: Data::Canvas(map), _charge: charge }
    }
}

#[derive(Clone)]
pub struct Frame {
    /// Lo que dibuja el lienzo de este fotograma, una vez hecho. Se suelta antes que `pixels`, cuyo
    /// cargo repasa al soltarse lo que ya no tiene nadie.
    pub drawn: Option<Bitmap>,
    /// `None` tras `close()`.
    pub pixels: Option<Arc<Pixels>>,
    /// El formato que ve el script: el de los pixeles, o sin alfa.
    pub format: &'static Format,
    pub visible: Rect,
    pub display: (u32, u32),
    pub rotation: u16,
    pub flip: bool,
    pub timestamp: i64,
    pub duration: Option<u64>,
    pub color: ColorSpace,
}

/// `[EnforceRange] unsigned long` de un miembro opcional.
fn u32_member(cx: &Cx, rt: &mut Runtime, dict: Value, name: &str, what: &str) -> Res<Option<u32>> {
    match dict_get(cx, rt, dict, name)? {
        v if v.is_undefined() => Ok(None),
        v => Ok(Some(enforce(cx, rt, v, 0.0, f64::from(u32::MAX), what, name)? as u32)),
    }
}

/// `DOMRectInit` como rectangulo entero: sus miembros faltan como 0.
fn rect_init(cx: &Cx, rt: &mut Runtime, v: Value, what: &str) -> Res<Option<Rect>> {
    if v.is_undefined() {
        return Ok(None);
    }
    let v = dictionary(cx, rt, v, what, "DOMRectInit")?;
    let mut n = [0u32; 4];
    for (i, name) in [(3, "height"), (2, "width"), (0, "x"), (1, "y")] {
        let x = dict_get(cx, rt, v, name)?;
        if x.is_undefined() {
            continue;
        }
        let x = to_num(cx, rt, x)?;
        if !x.is_finite() || x < 0.0 || x > f64::from(u32::MAX) {
            return Err(cx.type_error(rt, &format!("Failed to {what}: Invalid rect. {name} is out of range.")));
        }
        n[i] = x as u32;
    }
    Ok(Some(Rect { x: n[0], y: n[1], w: n[2], h: n[3] }))
}

/// Comprueba que `r` cabe en `w`x`h` y esta alineado con los planos de `f`.
fn check_rect(cx: &Cx, rt: &mut Runtime, r: Rect, f: &Format, (w, h): (u32, u32), what: &str, name: &str) -> Res<()> {
    let bad = |m: String| format!("Failed to {what}: Invalid {name}. {m}");
    for (side, size) in [("width", r.w), ("height", r.h)] {
        if size == 0 {
            return Err(cx.type_error(rt, &bad(format!("{side} must be nonzero."))));
        }
    }
    for (edge, start, size, limit, coded) in [("right", r.x, r.w, w, "codedWidth"), ("bottom", r.y, r.h, h, "codedHeight")] {
        let end = u64::from(start) + u64::from(size);
        if end > u64::from(limit) {
            return Err(cx.type_error(rt, &bad(format!("{edge} {end} exceeds {coded} {limit}."))));
        }
    }
    r.aligned(f).map_err(|m| cx.type_error(rt, &bad(m)))
}

/// `sequence<PlaneLayout>`.
fn layout_member(cx: &Cx, rt: &mut Runtime, dict: Value, what: &str) -> Res<Option<Vec<PlaneLayout>>> {
    let v = dict_get(cx, rt, dict, "layout")?;
    if v.is_undefined() {
        return Ok(None);
    }
    let list = list_from(cx, rt, v, 8)?;
    let list = array(rt, &list)?;
    let list = rt.root(list);
    let mut out = Vec::new();
    for i in 0..8 {
        let at = list.get(rt);
        let item = rt.get_index(at, i).map_err(|e| cx.jerr(e))?;
        if item.is_undefined() {
            break;
        }
        let item = dictionary(cx, rt, item, what, "PlaneLayout")?;
        let item = rt.root(item);
        let mut n = [0; 2];
        for (k, name) in ["offset", "stride"].into_iter().enumerate() {
            let d = item.get(rt);
            let Some(x) = u32_member(cx, rt, d, name, what)? else { return Err(missing(cx, rt, what, "PlaneLayout", name)) };
            n[k] = x;
        }
        out.push(PlaneLayout { offset: n[0], stride: n[1] });
    }
    Ok(Some(out))
}

/// Grados de un giro: al multiplo de 90 mas cercano, de 0 a 270.
fn quarter(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<u16> {
    let deg = to_num(cx, rt, v)?;
    if !deg.is_finite() {
        return Err(cx.type_error(rt, "Failed to construct 'VideoFrame': Failed to read the 'rotation' property: The provided double value is non-finite."));
    }
    Ok(quarter_of(deg))
}

/// Al multiplo de 90 mas cercano (finito); a igual distancia, al mayor.
#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn quarter_of(deg: f64) -> u16 {
    (((deg.rem_euclid(360.0) / 90.0 + 0.5).floor() % 4.0) as u16) * 90
}

/// Un fotograma que acaba de dar un decodificador de video.
#[doc(hidden)] // interno de sillar-webapi-decoders
pub struct Decoded {
    /// Tamano codificado, con los planos NV12 sin huecos en `data` (contada en `charge`).
    pub size: (u32, u32),
    pub data: Vec<u8>,
    pub charge: Charge,
    pub visible: Rect,
    pub display: (u32, u32),
    pub rotation: u16,
    pub flip: bool,
    pub timestamp: i64,
    pub duration: Option<u64>,
    pub color: ColorSpace,
}

#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn decoded(d: Decoded) -> Frame {
    let format = Format::by_name("NV12").unwrap_or(&crate::layout::FORMATS[0]);
    let pixels = Pixels { format, width: d.size.0, height: d.size.1, data: Data::Packed(d.data), _charge: d.charge };
    Frame {
        drawn: None,
        pixels: Some(Arc::new(pixels)),
        format,
        visible: d.visible,
        display: d.display,
        rotation: d.rotation,
        flip: d.flip,
        timestamp: d.timestamp,
        duration: d.duration,
        color: d.color,
    }
}

/// Lo que comparten los dos diccionarios del constructor.
struct Shown {
    display: Option<(u32, u32)>,
    duration: Option<u64>,
    flip: bool,
    rotation: u16,
    timestamp: Option<i64>,
}

fn display_pair(cx: &Cx, rt: &mut Runtime, h: Option<u32>, w: Option<u32>, what: &str) -> Res<Option<(u32, u32)>> {
    match (w, h) {
        (None, None) => Ok(None),
        (Some(w), Some(h)) if w > 0 && h > 0 => Ok(Some((w, h))),
        (Some(_), Some(_)) => Err(cx.type_error(rt, &format!("Failed to {what}: displayWidth and displayHeight must be nonzero."))),
        (w, _) => {
            let (a, b) = if w.is_some() { ("displayWidth", "displayHeight") } else { ("displayHeight", "displayWidth") };
            Err(cx.type_error(rt, &format!("Failed to {what}: {a} specified without {b}.")))
        }
    }
}

fn too_large(cx: &Cx, rt: &mut Runtime, w: u32, h: u32) -> Value {
    cx.type_error(rt, &format!("Failed to construct 'VideoFrame': Coded size {w} x {h} exceeds implementation limit."))
}

/// `new VideoFrame(data, VideoFrameBufferInit)`: los miembros se leen en orden alfabetico.
fn from_buffer(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let what = "construct 'VideoFrame'";
    let dict = "VideoFrameBufferInit";
    let init = dictionary(cx, rt, call.arg(1), what, dict)?;
    let required = |cx: &Cx, rt: &mut Runtime, name: &str| match u32_member(cx, rt, init, name, what)? {
        Some(n) => Ok(n),
        None => Err(missing(cx, rt, what, dict, name)),
    };
    let coded_h = required(cx, rt, "codedHeight")?;
    let coded_w = required(cx, rt, "codedWidth")?;
    let color = match dict_get(cx, rt, init, "colorSpace")? {
        v if v.is_undefined() || v.is_null() => None,
        v => {
            let v = dictionary(cx, rt, v, what, "VideoColorSpaceInit")?;
            Some(ColorSpace::read(cx, rt, v, what)?)
        }
    };
    let dh = u32_member(cx, rt, init, "displayHeight", what)?;
    let dw = u32_member(cx, rt, init, "displayWidth", what)?;
    let duration = match dict_get(cx, rt, init, "duration")? {
        v if v.is_undefined() => None,
        v => Some(enforce(cx, rt, v, 0.0, MAX_SAFE, what, "duration")? as u64),
    };
    let flip = dict_bool(cx, rt, init, "flip", false)?;
    let format = match dict_get(cx, rt, init, "format")? {
        v if v.is_undefined() => return Err(missing(cx, rt, what, dict, "format")),
        v => {
            let names: Vec<&'static str> = crate::layout::FORMATS.iter().map(|f| f.name).collect();
            let name = crate::choice(cx, rt, v, &names, what, "VideoPixelFormat")?;
            Format::by_name(name).unwrap_or(&crate::layout::FORMATS[0])
        }
    };
    let given = layout_member(cx, rt, init, what)?;
    let rotation = match dict_get(cx, rt, init, "rotation")? {
        v if v.is_undefined() => 0,
        v => quarter(cx, rt, v)?,
    };
    let timestamp = match dict_get(cx, rt, init, "timestamp")? {
        v if v.is_undefined() => return Err(missing(cx, rt, what, dict, "timestamp")),
        v => enforce(cx, rt, v, -MAX_SAFE, MAX_SAFE, what, "timestamp")? as i64,
    };
    let transfer = transfer_list(cx, rt, init, what)?;
    let visible = dict_get(cx, rt, init, "visibleRect")?;
    let visible = rect_init(cx, rt, visible, what)?;

    for (n, name) in [(coded_w, "codedWidth"), (coded_h, "codedHeight")] {
        if n == 0 {
            return Err(cx.type_error(rt, &format!("Failed to {what}: {name} must be nonzero.")));
        }
    }
    if coded_w > MAX_SIDE || coded_h > MAX_SIDE {
        return Err(too_large(cx, rt, coded_w, coded_h));
    }
    let display = display_pair(cx, rt, dh, dw, what)?;
    let visible = match visible {
        Some(r) => {
            check_rect(cx, rt, r, format, (coded_w, coded_h), what, "visibleRect")?;
            r
        }
        None => Rect { x: 0, y: 0, w: coded_w, h: coded_h },
    };
    // El bufer describe el fotograma codificado entero; `visibleRect` elige dentro de el.
    let coded = Rect { x: 0, y: 0, w: coded_w, h: coded_h };
    let source = compute(format, coded, given.as_deref()).map_err(|m| cx.type_error(rt, &format!("Failed to {what}: {m}")))?;
    // El fotograma guarda solo lo visible, con el tamano codificado alineado a sus muestras.
    let (ax, ay) = format.alignment();
    let (w, h) = (visible.w.div_ceil(ax) * ax, visible.h.div_ceil(ay) * ay);
    let Some(size) = format.packed_size(w, h).filter(|n| *n <= MAX_BUFFER) else { return Err(too_large(cx, rt, coded_w, coded_h)) };
    let data = call.arg(0);
    let Some(have) = rt.allow_shared_bytes(data).map(|b| b.len()).or_else(|| crate::is_buffer(rt, data).then_some(0)) else {
        return Err(cx.type_error(
            rt,
            "Failed to construct 'VideoFrame': The provided value is not of type '([AllowShared] ArrayBuffer or [AllowShared] ArrayBufferView)'.",
        ));
    };
    if have < source.size {
        return Err(cx.type_error(rt, "Failed to construct 'VideoFrame': data is not large enough."));
    }
    let charge = Account::of(cx).charge(cx, rt, size)?;
    let mut packed = vec![0u8; size];
    let target = compute(format, Rect { x: 0, y: 0, w: visible.w, h: visible.h }, None).map_err(|m| cx.type_error(rt, &m))?;
    if let Some(bytes) = rt.allow_shared_bytes(data) {
        unpack(format, (w, h), &source, (visible.x, visible.y), &target, &bytes, &mut packed);
    }
    let turned = rotation % 180 == 90;
    let natural = if turned { (visible.h, visible.w) } else { (visible.w, visible.h) };
    let frame = Frame {
        pixels: Some(Arc::new(Pixels { format, width: w, height: h, data: Data::Packed(packed), _charge: charge })),
        format,
        visible: Rect { x: 0, y: 0, w: visible.w, h: visible.h },
        display: display.unwrap_or(natural),
        rotation,
        flip,
        timestamp,
        duration,
        color: color.unwrap_or_else(|| ColorSpace::default_for(format)),
        drawn: None,
    };
    let o = cx.new_obj_for(rt, call, cx.c().get("VideoFrame"), ObjData::area_new(frame))?;
    detach(rt, transfer);
    Ok(o)
}

/// Pasa lo visible (desde `at`) de un bufer de la pagina (`from`) a planos sin huecos de `size`.
fn unpack(format: &Format, size: (u32, u32), from: &Layout, at: (u32, u32), to: &Layout, src: &[u8], dst: &mut [u8]) {
    let mut base = 0usize;
    for ((p, a), b) in format.planes.iter().zip(&from.planes).zip(&to.planes) {
        let stride = size.0.div_ceil(p.sub_x) as usize * p.bytes as usize;
        let (top, left) = ((at.1 / p.sub_y) as usize, (at.0 / p.sub_x) as usize * p.bytes as usize);
        for row in 0..b.rows as usize {
            let s = a.at.offset as usize + (top + row) * a.at.stride as usize + left;
            let d = base + row * stride;
            let n = b.row_bytes as usize;
            if let (Some(s), Some(d)) = (src.get(s..s + n), dst.get_mut(d..d + n)) {
                d.copy_from_slice(s);
            }
        }
        base += stride * size.1.div_ceil(p.sub_y) as usize;
    }
}

/// `VideoFrameInit`, el segundo argumento cuando el primero es una imagen u otro fotograma.
pub struct Init {
    discard: bool,
    shown: Shown,
    visible: Option<Rect>,
}

impl Init {
    pub fn read(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Init> {
        let what = "construct 'VideoFrame'";
        let init = dictionary(cx, rt, v, what, "VideoFrameInit")?;
        let discard = match dict_get(cx, rt, init, "alpha")? {
            v if v.is_undefined() => false,
            v => crate::choice(cx, rt, v, &["discard", "keep"], what, "AlphaOption")? == "discard",
        };
        let dh = u32_member(cx, rt, init, "displayHeight", what)?;
        let dw = u32_member(cx, rt, init, "displayWidth", what)?;
        let duration = match dict_get(cx, rt, init, "duration")? {
            v if v.is_undefined() => None,
            v => Some(enforce(cx, rt, v, 0.0, MAX_SAFE, what, "duration")? as u64),
        };
        let flip = dict_bool(cx, rt, init, "flip", false)?;
        let rotation = match dict_get(cx, rt, init, "rotation")? {
            v if v.is_undefined() => 0,
            v => quarter(cx, rt, v)?,
        };
        let timestamp = match dict_get(cx, rt, init, "timestamp")? {
            v if v.is_undefined() => None,
            v => Some(enforce(cx, rt, v, -MAX_SAFE, MAX_SAFE, what, "timestamp")? as i64),
        };
        let visible = dict_get(cx, rt, init, "visibleRect")?;
        let visible = rect_init(cx, rt, visible, what)?;
        let shown = Shown { display: display_pair(cx, rt, dh, dw, what)?, duration, flip, rotation, timestamp };
        Ok(Init { discard, shown, visible })
    }

    pub fn timestamp(&self) -> Option<i64> {
        self.shown.timestamp
    }

    /// El fotograma que sale de `source` (abierto) con estas opciones.
    pub fn apply(&self, cx: &Cx, rt: &mut Runtime, source: Frame) -> Res<Frame> {
        let what = "construct 'VideoFrame'";
        let Some(px) = &source.pixels else { return Err(closed(cx, rt)) };
        let visible = match self.visible {
            Some(r) => {
                check_rect(cx, rt, r, px.format, (px.width, px.height), what, "visibleRect")?;
                r
            }
            None => source.visible,
        };
        let shown = &self.shown;
        // Girar lo que ya esta reflejado es girar al reves y despues reflejar.
        let turn = if source.flip { 360 - shown.rotation } else { shown.rotation };
        let rotation = (source.rotation + turn) % 360;
        let flip = source.flip ^ shown.flip;
        let display = match shown.display {
            Some(d) => d,
            None => scaled_display(&source, visible, rotation)
                .ok_or_else(|| cx.type_error(rt, "Failed to construct 'VideoFrame': Invalid visibleRect. The computed display size rounds to zero."))?,
        };
        Ok(Frame {
            format: if self.discard { source.format.opaque() } else { source.format },
            visible,
            display,
            rotation,
            flip,
            timestamp: shown.timestamp.unwrap_or(source.timestamp),
            duration: shown.duration.or(source.duration),
            drawn: None,
            ..source
        })
    }
}

fn closed(cx: &Cx, rt: &mut Runtime) -> Value {
    dom_err(cx, rt, "InvalidStateError", "Failed to construct 'VideoFrame': The VideoFrame has been closed")
}

/// `new VideoFrame(frame, VideoFrameInit)`.
fn from_frame(cx: &Cx, rt: &mut Runtime, call: &CallInfo, source: Frame) -> HostResult {
    if source.pixels.is_none() {
        return Err(closed(cx, rt));
    }
    let init = Init::read(cx, rt, call.arg(1))?;
    // Las opciones pueden haber cerrado el original.
    let source = match crate::peek::<Frame>(cx, rt, call.arg(0)) {
        Some(f) if f.pixels.is_some() => f,
        _ => return Err(closed(cx, rt)),
    };
    let frame = init.apply(cx, rt, source)?;
    cx.new_obj_for(rt, call, cx.c().get("VideoFrame"), ObjData::area_new(frame))
}

/// El tamano de presentacion de un recorte de `f`: con la misma escala por eje que el original.
fn scaled_display(f: &Frame, visible: Rect, rotation: u16) -> Option<(u32, u32)> {
    let turned = |r: u16, (w, h): (u32, u32)| if r % 180 == 90 { (h, w) } else { (w, h) };
    let (sw, sh) = turned(f.rotation, f.display);
    let scale = |n: u32, num: u32, den: u32| ((u64::from(n) * u64::from(num) + u64::from(den / 2)) / u64::from(den.max(1))).min(u64::from(u32::MAX)) as u32;
    let (w, h) = (scale(visible.w, sw, f.visible.w), scale(visible.h, sh, f.visible.h));
    (w > 0 && h > 0).then(|| turned(rotation, (w, h)))
}

fn construct(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    need(cx, rt, call, 1, "VideoFrame")?;
    let first = call.arg(0);
    if let Some(f) = crate::peek::<Frame>(cx, rt, first) {
        return from_frame(cx, rt, call, f);
    }
    if crate::is_buffer(rt, first) {
        need(cx, rt, call, 2, "VideoFrame")?;
        return from_buffer(cx, rt, call);
    }
    crate::source::from_image(cx, rt, call)
}

/// Lo que pide `VideoFrameCopyToOptions`, ya comprobado.
struct Copy {
    /// El formato RGB pedido, o `None` para copiar en el del fotograma.
    to: Option<&'static Format>,
    rect: Rect,
    layout: Layout,
    p3: bool,
}

fn copy_options(cx: &Cx, rt: &mut Runtime, v: Value, f: &Frame, px: &Pixels, method: &str) -> Res<Copy> {
    let what = format!("execute '{method}' on 'VideoFrame'");
    let o = dictionary(cx, rt, v, &what, "VideoFrameCopyToOptions")?;
    let p3 = match dict_get(cx, rt, o, "colorSpace")? {
        v if v.is_undefined() => false,
        v => crate::choice(cx, rt, v, &["srgb", "display-p3"], &what, "PredefinedColorSpace")? == "display-p3",
    };
    let to = match dict_get(cx, rt, o, "format")? {
        v if v.is_undefined() => None,
        v => {
            let names: Vec<&'static str> = crate::layout::FORMATS.iter().map(|f| f.name).collect();
            let name = crate::choice(cx, rt, v, &names, &what, "VideoPixelFormat")?;
            match Format::by_name(name).filter(|f| f.is_rgb()) {
                Some(f) => Some(f),
                None => {
                    let m = format!(
                        "Failed to {what}: copyTo() doesn't support explicit copy to non-RGB formats. Remove format parameter to use VideoFrame's pixel format."
                    );
                    return Err(dom_err(cx, rt, "NotSupportedError", &m));
                }
            }
        }
    };
    let given = layout_member(cx, rt, o, &what)?;
    let rect = dict_get(cx, rt, o, "rect")?;
    let rect = match rect_init(cx, rt, rect, &what)? {
        Some(r) => {
            check_rect(cx, rt, r, px.format, (px.width, px.height), &what, "rect")?;
            r
        }
        None => f.visible,
    };
    let layout = compute(to.unwrap_or(px.format), rect, given.as_deref()).map_err(|m| cx.type_error(rt, &format!("Failed to {what}: {m}")))?;
    Ok(Copy { to, rect, layout, p3 })
}

/// Escribe en `out` (del tamano que dice la disposicion) lo pedido de `f`. `noise` es la clave de
/// la perturbacion de huella del sitio, para lo que viene de un lienzo.
fn copy_into(f: &Frame, px: &Pixels, c: &Copy, noise: Option<u64>, out: &mut [u8]) {
    let dst = c.to.unwrap_or(f.format);
    let r = c.rect;
    let mut rgba = match &px.data {
        Data::Packed(data) => {
            // El cuarto byte de `RGBX` y `BGRX` es relleno: sale opaco.
            if !(dst.is_rgb() && (c.to.is_some_and(|t| t != f.format) || c.p3 || !f.format.has_alpha())) {
                copy_planes(px.format, px.width, px.height, &c.layout, data, out, false);
                return;
            }
            // Lo corriente en video va derecho al destino, sin copia intermedia.
            let bgr = matches!(dst.kind, Kind::Rgb { bgr: true, .. });
            if !c.p3
                && let Some(at) = c.layout.planes.first()
                && yuv_into(f.format_of(px), px.width, px.height, data, r, &f.color, bgr, out, at.at.offset as usize, at.at.stride as usize)
            {
                return;
            }
            to_rgba(f.format_of(px), px.width, px.height, data, r, &f.color)
        }
        Data::Canvas(map) => {
            // Lo mismo, pixel a pixel, que `getImageData(x, y, w, h)` sobre el lienzo de origen.
            let mut rgba = map.read_rgba(r.x as i32, r.y as i32, r.w, r.h);
            if let Some(key) = noise {
                perturb(&mut rgba, key, r.x as i32, r.y as i32, r.w);
            }
            if !f.format.has_alpha() {
                rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
            }
            rgba
        }
    };
    if !dst.has_alpha() {
        rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    }
    if c.p3 {
        srgb_to_p3(&mut rgba);
    }
    order_channels(&mut rgba, dst);
    let row = r.w as usize * 4;
    if let Some(at) = c.layout.planes.first() {
        for (i, line) in rgba.chunks_exact(row.max(4)).enumerate() {
            let d = at.at.offset as usize + i * at.at.stride as usize;
            if let Some(d) = out.get_mut(d..d + row) {
                d.copy_from_slice(line);
            }
        }
    }
}

impl Frame {
    pub fn close(&mut self) {
        self.drawn = None;
        self.pixels = None;
    }

    /// El formato con que se leen los pixeles: el suyo, sin el alfa que se haya descartado.
    pub(crate) fn format_of(&self, px: &Pixels) -> &'static Format {
        // Los planos de un formato sin alfa son los primeros del formato con el.
        if self.format.planes.len() <= px.format.planes.len() { self.format } else { px.format }
    }
}

fn layout_array(cx: &Cx, rt: &mut Runtime, l: &Layout) -> Res<Value> {
    let out = rt.array(&[])?;
    let out = rt.root(out);
    for (i, p) in l.planes.iter().enumerate() {
        let o = rt.object();
        let a = out.get(rt);
        rt.define_property(a, &i.to_string(), o, true).map_err(|e| cx.jerr(e))?;
        define(cx, rt, o, "offset", Value::number(f64::from(p.at.offset)))?;
        define(cx, rt, o, "stride", Value::number(f64::from(p.at.stride)))?;
    }
    Ok(out.get(rt))
}

fn copy_to(cx: &Cx, rt: &mut Runtime, call: &CallInfo, f: Frame) -> Res<Value> {
    need(cx, rt, call, 1, "copyTo")?;
    let closed = "Failed to execute 'copyTo' on 'VideoFrame': Cannot copy closed VideoFrame.";
    let Some(px) = f.pixels.clone() else { return Err(dom_err(cx, rt, "InvalidStateError", closed)) };
    let c = copy_options(cx, rt, call.arg(1), &f, &px, "copyTo")?;
    let noise = noise_key(cx);
    // El destino se mira al final: las opciones pueden haberlo separado o encogido.
    let dest = call.arg(0);
    if !crate::is_buffer(rt, dest) {
        return Err(cx.type_error(
            rt,
            "Failed to execute 'copyTo' on 'VideoFrame': The provided value is not of type '([AllowShared] ArrayBuffer or [AllowShared] ArrayBufferView)'.",
        ));
    }
    if !crate::write_into(rt, dest, c.layout.size, |d| copy_into(&f, &px, &c, noise, d)) {
        return Err(cx.type_error(rt, "Failed to execute 'copyTo' on 'VideoFrame': destination is not large enough."));
    }
    layout_array(cx, rt, &c.layout)
}

fn this(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<Frame> {
    crate::this::<Frame>(cx, rt, call)
}

/// Un numero que vale 0 en un fotograma cerrado.
fn open(f: &Frame, v: u32) -> HostResult {
    num(if f.pixels.is_some() { f64::from(v) } else { 0.0 })
}

pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) {
    needs_argument(Cls::new(cx, "VideoFrame"))
        .ctor(construct)
        .getter("format", |cx, rt, call| {
            let f = this(cx, rt, call)?;
            if f.pixels.is_some() { sv(rt, f.format.name) } else { Ok(Value::NULL) }
        })
        .getter("codedWidth", |cx, rt, call| this(cx, rt, call).and_then(|f| open(&f, f.pixels.as_ref().map_or(0, |p| p.width))))
        .getter("codedHeight", |cx, rt, call| this(cx, rt, call).and_then(|f| open(&f, f.pixels.as_ref().map_or(0, |p| p.height))))
        .getter("codedRect", |cx, rt, call| match this(cx, rt, call)?.pixels {
            Some(p) => crate::rect(cx, rt, 0, 0, p.width, p.height),
            None => Ok(Value::NULL),
        })
        .getter("visibleRect", |cx, rt, call| {
            let f = this(cx, rt, call)?;
            if f.pixels.is_none() {
                return Ok(Value::NULL);
            }
            crate::rect(cx, rt, f.visible.x, f.visible.y, f.visible.w, f.visible.h)
        })
        .getter("rotation", |cx, rt, call| this(cx, rt, call).and_then(|f| open(&f, u32::from(f.rotation))))
        .getter("flip", |cx, rt, call| this(cx, rt, call).map(|f| Value::boolean(f.pixels.is_some() && f.flip)))
        .getter("displayWidth", |cx, rt, call| this(cx, rt, call).and_then(|f| open(&f, f.display.0)))
        .getter("displayHeight", |cx, rt, call| this(cx, rt, call).and_then(|f| open(&f, f.display.1)))
        .getter("duration", |cx, rt, call| {
            let f = this(cx, rt, call)?;
            Ok(f.duration.map_or(Value::NULL, |d| Value::number(d as f64)))
        })
        .getter("timestamp", |cx, rt, call| num(this(cx, rt, call)?.timestamp as f64))
        .getter("colorSpace", |cx, rt, call| {
            let f = this(cx, rt, call)?;
            if f.pixels.is_none() {
                return ColorSpace::default().object(cx, rt);
            }
            // El mismo objeto cada vez.
            let v = cx.slot_get(rt, call.this, "colorSpace")?;
            if v.is_object() {
                return Ok(v);
            }
            let v = f.color.object(cx, rt)?;
            cx.slot_set(rt, call.this, "colorSpace", v)?;
            Ok(v)
        })
        .method("metadata", 0, |cx, rt, call| {
            if this(cx, rt, call)?.pixels.is_none() {
                return Err(dom_err(cx, rt, "InvalidStateError", "Failed to execute 'metadata' on 'VideoFrame': VideoFrame is closed."));
            }
            Ok(rt.object())
        })
        .method("allocationSize", 0, |cx, rt, call| {
            let f = this(cx, rt, call)?;
            let Some(px) = f.pixels.clone() else {
                return Err(dom_err(cx, rt, "InvalidStateError", "Failed to execute 'allocationSize' on 'VideoFrame': VideoFrame is closed."));
            };
            let c = copy_options(cx, rt, call.arg(0), &f, &px, "allocationSize")?;
            num(c.layout.size as f64)
        })
        .method("copyTo", 1, |cx, rt, call| {
            let f = this(cx, rt, call)?;
            let r = copy_to(cx, rt, call, f);
            sillar_webapi_core::data::resolved(cx, rt, r)
        })
        .method("clone", 0, |cx, rt, call| {
            let f = this(cx, rt, call)?;
            if f.pixels.is_none() {
                return Err(dom_err(cx, rt, "InvalidStateError", "Failed to execute 'clone' on 'VideoFrame': Cannot clone closed VideoFrame."));
            }
            cx.new_obj(rt, cx.c().get("VideoFrame"), ObjData::area_new(f))
        })
        .method("close", 0, |cx, rt, call| {
            this(cx, rt, call)?;
            crate::update::<Frame>(cx, rt, call.this, Frame::close);
            (sillar_webapi_core::areas::areas().media_freed)(cx, rt)?;
            Ok(Value::UNDEFINED)
        })
        .obj(rt, reg);
}
