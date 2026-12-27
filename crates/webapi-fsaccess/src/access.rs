//! `createSyncAccessHandle` y las operaciones de `FileSystemSyncAccessHandle`, que esperan su
//! respuesta en el sitio (solo en workers dedicados). Los argumentos los comprueba el guion.

use crate::cache::{Browser, CHUNK, Fail};
use crate::held::{self, Open};
use crate::{error_name, number, path, send};
use sillar_js::{CallInfo, Runtime, Value};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::worker;
use sillar_webapi_host::fsaccess::{FsAnswer, FsCall, FsError, Posted};
use std::rc::Rc;

/// `open(path, mode)`: la promesa la cumple la respuesta, como las demas.
pub(crate) fn open(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let path = path(cx, rt, call.arg(0))?;
    let mode = number(call.arg(1)).min(2) as u8;
    let request = send(cx, FsCall::AccessOpen { path, mode })?;
    held::asked(number(request), mode);
    Ok(request)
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

/// El navegador, como lo usa lo que el renderer sabe de un manejador.
struct Services<'a>(&'a Cx);

impl Browser for Services<'_> {
    fn ask(&self, call: FsCall) -> Result<FsAnswer, FsError> {
        ask(self.0, call)
    }
    fn post(&self, call: FsCall, done: Posted) -> Result<(), FsCall> {
        match worker::thread_services(self.0) {
            Some(services) => services.fs_post(call, done),
            None => Err(call),
        }
    }
    fn closing(&self) -> bool {
        worker::closing(self.0)
    }
}

/// Un numero si ha ido bien y, si no, el nombre del error (`WriteFailed`: una escritura anterior
/// no llego al archivo).
fn result(cx: &Cx, rt: &mut Runtime, r: Result<u64, Fail>) -> Res<Value> {
    let name = match r {
        Ok(n) => return Ok(Value::number(n as f64)),
        Err(Fail::Now(e)) => error_name(e),
        Err(Fail::Lost(FsError::Quota)) => error_name(FsError::Quota),
        Err(Fail::Lost(_)) => "WriteFailed",
    };
    rt.string(name).map_err(|e| cx.jerr(e))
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
fn is_buffer(_: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo, _: &Open) -> Res<Value> {
    Ok(Value::boolean(rt.buffer_bytes(call.arg(0)).is_some()))
}

fn read(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo, open: &Open) -> Res<Value> {
    let (handle, buffer, at) = (number(call.arg(0)), call.arg(1), number(call.arg(2)));
    let r = match open.file(handle) {
        Some(mut file) => match rt.buffer_bytes_mut(buffer) {
            Some(out) => file.read(&Services(cx), out, at).map(|n| n as u64),
            None => Err(Fail::Now(FsError::InvalidState)),
        },
        None => read_at(cx, rt, handle, buffer, at).map_err(Fail::Now),
    };
    result(cx, rt, r)
}

fn write(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo, open: &Open) -> Res<Value> {
    let (handle, buffer, at) = (number(call.arg(0)), call.arg(1), number(call.arg(2)));
    let r = match open.file(handle) {
        Some(mut file) => match rt.buffer_bytes(buffer) {
            Some(data) => file.write(&Services(cx), data, at).map(|()| data.len() as u64),
            None => Err(Fail::Now(FsError::InvalidState)),
        },
        None => write_at(cx, rt, handle, buffer, at).map_err(Fail::Now),
    };
    result(cx, rt, r)
}

fn truncate(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo, open: &Open) -> Res<Value> {
    let (handle, size) = (number(call.arg(0)), number(call.arg(1)));
    let r = match open.file(handle) {
        Some(mut file) => file.truncate(&Services(cx), size).map(|()| size),
        None => ask(cx, FsCall::AccessTruncate { handle, size }).map(|_| size).map_err(Fail::Now),
    };
    result(cx, rt, r)
}

fn size(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo, open: &Open) -> Res<Value> {
    let handle = number(call.arg(0));
    let r = match open.file(handle) {
        Some(file) => Ok(file.size()),
        None => ask(cx, FsCall::AccessSize { handle })
            .map(|a| match a {
                FsAnswer::Size(n) => n,
                _ => 0,
            })
            .map_err(Fail::Now),
    };
    result(cx, rt, r)
}

fn flush(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo, open: &Open) -> Res<Value> {
    let handle = number(call.arg(0));
    let r = match open.file(handle) {
        Some(mut file) => file.flush(&Services(cx)).map(|()| 0),
        None => ask(cx, FsCall::AccessFlush { handle }).map(|_| 0).map_err(Fail::Now),
    };
    result(cx, rt, r)
}

fn close(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo, _: &Open) -> Res<Value> {
    let handle = number(call.arg(0));
    held::released(handle);
    // La respuesta llega despues de las de todo lo mandado antes.
    let r = ask(cx, FsCall::AccessClose { handle }).map(|_| 0).map_err(Fail::Now);
    result(cx, rt, r)
}

type Native = fn(&Rc<Cx>, &mut Runtime, &CallInfo, &Open) -> Res<Value>;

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
        let v = rt.new_function(name, arity, move |rt, call| f(&c, rt, call, &keep));
        rt.define_property(n, name, v, false).map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}
