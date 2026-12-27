//! Los simbolos de teclado. Los de caracter se guardan por su punto de codigo (Latin-1 tal cual; el resto con
//! la marca `0x0100_0000` del protocolo X) y los de funcion con su valor de X11. Un nombre que no esta en la tabla
//! es un simbolo opaco: no se inventa.

/// Un simbolo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sym(pub u32);

const UNICODE: u32 = 0x0100_0000;

impl Sym {
    pub const NONE: Sym = Sym(0);
    /// Un simbolo que no escribe ni hace nada aqui (`VoidSymbol` o un nombre que no esta en la tabla). Ocupa su
    /// nivel: cuenta para elegir el tipo de la tecla.
    pub(crate) const OPAQUE: Sym = Sym(0x00FF_FFFF);
    /// Una tecla muerta: se sabe que hay algo, pero aun no se compone.
    pub(crate) const DEAD: Sym = Sym(0xFE50);

    pub(crate) fn from_char(c: char) -> Sym {
        let code = u32::from(c);
        Sym(if code <= 0xFF { code } else { UNICODE | code })
    }

    /// El caracter que escribe, incluidos los del teclado numerico; `None` en las teclas de funcion.
    pub fn to_char(self) -> Option<char> {
        let code = match self.0 {
            0x20..=0x7E | 0xA0..=0xFF => self.0,
            0x0100_0020..=0x0100_007E | 0x0100_00A0..=0x0110_FFFF => self.0 - UNICODE,
            // KP_Space, KP_Multiply...KP_9 y KP_Equal.
            0xFF80 => 0x20,
            0xFFAA..=0xFFB9 => self.0 - 0xFF80,
            0xFFBD => 0x3D,
            _ => return None,
        };
        char::from_u32(code)
    }

    pub fn is_keypad(self) -> bool {
        (0xFF80..=0xFFBD).contains(&self.0)
    }

    /// La mayuscula, si es una letra que la tiene.
    pub(crate) fn upper(self) -> Sym {
        self.letter().and_then(upper_of).map_or(self, Sym::from_char)
    }

    pub(crate) fn is_lower(self) -> bool {
        self.letter().and_then(upper_of).is_some()
    }

    pub(crate) fn is_upper(self) -> bool {
        self.letter().and_then(lower_of).is_some()
    }

    fn letter(self) -> Option<char> {
        self.to_char().filter(|_| !self.is_keypad())
    }

    /// Por su nombre en el formato de texto (tambien `U20AC` y `0x...`).
    pub(crate) fn from_name(name: &str) -> Option<Sym> {
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && c.is_ascii_alphanumeric()
        {
            return Some(Sym::from_char(c));
        }
        match name {
            "NoSymbol" => return Some(Sym::NONE),
            "VoidSymbol" => return Some(Sym::OPAQUE),
            _ => {}
        }
        if let Some(hex) = name.strip_prefix("0x") {
            return u32::from_str_radix(hex, 16).ok().map(Sym);
        }
        if let Some(hex) = name.strip_prefix('U')
            && (2..=8).contains(&hex.len())
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            let c = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
            return c.filter(|c| !c.is_control()).map(Sym::from_char);
        }
        if name.starts_with("dead_") {
            return Some(Sym::DEAD);
        }
        let number = |prefix: &str, first: u32, range: std::ops::RangeInclusive<u32>| {
            let n: u32 = name.strip_prefix(prefix)?.parse().ok()?;
            range.contains(&n).then(|| Sym(first + n - range.start()))
        };
        if let Some(sym) = number("F", 0xFFBE, 1..=35).or_else(|| number("KP_", 0xFFB0, 0..=9)) {
            return Some(sym);
        }
        if let Some(i) = ASCII.iter().position(|n| n.0 == name) {
            return Some(Sym(ASCII[i].1));
        }
        if let Some(i) = LATIN1.split_ascii_whitespace().position(|n| n == name) {
            return Some(Sym(0xA0 + i as u32));
        }
        for &(prefix, first, names) in RUNS {
            if let Some(rest) = name.strip_prefix(prefix)
                && let Some(i) = names.split_ascii_whitespace().position(|n| n == rest)
            {
                return char::from_u32(first + i as u32).map(Sym::from_char);
            }
        }
        let function = FUNCTION.iter().find(|n| n.0 == name).map(|n| Sym(n.1));
        function.or_else(|| CHARACTERS.iter().find(|n| n.0 == name).map(|n| Sym::from_char(n.1)))
    }
}

