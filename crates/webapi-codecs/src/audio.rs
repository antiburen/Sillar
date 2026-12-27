//! `AudioData`: un bloque de audio sin comprimir, y la conversion entre sus formatos.

use crate::memory::{Account, Charge, MAX_BUFFER};
use crate::{MAX_SAFE, detach, dictionary, enforce, missing, needs_argument, transfer_list};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use std::rc::Rc;
use std::sync::Arc;

const FORMATS: [&str; 8] = ["u8", "s16", "s32", "f32", "u8-planar", "s16-planar", "s32-planar", "f32-planar"];
/// Limites de Chrome.
const MIN_RATE: f64 = 3000.0;
const MAX_RATE: f64 = 768_000.0;
const MAX_CHANNELS: u32 = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sample {
    U8,
    S16,
    S32,
    F32,
}

impl Sample {
    fn of(format: &str) -> Sample {
        match format.split('-').next().unwrap_or("") {
            "u8" => Sample::U8,
            "s16" => Sample::S16,
            "s32" => Sample::S32,
            _ => Sample::F32,
        }
    }
    fn bytes(self) -> usize {
        match self {
            Sample::U8 => 1,
            Sample::S16 => 2,
            Sample::S32 | Sample::F32 => 4,
        }
    }
    /// La muestra en -1..1, con la escala de Chrome: la parte negativa y la positiva tienen cada
    /// una la suya.
    fn read(self, b: &[u8]) -> f64 {
        let scaled = |v: f64, down: f64, up: f64| if v < 0.0 { v / down } else { v / up };
        match (self, b) {
            (Sample::U8, [a]) => scaled(f64::from(*a) - 128.0, 128.0, 127.0),
            (Sample::S16, [a, b]) => scaled(f64::from(i16::from_le_bytes([*a, *b])), 32768.0, 32767.0),
            (Sample::S32, [a, b, c, d]) => scaled(f64::from(i32::from_le_bytes([*a, *b, *c, *d])), 2_147_483_648.0, 2_147_483_647.0),
            (Sample::F32, [a, b, c, d]) => f64::from(f32::from_le_bytes([*a, *b, *c, *d])),
            _ => 0.0,
        }
    }
    fn write(self, v: f64, out: &mut [u8]) {
        let scaled = |down: f64, up: f64| {
            let v = if v.is_nan() { 0.0 } else { v.clamp(-1.0, 1.0) };
            if v < 0.0 { v * down } else { v * up }
        };
        match self {
            Sample::U8 => out.copy_from_slice(&[(128.0 + scaled(128.0, 127.0)) as u8]),
            Sample::S16 => out.copy_from_slice(&(scaled(32768.0, 32767.0) as i16).to_le_bytes()),
            Sample::S32 => out.copy_from_slice(&(scaled(2_147_483_648.0, 2_147_483_647.0) as i32).to_le_bytes()),
            Sample::F32 => out.copy_from_slice(&(v as f32).to_le_bytes()),
        }
    }
}

/// Las muestras, contadas mientras alguien las tenga.
pub struct Samples {
    pub data: Vec<u8>,
    _charge: Charge,
}

impl Samples {
    pub fn new(data: Vec<u8>, charge: Charge) -> Samples {
        Samples { data, _charge: charge }
    }
}

#[derive(Clone)]
pub struct Audio {
    /// `None` tras `close()`.
    pub samples: Option<Arc<Samples>>,
    pub format: &'static str,
    pub rate: f32,
    pub frames: u32,
    pub channels: u32,
    pub timestamp: i64,
}

