//! Manejadores en Python de `clear-site-data/`, escritos en Rust.

use super::service_workers::{crc32, zlib_stored};
use super::{Reply, Request, Server};

const DIR: &str = "/clear-site-data/support/";

/// Un PNG en negro de `width` x `height`, para mirar por su tamano si se sirvio de la cache.
fn png(width: u32, height: u32) -> Vec<u8> {
    let chunk = |out: &mut Vec<u8>, kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let body = [kind, data].concat();
        out.extend(&body);
        out.extend(crc32(&body).to_be_bytes());
    };
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[&width.to_be_bytes()[..], &height.to_be_bytes(), &[8, 2, 0, 0, 0]].concat());
    let rows = vec![0; (height * (1 + width * 3)) as usize];
    chunk(&mut out, b"IDAT", &zlib_stored(&rows));
    chunk(&mut out, b"IEND", &[]);
    out
}

impl Server {
    pub(super) fn clear_site_data_handler(&self, path: &str, req: &Request) -> Option<Reply> {
        let name = path.strip_prefix(DIR)?;
        let mut r = Reply::ok(Vec::new());
        r.set("Content-Type", "text/html");
        match name {
            "echo-clear-site-data.py" => {
                // Un tipo por parametro, sin repetir, como las claves de `request.GET`.
                let mut types: Vec<String> = Vec::new();
                for (k, _) in req.url.search_params().iter() {
                    if !types.iter().any(|t| t == k) {
                        types.push(k.to_string());
                    }
                }
                let list: Vec<String> = types.iter().map(|t| format!("\"{t}\"")).collect();
                r.add("Clear-Site-Data", list.join(","));
                // La pagina que informa viene en el propio manejador.
                let source = std::fs::read_to_string(self.root.join("clear-site-data/support/echo-clear-site-data.py")).ok()?;
                r.body = source.split_once("u\"\"\"")?.1.split_once("\"\"\"")?.0.into();
            }
            "clear-site-data-cookie.py" => {
                let header = format!("\"{}\"", req.get("target").unwrap_or_else(|| "*".into()));
                let cookie = "testSetWithClear=true";
                if req.get("location").as_deref() == Some("after") {
                    r.add("Clear-Site-Data", header);
                    r.add("Set-Cookie", cookie);
                } else {
                    r.add("Set-Cookie", cookie);
                    r.add("Clear-Site-Data", header);
                }
                r.body = b"<script>window.opener.postMessage(document.cookie, '*');</script>".to_vec();
            }
            "clear-site-data-cache.py" => return self.clear_cache_page(req),
            "controlled-endpoint.py" => r.body = b"FROM_NETWORK".to_vec(),
            _ => return None,
        }
        Some(r)
    }

    /// `clear-site-data-cache.py`: cada respuesta lleva algo que no se repite, asi que verlo otra
    /// vez es que salio de la cache.
    fn clear_cache_page(&self, req: &Request) -> Option<Reply> {
        let kind = req.get("response")?;
        let helper = req.get("cache_helper").unwrap_or_default();
        let mut clear = req.get("clear");
        if let Some(first) = req.get("clear_first") {
            let key = format!("clear_first:{helper}");
            if self.stash.borrow_mut().remove(&key).is_none() {
                clear = Some(first);
                self.stash.borrow_mut().insert(key, String::new());
            }
        }
        let mut r = Reply::ok(Vec::new());
        r.set(
            "Content-Type",
            match kind.as_str() {
                "json" => "application/json",
                "image" => "image/png",
                "css" => "text/css",
                "js" => "text/javascript",
                _ => "text/html",
            },
        );
        r.add("Access-Control-Allow-Origin", "*");
        r.add("Cache-Control", if req.has("cache") { "public, max-age=31536000, immutable" } else { "no-store" });
        if let Some(c) = clear {
            r.add("Clear-Site-Data", format!("\"{}\"", if c == "all" { "*" } else { &c }));
        }
        let path = req.url.path();
        let again = |what: &str| format!("{path}?response={what}&cache&cache_helper={helper}");
        let unique = self.uuid();
        let tail = |url: &str| format!("<body>{url}</body>");
        let body = match kind.as_str() {
            "single_html" => match req.get("iframe") {
                // Lo que diga el marco sube a quien abrio la ventana.
                Some(frame) => format!(
                    "<script>addEventListener('message', e => {{ (window.opener || window.parent).postMessage(e.data, '*'); close(); }});</script>\
                     <body><iframe src=\"{}\"></iframe></body>",
                    frame.replace('&', "&amp;").replace('"', "&quot;")
                ),
                None => format!("<script>(window.opener || window.parent).postMessage('{unique}', '*'); close();</script>"),
            },
            "json" => format!("[\"{unique}\"]"),
            "html_embed_json" => {
                format!("<script>fetch('{}').then(r => r.json()).then(u => {{ opener.postMessage(u[0], '*'); close(); }});</script>", again("json"))
            }
            "image" => {
                // El tamano es lo que distingue una respuesta de otra.
                let n = u32::from_str_radix(&unique[unique.len() - 6..], 16).unwrap_or(1);
                r.body = png(n % 61 + 1, n % 53 + 1);
                return Some(r);
            }
            "html_embed_image" => {
                let url = again("image");
                format!(
                    "<script>addEventListener('load', () => {{ const size = i => i.naturalWidth + 'x' + i.naturalHeight; \
                     opener.postMessage(size(a) + '-' + size(b), '*'); }});</script>\
                     <body><img id=\"a\" src=\"{url}&img=0\"><img id=\"b\" src=\"{url}&img=1\"></body>"
                )
            }
            "css" => format!(":root {{ --uuid: \"{unique}\" }}"),
            "html_embed_css" => format!(
                "<!DOCTYPE html><link rel=\"stylesheet\" href=\"{}\"><script>\
                 opener.postMessage(getComputedStyle(document.documentElement).getPropertyValue('--uuid').trim().replaceAll('\"', ''), '*'); \
                 close();</script>{}",
                again("css"),
                tail(path)
            ),
            "js" => format!("opener.postMessage('{unique}', '*'); close();"),
            "html_embed_js" => format!("<script src=\"{}\"></script>{}", again("js"), tail(path)),
            _ => return None,
        };
        r.body = body.into_bytes();
        Some(r)
    }
}
