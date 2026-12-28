//! Teclas muertas y Compose con el teclado del mapa de pruebas, las tablas hostiles, donde se buscan, AltGr y
//! las teclas virtuales de las distribuciones que no son la estadounidense.

use super::{AC01, MAP, keyboard, stroke};
use crate::{
    Compose, Keyboard, MAX_COMPOSE_DEPTH, MAX_COMPOSE_FILE, MAX_COMPOSE_INCLUDES, MAX_COMPOSE_RESULT, MAX_COMPOSE_SEQUENCE, MAX_COMPOSE_TOTAL, Mods, Stroke,
    mask,
};
use std::collections::HashMap;
use std::time::Instant;

const TABLE: &str = r#"
# Comentario.
<dead_acute> <a> : "á" aacute
<dead_acute> <A> : "Á" Aacute   # otro
<dead_acute> <dead_acute> : "´" acute
<dead_acute> <space> : "'"
<dead_diaeresis> <e> : ediaeresis
<dead_acute> <e> : "ignorada"
<dead_acute> <e> : "é"
<dead_caron> <a> <a> : "dos"
<dead_acute> <ntilde> : "a\"\\\x41\101"
! Ctrl <dead_acute> <AE> : "con modificador"
<dead_acute> <no_existe> : "x"
<dead_acute> <ae> : "sin cerrar
<dead_acute> <AE>
basura
"#;

// Codigos de evdev en el mapa de pruebas.
const Q: u32 = 16;
const E: u32 = 18;
const A: u32 = AC01 - 8;
const DEAD: u32 = 40;
const SPACE: u32 = 57;
const NTILDE: u32 = 39;
const ENTER: u32 = 28;
const SHIFT: u32 = 42;
const CTRL: u32 = 29;
const ALTGR: u32 = 100;

fn none(_: &str) -> Option<Vec<u8>> {
    None
}

fn table(text: &str) -> Compose {
    Compose::parse(text.as_bytes(), None, &mut none).unwrap()
}

fn composing() -> Keyboard {
    let mut k = keyboard();
    k.set_compose(Some(table(TABLE)));
    k
}

/// Lo que escribe la pulsacion (y la suelta, que no escribe nada).
fn press(k: &mut Keyboard, code: u32) -> Option<String> {
    let s = stroke(k, code);
    let up = k.key(code, false, Instant::now()).unwrap();
    assert_eq!((up.text, up.composed), (None, None));
    s.composed.or(s.text.map(String::from))
}

fn typed(k: &mut Keyboard, codes: &[u32]) -> Vec<String> {
    codes.iter().filter_map(|&c| press(k, c)).collect()
}

fn shifted(k: &mut Keyboard, code: u32) -> Option<String> {
    k.set_modifiers(mask::SHIFT, 0, 0, 0);
    let text = press(k, code);
    k.set_modifiers(0, 0, 0, 0);
    text
}

#[test]
fn dead_keys_compose_with_the_next_key() {
    let mut k = composing();
    assert_eq!(typed(&mut k, &[DEAD, A, A]), ["á", "a"]);
    assert_eq!(typed(&mut k, &[DEAD, DEAD, DEAD, SPACE]), ["´", "'"]);
    // La ultima definicion manda.
    assert_eq!(typed(&mut k, &[DEAD, E]), ["é"]);
    assert_eq!(shifted(&mut k, DEAD), None);
    assert_eq!(typed(&mut k, &[E]), ["ë"]);
    // Una tecla muerta que no combina se escribe delante de la que la sigue, como en Windows.
    assert_eq!(typed(&mut k, &[DEAD, Q, Q]), ["´q", "q"]);
    // Una secuencia de tres teclas y mas de un caracter.
    k.set_modifiers(mask::SHIFT | mask::MOD5, 0, 0, 0);
    assert_eq!(press(&mut k, DEAD), None);
    k.set_modifiers(0, 0, 0, 0);
    let out: Vec<_> = [A, A].iter().map(|&c| stroke(&mut k, c)).collect();
    assert_eq!((out[0].text, out[1].text, out[1].composed.as_deref()), (None, None, Some("dos")));
    assert_eq!(typed(&mut k, &[DEAD, NTILDE]), ["a\"\\AA"]);
}