/// `new AudioData(init)`: los miembros se leen en orden alfabetico.
fn construct(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let what = "construct 'AudioData'";
    let dict = "AudioDataInit";
    need(cx, rt, call, 1, "AudioData")?;
    let init = dictionary(cx, rt, call.arg(0), what, dict)?;
    let data = dict_get(cx, rt, init, "data")?;
    if data.is_undefined() {
        return Err(missing(cx, rt, what, dict, "data"));
    }
    let data = rt.root(data);
    let format = match dict_get(cx, rt, init, "format")? {
        v if v.is_undefined() => return Err(missing(cx, rt, what, dict, "format")),
        v => crate::choice(cx, rt, v, &FORMATS, what, "AudioSampleFormat")?,
    };
    let count = |cx: &Cx, rt: &mut Runtime, name: &str| match dict_get(cx, rt, init, name)? {
        v if v.is_undefined() => Err(missing(cx, rt, what, dict, name)),
        v => Ok(enforce(cx, rt, v, 0.0, f64::from(u32::MAX), what, name)? as u32),
    };
    let channels = count(cx, rt, "numberOfChannels")?;
    let frames = count(cx, rt, "numberOfFrames")?;
    let rate = match dict_get(cx, rt, init, "sampleRate")? {
        v if v.is_undefined() => return Err(missing(cx, rt, what, dict, "sampleRate")),
        v => {
            let n = to_num(cx, rt, v)? as f32;
            if !n.is_finite() {
                return Err(cx.type_error(rt, "Failed to construct 'AudioData': The provided float value is non-finite."));
            }
            n
        }
    };
    let timestamp = match dict_get(cx, rt, init, "timestamp")? {
        v if v.is_undefined() => return Err(missing(cx, rt, what, dict, "timestamp")),
        v => enforce(cx, rt, v, -MAX_SAFE, MAX_SAFE, what, "timestamp")? as i64,
    };
    let transfer = transfer_list(cx, rt, init, what)?;
    for (bad, name) in [(rate <= 0.0, "sampleRate"), (frames == 0, "numberOfFrames"), (channels == 0, "numberOfChannels")] {
        if bad {
            return Err(cx.type_error(rt, &format!("Failed to {what}: {name} must be greater than 0.")));
        }
    }
    let unsupported = if !(MIN_RATE..=MAX_RATE).contains(&f64::from(rate)) {
        Some(format!("sampleRate is outside of supported implementation limits: need between {MIN_RATE} and {MAX_RATE}, received {rate}."))
    } else if channels > MAX_CHANNELS {
        Some(format!("numberOfChannels exceeds supported implementation limits: {channels} vs {MAX_CHANNELS}."))
    } else {
        None
    };
    if let Some(m) = unsupported {
        return Err(dom_err(cx, rt, "NotSupportedError", &format!("Failed to {what}: {m}")));
    }
    let need = u64::from(frames) * u64::from(channels) * Sample::of(format).bytes() as u64;
    let v = data.get(rt);
    let Some(have) = rt.allow_shared_bytes(v).map(|b| b.len()).or_else(|| crate::is_buffer(rt, v).then_some(0)) else {
        return Err(cx.type_error(
            rt,
            "Failed to construct 'AudioData': The provided value is not of type '([AllowShared] ArrayBuffer or [AllowShared] ArrayBufferView)'.",
        ));
    };
    if (have as u64) < need {
        return Err(cx.type_error(rt, &format!("Failed to {what}: data is too small: needs {need} bytes, received {have}.")));
    }
    if need > MAX_BUFFER as u64 {
        return Err(dom_err(cx, rt, "NotSupportedError", &format!("Failed to {what}: The data is larger than the implementation limit.")));
    }
    let need = need as usize;
    let charge = Account::of(cx).charge(cx, rt, need)?;
    let v = data.get(rt);
    let mut bytes = rt.allow_shared_bytes(v).map_or_else(Vec::new, |b| b[..need.min(b.len())].to_vec());
    bytes.resize(need, 0);
    let audio = Audio { samples: Some(Arc::new(Samples { data: bytes, _charge: charge })), format, rate, frames, channels, timestamp };
    let o = cx.new_obj_for(rt, call, cx.c().get("AudioData"), ObjData::area_new(audio))?;
    detach(rt, transfer);
    Ok(o)
}

/// Lo que pide `AudioDataCopyToOptions`, ya comprobado contra el bloque.
struct Wanted {
    format: &'static str,
    plane: u32,
    offset: u32,
    count: u32,
}

impl Wanted {
    fn size(&self, a: &Audio) -> usize {
        let per_frame = if self.format.ends_with("-planar") { 1 } else { a.channels as usize };
        self.count as usize * per_frame * Sample::of(self.format).bytes()
    }
}

