//! Los dos manejadores de cache de `fetch`: `api/request/resources/cache.py` (apunta las cabeceras
//! condicionales que le llegan) y `http-cache/resources/http-cache.py` (contesta lo que cada paso
//! de la prueba pide en su cabecera `Test-Requests` y apunta lo que recibio).

use super::{Reply, Request, Server, base64, json_string, unbase64};

/// Valor JSON, lo justo para `Test-Requests`.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Map(m) => m.iter().find(|e| e.0 == key).map(|e| &e.1),
            _ => None,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Json::Text(t) => Some(t),
            _ => None,
        }
    }

    fn list(&self) -> &[Json] {
        match self {
            Json::List(l) => l,
            _ => &[],
        }
    }
}

/// Anidamiento maximo de lo que se analiza.
const MAX_DEPTH: usize = 16;

fn parse(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, depth: usize) -> Option<Json> {
    let space = |c: &mut std::iter::Peekable<std::str::Chars<'_>>| while c.next_if(|x| x.is_ascii_whitespace()).is_some() {};
    space(chars);
    if depth > MAX_DEPTH {
        return None;
    }
    let out = match chars.peek()? {
        '"' => Json::Text(string(chars)?),
        '[' => {
            chars.next();
            let mut list = Vec::new();
            loop {
                space(chars);
                if chars.next_if_eq(&']').is_some() {
                    break;
                }
                list.push(parse(chars, depth + 1)?);
                space(chars);
                chars.next_if_eq(&',');
            }
            Json::List(list)
        }
        '{' => {
            chars.next();
            let mut map = Vec::new();
            loop {
                space(chars);
                if chars.next_if_eq(&'}').is_some() {
                    break;
                }
                let key = string(chars)?;
                space(chars);
                chars.next_if_eq(&':')?;
                map.push((key, parse(chars, depth + 1)?));
                space(chars);
                chars.next_if_eq(&',');
            }
            Json::Map(map)
        }
        _ => {
            let mut word = String::new();
            while let Some(c) = chars.next_if(|c| c.is_ascii_alphanumeric() || "+-.".contains(*c)) {
                word.push(c);
            }
            match word.as_str() {
                "null" => Json::Null,
                "true" => Json::Bool(true),
                "false" => Json::Bool(false),
                n => Json::Number(n.parse().ok()?),
            }
        }
    };
    Some(out)
}

fn string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<String> {
    chars.next_if_eq(&'"')?;
    let mut units: Vec<u16> = Vec::new();
    let mut buf = [0u16; 2];
    loop {
        let c = match chars.next()? {
            '"' => return Some(String::from_utf16_lossy(&units)),
            '\\' => match chars.next()? {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'u' => {
                    let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                    units.push(u16::from_str_radix(&hex, 16).ok()?);
                    continue;
                }
                other => other,
            },
            other => other,
        };
        units.extend_from_slice(c.encode_utf16(&mut buf));
    }
}

/// `%a, %d %b %Y %H:%M:%S GMT` de `now + delta` segundos.
fn http_date(delta: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) + delta;
    let (days, secs) = (now.div_euclid(86_400), now.rem_euclid(86_400));
    // Fecha civil a partir de los dias desde 1970-01-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{}, {day:02} {} {year:04} {:02}:{:02}:{:02} GMT",
        DAYS[days.rem_euclid(7) as usize],
        MONTHS[(month - 1) as usize],
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

impl Server {
    pub(super) fn request_cache_handler(&self, req: &Request) -> Reply {
        let mut r = Reply::ok(Vec::new());
        let key = format!("cache.py:{}", req.get("token").unwrap_or_default());
        if req.has("querystate") {
            r.set("Content-Type", "text/plain");
            r.body = match self.stash.borrow_mut().remove(&key) {
                Some(l) => format!("[{l}]").into_bytes(),
                None => b"null".to_vec(),
            };
            return r;
        }
        let inm = req.header("If-None-Match");
        let ims = req.header("If-Modified-Since");
        let mut state = Vec::new();
        if !req.has("ignore") {
            for (name, value) in
                [("If-None-Match", inm), ("If-Modified-Since", ims), ("Pragma", req.header("Pragma")), ("Cache-Control", req.header("Cache-Control"))]
            {
                if let Some(v) = value {
                    state.push(format!("{}: {}", json_string(name), json_string(v)));
                }
            }
        }
        let entry = format!("{{{}}}", state.join(", "));
        self.stash.borrow_mut().entry(key).and_modify(|l| *l = format!("{l},{entry}")).or_insert(entry);
        let tag = req.get("tag").map(|t| format!("\"{t}\""));
        let date = req.get("date");
        if let Some(t) = &tag {
            r.set("ETag", t.clone());
        } else if let Some(d) = &date {
            r.set("Last-Modified", d.clone());
        }
        for (arg, header) in [("expires", "Expires"), ("vary", "Vary"), ("cache_control", "Cache-Control")] {
            if let Some(v) = req.get(arg) {
                r.set(header, v);
            }
        }
        r.set("Access-Control-Allow-Origin", "*");
        if let Some(to) = req.get("redirect") {
            r.set("Location", to);
            (r.status, r.text) = (302, "Redirect".into());
        } else if (inm.is_some() && inm == tag.as_deref()) || (ims.is_some() && ims == date.as_deref()) {
            (r.status, r.text) = (304, "Not Modified".into());
        } else {
            r.set("Content-Type", "text/plain");
            r.body = req.get("content").unwrap_or_default().into_bytes();
        }
        r
    }