#[test]
fn escapes_stop_at_their_length_and_a_longer_sequence_replaces_a_shorter_one() {
    let mut k = keyboard();
    k.set_compose(Some(table(
        r#"
<dead_acute> <a> : "x"
<dead_acute> <a> <a> : "y"
<dead_acute> <e> : "\x414\1014"
<q> <VoidSymbol> : "v"
<e> <NoSymbol> : "n"
"#,
    )));
    assert_eq!(typed(&mut k, &[DEAD, A, A]), ["y"]);
    assert_eq!(typed(&mut k, &[DEAD, E]), ["A4A4"]);
    // Una linea con una tecla que no lo es no se atiende: `q` y `e` se escriben.
    assert_eq!(typed(&mut k, &[Q, E]), ["q", "e"]);
}

#[test]
fn modifiers_stay_out_of_a_sequence_and_shortcuts_and_focus_cut_it() {
    let mut k = composing();
    let now = Instant::now();
    assert_eq!(press(&mut k, DEAD), None);
    k.key(SHIFT, true, now);
    k.set_modifiers(mask::SHIFT, 0, 0, 0);
    assert_eq!(press(&mut k, A).as_deref(), Some("Á"));
    k.key(SHIFT, false, now);
    k.set_modifiers(0, 0, 0, 0);

    assert_eq!(press(&mut k, DEAD), None);
    k.key(CTRL, true, now);
    k.set_modifiers(mask::CONTROL, 0, 0, 0);
    assert_eq!(press(&mut k, A), None);
    k.key(CTRL, false, now);
    k.set_modifiers(0, 0, 0, 0);
    assert_eq!(press(&mut k, A).as_deref(), Some("a"));

    assert_eq!(press(&mut k, DEAD), None);
    k.release_all();
    assert_eq!(press(&mut k, A).as_deref(), Some("a"));
    assert_eq!(press(&mut k, DEAD), None);
    k.set_keymap(MAP.as_bytes()).unwrap();
    assert_eq!(press(&mut k, A).as_deref(), Some("a"));

    // Sin tabla, la tecla muerta no escribe y no estorba.
    k.set_compose(None);
    assert_eq!(typed(&mut k, &[DEAD, A]), ["a"]);
}

#[test]
fn altgr_arrives_as_control_and_alt_with_the_control_key_before() {
    let mut k = keyboard();
    let now = Instant::now();
    let both = Mods { ctrl: true, alt: true, ..Mods::default() };
    let down = k.key(ALTGR, true, now).unwrap();
    assert_eq!((down.vk, down.scancode, down.extended, down.altgr, down.mods), (0x12, 0x38, true, true, both));
    let ctrl = down.altgr_control().unwrap();
    assert_eq!((ctrl.vk, ctrl.scancode, ctrl.extended, ctrl.pressed, ctrl.text), (0x11, 0x1D, false, true, None));
    assert_eq!(ctrl.mods, Mods { ctrl: true, ..Mods::default() });
    k.set_modifiers(mask::MOD5, 0, 0, 0);
    let euro = stroke(&mut k, E);
    assert_eq!((euro.vk, euro.text, euro.mods, euro.altgr), (0x45, Some('€'), both, false));
    assert_eq!(euro.altgr_control(), None);
    assert_eq!(k.mods(), both);
    let up = k.key(ALTGR, false, now).unwrap();
    assert_eq!(up.mods, Mods::default());
    assert_eq!(up.altgr_control().unwrap().mods, Mods { alt: true, ..Mods::default() });
    // La repeticion no repite el Ctrl.
    assert_eq!(Stroke { repeat: true, ..up }.altgr_control(), None);
}

/// Un mapa con una tecla por codigo de evdev y sus dos grupos.
fn layout(keys: &[(u32, &str, &str)]) -> Keyboard {
    let codes: String = keys.iter().enumerate().map(|(i, k)| format!("<K{i}> = {};", k.0 + 8)).collect();
    let symbols: String =
        keys.iter().enumerate().map(|(i, k)| format!("key <K{i}> {{ symbols[Group1]= [ {} ], symbols[Group2]= [ {} ] }};\n", k.1, k.2)).collect();
    let map = format!(
        "xkb_keymap {{ xkb_keycodes \"k\" {{ {codes} }}; xkb_types \"t\" {{ type \"ONE_LEVEL\" {{ modifiers = none; }}; }}; \
         xkb_compatibility \"c\" {{ }}; xkb_symbols \"s\" {{ {symbols} }}; }};"
    );
    let mut k = Keyboard::new();
    k.set_keymap(map.as_bytes()).unwrap();
    k
}

fn codes(k: &mut Keyboard, keys: &[u32]) -> Vec<u16> {
    keys.iter().map(|&c| stroke(k, c).vk).collect()
}

