//! Un `Blob` de la pagina como fuente de un reproductor: sus bytes llegan del documento despues de
//! abrirlo y aqui se sirven por rangos, como una respuesta mas. La pagina puede revocar la URL
//! despues: lo que suena ya no depende de ella.

use sillar_net::{Body, Event, Feed, Feeder, Fetch, Headers, Request, ResponseHead, ResponseType};
use std::io::{self, Read};
use std::ops::Range;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Bytes entregados a un reproductor y aun sin leer, como mucho (mas un trozo).
const WINDOW: usize = 1 << 20;
const CHUNK: usize = 64 << 10;

/// Abre un rango de archivo del `Blob` desde su byte `n`.
pub type OpenAt = Box<dyn Fn(u64) -> io::Result<Box<dyn Read + Send>> + Send + Sync>;

enum Part {
    /// Un tramo de lo que mando la pagina.
    Sent(Range<usize>),
    File {
        len: u64,
        open: OpenAt,
    },
}

pub struct Blob {
    ty: String,
    /// Lo que mando la pagina; mientras vive, sigue contando en el sitio de las subidas.
    sent: Body,
    parts: Vec<Part>,
    len: u64,
}

impl Blob {
    /// `files`: cada rango de archivo, detras de cuantos bytes de `sent` va (en orden) y cuanto
    /// mide. `None` si no encajan.
    pub fn new(ty: String, sent: Body, files: Vec<(u64, u64, OpenAt)>) -> Option<Blob> {
        let have = sent.in_memory().unwrap_or_default().len();
        let (mut parts, mut done, mut len) = (Vec::new(), 0, have as u64);
        for (at, size, open) in files {
            let at = usize::try_from(at).ok().filter(|at| (done..=have).contains(at))?;
            parts.extend([Part::Sent(done..at), Part::File { len: size, open }]);
            (done, len) = (at, len.checked_add(size)?);
        }
        parts.push(Part::Sent(done..have));
        Some(Blob { ty, sent, parts, len })
    }

