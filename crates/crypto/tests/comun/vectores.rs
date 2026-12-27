//! Lectura de los vectores de Wycheproof y su recuento, compartida por la suite (`tests/wycheproof.rs`) y la prueba de
//! la aritmetica propia (`src/propio_tests.rs`), que la incluye con `#[path]`.

use std::path::Path;

// ---- JSON minimo (solo para leer los vectores) ----

#[derive(Debug, Clone)]
pub enum J {
    Null,
    Bool,
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn get(&self, k: &str) -> Option<&J> {
        match self {
            J::Obj(m) => m.iter().find(|(n, _)| n == k).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn s(&self, k: &str) -> &str {
        match self.get(k) {
            Some(J::Str(s)) => s,
            _ => "",
        }
    }
    pub fn n(&self, k: &str) -> u32 {
        match self.get(k) {
            Some(J::Num(n)) => *n as u32,
            _ => 0,
        }
    }
    pub fn arr(&self, k: &str) -> &[J] {
        match self.get(k) {
            Some(J::Arr(a)) => a,
            _ => &[],
        }
    }
    pub fn hex(&self, k: &str) -> Vec<u8> {
        hex(self.s(k))
    }
}

pub fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap_or(0)).collect()
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn value(&mut self, depth: u32) -> Option<J> {
        if depth > 64 {
            return None;
        }
        self.ws();
        let c = *self.s.get(self.i)?;
        match c {
            b'{' => {
                self.i += 1;
                let mut m = Vec::new();
                loop {
                    self.ws();
                    if self.s.get(self.i) == Some(&b'}') {
                        self.i += 1;
                        return Some(J::Obj(m));
                    }
                    let J::Str(k) = self.value(depth + 1)? else { return None };
                    self.ws();
                    self.i += 1; // ':'
                    let v = self.value(depth + 1)?;
                    m.push((k, v));
                    self.ws();
                    if self.s.get(self.i) == Some(&b',') {
                        self.i += 1;
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                loop {
                    self.ws();
                    if self.s.get(self.i) == Some(&b']') {
                        self.i += 1;
                        return Some(J::Arr(a));
                    }
                    a.push(self.value(depth + 1)?);
                    self.ws();
                    if self.s.get(self.i) == Some(&b',') {
                        self.i += 1;
                    }
                }
            }
            b'"' => {
                self.i += 1;
                let mut out = String::new();
                loop {
                    let c = *self.s.get(self.i)?;
                    self.i += 1;
                    match c {
                        b'"' => return Some(J::Str(out)),
                        b'\\' => {
                            let e = *self.s.get(self.i)?;
                            self.i += 1;
                            match e {
                                b'n' => out.push('\n'),
                                b't' => out.push('\t'),
                                b'u' => {
                                    let h = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
                                    self.i += 4;
                                    out.push(char::from_u32(u32::from_str_radix(h, 16).ok()?).unwrap_or('?'));
                                }
                                c => out.push(c as char),
                            }
                        }
                        _ => {
                            let start = self.i - 1;
                            let mut end = self.i;
                            while end < self.s.len() && self.s[end] != b'"' && self.s[end] != b'\\' {
                                end += 1;
                            }
                            out.push_str(std::str::from_utf8(&self.s[start..end]).ok()?);
                            self.i = end;
                        }
                    }
                }
            }
            b't' => {
                self.i += 4;
                Some(J::Bool)
            }
            b'f' => {
                self.i += 5;
                Some(J::Bool)
            }
            b'n' => {
                self.i += 4;
                Some(J::Null)
            }
            _ => {
                let start = self.i;
                while self.i < self.s.len() && matches!(self.s[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok().map(J::Num)
            }
        }
    }
}

pub fn load(dir: &Path, file: &str) -> Option<J> {
    let text = std::fs::read(dir.join(file)).ok()?;
    P { s: &text, i: 0 }.value(0)
}

/// Resultado de un caso: `Some(true)` si se comporto como pide el vector.
pub fn judge(result: &str, ok: bool) -> bool {
    match result {
        "valid" => ok,
        "invalid" => !ok,
        _ => true,
    }
}

#[derive(Default)]
pub struct Tally {
    pub pass: u64,
    pub fail: Vec<String>,
}

pub fn run_family(dir: &Path, files: &[&str], tally: &mut Tally, case: &mut dyn FnMut(&J, &J) -> Option<bool>) {
    for f in files {
        let Some(doc) = load(dir, f) else {
            tally.fail.push(format!("{f}: no se pudo leer"));
            continue;
        };
        for g in doc.arr("testGroups") {
            for t in g.arr("tests") {
                let Some(ok) = case(g, t) else { continue };
                if judge(t.s("result"), ok) {
                    tally.pass += 1;
                } else {
                    tally.fail.push(format!("{f} #{} ({}): {}", t.n("tcId"), t.s("result"), t.s("comment")));
                }
            }
        }
    }
}

/// Lo que no puede hacer su trabajo lo dice para `cargo x probar`: `println!` lo retiene el arnes
/// y contaria como superado.
pub fn omitida(motivo: impl std::fmt::Display) {
    let prueba = std::thread::current().name().unwrap_or("?").to_string();
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {prueba}: {motivo}\n").as_bytes());
}
