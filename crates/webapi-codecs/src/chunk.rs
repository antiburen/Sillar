//! `EncodedVideoChunk` y `EncodedAudioChunk`: bytes comprimidos con su marca de tiempo. Las dos
//! interfaces son iguales salvo el nombre.

use crate::memory::{Account, Charge, MAX_BUFFER};
use crate::{MAX_SAFE, detach, dictionary, enforce, missing, needs_argument, transfer_list};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use std::rc::Rc;
use std::sync::Arc;

/// Los bytes de un trozo, contados mientras alguien los tenga.
pub struct Bytes {
    pub data: Vec<u8>,
    _charge: Charge,
}

#[derive(Clone)]
pub struct Chunk {
    pub video: bool,
    pub key: bool,
    pub timestamp: i64,
    pub duration: Option<u64>,
    pub bytes: Arc<Bytes>,
}

impl Chunk {
    pub fn interface(video: bool) -> &'static str {
        if video { "EncodedVideoChunk" } else { "EncodedAudioChunk" }
    }
}

/// `new Encoded*Chunk(init)`: los miembros se leen en orden alfabetico.
fn construct(cx: &Cx, rt: &mut Runtime, call: &CallInfo, video: bool) -> HostResult {
    let name = Chunk::interface(video);
    let what = format!("construct '{name}'");
    let dict = format!("{name}Init");
    need(cx, rt, call, 1, name)?;
    let init = dictionary(cx, rt, call.arg(0), &what, &dict)?;
    let data = dict_get(cx, rt, init, "data")?;
    if data.is_undefined() {
        return Err(missing(cx, rt, &what, &dict, "data"));
    }
    let data = rt.root(data);
    let duration = match dict_get(cx, rt, init, "duration")? {
        v if v.is_undefined() => None,
        v => Some(enforce(cx, rt, v, 0.0, MAX_SAFE, &what, "duration")? as u64),
    };
    let timestamp = match dict_get(cx, rt, init, "timestamp")? {
        v if v.is_undefined() => return Err(missing(cx, rt, &what, &dict, "timestamp")),
        v => enforce(cx, rt, v, -MAX_SAFE, MAX_SAFE, &what, "timestamp")? as i64,
    };
    let transfer = transfer_list(cx, rt, init, &what)?;
    let kind = match dict_get(cx, rt, init, "type")? {
        v if v.is_undefined() => return Err(missing(cx, rt, &what, &dict, "type")),
        v => crate::choice(cx, rt, v, &["key", "delta"], &what, &format!("{name}Type"))?,
    };
    let v = data.get(rt);
    let Some(len) = rt.allow_shared_bytes(v).map(|b| b.len()).or_else(|| crate::is_buffer(rt, v).then_some(0)) else {
        return Err(cx.type_error(rt, &format!("Failed to {what}: Failed to read the 'data' property from '{dict}': The provided value is not of type '([AllowShared] ArrayBuffer or [AllowShared] ArrayBufferView)'.")));
    };
    if len > MAX_BUFFER {
        return Err(dom_err(cx, rt, "NotSupportedError", &format!("Failed to {what}: The data is larger than the implementation limit.")));
    }
    let charge = Account::of(cx).charge(cx, rt, len)?;
    let v = data.get(rt);
    let bytes = rt.allow_shared_bytes(v).map_or_else(Vec::new, |b| b.into_owned());
    let chunk = Chunk { video, key: kind == "key", timestamp, duration, bytes: Arc::new(Bytes { data: bytes, _charge: charge }) };
    let o = cx.new_obj_for(rt, call, cx.c().get(name), ObjData::area_new(chunk))?;
    detach(rt, transfer);
    Ok(o)
}

fn this(cx: &Cx, rt: &mut Runtime, call: &CallInfo, video: bool) -> Res<Chunk> {
    match crate::this::<Chunk>(cx, rt, call)? {
        c if c.video == video => Ok(c),
        _ => Err(cx.type_error(rt, "Illegal invocation")),
    }
}

/// `copyTo(destination)`.
fn copy_to(cx: &Cx, rt: &mut Runtime, call: &CallInfo, video: bool) -> HostResult {
    let chunk = this(cx, rt, call, video)?;
    let name = Chunk::interface(video);
    need(cx, rt, call, 1, "copyTo")?;
    let n = chunk.bytes.data.len();
    let dest = call.arg(0);
    if !crate::is_buffer(rt, dest) {
        return Err(cx.type_error(
            rt,
            &format!(
                "Failed to execute 'copyTo' on '{name}': The provided value is not of type '([AllowShared] ArrayBuffer or [AllowShared] ArrayBufferView)'."
            ),
        ));
    }
    if !crate::write_into(rt, dest, n, |d| d.copy_from_slice(&chunk.bytes.data)) && n != 0 {
        return Err(cx.type_error(rt, &format!("Failed to execute 'copyTo' on '{name}': destination is not large enough.")));
    }
    Ok(Value::UNDEFINED)
}

pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) {
    for video in [false, true] {
        needs_argument(Cls::new(cx, Chunk::interface(video)))
            .ctor(move |cx, rt, call| construct(cx, rt, call, video))
            .getter("type", move |cx, rt, call| {
                let key = this(cx, rt, call, video)?.key;
                sv(rt, if key { "key" } else { "delta" })
            })
            .getter("timestamp", move |cx, rt, call| num(this(cx, rt, call, video)?.timestamp as f64))
            .getter("duration", move |cx, rt, call| Ok(this(cx, rt, call, video)?.duration.map_or(Value::NULL, |d| Value::number(d as f64))))
            .getter("byteLength", move |cx, rt, call| num(this(cx, rt, call, video)?.bytes.data.len() as f64))
            .method("copyTo", 1, move |cx, rt, call| copy_to(cx, rt, call, video))
            .obj(rt, reg);
    }
}
