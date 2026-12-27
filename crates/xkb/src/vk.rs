//! La tecla virtual (el `keyCode` web, que el motor y el navegador ya esperan) y la posicion (juego de codigos 1
//! con su marca de extendida) a partir del codigo de evdev y de los simbolos.

use crate::keysym::Sym;

/// Codigo de exploracion y si es de las extendidas. Las que no tienen uno conocido dan 0.
pub fn scancode(code: u32) -> (u16, bool) {
    let extended = |v: u16| (v, true);
    match code {
        // Bloq Num lleva la marca de extendida, como en los mensajes de Windows.
        69 => extended(0x45),
        1..=88 => (code as u16, false),
        89 => (0x73, false),
        96 => extended(0x1C),
        97 => extended(0x1D),
        98 => extended(0x35),
        99 => extended(0x37),
        100 => extended(0x38),
        102 => extended(0x47),
        103 => extended(0x48),
        104 => extended(0x49),
        105 => extended(0x4B),
        106 => extended(0x4D),
        107 => extended(0x4F),
        108 => extended(0x50),
        109 => extended(0x51),
        110 => extended(0x52),
        111 => extended(0x53),
        113 => extended(0x20),
        114 => extended(0x2E),
        115 => extended(0x30),
        119 => (0x45, false),
        121 => (0x7E, false),
        124 => (0x7D, false),
        125 => extended(0x5B),
        126 => extended(0x5C),
        127 => extended(0x5D),
        _ => (0, false),
    }
}

/// La letra que hay en esa posicion en un teclado latino corriente.
fn position_letter(code: u32) -> Option<u8> {
    let row = |first: u32, letters: &[u8]| code.checked_sub(first).and_then(|i| letters.get(i as usize).copied());
    row(16, b"QWERTYUIOP").or_else(|| row(30, b"ASDFGHJKL")).or_else(|| row(44, b"ZXCVBNM"))
}

fn function(sym: Sym) -> Option<u16> {
    let vk = match sym.0 {
        0xFF08 => 0x08,
        0xFF09 | 0xFE20 | 0xFF89 => 0x09,
        0xFF0B | 0xFF9D => 0x0C,
        0xFF0D | 0xFF8D => 0x0D,
        0xFFE1 | 0xFFE2 => 0x10,
        0xFFE3 | 0xFFE4 => 0x11,
        // Alt, Meta y AltGr.
        0xFFE7..=0xFFEA | 0xFE03 => 0x12,
        0xFF13 => 0x13,
        0xFFE5 => 0x14,
        0xFF1B => 0x1B,
        0x20 => 0x20,
        0xFF55 | 0xFF9A => 0x21,
        0xFF56 | 0xFF9B => 0x22,
        0xFF57 | 0xFF9C => 0x23,
        0xFF50 | 0xFF95 => 0x24,
        0xFF51 | 0xFF96 => 0x25,
        0xFF52 | 0xFF97 => 0x26,
        0xFF53 | 0xFF98 => 0x27,
        0xFF54 | 0xFF99 => 0x28,
        0xFF61 => 0x2C,
        0xFF63 | 0xFF9E => 0x2D,
        0xFFFF | 0xFF9F => 0x2E,
        0xFFEB => 0x5B,
        0xFFEC => 0x5C,
        0xFF67 => 0x5D,
        0xFFB0..=0xFFB9 => 0x60 + (sym.0 - 0xFFB0) as u16,
        0xFFAA => 0x6A,
        0xFFAB => 0x6B,
        0xFFAC => 0x6C,
        0xFFAD => 0x6D,
        0xFFAE => 0x6E,
        0xFFAF => 0x6F,
        // F1 a F24.
        0xFFBE..=0xFFD5 => 0x70 + (sym.0 - 0xFFBE) as u16,
        0xFF7F => 0x90,
        0xFF14 => 0x91,
        _ => return None,
    };
    Some(vk)
}

