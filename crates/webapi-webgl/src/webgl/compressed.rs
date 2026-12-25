//! `compressedTexImage2D/3D` y `compressedTexSubImage2D/3D`: desde una vista o, en WebGL 2,
//! desde el buffer de pixeles enlazado. Los formatos y las medidas los valida el estado.

use super::*;

fn fail(cx: &Cx, d: u64, e: GlError) -> HostResult {
    with(cx, d, |g| {
        if !g.lost {
            g.set_error(e)
        }
    });
    UNDEF
}

/// Los bytes del argumento `at`: `(imageSize, offset)` en el buffer de pixeles, o una vista con,
/// en WebGL 2, desplazamiento y longitud en elementos. `None`: el error ya quedo anotado.
fn blocks(cx: &Cx, rt: &mut Runtime, call: &CallInfo, d: u64, at: usize, what: &str) -> Res<Option<Vec<u8>>> {
    let (v2, bound) = with(cx, d, |g| {
        let bound = g.st.v2.bound.get(&PIXEL_UNPACK_BUFFER).map(|b| (b.borrow().track.serial, b.borrow().size as u64));
        (g.attrs.webgl2, bound)
    })
    .unwrap_or((false, None));
    let src = call.arg(at);
    let none = |e: GlError| {
        fail(cx, d, e)?;
        Ok(None)
    };
    if v2 && src.as_number().is_some() {
        let (size, offset) = (a_i64(cx, rt, call, at)?, a_i64(cx, rt, call, at + 1)?);
        let Some((serial, len)) = bound.filter(|_| !v2::tf_conflict(cx, d, PIXEL_UNPACK_BUFFER)) else {
            return none(GlError::InvalidOperation);
        };
        if size < 0 || offset < 0 {
            return none(GlError::InvalidValue);
        }
        if (offset as u64).checked_add(size as u64).is_none_or(|end| end > len) {
            return none(GlError::InvalidOperation);
        }
        if size == 0 {
            return Ok(Some(Vec::new()));
        }
        let bytes = with(cx, d, |g| if g.send() { g.backend.as_mut().and_then(|b| b.read_buffer(serial, offset as u32, size as u32)) } else { None });
        return match bytes.flatten() {
            Some(b) => Ok(Some(b)),
            None => none(GlError::InvalidOperation),
        };
    }
    let Some(view) = rt.typed_array_type(src) else {
        let n = at + 1;
        let kind = if v2 { "WebGL2RenderingContext" } else { "WebGLRenderingContext" };
        return Err(cx.type_error(rt, &format!("Failed to execute '{what}' on '{kind}': parameter {n} is not of type 'ArrayBufferView'.")));
    };
    if bound.is_some() {
        return none(GlError::InvalidOperation);
    }
    let elem = elem_bytes(view);
    let mut extra = [0usize; 2];
    for (i, x) in extra.iter_mut().enumerate() {
        if v2 && call.args.len() > at + 1 + i {
            *x = (to_u32(cx, rt, call.arg(at + 1 + i))? as usize).saturating_mul(elem);
        }
    }
    let [from, length] = extra;
    let total = rt.allow_shared_len(src).unwrap_or(0);
    if from > total || length > total - from {
        return none(GlError::InvalidValue);
    }
    let length = if length == 0 { total - from } else { length };
    Ok(Some(rt.allow_shared_range(src, from, length).map(|b| b.into_owned()).unwrap_or_default()))
}

/// `compressedTex[Sub]Image{2,3}D`, segun `sub` y `three`.
pub(super) fn compressed(cx: &Cx, rt: &mut Runtime, call: &CallInfo, sub: bool, three: bool) -> HostResult {
    let what = match (sub, three) {
        (false, false) => "compressedTexImage2D",
        (true, false) => "compressedTexSubImage2D",
        (false, true) => "compressedTexImage3D",
        (true, true) => "compressedTexSubImage3D",
    };
    let d = this(cx, rt, call)?;
    // destino, nivel, [formato] o [x, y, (z)], medidas, borde o formato, datos.
    let data_at = match (sub, three) {
        (false, false) => 6,
        (true, false) | (false, true) => 7,
        (true, true) => 9,
    };
    need_n(cx, rt, call, data_at + 1, what)?;
    let mut a = [0i32; 9];
    for (i, x) in a.iter_mut().enumerate().take(data_at) {
        *x = a_i32(cx, rt, call, i)?;
    }
    if with(cx, d, |g| g.lost).unwrap_or(true) {
        return UNDEF;
    }
    let Some(data) = blocks(cx, rt, call, d, data_at, what)? else { return UNDEF };
    let [target, level] = [a[0] as u32, a[1] as u32];
    let level = level as i32;
    let cmd = match (sub, three) {
        (false, false) if a[5] == 0 => Cmd::CompressedTexImage2D { target, level, internal: a[2] as u32, width: a[3], height: a[4], data },
        (false, true) if a[6] == 0 => Cmd::CompressedTexImage3D { target, level, internal: a[2] as u32, width: a[3], height: a[4], depth: a[5], data },
        (false, _) => return fail(cx, d, GlError::InvalidValue),
        (true, false) => {
            let [_, _, x, y, width, height, format, ..] = a;
            Cmd::CompressedTexSubImage2D { target, level, x, y, width, height, format: format as u32, data }
        }
        (true, true) => {
            let [_, _, x, y, z, width, height, depth, format] = a;
            Cmd::CompressedTexSubImage3D { target, level, x, y, z, width, height, depth, format: format as u32, data }
        }
    };
    with(cx, d, |g| {
        if !g.lost {
            let _ = g.call(cmd);
        }
    });
    UNDEF
}