/// Parejas de letras que van y vuelven: `µ`, la `i` sin punto o la sigma final no cambian con el bloqueo de
/// mayusculas. El georgiano se escribe sin ellas.
fn upper_of(c: char) -> Option<char> {
    if c == '\u{DF}' {
        return Some('\u{1E9E}');
    }
    if ('\u{10D0}'..='\u{10FF}').contains(&c) {
        return None;
    }
    let up = single(c.to_uppercase())?;
    (up != c && single(up.to_lowercase()) == Some(c)).then_some(up)
}

fn lower_of(c: char) -> Option<char> {
    if c == '\u{1E9E}' {
        return Some('\u{DF}');
    }
    let low = single(c.to_lowercase())?;
    (low != c && upper_of(low) == Some(c)).then_some(low)
}

fn single(mut chars: impl Iterator<Item = char>) -> Option<char> {
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

const ASCII: &[(&str, u32)] = &[
    ("space", 0x20),
    ("exclam", 0x21),
    ("quotedbl", 0x22),
    ("numbersign", 0x23),
    ("dollar", 0x24),
    ("percent", 0x25),
    ("ampersand", 0x26),
    ("apostrophe", 0x27),
    ("quoteright", 0x27),
    ("parenleft", 0x28),
    ("parenright", 0x29),
    ("asterisk", 0x2A),
    ("plus", 0x2B),
    ("comma", 0x2C),
    ("minus", 0x2D),
    ("period", 0x2E),
    ("slash", 0x2F),
    ("colon", 0x3A),
    ("semicolon", 0x3B),
    ("less", 0x3C),
    ("equal", 0x3D),
    ("greater", 0x3E),
    ("question", 0x3F),
    ("at", 0x40),
    ("bracketleft", 0x5B),
    ("backslash", 0x5C),
    ("bracketright", 0x5D),
    ("asciicircum", 0x5E),
    ("underscore", 0x5F),
    ("grave", 0x60),
    ("quoteleft", 0x60),
    ("braceleft", 0x7B),
    ("bar", 0x7C),
    ("braceright", 0x7D),
    ("asciitilde", 0x7E),
    ("guillemetleft", 0xAB),
    ("ordmasculine", 0xBA),
    ("guillemetright", 0xBB),
    ("Eth", 0xD0),
    ("Ooblique", 0xD8),
    ("Thorn", 0xDE),
    ("ooblique", 0xF8),
];

/// Los de 0xA0 a 0xFF, en orden.
const LATIN1: &str = "nobreakspace exclamdown cent sterling currency yen brokenbar section diaeresis copyright ordfeminine \
    guillemotleft notsign hyphen registered macron degree plusminus twosuperior threesuperior acute mu paragraph periodcentered cedilla \
    onesuperior masculine guillemotright onequarter onehalf threequarters questiondown Agrave Aacute Acircumflex Atilde Adiaeresis \
    Aring AE Ccedilla Egrave Eacute Ecircumflex Ediaeresis Igrave Iacute Icircumflex Idiaeresis ETH Ntilde Ograve Oacute Ocircumflex \
    Otilde Odiaeresis multiply Oslash Ugrave Uacute Ucircumflex Udiaeresis Yacute THORN ssharp agrave aacute acircumflex atilde \
    adiaeresis aring ae ccedilla egrave eacute ecircumflex ediaeresis igrave iacute icircumflex idiaeresis eth ntilde ograve oacute \
    ocircumflex otilde odiaeresis division oslash ugrave uacute ucircumflex udiaeresis yacute thorn ydiaeresis";

const FUNCTION: &[(&str, u32)] = &[
    ("BackSpace", 0xFF08),
    ("Tab", 0xFF09),
    ("Linefeed", 0xFF0A),
    ("Clear", 0xFF0B),
    ("Return", 0xFF0D),
    ("Pause", 0xFF13),
    ("Scroll_Lock", 0xFF14),
    ("Sys_Req", 0xFF15),
    ("Escape", 0xFF1B),
    ("Delete", 0xFFFF),
    ("Multi_key", 0xFF20),
    ("Home", 0xFF50),
    ("Left", 0xFF51),
    ("Up", 0xFF52),
    ("Right", 0xFF53),
    ("Down", 0xFF54),
    ("Prior", 0xFF55),
    ("Page_Up", 0xFF55),
    ("Next", 0xFF56),
    ("Page_Down", 0xFF56),
    ("End", 0xFF57),
    ("Begin", 0xFF58),
    ("Select", 0xFF60),
    ("Print", 0xFF61),
    ("Execute", 0xFF62),
    ("Insert", 0xFF63),
    ("Undo", 0xFF65),
    ("Redo", 0xFF66),
    ("Menu", 0xFF67),
    ("Find", 0xFF68),
    ("Cancel", 0xFF69),
    ("Help", 0xFF6A),
    ("Break", 0xFF6B),
    ("Mode_switch", 0xFF7E),
    ("Num_Lock", 0xFF7F),
    ("KP_Space", 0xFF80),
    ("KP_Tab", 0xFF89),
    ("KP_Enter", 0xFF8D),
    ("KP_Home", 0xFF95),
    ("KP_Left", 0xFF96),
    ("KP_Up", 0xFF97),
    ("KP_Right", 0xFF98),
    ("KP_Down", 0xFF99),
    ("KP_Prior", 0xFF9A),
    ("KP_Page_Up", 0xFF9A),
    ("KP_Next", 0xFF9B),
    ("KP_Page_Down", 0xFF9B),
    ("KP_End", 0xFF9C),
    ("KP_Begin", 0xFF9D),
    ("KP_Insert", 0xFF9E),
    ("KP_Delete", 0xFF9F),
    ("KP_Multiply", 0xFFAA),
    ("KP_Add", 0xFFAB),
    ("KP_Separator", 0xFFAC),
    ("KP_Subtract", 0xFFAD),
    ("KP_Decimal", 0xFFAE),
    ("KP_Divide", 0xFFAF),
    ("KP_Equal", 0xFFBD),
    ("Shift_L", 0xFFE1),
    ("Shift_R", 0xFFE2),
    ("Control_L", 0xFFE3),
    ("Control_R", 0xFFE4),
    ("Caps_Lock", 0xFFE5),
    ("Shift_Lock", 0xFFE6),
    ("Meta_L", 0xFFE7),
    ("Meta_R", 0xFFE8),
    ("Alt_L", 0xFFE9),
    ("Alt_R", 0xFFEA),
    ("Super_L", 0xFFEB),
    ("Super_R", 0xFFEC),
    ("Hyper_L", 0xFFED),
    ("Hyper_R", 0xFFEE),
    ("ISO_Lock", 0xFE01),
    ("ISO_Level2_Latch", 0xFE02),
    ("ISO_Level3_Shift", 0xFE03),
    ("ISO_Level3_Latch", 0xFE04),
    ("ISO_Level3_Lock", 0xFE05),
    ("ISO_Group_Latch", 0xFE06),
    ("ISO_Group_Lock", 0xFE07),
    ("ISO_Next_Group", 0xFE08),
    ("ISO_Prev_Group", 0xFE0A),
    ("ISO_First_Group", 0xFE0C),
    ("ISO_Last_Group", 0xFE0E),
    ("ISO_Level5_Shift", 0xFE11),
    ("ISO_Level5_Latch", 0xFE12),
    ("ISO_Level5_Lock", 0xFE13),
    ("ISO_Left_Tab", 0xFE20),
];

/// Caracteres con nombre propio fuera de Latin-1.
const CHARACTERS: &[(&str, char)] = &[
    // Latin-2.
    ("Aogonek", 'Ą'),
    ("breve", '˘'),
    ("Lstroke", 'Ł'),
    ("Lcaron", 'Ľ'),
    ("Sacute", 'Ś'),
    ("Scaron", 'Š'),
    ("Scedilla", 'Ş'),
    ("Tcaron", 'Ť'),
    ("Zacute", 'Ź'),
    ("Zcaron", 'Ž'),
    ("Zabovedot", 'Ż'),
    ("aogonek", 'ą'),
    ("ogonek", '˛'),
    ("lstroke", 'ł'),
    ("lcaron", 'ľ'),
    ("sacute", 'ś'),
    ("caron", 'ˇ'),
    ("scaron", 'š'),
    ("scedilla", 'ş'),
    ("tcaron", 'ť'),
    ("zacute", 'ź'),
    ("doubleacute", '˝'),
    ("zcaron", 'ž'),
    ("zabovedot", 'ż'),
    ("Racute", 'Ŕ'),
    ("Abreve", 'Ă'),
    ("Lacute", 'Ĺ'),
    ("Cacute", 'Ć'),
    ("Ccaron", 'Č'),
    ("Eogonek", 'Ę'),
    ("Ecaron", 'Ě'),
    ("Dcaron", 'Ď'),
    ("Dstroke", 'Đ'),
    ("Nacute", 'Ń'),
    ("Ncaron", 'Ň'),
    ("Odoubleacute", 'Ő'),
    ("Rcaron", 'Ř'),
    ("Uring", 'Ů'),
    ("Udoubleacute", 'Ű'),
    ("Tcedilla", 'Ţ'),
    ("racute", 'ŕ'),
    ("abreve", 'ă'),
    ("lacute", 'ĺ'),
    ("cacute", 'ć'),
    ("ccaron", 'č'),
    ("eogonek", 'ę'),
    ("ecaron", 'ě'),
    ("dcaron", 'ď'),
    ("dstroke", 'đ'),
    ("nacute", 'ń'),
    ("ncaron", 'ň'),
    ("odoubleacute", 'ő'),
    ("rcaron", 'ř'),
    ("uring", 'ů'),
    ("udoubleacute", 'ű'),
    ("tcedilla", 'ţ'),
    ("abovedot", '˙'),
    // Latin-3 y Latin-4.
    ("Hstroke", 'Ħ'),
    ("Hcircumflex", 'Ĥ'),
    ("Iabovedot", 'İ'),
    ("Gbreve", 'Ğ'),
    ("Jcircumflex", 'Ĵ'),
    ("hstroke", 'ħ'),
    ("hcircumflex", 'ĥ'),
    ("idotless", 'ı'),
    ("gbreve", 'ğ'),
    ("jcircumflex", 'ĵ'),
    ("Cabovedot", 'Ċ'),
    ("Ccircumflex", 'Ĉ'),
    ("Gabovedot", 'Ġ'),
    ("Gcircumflex", 'Ĝ'),
    ("Ubreve", 'Ŭ'),
    ("Scircumflex", 'Ŝ'),
    ("cabovedot", 'ċ'),
    ("ccircumflex", 'ĉ'),
    ("gabovedot", 'ġ'),
    ("gcircumflex", 'ĝ'),
    ("ubreve", 'ŭ'),
    ("scircumflex", 'ŝ'),
    ("kra", 'ĸ'),
    ("Rcedilla", 'Ŗ'),
    ("Itilde", 'Ĩ'),
    ("Lcedilla", 'Ļ'),
    ("Emacron", 'Ē'),
    ("Gcedilla", 'Ģ'),
    ("Tslash", 'Ŧ'),
    ("rcedilla", 'ŗ'),
    ("itilde", 'ĩ'),
    ("lcedilla", 'ļ'),
    ("emacron", 'ē'),
    ("gcedilla", 'ģ'),
    ("tslash", 'ŧ'),
    ("ENG", 'Ŋ'),
    ("eng", 'ŋ'),
    ("Amacron", 'Ā'),
    ("Iogonek", 'Į'),
    ("Eabovedot", 'Ė'),
    ("Imacron", 'Ī'),
    ("Ncedilla", 'Ņ'),
    ("Omacron", 'Ō'),
    ("Kcedilla", 'Ķ'),
    ("Uogonek", 'Ų'),
    ("Utilde", 'Ũ'),
    ("Umacron", 'Ū'),
    ("amacron", 'ā'),
    ("iogonek", 'į'),
    ("eabovedot", 'ė'),
    ("imacron", 'ī'),
    ("ncedilla", 'ņ'),
    ("omacron", 'ō'),
    ("kcedilla", 'ķ'),
    ("uogonek", 'ų'),
    ("utilde", 'ũ'),
    ("umacron", 'ū'),
    ("OE", 'Œ'),
    ("oe", 'œ'),
    ("Ydiaeresis", 'Ÿ'),
    ("EuroSign", '€'),
    // Tipografia, fracciones y tecnicos.
    ("emspace", '\u{2003}'),
    ("enspace", '\u{2002}'),
    ("thinspace", '\u{2009}'),
    ("hairspace", '\u{200A}'),
    ("emdash", '—'),
    ("endash", '–'),
    ("ellipsis", '…'),
    ("doubbaselinedot", '‥'),
    ("onethird", '⅓'),
    ("twothirds", '⅔'),
    ("onefifth", '⅕'),
    ("twofifths", '⅖'),
    ("threefifths", '⅗'),
    ("fourfifths", '⅘'),
    ("onesixth", '⅙'),
    ("fivesixths", '⅚'),
    ("careof", '℅'),
    ("figdash", '‒'),
    ("oneeighth", '⅛'),
    ("threeeighths", '⅜'),
    ("fiveeighths", '⅝'),
    ("seveneighths", '⅞'),
    ("trademark", '™'),
    ("leftsinglequotemark", '‘'),
    ("rightsinglequotemark", '’'),
    ("leftdoublequotemark", '“'),
    ("rightdoublequotemark", '”'),
    ("singlelowquotemark", '‚'),
    ("doublelowquotemark", '„'),
    ("permille", '‰'),
    ("minutes", '′'),
    ("seconds", '″'),
    ("dagger", '†'),
    ("doubledagger", '‡'),
    ("enfilledcircbullet", '•'),
    ("numerosign", '№'),
    ("prescription", '℞'),
    ("leftarrow", '←'),
    ("uparrow", '↑'),
    ("rightarrow", '→'),
    ("downarrow", '↓'),
    ("notequal", '≠'),
    ("lessthanequal", '≤'),
    ("greaterthanequal", '≥'),
    ("integral", '∫'),
    ("infinity", '∞'),
    ("partialderivative", '∂'),
    ("radical", '√'),
    ("includedin", '⊂'),
    ("includes", '⊃'),
    ("intersection", '∩'),
    ("union", '∪'),
    ("logicaland", '∧'),
    ("logicalor", '∨'),
    ("identical", '≡'),
    ("implies", '⇒'),
    ("ifonlyif", '⇔'),
    ("nabla", '∇'),
    ("function", 'ƒ'),
    ("therefore", '∴'),
    ("checkmark", '✓'),
    ("ballotcross", '✗'),
    ("club", '♣'),
    ("diamond", '♦'),
    ("heart", '♥'),
    ("musicalsharp", '♯'),
    ("musicalflat", '♭'),
    // Griego.
    ("Greek_ALPHA", 'Α'),
    ("Greek_BETA", 'Β'),
    ("Greek_GAMMA", 'Γ'),
    ("Greek_DELTA", 'Δ'),
    ("Greek_EPSILON", 'Ε'),
    ("Greek_ZETA", 'Ζ'),
    ("Greek_ETA", 'Η'),
    ("Greek_THETA", 'Θ'),
    ("Greek_IOTA", 'Ι'),
    ("Greek_KAPPA", 'Κ'),
    ("Greek_LAMDA", 'Λ'),
    ("Greek_LAMBDA", 'Λ'),
    ("Greek_MU", 'Μ'),
    ("Greek_NU", 'Ν'),
    ("Greek_XI", 'Ξ'),
    ("Greek_OMICRON", 'Ο'),
    ("Greek_PI", 'Π'),
    ("Greek_RHO", 'Ρ'),
    ("Greek_SIGMA", 'Σ'),
    ("Greek_TAU", 'Τ'),
    ("Greek_UPSILON", 'Υ'),
    ("Greek_PHI", 'Φ'),
    ("Greek_CHI", 'Χ'),
    ("Greek_PSI", 'Ψ'),
    ("Greek_OMEGA", 'Ω'),
    ("Greek_alpha", 'α'),
    ("Greek_beta", 'β'),
    ("Greek_gamma", 'γ'),
    ("Greek_delta", 'δ'),
    ("Greek_epsilon", 'ε'),
    ("Greek_zeta", 'ζ'),
    ("Greek_eta", 'η'),
    ("Greek_theta", 'θ'),
    ("Greek_iota", 'ι'),
    ("Greek_kappa", 'κ'),
    ("Greek_lamda", 'λ'),
    ("Greek_lambda", 'λ'),
    ("Greek_mu", 'μ'),
    ("Greek_nu", 'ν'),
    ("Greek_xi", 'ξ'),
    ("Greek_omicron", 'ο'),
    ("Greek_pi", 'π'),
    ("Greek_rho", 'ρ'),
    ("Greek_sigma", 'σ'),
    ("Greek_finalsmallsigma", 'ς'),
    ("Greek_tau", 'τ'),
    ("Greek_upsilon", 'υ'),
    ("Greek_phi", 'φ'),
    ("Greek_chi", 'χ'),
    ("Greek_psi", 'ψ'),
    ("Greek_omega", 'ω'),
    // Cirilico.
    ("Cyrillic_a", 'а'),
    ("Cyrillic_be", 'б'),
    ("Cyrillic_ve", 'в'),
    ("Cyrillic_ghe", 'г'),
    ("Cyrillic_de", 'д'),
    ("Cyrillic_ie", 'е'),
    ("Cyrillic_io", 'ё'),
    ("Cyrillic_zhe", 'ж'),
    ("Cyrillic_ze", 'з'),
    ("Cyrillic_i", 'и'),
    ("Cyrillic_shorti", 'й'),
    ("Cyrillic_ka", 'к'),
    ("Cyrillic_el", 'л'),
    ("Cyrillic_em", 'м'),
    ("Cyrillic_en", 'н'),
    ("Cyrillic_o", 'о'),
    ("Cyrillic_pe", 'п'),
    ("Cyrillic_er", 'р'),
    ("Cyrillic_es", 'с'),
    ("Cyrillic_te", 'т'),
    ("Cyrillic_u", 'у'),
    ("Cyrillic_ef", 'ф'),
    ("Cyrillic_ha", 'х'),
    ("Cyrillic_tse", 'ц'),
    ("Cyrillic_che", 'ч'),
    ("Cyrillic_sha", 'ш'),
    ("Cyrillic_shcha", 'щ'),
    ("Cyrillic_hardsign", 'ъ'),
    ("Cyrillic_yeru", 'ы'),
    ("Cyrillic_softsign", 'ь'),
    ("Cyrillic_e", 'э'),
    ("Cyrillic_yu", 'ю'),
    ("Cyrillic_ya", 'я'),
    ("Cyrillic_A", 'А'),
    ("Cyrillic_BE", 'Б'),
    ("Cyrillic_VE", 'В'),
    ("Cyrillic_GHE", 'Г'),
    ("Cyrillic_DE", 'Д'),
    ("Cyrillic_IE", 'Е'),
    ("Cyrillic_IO", 'Ё'),
    ("Cyrillic_ZHE", 'Ж'),
    ("Cyrillic_ZE", 'З'),
    ("Cyrillic_I", 'И'),
    ("Cyrillic_SHORTI", 'Й'),
    ("Cyrillic_KA", 'К'),
    ("Cyrillic_EL", 'Л'),
    ("Cyrillic_EM", 'М'),
    ("Cyrillic_EN", 'Н'),
    ("Cyrillic_O", 'О'),
    ("Cyrillic_PE", 'П'),
    ("Cyrillic_ER", 'Р'),
    ("Cyrillic_ES", 'С'),
    ("Cyrillic_TE", 'Т'),
    ("Cyrillic_U", 'У'),
    ("Cyrillic_EF", 'Ф'),
    ("Cyrillic_HA", 'Х'),
    ("Cyrillic_TSE", 'Ц'),
    ("Cyrillic_CHE", 'Ч'),
    ("Cyrillic_SHA", 'Ш'),
    ("Cyrillic_SHCHA", 'Щ'),
    ("Cyrillic_HARDSIGN", 'Ъ'),
    ("Cyrillic_YERU", 'Ы'),
    ("Cyrillic_SOFTSIGN", 'Ь'),
    ("Cyrillic_E", 'Э'),
    ("Cyrillic_YU", 'Ю'),
    ("Cyrillic_YA", 'Я'),
    ("Ukrainian_ie", 'є'),
    ("Ukrainian_i", 'і'),
    ("Ukrainian_yi", 'ї'),
    ("Ukrainian_ghe_with_upturn", 'ґ'),
    ("Ukrainian_IE", 'Є'),
    ("Ukrainian_I", 'І'),
    ("Ukrainian_YI", 'Ї'),
    ("Ukrainian_GHE_WITH_UPTURN", 'Ґ'),
    ("Byelorussian_shortu", 'ў'),
    ("Byelorussian_SHORTU", 'Ў'),
    ("Serbian_DJE", '\u{402}'),
    ("Serbian_TSHE", '\u{40B}'),
    ("Serbian_dje", '\u{452}'),
    ("Serbian_tshe", '\u{45B}'),
    ("Macedonia_GJE", '\u{403}'),
    ("Macedonia_DSE", '\u{405}'),
    ("Macedonia_KJE", '\u{40C}'),
    ("Macedonia_gje", '\u{453}'),
    ("Macedonia_dse", '\u{455}'),
    ("Macedonia_kje", '\u{45C}'),
    ("Cyrillic_JE", '\u{408}'),
    ("Cyrillic_LJE", '\u{409}'),
    ("Cyrillic_NJE", '\u{40A}'),
    ("Cyrillic_DZHE", '\u{40F}'),
    ("Cyrillic_je", '\u{458}'),
    ("Cyrillic_lje", '\u{459}'),
    ("Cyrillic_nje", '\u{45A}'),
    ("Cyrillic_dzhe", '\u{45F}'),
    ("Cyrillic_GHE_bar", '\u{492}'),
    ("Cyrillic_ghe_bar", '\u{493}'),
    ("Cyrillic_KA_descender", '\u{49A}'),
    ("Cyrillic_ka_descender", '\u{49B}'),
    ("Cyrillic_EN_descender", '\u{4A2}'),
    ("Cyrillic_en_descender", '\u{4A3}'),
    ("Cyrillic_U_straight", '\u{4AE}'),
    ("Cyrillic_u_straight", '\u{4AF}'),
    ("Cyrillic_U_straight_bar", '\u{4B0}'),
    ("Cyrillic_u_straight_bar", '\u{4B1}'),
    ("Cyrillic_SHHA", '\u{4BA}'),
    ("Cyrillic_shha", '\u{4BB}'),
    ("Cyrillic_SCHWA", '\u{4D8}'),
    ("Cyrillic_schwa", '\u{4D9}'),
    ("Cyrillic_O_bar", '\u{4E8}'),
    ("Cyrillic_o_bar", '\u{4E9}'),
    ("SCHWA", '\u{18F}'),
    ("schwa", '\u{259}'),
    ("EZH", '\u{1B7}'),
    ("ezh", '\u{292}'),
    ("Ohorn", '\u{1A0}'),
    ("ohorn", '\u{1A1}'),
    ("Uhorn", '\u{1AF}'),
    ("uhorn", '\u{1B0}'),
    ("combining_grave", '\u{300}'),
    ("combining_acute", '\u{301}'),
    ("combining_tilde", '\u{303}'),
    ("combining_hook", '\u{309}'),
    ("combining_belowdot", '\u{323}'),
    ("NewSheqelSign", '\u{20AA}'),
    ("DongSign", '\u{20AB}'),
    ("approximate", '\u{223C}'),
    ("approxeq", '\u{2248}'),
    ("leftanglebracket", '\u{27E8}'),
    ("rightanglebracket", '\u{27E9}'),
];

/// Tramos de puntos de codigo seguidos: prefijo, primero y nombres en orden.
const RUNS: &[(&str, u32, &str)] = &[
    (
        "hebrew_",
        0x05D0,
        "aleph bet gimel dalet he waw zain chet tet yod finalkaph kaph lamed finalmem mem finalnun nun samech \
         ayin finalpe pe finalzade zade qoph resh shin taw",
    ),
    ("Arabic_", 0x060C, "comma"),
    ("Arabic_", 0x061B, "semicolon"),
    ("Arabic_", 0x061F, "question_mark"),
    (
        "Arabic_",
        0x0621,
        "hamza maddaonalef hamzaonalef hamzaonwaw hamzaunderalef hamzaonyeh alef beh tehmarbuta teh theh jeem \
         hah khah dal thal ra zain seen sheen sad dad tah zah ain ghain",
    ),
    (
        "Arabic_",
        0x0640,
        "tatweel feh qaf kaf lam meem noon ha waw alefmaksura yeh fathatan dammatan kasratan fatha damma \
         kasra shadda sukun madda_above hamza_above hamza_below",
    ),
    ("Arabic_", 0x0660, "0 1 2 3 4 5 6 7 8 9 percent"),
    ("Arabic_", 0x0670, "superscript_alef"),
    ("Arabic_", 0x0679, "tteh"),
    ("Arabic_", 0x067E, "peh"),
    ("Arabic_", 0x0686, "tcheh"),
    ("Arabic_", 0x0688, "ddal"),
    ("Arabic_", 0x0691, "rreh"),
    ("Arabic_", 0x0698, "jeh"),
    ("Arabic_", 0x06A4, "veh"),
    ("Arabic_", 0x06A9, "keheh"),
    ("Arabic_", 0x06AF, "gaf"),
    ("Arabic_", 0x06BA, "noon_ghunna"),
    ("Arabic_", 0x06BE, "heh_doachashmee"),
    ("Arabic_", 0x06C1, "heh_goal"),
    ("Arabic_", 0x06D2, "yeh_baree"),
    ("Arabic_", 0x06D4, "fullstop"),
    ("Farsi_", 0x06CC, "yeh"),
    ("Farsi_", 0x06F0, "0 1 2 3 4 5 6 7 8 9"),
    (
        "Thai_",
        0x0E01,
        "kokai khokhai khokhuat khokhwai khokhon khorakhang ngongu chochan choching chochang soso chochoe \
         yoying dochada topatak thothan thonangmontho thophuthao nonen dodek totao thothung thothahan \
         thothong nonu bobaimai popla phophung fofa phophan fofan phosamphao moma yoyak rorua ru loling lu \
         wowaen sosala sorusi sosua hohip lochula oang honokhuk paiyannoi saraa maihanakat saraaa saraam \
         sarai saraii saraue sarauee sarau sarauu phinthu",
    ),
    (
        "Thai_",
        0x0E3F,
        "baht sarae saraae sarao saraaimaimuan saraaimaimalai lakkhangyao maiyamok maitaikhu maiek maitho \
         maitri maichattawa thanthakhat nikhahit",
    ),
    ("Thai_", 0x0E50, "leksun leknung leksong leksam leksi lekha lekhok lekchet lekpaet lekkao"),
    (
        "Georgian_",
        0x10D0,
        "an ban gan don en vin zen tan in kan las man nar on par zhar rae san tar un phar khar ghan qar shin \
         chin can jil cil char xan jhan hae he hie we har hoe fi",
    ),
];
