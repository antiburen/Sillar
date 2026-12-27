//! Los patrones de CLDR (texto fijo y argumentos `{n}`) y las partes de un texto formateado.

/// Una parte de un texto formateado: su tipo (`formatToParts`) y su texto.
pub type Part = (&'static str, String);

/// El texto de las partes, seguido.
pub fn join(parts: &[Part]) -> String {
    parts.iter().map(|p| p.1.as_str()).collect()
}

/// Trozo de un patron de CLDR: texto fijo o argumento `{n}`.
pub enum Piece<'a> {
    Lit(&'a str),
    Arg(usize),
}

/// Divide un patron de CLDR en texto fijo y argumentos `{0}`, `{1}`...
pub fn pieces(pattern: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut rest = pattern;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else { break };
        if i > 0 {
            out.push(Piece::Lit(&rest[..i]));
        }
        if let Ok(n) = rest[i + 1..i + j].parse::<usize>() {
            out.push(Piece::Arg(n));
        }
        rest = &rest[i + j + 1..];
    }
    if !rest.is_empty() {
        out.push(Piece::Lit(rest));
    }
    out
}

/// Sustituye los argumentos de un patron por cadenas.
pub fn fill_str(pattern: &str, args: &[&str]) -> String {
    let mut s = String::with_capacity(pattern.len() + args.iter().map(|a| a.len()).sum::<usize>());
    for p in pieces(pattern) {
        match p {
            Piece::Lit(l) => s.push_str(l),
            Piece::Arg(i) => s.push_str(args.get(i).copied().unwrap_or("")),
        }
    }
    s
}