#[test]
fn punctuation_keys_of_known_layouts_get_the_codes_of_windows() {
    let spanish = [
        (41, "masculine", "grave"),
        (12, "apostrophe", "minus"),
        (13, "exclamdown", "equal"),
        (26, "dead_grave", "bracketleft"),
        (27, "plus", "bracketright"),
        (39, "ntilde", "semicolon"),
        (40, "dead_acute", "apostrophe"),
        (43, "ccedilla", "backslash"),
    ];
    let mut k = layout(&spanish);
    let all = [41, 12, 13, 26, 27, 39, 40, 43];
    assert_eq!(codes(&mut k, &all), [0xDC, 0xDB, 0xDD, 0xBA, 0xBB, 0xC0, 0xDE, 0xBF]);
    // El otro grupo es estadounidense: las de siempre.
    k.set_modifiers(0, 0, 0, 1);
    assert_eq!(codes(&mut k, &all), [0xC0, 0xBD, 0xBB, 0xDB, 0xDD, 0xBA, 0xDE, 0xDC]);

    let german = [(39, "odiaeresis", "a"), (12, "ssharp", "a"), (26, "udiaeresis", "a"), (43, "numbersign", "a")];
    assert_eq!(codes(&mut layout(&german), &[39, 12, 26, 43]), [0xC0, 0xDB, 0xBA, 0xBF]);
    let french = [(16, "a", "a"), (2, "ampersand", "a"), (12, "parenright", "a"), (13, "equal", "a"), (53, "exclam", "a")];
    assert_eq!(codes(&mut layout(&french), &[16, 2, 12, 13, 53]), [0x41, 0x31, 0xDB, 0xBB, 0xDF]);
    // Latinoamericana: solo se sabe la enie.
    let latam = [(39, "ntilde", "a"), (12, "apostrophe", "a"), (13, "questiondown", "a")];
    assert_eq!(codes(&mut layout(&latam), &[39, 13]), [0xC0, 0xBB]);
}

#[test]
fn letters_of_other_scripts_take_the_latin_letter_of_their_position() {
    // Armenio, georgiano y singales solos, sin grupo latino.
    for (letter, vowel) in [("Armenian_ayb", "Armenian_ben"), ("Georgian_an", "Georgian_ban"), ("Sinh_al", "Sinh_aa2")] {
        let mut k = layout(&[(30, letter, letter), (48, vowel, vowel), (26, letter, letter)]);
        assert_eq!(codes(&mut k, &[30, 48, 26]), [0x41, 0x42, 0xDB], "{letter}");
        assert!(stroke(&mut k, 30).text.is_some(), "{letter}");
    }
}

/// Los archivos de una prueba.
fn files<'a>(list: &'a [(&'a str, &'a str)]) -> impl FnMut(&str) -> Option<Vec<u8>> + 'a {
    move |path| list.iter().find(|f| f.0 == path).map(|f| f.1.as_bytes().to_vec())
}

/// Lo que escribe `dead_acute a` con la tabla que sale de ese entorno.
fn loaded(env: &[(&str, &str)], list: &[(&str, &str)]) -> Option<String> {
    let env: HashMap<&str, &str> = env.iter().copied().collect();
    let table = Compose::load(&|name| env.get(name).map(|v| v.to_string()), &mut files(list)).ok()?;
    let mut k = keyboard();
    k.set_compose(Some(table));
    Some(typed(&mut k, &[DEAD, A]).concat())
}

#[test]
fn the_table_is_looked_for_where_compose_says() {
    let line = |s: &str| format!("<dead_acute> <a> : \"{s}\"");
    let (file, home, spanish, english) = (line("archivo"), line("casa"), line("es"), line("en"));
    let list = [
        ("/x/mio", file.as_str()),
        ("/h/.XCompose", home.as_str()),
        ("/usr/share/X11/locale/es_ES.UTF-8/Compose", spanish.as_str()),
        ("/usr/share/X11/locale/en_US.UTF-8/Compose", english.as_str()),
        ("/usr/share/X11/locale/compose.dir", "# c\nes_ES.UTF-8/Compose:\tes_ES.UTF-8\nen_US.UTF-8/Compose en_US.UTF-8\n"),
        ("/usr/share/X11/locale/locale.alias", "es_ES.utf8:\tes_ES.UTF-8\n"),
    ];
    assert_eq!(loaded(&[("XCOMPOSEFILE", "/x/mio"), ("HOME", "/h")], &list).as_deref(), Some("archivo"));
    assert_eq!(loaded(&[("XCOMPOSEFILE", "/no"), ("HOME", "/h")], &list).as_deref(), Some("casa"));
    assert_eq!(loaded(&[("LANG", "es_ES.utf8")], &list).as_deref(), Some("es"));
    assert_eq!(loaded(&[("LANG", "en_US.UTF-8"), ("LC_CTYPE", "es_ES.UTF-8")], &list).as_deref(), Some("es"));
    assert_eq!(loaded(&[("LC_ALL", "en_US.UTF-8"), ("LC_CTYPE", "es_ES.UTF-8")], &list).as_deref(), Some("en"));
    // Sin localizacion, en otra codificacion o desconocida: la inglesa.
    for locale in ["", "C", "POSIX", "es_ES.ISO-8859-1", "xx_XX.UTF-8"] {
        assert_eq!(loaded(&[("LANG", locale)], &list).as_deref(), Some("en"), "{locale}");
    }
    assert_eq!(loaded(&[("XLOCALEDIR", "/otra")], &list), None);
}