/// La tecla de puntuacion que escribe ese caracter en un teclado estadounidense.
fn punctuation(c: char) -> Option<u16> {
    let vk = match c {
        ';' | ':' => 0xBA,
        '=' | '+' => 0xBB,
        ',' => 0xBC,
        '-' | '_' => 0xBD,
        '.' => 0xBE,
        '/' | '?' => 0xBF,
        '`' | '~' => 0xC0,
        '[' | '{' => 0xDB,
        '\\' | '|' => 0xDC,
        ']' | '}' => 0xDD,
        '\'' | '"' => 0xDE,
        '<' | '>' => 0xE2,
        _ => return None,
    };
    Some(vk)
}

fn position_punctuation(code: u32) -> u16 {
    match code {
        12 => 0xBD,
        13 => 0xBB,
        26 => 0xDB,
        27 => 0xDD,
        39 => 0xBA,
        40 => 0xDE,
        41 => 0xC0,
        43 => 0xDC,
        51 => 0xBC,
        52 => 0xBE,
        53 => 0xBF,
        86 => 0xE2,
        _ => 0,
    }
}

/// Lo que da Windows a las teclas de signos de una distribucion que no es la estadounidense, por codigo de evdev.
type Layout = &'static [(u32, u16)];

/// Espanol (Espana), aleman y frances, reconocidas por las teclas que las distinguen. De las demas no se sabe:
/// vale la regla general. De la latinoamericana, solo la tecla de la enie.
pub fn layout(base: impl Fn(u32) -> Sym) -> Layout {
    let at = |code: u32| base(code).to_char();
    match (at(39), at(12), at(13)) {
        (Some('ñ'), Some('\''), Some('¡')) => {
            &[(12, 0xDB), (13, 0xDD), (26, 0xBA), (27, 0xBB), (39, 0xC0), (40, 0xDE), (41, 0xDC), (43, 0xBF), (51, 0xBC), (52, 0xBE), (53, 0xBD), (86, 0xE2)]
        }
        (Some('ñ'), Some('\''), Some('¿')) => &[(39, 0xC0)],
        (Some('ö'), Some('ß'), _) => {
            &[(12, 0xDB), (13, 0xDD), (26, 0xBA), (27, 0xBB), (39, 0xC0), (40, 0xDE), (41, 0xDC), (43, 0xBF), (51, 0xBC), (52, 0xBE), (53, 0xBD), (86, 0xE2)]
        }
        (_, Some(')'), Some('=')) if at(16) == Some('a') && at(2) == Some('&') => {
            &[(12, 0xDB), (13, 0xBB), (26, 0xDD), (27, 0xBA), (40, 0xC0), (41, 0xDE), (43, 0xDC), (50, 0xBC), (51, 0xBE), (52, 0xBF), (53, 0xDF), (86, 0xE2)]
        }
        _ => &[],
    }
}

/// `sym`: lo que sale con los modificadores actuales; `base`: sin ellos en el grupo activo; `latin`: la letra
/// latina sin modificadores de algun otro grupo, para los alfabetos que no lo son; `layout`: la del grupo
/// activo ([`layout`]). 0 si no hay ninguna.
pub fn virtual_key(code: u32, sym: Sym, base: Sym, latin: Option<char>, layout: Layout) -> u16 {
    // El teclado numerico cambia con Bloq Num: manda lo que sale.
    if sym.is_keypad()
        && let Some(vk) = function(sym)
    {
        return vk;
    }
    if let Some(vk) = function(base) {
        return vk;
    }
    let c = base.to_char();
    if let Some(c) = c.filter(char::is_ascii_alphabetic) {
        return u16::from(c.to_ascii_uppercase() as u8);
    }
    // La fila de cifras, lleven lo que lleven encima.
    if (2..=11).contains(&code) {
        return u16::from(b"1234567890"[code as usize - 2]);
    }
    if let Some(c) = c.filter(char::is_ascii_digit) {
        return c as u16;
    }
    // Un signo de otra escritura (desde el griego): la latina de otro grupo o la de la posicion. En el
    // singales o el tailandes, las vocales y los tonos no cuentan como letras.
    if c.is_some_and(|c| c >= '\u{370}') {
        if let Some(l) = latin {
            return u16::from(l.to_ascii_uppercase() as u8);
        }
        if let Some(l) = position_letter(code) {
            return u16::from(l);
        }
    }
    let national = layout.iter().find(|l| l.0 == code).map(|l| l.1);
    national.or_else(|| c.and_then(punctuation)).unwrap_or_else(|| position_punctuation(code))
}
