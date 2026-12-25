//! `createSyncAccessHandle` y las operaciones de `FileSystemSyncAccessHandle`, que esperan su
//! respuesta en el sitio (solo en workers dedicados). Los argumentos los comprueba el guion.

use crate::held::{self, Open};
use crate::{error_name, number, path, send};
use rsm_js::{CallInfo, Runtime, Value};
use rsm_webapi_core::cx::{Cx, Res};
use rsm_webapi_core::worker;
use rsm_webapi_host::fsaccess::{FsAnswer, FsCall, FsError};
use std::rc::Rc;

/// Lo mas que va en un mensaje.
const CHUNK: usize = 1 << 20;

/// `open(path, mode)`: la promesa la cumple la respuesta, como las demas.
pub(crate) fn open(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let path = path(cx, rt, call.arg(0))?;
    send(cx, FsCall::AccessOpen { path, mode: number(call.arg(1)).min(2) as u8 })
}

/// La respuesta a `call`, esperandola; `terminate()` corta la espera. `None`: no hay worker, se esta
/// cerrando o el canal se corto.
pub(crate) fn wait(cx: &Cx, call: FsCall) -> Option<FsAnswer> {
    worker::thread_services(cx)?.fs_call_now(call, &|| worker::closing(cx))
}

fn ask(cx: &Cx, call: FsCall) -> Result<FsAnswer, FsError> {
    match wait(cx, call) {
        Some(FsAnswer::Failed(why)) => Err(why),
        Some(answer) => Ok(answer),
        // El worker se cierra o el canal se corto.
        None => Err(FsError::InvalidState),
    }
}

/// Un numero si ha ido bien y, si no, el nombre del error.
fn result(cx: &Cx, rt: &mut Runtime, r: Result<u64, FsError>) -> Res<Value> {
    match r {
        Ok(n) => Ok(Value::number(n as f64)),
        Err(e) => rt.string(error_name(e)).map_err(|e| cx.jerr(e)),
    }
}

fn read_at(cx: &Cx, rt: &mut Runtime, handle: u64, buffer: Value, at: u64) -> Result<u64, FsError> {
    let len = rt.buffer_bytes(buffer).ok_or(FsError::InvalidState)?.len();
    let mut done = 0;
    while done < len {
        let want = (len - done).min(CHUNK);
        let FsAnswer::Data(data) = ask(cx, FsCall::AccessRead { handle, offset: at + done as u64, len: want as u32 })? else {
            return Err(FsError::InvalidState);
        };
        let n = data.len().min(want);
        if let Some(out) = rt.buffer_bytes_mut(buffer).and_then(|b| b.get_mut(done..done + n)) {
            out.copy_from_slice(&data[..n]);
        }
        done += n;
        if n < want {
            break;
        }
    }
    Ok(done as u64)
}

fn write_at(cx: &Cx, rt: &mut Runtime, handle: u64, buffer: Value, at: u64) -> Result<u64, FsError> {
    let len = rt.buffer_bytes(buffer).ok_or(FsError::InvalidState)?.len();
    let mut done = 0;
    loop {
        let want = (len - done).min(CHUNK);
        let data = rt.buffer_bytes(buffer).and_then(|b| b.get(done..done + want)).ok_or(FsError::InvalidState)?.to_vec();
        ask(cx, FsCall::AccessWrite { handle, offset: at.saturating_add(done as u64), data })?;
        done += want;
        if done >= len {
            return Ok(done as u64);
        }
    }
}

/// Si el valor es un bufer o una vista de uno.
fn is_buffer(_: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    Ok(Value::boolean(rt.buffer_bytes(call.arg(0)).is_some()))
}

fn read(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let r = read_at(cx, rt, number(call.arg(0)), call.arg(1), number(call.arg(2)));
    result(cx, rt, r)
}

fn write(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let r = write_at(cx, rt, number(call.arg(0)), call.arg(1), number(call.arg(2)));
    result(cx, rt, r)
}

fn truncate(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let size = number(call.arg(1));
    let r = ask(cx, FsCall::AccessTruncate { handle: number(call.arg(0)), size }).map(|_| size);
    result(cx, rt, r)
}

fn size(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let r = ask(cx, FsCall::AccessSize { handle: number(call.arg(0)) }).map(|a| match a {
        FsAnswer::Size(n) => n,
        _ => 0,
    });
    result(cx, rt, r)
}

fn flush(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let r = ask(cx, FsCall::AccessFlush { handle: number(call.arg(0)) }).map(|_| 0);
    result(cx, rt, r)
}

fn close(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let handle = number(call.arg(0));
    held::released(handle);
    let r = ask(cx, FsCall::AccessClose { handle }).map(|_| 0);
    result(cx, rt, r)
}

type Native = fn(&Rc<Cx>, &mut Runtime, &CallInfo) -> Res<Value>;

/// Pone en `n` las operaciones de los manejadores. Guardan `open`: cuando el hilo suelta el
/// contexto, lo que siga abierto se cierra.
pub(crate) fn define(cx: &Rc<Cx>, rt: &mut Runtime, n: Value, open: Rc<Open>) -> Res<()> {
    let natives: [(&str, u32, Native); 7] = [
        ("isBuffer", 1, is_buffer),
        ("syncRead", 3, read),
        ("syncWrite", 3, write),
        ("syncTruncate", 2, truncate),
        ("syncSize", 1, size),
        ("syncFlush", 1, flush),
        ("syncClose", 1, close),
    ];
    for (name, arity, f) in natives {
        let (c, keep) = (cx.clone(), open.clone());
        let v = rt.new_function(name, arity, move |rt, call| {
            let _ = &keep;
            f(&c, rt, call)
        });
        rt.define_property(n, name, v, false).map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}