#[test]
fn a_table_includes_others_and_a_broken_one_of_the_user_leaves_the_system_one() {
    let user =
        "include \"%L\"\ninclude \"%H/mas\"\ninclude \"%S/extra\"\ninclude \"no/absoluta\"\ninclude \"%Z\"\ninclude \"/no/esta\"\n<dead_diaeresis> <e> : \"%\"";
    let list = [
        ("/h/.XCompose", user),
        ("/usr/share/X11/locale/en_US.UTF-8/Compose", "<dead_acute> <a> : \"á\""),
        ("/h/mas", "<dead_acute> <e> : \"mas\""),
        ("/usr/share/X11/locale/extra", "<dead_acute> <q> : \"extra\""),
    ];
    let env = |name: &str| (name == "HOME").then(|| "/h".to_string());
    let mut k = keyboard();
    k.set_compose(Some(Compose::load(&env, &mut files(&list)).unwrap()));
    assert_eq!(typed(&mut k, &[DEAD, A, DEAD, E, DEAD, Q]), ["á", "mas", "extra"]);

    let looping = [("/h/.XCompose", "include \"%H/.XCompose\""), ("/usr/share/X11/locale/en_US.UTF-8/Compose", "<dead_acute> <a> : \"á\"")];
    assert_eq!(loaded(&[("HOME", "/h")], &looping).as_deref(), Some("á"));
    let alone = [("/h/.XCompose", "include \"%H/.XCompose\"")];
    assert_eq!(loaded(&[("HOME", "/h")], &alone), None);
}

#[test]
fn every_compose_limit_takes_its_maximum_and_not_one_more() {
    let chain = |n: usize| {
        let mut read = |path: &str| {
            let i: usize = path.strip_prefix('/')?.parse().ok()?;
            Some(if i < n { format!("include \"/{}\"", i + 1).into_bytes() } else { b"<a> : \"b\"".to_vec() })
        };
        Compose::parse(b"include \"/1\"", None, &mut read).is_ok()
    };
    assert!(chain(MAX_COMPOSE_DEPTH) && !chain(MAX_COMPOSE_DEPTH + 1));
    let many = |n: usize| Compose::parse("include \"/a\"\n".repeat(n).as_bytes(), None, &mut |_: &str| Some(Vec::new())).is_ok();
    assert!(many(MAX_COMPOSE_INCLUDES) && !many(MAX_COMPOSE_INCLUDES + 1));
    let big = |n: usize| Compose::parse(&vec![b'#'; n], None, &mut none).is_ok();
    assert!(big(MAX_COMPOSE_FILE) && !big(MAX_COMPOSE_FILE + 1));
    // El archivo y los dos que incluye suman el tope justo; con un byte mas, no.
    let total = |extra: usize| {
        let head = "include \"/a\"\ninclude \"/a\"\n#";
        let size = MAX_COMPOSE_FILE - 100;
        let text = format!("{head}{}", "#".repeat(MAX_COMPOSE_TOTAL - 2 * size - head.len() + extra));
        Compose::parse(text.as_bytes(), None, &mut |_: &str| Some(vec![b'#'; size])).is_ok()
    };
    assert!(total(0) && !total(1));
    let nodes = |n: u32| {
        let text: String = (0..n).map(|i| format!("<U{:04X}> <a> <a> <a> : \"x\"\n", 0x4E00 + i)).collect();
        Compose::parse(text.as_bytes(), None, &mut none).is_ok()
    };
    assert!(nodes(32_000) && !nodes(33_000));
    // Una linea de mas teclas o que escriba de mas se salta.
    let mut k = keyboard();
    let keys = |n: usize| "<a> ".repeat(n);
    let mut wrote = |text: String| {
        k.set_compose(Some(table(&text)));
        press(&mut k, A)
    };
    assert_eq!(wrote(format!("{}: \"x\"", keys(MAX_COMPOSE_SEQUENCE))), None);
    assert_eq!(wrote(format!("{}: \"x\"", keys(MAX_COMPOSE_SEQUENCE + 1))).as_deref(), Some("a"));
    assert_eq!(wrote(format!("<a> : \"{}\"", "x".repeat(MAX_COMPOSE_RESULT))).map(|s| s.len()), Some(MAX_COMPOSE_RESULT));
    assert_eq!(wrote(format!("<a> : \"{}\"", "x".repeat(MAX_COMPOSE_RESULT + 1))).as_deref(), Some("a"));
    assert_eq!(wrote("<a> : \"a\\nb\"".into()).as_deref(), Some("a"));
    assert_eq!(wrote("<a> : \"\\xZ\"".into()).as_deref(), Some("a"));
    assert_eq!(wrote("<a> : \"\\777\"".into()).as_deref(), Some("a"));
}

