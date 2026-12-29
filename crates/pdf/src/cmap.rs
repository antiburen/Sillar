//! CMaps (ISO 32000-1, 9.7.5 y 9.10.3): los incrustados de codificacion y los `ToUnicode`. Se leen
//! con el lexico de PDF, sin ejecutar PostScript; las entradas estan acotadas.

use crate::Limits;
use crate::lexer::{Lexer, Token};

/// Rangos (de espacio de codigos, a CID o a Unicode) que se leen como mucho.
const MAX_CMAP_ENTRIES: usize = 1 << 17;
/// Rangos de espacio de codigos (la norma permite pocos).
const MAX_CODESPACES: usize = 64;

/// Codigos `lo..=hi` (con su longitud en la parte alta de la clave) y el valor del primero.
#[derive(Clone, Copy)]
struct Range {
    lo: u64,
    hi: u64,
    value: u32,
}

#[derive(Default)]
pub(crate) struct CMap {
    /// Longitud y bytes minimo y maximo de cada espacio de codigos.
    spaces: Vec<(usize, [u8; 4], [u8; 4])>,
    cids: Vec<Range>,
    unicode: Vec<Range>,
    pub(crate) vertical: bool,
    /// `usecmap` de `Identity-H/V`: lo no definido es la identidad.
    pub(crate) identity: bool,
}

/// Clave de un codigo de `len` bytes.
pub(crate) fn key(len: usize, code: u32) -> u64 {
    (len as u64) << 32 | code as u64
}

/// El codigo de `bytes` (hasta 4), de mas a menos significativo.
pub(crate) fn code_of(bytes: &[u8]) -> u32 {
    bytes.iter().take(4).fold(0, |v, &b| v << 8 | b as u32)
}

/// El caracter de un destino de `ToUnicode` (UTF-16BE). De las ligaduras latinas se da su caracter.
fn first_char(s: &[u8]) -> Option<char> {
    let units: Vec<u16> = s.as_chunks::<2>().0.iter().take(4).map(|c| u16::from_be_bytes(*c)).collect();
    let text: String = char::decode_utf16(units).map_while(Result::ok).collect();
    match text.as_str() {
        "ff" => Some('\u{FB00}'),
        "fi" => Some('\u{FB01}'),
        "fl" => Some('\u{FB02}'),
        "ffi" => Some('\u{FB03}'),
        "ffl" => Some('\u{FB04}'),
        t => t.chars().next(),
    }
}

fn find(ranges: &[Range], k: u64) -> Option<u32> {
    let i = ranges.partition_point(|r| r.lo <= k).checked_sub(1)?;
    let r = ranges[i];
    (k <= r.hi).then(|| r.value.wrapping_add((k - r.lo) as u32))
}

impl CMap {
    pub(crate) fn parse(data: &[u8], limits: &Limits) -> CMap {
        let mut map = CMap::default();
        let mut lx = Lexer::new(data, limits);
        // Operandos de la seccion abierta, y el ultimo nombre visto fuera de ellas.
        let mut section: Option<&[u8]> = None;
        let mut args: Vec<Token> = Vec::new();
        let mut name: Vec<u8> = Vec::new();
        let mut in_array: Option<Vec<Vec<u8>>> = None;
        loop {
            let t = match lx.next_token() {
                Ok(Some((_, t))) => t,
                Ok(None) => break,
                Err(_) => {
                    let at = lx.pos();
                    lx.set_pos(at + 1);
                    continue;
                }
            };
            if map.spaces.len() + map.cids.len() + map.unicode.len() >= MAX_CMAP_ENTRIES {
                break;
            }
            let Some(kind) = section else {
                match t {
                    Token::Name(n) => name = n,
                    Token::Int(v) if name == b"WMode" => map.vertical = v == 1,
                    Token::Keyword(b"usecmap") => map.identity |= name.starts_with(b"Identity-"),
                    Token::Keyword(k) => {
                        if let Some(s) = k.strip_prefix(b"begin")
                            && matches!(s, b"codespacerange" | b"cidrange" | b"cidchar" | b"bfrange" | b"bfchar")
                        {
                            section = Some(s);
                            args.clear();
                        }
                    }
                    _ => {}
                }
                continue;
            };
            match t {
                Token::Keyword(k) if k.starts_with(b"end") => {
                    section = None;
                    in_array = None;
                    continue;
                }
                Token::ArrayOpen => {
                    in_array = Some(Vec::new());
                    continue;
                }
                Token::Str(s) => match &mut in_array {
                    Some(a) => {
                        if a.len() < 65_536 {
                            a.push(s);
                        }
                        continue;
                    }
                    None => args.push(Token::Str(s)),
                },
                Token::ArrayClose => {
                    // `lo hi [dst...]`: un destino por codigo.
                    if let (Some(a), [Token::Str(lo), Token::Str(hi)]) = (in_array.take(), args.as_slice()) {
                        let (len, lo, hi) = (lo.len(), code_of(lo), code_of(hi));
                        for (i, dst) in a.iter().enumerate().take(MAX_CMAP_ENTRIES - map.unicode.len()) {
                            let Some(code) = lo.checked_add(i as u32).filter(|&c| c <= hi) else { break };
                            if let Some(c) = first_char(dst) {
                                map.unicode.push(Range { lo: key(len, code), hi: key(len, code), value: c as u32 });
                            }
                        }
                    }
                    args.clear();
                    continue;
                }
                t => args.push(t),
            }
            let need = if matches!(kind, b"cidrange" | b"bfrange") { 3 } else { 2 };
            if args.len() < need {
                continue;
            }
            match (kind, args.as_slice()) {
                (b"codespacerange", [Token::Str(lo), Token::Str(hi)]) if (1..=4).contains(&lo.len()) && lo.len() == hi.len() => {
                    if map.spaces.len() < MAX_CODESPACES {
                        let (mut a, mut b) = ([0; 4], [0; 4]);
                        a[..lo.len()].copy_from_slice(lo);
                        b[..hi.len()].copy_from_slice(hi);
                        map.spaces.push((lo.len(), a, b));
                    }
                }
                (b"cidrange", [Token::Str(lo), Token::Str(hi), Token::Int(cid)]) => {
                    map.cids.push(Range { lo: key(lo.len(), code_of(lo)), hi: key(lo.len(), code_of(hi)), value: (*cid).clamp(0, 65_535) as u32 });
                }
                (b"cidchar", [Token::Str(c), Token::Int(cid)]) => {
                    let k = key(c.len(), code_of(c));
                    map.cids.push(Range { lo: k, hi: k, value: (*cid).clamp(0, 65_535) as u32 });
                }
                (b"bfchar", [Token::Str(c), Token::Str(dst)]) => {
                    if let Some(v) = first_char(dst) {
                        let k = key(c.len(), code_of(c));
                        map.unicode.push(Range { lo: k, hi: k, value: v as u32 });
                    }
                }
                (b"bfrange", [Token::Str(lo), Token::Str(hi), Token::Str(dst)]) => {
                    if let Some(v) = first_char(dst) {
                        map.unicode.push(Range { lo: key(lo.len(), code_of(lo)), hi: key(lo.len(), code_of(hi)), value: v as u32 });
                    }
                }
                _ => {}
            }
            args.clear();
        }
        map.cids.sort_by_key(|r| r.lo);
        map.unicode.sort_by_key(|r| r.lo);
        map
    }