fn options(cx: &Cx, rt: &mut Runtime, v: Value, a: &Audio, method: &str) -> Res<Wanted> {
    let what = format!("execute '{method}' on 'AudioData'");
    let dict = "AudioDataCopyToOptions";
    let o = dictionary(cx, rt, v, &what, dict)?;
    let format = match dict_get(cx, rt, o, "format")? {
        v if v.is_undefined() => a.format,
        v => crate::choice(cx, rt, v, &FORMATS, &what, "AudioSampleFormat")?,
    };
    let count = match dict_get(cx, rt, o, "frameCount")? {
        v if v.is_undefined() => None,
        v => Some(enforce(cx, rt, v, 0.0, f64::from(u32::MAX), &what, "frameCount")? as u32),
    };
    let offset = match dict_get(cx, rt, o, "frameOffset")? {
        v if v.is_undefined() => 0,
        v => enforce(cx, rt, v, 0.0, f64::from(u32::MAX), &what, "frameOffset")? as u32,
    };
    let plane = match dict_get(cx, rt, o, "planeIndex")? {
        v if v.is_undefined() => return Err(missing(cx, rt, &what, dict, "planeIndex")),
        v => enforce(cx, rt, v, 0.0, f64::from(u32::MAX), &what, "planeIndex")? as u32,
    };
    let planes = if format.ends_with("-planar") { a.channels } else { 1 };
    let range = |cx: &Cx, rt: &mut Runtime, m: String| Err(cx.range_error(rt, &format!("Failed to {what}: {m}")));
    if plane >= planes {
        return range(cx, rt, "Invalid planeIndex.".into());
    }
    if offset >= a.frames {
        return range(cx, rt, format!("Frame offset exceeds total frames ({offset} >= {}).", a.frames));
    }
    let available = a.frames - offset;
    let count = count.unwrap_or(available);
    if count > available {
        return range(cx, rt, format!("Frame count exceeds available_frames frames ({count} > {available})."));
    }
    Ok(Wanted { format, plane, offset, count })
}

/// Las muestras pedidas de `data` (las del bloque `a`) en el formato pedido.
fn convert(a: &Audio, data: &[u8], w: &Wanted, out: &mut [u8]) {
    let (from, to) = (Sample::of(a.format), Sample::of(w.format));
    let (src_planar, dst_planar) = (a.format.ends_with("-planar"), w.format.ends_with("-planar"));
    let channels = a.channels as usize;
    let (first, per_frame) = if dst_planar { (w.plane as usize, 1) } else { (0, channels) };
    for frame in 0..w.count as usize {
        let at = w.offset as usize + frame;
        for k in 0..per_frame {
            let channel = first + k;
            let s = if src_planar { channel * a.frames as usize + at } else { at * channels + channel } * from.bytes();
            let d = (frame * per_frame + k) * to.bytes();
            let (Some(s), Some(d)) = (data.get(s..s + from.bytes()), out.get_mut(d..d + to.bytes())) else { return };
            // Sin cambio de tipo, los mismos bytes: un `f32` fuera de -1..1 no se recorta.
            if from == to { d.copy_from_slice(s) } else { to.write(from.read(s), d) }
        }
    }
}

const CLOSED: &str = "AudioData is closed.";

fn copy_to(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let a = crate::this::<Audio>(cx, rt, call)?;
    need(cx, rt, call, 2, "copyTo")?;
    if a.samples.is_none() {
        return Err(dom_err(cx, rt, "InvalidStateError", "Failed to execute 'copyTo' on 'AudioData': Cannot copy closed AudioData."));
    }
    let w = options(cx, rt, call.arg(1), &a, "copyTo")?;
    // Las opciones pueden haber cerrado el bloque o separado el destino: se miran despues.
    let Some(samples) = crate::this::<Audio>(cx, rt, call)?.samples else {
        return Err(dom_err(cx, rt, "InvalidStateError", &format!("Failed to execute 'copyTo' on 'AudioData': {CLOSED}")));
    };
    let size = w.size(&a);
    let dest = call.arg(0);
    if !crate::is_buffer(rt, dest) {
        return Err(cx.type_error(
            rt,
            "Failed to execute 'copyTo' on 'AudioData': The provided value is not of type '([AllowShared] ArrayBuffer or [AllowShared] ArrayBufferView)'.",
        ));
    }
    if !crate::write_into(rt, dest, size, |d| convert(&a, &samples.data, &w, d)) {
        return Err(cx.range_error(rt, "Failed to execute 'copyTo' on 'AudioData': destination is not large enough."));
    }
    Ok(Value::UNDEFINED)
}

pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) {
    fn this(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<Audio> {
        crate::this::<Audio>(cx, rt, call)
    }
    fn open(a: &Audio, v: f64) -> HostResult {
        num(if a.samples.is_some() { v } else { 0.0 })
    }
    needs_argument(Cls::new(cx, "AudioData"))
        .ctor(construct)
        .getter("format", |cx, rt, call| {
            let a = this(cx, rt, call)?;
            if a.samples.is_some() { sv(rt, a.format) } else { Ok(Value::NULL) }
        })
        .getter("sampleRate", |cx, rt, call| this(cx, rt, call).and_then(|a| open(&a, f64::from(a.rate))))
        .getter("numberOfFrames", |cx, rt, call| this(cx, rt, call).and_then(|a| open(&a, f64::from(a.frames))))
        .getter("numberOfChannels", |cx, rt, call| this(cx, rt, call).and_then(|a| open(&a, f64::from(a.channels))))
        .getter("duration", |cx, rt, call| {
            let a = this(cx, rt, call)?;
            open(&a, (f64::from(a.frames) / f64::from(a.rate) * 1_000_000.0).trunc())
        })
        .getter("timestamp", |cx, rt, call| num(this(cx, rt, call)?.timestamp as f64))
        .method("allocationSize", 1, |cx, rt, call| {
            let a = this(cx, rt, call)?;
            need(cx, rt, call, 1, "allocationSize")?;
            if a.samples.is_none() {
                return Err(dom_err(cx, rt, "InvalidStateError", &format!("Failed to execute 'allocationSize' on 'AudioData': {CLOSED}")));
            }
            let w = options(cx, rt, call.arg(0), &a, "allocationSize")?;
            num(w.size(&a) as f64)
        })
        .method("clone", 0, |cx, rt, call| {
            let a = this(cx, rt, call)?;
            if a.samples.is_none() {
                return Err(dom_err(cx, rt, "InvalidStateError", "Failed to execute 'clone' on 'AudioData': Cannot clone closed AudioData."));
            }
            cx.new_obj(rt, cx.c().get("AudioData"), ObjData::area_new(a))
        })
        .method("close", 0, |cx, rt, call| {
            this(cx, rt, call)?;
            crate::update::<Audio>(cx, rt, call.this, |a| a.samples = None);
            (sillar_webapi_core::areas::areas().media_freed)(cx, rt)?;
            Ok(Value::UNDEFINED)
        })
        .method("copyTo", 2, copy_to)
        .obj(rt, reg);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to(from: &str, bytes: &[u8], to: &str) -> Vec<u8> {
        let (f, t) = (Sample::of(from), Sample::of(to));
        let mut out = vec![0u8; bytes.len() / f.bytes() * t.bytes()];
        for (s, d) in bytes.chunks_exact(f.bytes()).zip(out.chunks_exact_mut(t.bytes())) {
            t.write(f.read(s), d);
        }
        out
    }

    /// Los valores que da Chrome 159.
    #[test]
    fn samples_convert_like_chrome() {
        let s16: Vec<u8> = [1i16, -2, 32767, -32768, 5].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(to("s16", &s16, "u8"), [128, 127, 255, 0, 128]);
        let s32: Vec<i32> = to("s16", &s16, "s32").as_chunks::<4>().0.iter().map(|c| i32::from_le_bytes(*c)).collect();
        assert_eq!(s32, [65538, -131072, 2147483647, -2147483648, 327690]);
        let f32s: Vec<u8> = [1.0f32, -1.0, 2.0, -2.0, 0.5, -0.00001, f32::NAN].iter().flat_map(|v| v.to_le_bytes()).collect();
        let back: Vec<i16> = to("f32", &f32s, "s16").as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
        assert_eq!(back, [32767, -32768, 32767, -32768, 16383, 0, 0]);
        assert_eq!(to("f32", &f32s, "u8"), [255, 0, 255, 0, 191, 127, 128]);
    }
}