#[test]
fn mutated_tables_never_panic() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut below = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n.max(1) as u64) as usize
    };
    let pieces = ["<", ">", ":", "\"", "\\", "\n", "#", "include ", "%H", "<a>", "<dead_acute>", "ñ", "\\x", "!"];
    for round in 0..4000 {
        let mut text = TABLE.as_bytes().to_vec();
        for _ in 0..1 + round % 4 {
            let at = below(text.len());
            match below(4) {
                0 => text[at] ^= 1 << below(8),
                1 => drop(text.splice(at..at, pieces[below(pieces.len())].bytes())),
                2 => drop(text.drain(at..(at + 1 + below(30)).min(text.len()))),
                _ => text.truncate(at + 1),
            }
        }
        let table = Compose::parse(&text, Some("/h".into()), &mut |_: &str| Some(b"<a> <b> : \"c\"".to_vec()));
        if let Ok(table) = table {
            let mut k = keyboard();
            k.set_compose(Some(table));
            typed(&mut k, &[DEAD, A, DEAD, DEAD, E]);
        }
    }
}

#[test]
fn a_dead_key_that_does_not_combine_is_written_before_what_follows() {
    let mut k = keyboard();
    k.set_compose(Some(table(
        r#"
<dead_acute> <dead_acute> : "´"
<dead_acute> <a> : "á"
<dead_diaeresis> <space> : "¨"
<dead_diaeresis> <dead_acute> <e> : "x"
<dead_caron> <a> <a> : "dos"
"#,
    )));
    let diaeresis = |k: &mut Keyboard| shifted(k, DEAD);
    let caron = |k: &mut Keyboard| {
        k.set_modifiers(mask::SHIFT | mask::MOD5, 0, 0, 0);
        let out = press(k, DEAD);
        k.set_modifiers(0, 0, 0, 0);
        out
    };
    // El signo sale de la tabla: la tecla repetida o, si no, seguida de un espacio.
    assert_eq!(typed(&mut k, &[DEAD, Q, Q]), ["´q", "q"]);
    assert_eq!(diaeresis(&mut k), None);
    assert_eq!(typed(&mut k, &[Q]), ["¨q"]);
    // Varias muertas pendientes, todas delante.
    assert_eq!(diaeresis(&mut k), None);
    assert_eq!(typed(&mut k, &[DEAD, Q]), ["¨´q"]);
    // La segunda tambien muerta y sin combinacion: los dos signos.
    assert_eq!(press(&mut k, DEAD), None);
    assert_eq!(diaeresis(&mut k).as_deref(), Some("´¨"));
    // Sin signo en la tabla, queda lo otro.
    assert_eq!(caron(&mut k), None);
    assert_eq!(typed(&mut k, &[Q]), ["q"]);
    // Una secuencia con una tecla que no es muerta se pierde entera, como en libxkbcommon.
    assert_eq!(caron(&mut k), None);
    assert_eq!(typed(&mut k, &[A, Q, Q]), ["q"]);
    // Lo que no escribe nada solo corta.
    assert_eq!(typed(&mut k, &[DEAD, ENTER, A]), ["a"]);
    // Y un atajo en medio no deja nada pendiente.
    assert_eq!(press(&mut k, DEAD), None);
    k.set_modifiers(mask::CONTROL, 0, 0, 0);
    assert_eq!(press(&mut k, Q), None);
    k.set_modifiers(0, 0, 0, 0);
    assert_eq!(typed(&mut k, &[Q]), ["q"]);
}