    /// Longitud del codigo con el que empieza `s` segun los espacios de codigos.
    pub(crate) fn code_len(&self, s: &[u8]) -> Option<usize> {
        (1..=4.min(s.len()))
            .find(|&n| self.spaces.iter().any(|(len, lo, hi)| *len == n && s[..n].iter().enumerate().all(|(i, &b)| (lo[i]..=hi[i]).contains(&b))))
    }

    pub(crate) fn cid(&self, len: usize, code: u32) -> Option<u32> {
        find(&self.cids, key(len, code)).filter(|&c| c <= 65_535)
    }

    /// Caracter de un codigo de `len` bytes. Muchos `ToUnicode` declaran otra longitud que la
    /// codificacion: se prueban las dos.
    pub(crate) fn unicode(&self, len: usize, code: u32) -> Option<char> {
        let other = if len == 1 { 2 } else { 1 };
        find(&self.unicode, key(len, code)).or_else(|| find(&self.unicode, key(other, code))).and_then(char::from_u32)
    }

    /// Primer caracter de cada rango, para saber si una letra del sistema los tiene.
    pub(crate) fn samples(&self) -> impl Iterator<Item = char> + '_ {
        self.unicode.iter().filter_map(|r| char::from_u32(r.value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_arrays_and_code_lengths() {
        let data = b"/CIDInit /ProcSet findresource begin\n/WMode 1 def\n2 begincodespacerange <00> <7F> <8000> <FFFF> endcodespacerange\n\
            2 begincidrange <20> <7E> 1 <8000> <80FF> 500 endcidrange\n1 begincidchar <41> 900 endcidchar\n\
            2 beginbfrange <8000> <8002> <0041> <8010> <8011> [<0078> <00660069>] endbfrange\n1 beginbfchar <41> <D835DC00> endbfchar";
        let m = CMap::parse(data, &Limits::default());
        assert!(m.vertical && !m.identity);
        assert_eq!(m.code_len(b"A"), Some(1));
        assert_eq!(m.code_len(&[0x80, 0x01]), Some(2));
        assert_eq!(m.code_len(&[0x80]), None);
        assert_eq!(m.cid(1, 0x20), Some(1));
        assert_eq!(m.cid(1, 0x41), Some(900));
        assert_eq!(m.cid(2, 0x8005), Some(505));
        assert_eq!(m.cid(2, 0x20), None);
        assert_eq!(m.unicode(2, 0x8002), Some('C'));
        assert_eq!(m.unicode(2, 0x8010), Some('x'));
        assert_eq!(m.unicode(2, 0x8011), Some('\u{FB01}'));
        assert_eq!(m.unicode(1, 0x41), Some('\u{1D400}'));
        assert_eq!(m.unicode(2, 0x9000), None);
    }

    #[test]
    fn garbage_does_not_panic() {
        for data in [&b"begincidrange <> <FFFFFFFFFF> 9999999999 endcidrange"[..], b"beginbfrange [ [ ] <", b"usecmap begincodespacerange <00> <0000>"] {
            let m = CMap::parse(data, &Limits::default());
            assert!(m.code_len(b"\0\0\0\0").is_none() || !data.is_empty());
        }
    }
}