    /// Da a `out` los bytes desde `from`, en trozos, hasta el final o hasta que no quiera mas.
    fn read_from(&self, mut from: u64, mut out: impl FnMut(Vec<u8>) -> bool) -> io::Result<bool> {
        for part in &self.parts {
            let size = match part {
                Part::Sent(r) => r.len() as u64,
                Part::File { len, .. } => *len,
            };
            if from >= size {
                from -= size;
                continue;
            }
            match part {
                Part::Sent(r) => {
                    let bytes = &self.sent.in_memory().unwrap_or_default()[r.clone()];
                    for chunk in bytes[from as usize..].chunks(CHUNK) {
                        if !out(chunk.to_vec()) {
                            return Ok(false);
                        }
                    }
                }
                Part::File { len, open } => {
                    let mut file = open(from)?.take(len - from);
                    let mut left = len - from;
                    while left > 0 {
                        let mut chunk = vec![0; CHUNK];
                        let n = file.read(&mut chunk)?;
                        // Cambiado o mas corto que al elegirlo: no se sustituye por nada.
                        if n == 0 {
                            return Err(io::ErrorKind::UnexpectedEof.into());
                        }
                        chunk.truncate(n);
                        left -= n as u64;
                        if !out(chunk) {
                            return Ok(false);
                        }
                    }
                }
            }
            from = 0;
        }
        Ok(true)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Donde un reproductor espera su `Blob`. Dentro, `None` si no lo va a haber.
#[derive(Default)]
pub(crate) struct Slot {
    blob: Mutex<Option<Option<Arc<Blob>>>>,
    cv: Condvar,
}

impl Slot {
    /// La primera vez vale; las demas no cambian nada.
    pub(crate) fn fill(&self, blob: Option<Blob>) {
        lock(&self.blob).get_or_insert(blob.map(Arc::new));
        self.cv.notify_all();
    }

    /// La respuesta a `request` (con su `Range`), cuando llegue el `Blob`; `None` si antes se
    /// cerro el reproductor.
    pub(crate) fn fetch(&self, closed: impl Fn() -> bool, request: &Request) -> Option<Fetch> {
        let mut slot = lock(&self.blob);
        let blob = loop {
            if let Some(blob) = &*slot {
                break blob.clone();
            }
            if closed() {
                return None;
            }
            slot = self.cv.wait_timeout(slot, Duration::from_millis(100)).unwrap_or_else(PoisonError::into_inner).0;
        };
        drop(slot);
        let head = |status, text: &str, headers| ResponseHead::supplied(request.url.clone(), None, status, text.into(), headers, ResponseType::Basic);
        let Some(blob) = blob else { return Some(Fetch::stored(head(404, "Not Found", Headers::new()), &[])) };
        let range = request.headers.get("range").and_then(|r| r.strip_prefix("bytes=")?.split('-').next()?.parse::<u64>().ok());
        let from = range.unwrap_or(0);
        if from > 0 && from >= blob.len {
            return Some(Fetch::stored(head(416, "Range Not Satisfiable", Headers::new()), &[]));
        }
        let mut headers = Headers::new();
        headers.append("content-type", &blob.ty);
        let partial = blob.len > 0;
        if partial {
            headers.append("content-range", &format!("bytes {from}-{}/{}", blob.len - 1, blob.len));
        }
        let mut head = if partial { head(206, "Partial Content", headers) } else { head(200, "OK", headers) };
        head.content_length = Some(blob.len - from);
        let (feeder, fetch, flow) = fed();
        // Si no arranca, soltar `feeder` corta la respuesta.
        let _ = std::thread::Builder::new().name("sillar-medios-blob".into()).stack_size(256 << 10).spawn(move || serve(&blob, from, head, feeder, &flow));
        Some(fetch)
    }
}

/// Lo entregado y aun sin leer, y si ya no se lee.
#[derive(Default)]
struct Flow {
    state: Mutex<(usize, bool)>,
    cv: Condvar,
}

fn fed() -> (Feeder, Fetch, Arc<Flow>) {
    let flow = Arc::new(Flow::default());
    let heard = flow.clone();
    let (feeder, fetch) = Fetch::fed(move |f| {
        let mut s = lock(&heard.state);
        match f {
            Feed::Read(n) => s.0 = s.0.saturating_sub(n),
            Feed::Closed => s.1 = true,
        }
        heard.cv.notify_all();
    });
    (feeder, fetch, flow)
}

fn serve(blob: &Blob, from: u64, head: ResponseHead, feeder: Feeder, flow: &Flow) {
    if !feeder.send(Event::Head(Box::new(head))) {
        return;
    }
    let whole = blob.read_from(from, |chunk| {
        let mut s = lock(&flow.state);
        while s.0 > WINDOW && !s.1 {
            s = flow.cv.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        s.0 += chunk.len();
        let closed = s.1;
        drop(s);
        !closed && feeder.send(Event::Data(chunk))
    });
    // Con un error de lectura se suelta `feeder`, que corta la respuesta.
    if matches!(whole, Ok(true)) {
        feeder.send(Event::Done { trailers: Headers::new(), timing: Default::default() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(sent: &[u8], files: Vec<(u64, u64, OpenAt)>) -> Option<Blob> {
        Blob::new("audio/wav".into(), Body::from(sent.to_vec()), files)
    }

    /// Un rango de «archivo» con los bytes de `data`.
    fn file(data: &'static [u8]) -> OpenAt {
        Box::new(move |skip| Ok(Box::new(&data[skip as usize..]) as Box<dyn Read + Send>))
    }

    fn ask(slot: &Slot, from: u64) -> (u16, Option<String>, Vec<u8>) {
        let url = sillar_url::Url::parse("blob:http://a.example/1").unwrap();
        let request = Request::get(url).with_range(from, None, None);
        let (head, body, _) = slot.fetch(|| false, &request).unwrap().collect().unwrap();
        (head.status, head.headers.get("content-range").map(str::to_string), body)
    }

    #[test]
    fn the_pieces_of_a_blob_are_served_from_any_byte() {
        let slot = Slot::default();
        slot.fill(blob(b"abcdef", vec![(2, 3, file(b"XYZ")), (2, 2, file(b"12"))]));
        assert_eq!(ask(&slot, 0), (206, Some("bytes 0-10/11".into()), b"abXYZ12cdef".to_vec()));
        for from in 1..11 {
            assert_eq!(ask(&slot, from).2, &b"abXYZ12cdef"[from as usize..], "desde {from}");
        }
        assert_eq!(ask(&slot, 11).0, 416);
    }

    #[test]
    fn more_than_the_window_arrives_whole() {
        let big: Vec<u8> = (0..3 * WINDOW + 17).map(|i| i as u8).collect();
        let slot = Slot::default();
        slot.fill(blob(&big, Vec::new()));
        assert_eq!(ask(&slot, 5).2, &big[5..]);
    }

    #[test]
    fn without_the_blob_the_source_does_not_exist() {
        let slot = Slot::default();
        slot.fill(None);
        // Lo que llegue despues no lo cambia.
        slot.fill(blob(b"abc", Vec::new()));
        assert_eq!(ask(&slot, 0).0, 404);
        assert!(blob(b"ab", vec![(3, 1, file(b"x"))]).is_none(), "un rango detras de lo que no llego");
        assert!(blob(b"ab", vec![(2, 1, file(b"x")), (1, 1, file(b"x"))]).is_none(), "en desorden");
        let empty = Slot::default();
        assert!(empty.fetch(|| true, &Request::get(sillar_url::Url::parse("blob:x").unwrap())).is_none(), "cerrado mientras esperaba");
    }
}