    pub(super) fn http_cache_handler(&self, req: &Request) -> Reply {
        let mut r = Reply::ok(Vec::new());
        r.set("Access-Control-Allow-Credentials", "true");
        let uuid = req.get("uuid").unwrap_or_default();
        if req.method == "OPTIONS" {
            r.set("Access-Control-Allow-Origin", req.header("Origin").unwrap_or("*"));
            r.set("Access-Control-Allow-Methods", "GET");
            r.set("Access-Control-Allow-Headers", req.header("Access-Control-Request-Headers").unwrap_or("*"));
            r.set("Access-Control-Max-Age", "86400");
            return r;
        }
        let key = format!("http-cache.py:{uuid}");
        match req.get("dispatch").as_deref() {
            Some("state") => {
                r.set("Content-Type", "text/plain");
                r.body = match self.stash.borrow_mut().remove(&key) {
                    Some(l) => format!("[{l}]").into_bytes(),
                    None => b"null".to_vec(),
                };
                return r;
            }
            Some("test") if !uuid.is_empty() => {}
            _ => return Reply::new(404, "Not Found"),
        }
        let count_key = format!("{key}:n");
        let count: usize = self.stash.borrow().get(&count_key).and_then(|n| n.parse().ok()).unwrap_or(0);
        let text = req.header("Test-Requests").and_then(unbase64).and_then(|b| String::from_utf8(b).ok());
        let Some(requests) = text.and_then(|t| parse(&mut t.chars().peekable(), 0)) else { return Reply::new(400, "Bad Request") };
        let Some(config) = requests.list().get(count) else { return Reply::new(404, "Not Found") };
        let mut noted = Vec::new();
        for header in config.get("response_headers").map_or(&[][..], Json::list) {
            let (Some(name), Some(value)) = (header.list().first().and_then(Json::text), header.list().get(1)) else { continue };
            let lower = name.to_ascii_lowercase();
            let value = match value {
                Json::Text(v) if matches!(lower.as_str(), "location" | "content-location") => match v.is_empty() {
                    true => req.url.as_str().to_string(),
                    false => format!("{}&target={v}", req.url.as_str()),
                },
                Json::Text(v) => v.clone(),
                Json::Number(n) if matches!(lower.as_str(), "date" | "expires" | "last-modified") => http_date(*n as i64),
                Json::Number(n) => n.to_string(),
                _ => continue,
            };
            r.set(name, value.clone());
            if matches!(lower.as_str(), "content-type" | "access-control-allow-origin" | "last-modified" | "etag") {
                noted.push((lower, value));
            }
        }
        let fields = |l: &[(String, String)]| {
            let l: Vec<String> = l.iter().map(|(n, v)| format!("{}: {}", json_string(n), json_string(v))).collect();
            format!("{{{}}}", l.join(", "))
        };
        let sent: Vec<(String, String)> = req.headers.iter().map(|(n, v)| (n.to_ascii_lowercase(), v.clone())).collect();
        let entry =
            format!("{{\"request_method\": {}, \"request_headers\": {}, \"response_headers\": {}}}", json_string(req.method), fields(&sent), fields(&noted));
        let mut stash = self.stash.borrow_mut();
        // Las cabeceras de la primera respuesta, para validar contra ellas.
        let first_key = format!("{key}:primera");
        if count == 0 {
            stash.insert(first_key.clone(), base64(fields(&noted).as_bytes()));
        }
        stash.entry(key).and_modify(|l| *l = format!("{l},{entry}")).or_insert(entry);
        stash.insert(count_key, (count + 1).to_string());
        let first = stash.get(&first_key).and_then(|s| unbase64(s)).and_then(|b| String::from_utf8(b).ok());
        drop(stash);
        let first = first.and_then(|t| parse(&mut t.chars().peekable(), 0)).unwrap_or(Json::Null);
        for (name, default) in [("Access-Control-Allow-Origin", "*"), ("Content-Type", "text/plain")] {
            if !noted.iter().any(|h| h.0.eq_ignore_ascii_case(name)) {
                r.set(name, default);
            }
        }
        r.set("Server-Request-Count", (count + 1).to_string());
        let status = config.get("response_status").map(Json::list);
        let mut code = status.and_then(|s| s.first()).and_then(|c| match c {
            Json::Number(n) => Some(*n as u16),
            _ => None,
        });
        let mut phrase = status.and_then(|s| s.get(1)).and_then(Json::text).unwrap_or("OK").to_string();
        if config.get("expected_type").and_then(Json::text).is_some_and(|t| t.ends_with("validated")) {
            let same = |stored: &str, sent: &str| first.get(stored).and_then(Json::text).is_some_and(|v| req.header(sent) == Some(v));
            (code, phrase) = match same("last-modified", "If-Modified-Since") || same("etag", "If-None-Match") {
                true => (Some(304), "Not Modified".into()),
                false => (Some(999), "304 Not Generated".into()),
            };
        }
        (r.status, r.text) = (code.unwrap_or(200), phrase);
        if !matches!(r.status, 204 | 304) {
            r.body = config.get("response_body").and_then(Json::text).map_or(uuid, str::to_string).into_bytes();
        }
        r
    }
}
