//! Un mapa pequeno escrito a mano, con la forma del que manda un compositor: dos grupos (latino y cirilico),
//! modificadores virtuales, teclado numerico y teclas de modificador.

use crate::{Error, Keyboard, Keymap, MAX_TEXT, Mods, Stroke, Sym, mask};
use std::time::{Duration, Instant};

mod compose;

const MAP: &str = r#"xkb_keymap {
xkb_keycodes "(unnamed)" {
    minimum = 8;
    maximum = 255;
    <ESC> = 9; <AE01> = 10; <AE02> = 11; <AE07> = 16; <BKSP> = 22; <TAB> = 23; <AD01> = 24; <AD03> = 26;
    <RTRN> = 36; <LCTL> = 37; <AC01> = 38; <AC10> = 47; <AC11> = 48; <TLDE> = 49; <LFSH> = 50; <AB01> = 52;
    <RTSH> = 62; <LALT> = 64; <SPCE> = 65; <CAPS> = 66; <FK05> = 71; <NMLK> = 77; <KP7> = 79; <LSGT> = 94;
    <KPEN> = 104; <RCTL> = 105; <RALT> = 108; <UP> = 111; <LWIN> = 133;
    alias <MENU> = <LWIN>;
    indicator 1 = "Caps Lock";
};
xkb_types "(unnamed)" {
    virtual_modifiers NumLock,Alt,LevelThree,Super;
    type "ONE_LEVEL" { modifiers= none; level_name[1]= "Any"; };
    type "TWO_LEVEL" { modifiers= Shift; map[Shift]= 2; };
    type "ALPHABETIC" { modifiers= Shift+Lock; map[Shift]= 2; map[Lock]= 2; };
    type "KEYPAD" { modifiers= Shift+NumLock; map[Shift]= 2; map[NumLock]= Level2; };
    type "FOUR_LEVEL" {
        modifiers= Shift+LevelThree;
        map[Shift]= 2; map[LevelThree]= 3; map[Shift+LevelThree]= 4;
    };
    type "FOUR_LEVEL_ALPHABETIC" {
        modifiers= Shift+Lock+LevelThree;
        map[Shift]= 2; map[Lock]= 2; map[LevelThree]= 3; map[Shift+LevelThree]= 4;
        map[Lock+LevelThree]= 4; map[Shift+Lock+LevelThree]= 3;
    };
    type "FOUR_LEVEL_SEMIALPHABETIC" {
        modifiers= Shift+Lock+LevelThree;
        map[Shift]= 2; map[Lock]= 2; map[LevelThree]= 3; map[Shift+LevelThree]= 4;
        map[Lock+LevelThree]= 3; preserve[Lock+LevelThree]= Lock;
        map[Shift+Lock+LevelThree]= 4; preserve[Shift+Lock+LevelThree]= Lock;
    };
    type "CTRL+ALT" {
        modifiers= Shift+Control+Alt+LevelThree;
        map[Shift]= 2; preserve[Shift]= Shift; map[LevelThree]= 3; map[Control+Alt]= 5;
    };
};
xkb_compatibility "(unnamed)" {
    virtual_modifiers NumLock,Alt,LevelThree,Super;
    interpret.useModMapMods= AnyLevel;
    interpret.repeat= False;
    interpret Num_Lock+AnyOf(all) { virtualModifier= NumLock; action= LockMods(modifiers=NumLock); };
    interpret ISO_Level3_Shift+AnyOf(all) {
        virtualModifier= LevelThree;
        useModMapMods=level1;
        action= SetMods(modifiers=LevelThree,clearLocks);
    };
    interpret Alt_L+AnyOf(all) { virtualModifier= Alt; action= SetMods(modifiers=modMapMods,clearLocks); };
    interpret Super_L+AnyOf(all) { virtualModifier= Super; action= SetMods(modifiers=modMapMods,clearLocks); };
    interpret Caps_Lock+AnyOfOrNone(all) { action= LockMods(modifiers=Lock); };
    interpret Any+AnyOf(all) { action= SetMods(modifiers=modMapMods,clearLocks); };
    interpret Up+AnyOfOrNone(all) { repeat= True; action= NoAction(); };
    indicator "Caps Lock" { whichModState= locked; modifiers= Lock; };
    group 2 = Mod5;
};
xkb_symbols "(unnamed)" {
    name[Group1]="Spanish";
    name[Group2]="Russian";
    key <ESC>  { [ Escape ] };
    key <AE01> { symbols[Group1]= [ 1, exclam, bar, exclamdown ], symbols[Group2]= [ 1, exclam ] };
    key <AE02> { symbols[Group1]= [ 2, quotedbl, at, oneeighth ], symbols[Group2]= [ 2, quotedbl ] };
    key <AE07> { symbols[Group1]= [ 7, slash, braceleft, seveneighths ], symbols[Group2]= [ 7, question ] };
    key <BKSP> { [ BackSpace, BackSpace ] };
    key <TAB>  { [ Tab, ISO_Left_Tab ] };
    key <AD01> { symbols[Group1]= [ q, Q, at, Greek_OMEGA ], symbols[Group2]= [ Cyrillic_shorti, Cyrillic_SHORTI ] };
    key <AD03> { symbols[1]= [ e, E, EuroSign, cent ], symbols[2]= [ Cyrillic_u, Cyrillic_U ] };
    key <RTRN> { [ Return ] };
    key <LCTL> { [ Control_L ] };
    key <AC01> { symbols[Group1]= [ a, A, ae, AE ], symbols[Group2]= [ Cyrillic_ef, Cyrillic_EF ] };
    key <AC10> { symbols[Group1]= [ ntilde, Ntilde ], symbols[Group2]= [ Cyrillic_zhe, Cyrillic_ZHE ] };
    key <AC11> { symbols[Group1]= [ dead_acute, dead_diaeresis, braceleft, dead_caron ], symbols[Group2]= [ Cyrillic_e, Cyrillic_E ] };
    key <TLDE> { [ masculine, ordfeminine ] };
    key <LFSH> { [ Shift_L ] };
    key <AB01> { symbols[Group1]= [ z, Z ], symbols[Group2]= [ Cyrillic_ya, Cyrillic_YA ] };
    key <RTSH> { [ Shift_R ] };
    key <LALT> { [ Alt_L, Meta_L ] };
    key <SPCE> { [ space ] };
    key <CAPS> { [ Caps_Lock ] };
    key <FK05> { type= "CTRL+ALT", symbols[Group1]= [ F5, F5, F5, F5, XF86Switch_VT_5 ] };
    key <NMLK> { [ Num_Lock ] };
    key <KP7>  { [ KP_Home, KP_7 ] };
    key <LSGT> { [ less, greater ] };
    key <KPEN> { [ KP_Enter ] };
    key <RCTL> { [ Control_R ] };
    key <RALT> { type= "ONE_LEVEL", symbols[Group1]= [ ISO_Level3_Shift ] };
    key <UP>   { [ Up ] };
    key <MENU> { [ Super_L ] };
    modifier_map Shift { <LFSH>, <RTSH> };
    modifier_map Lock { <CAPS> };
    modifier_map Control { <LCTL>, <RCTL> };
    modifier_map Mod1 { <LALT> };
    modifier_map Mod2 { <NMLK> };
    modifier_map Mod4 { <LWIN> };
    modifier_map Mod5 { ISO_Level3_Shift };
};
};
"#;

// Codigos de XKB.
const AE01: u32 = 10;
const AD01: u32 = 24;
const AD03: u32 = 26;
const AC01: u32 = 38;
const AC11: u32 = 48;
const KP7: u32 = 79;
const FK05: u32 = 71;

fn map() -> Keymap {
    Keymap::parse(MAP.as_bytes()).unwrap()
}

fn typed(map: &Keymap, code: u32, mods: u32, group: u32) -> Option<char> {
    map.lookup(code, mods, group).and_then(|l| l.sym.to_char())
}

#[test]
fn levels_follow_the_modifiers_of_each_type() {
    let map = map();
    let a = |mods| typed(&map, AC01, mods, 0);
    assert_eq!(a(0), Some('a'));
    assert_eq!(a(mask::SHIFT), Some('A'));
    assert_eq!(a(mask::LOCK), Some('A'));
    assert_eq!(a(mask::MOD5), Some('æ'));
    assert_eq!(a(mask::MOD5 | mask::SHIFT), Some('Æ'));
    assert_eq!(a(mask::MOD5 | mask::LOCK), Some('Æ'));
    // Ctrl no esta en el tipo: no cambia el nivel.
    assert_eq!(a(mask::CONTROL), Some('a'));
    // Semialfabetica: el bloqueo no afecta a la arroba.
    assert_eq!(typed(&map, AD01, mask::MOD5, 0), Some('@'));
    assert_eq!(typed(&map, AD01, mask::MOD5 | mask::LOCK, 0), Some('@'));
    assert_eq!(typed(&map, AD01, mask::LOCK, 0), Some('Q'));
    assert_eq!(typed(&map, AD03, mask::MOD5, 0), Some('€'));
    assert_eq!(typed(&map, AE01, mask::SHIFT, 0), Some('!'));
    assert_eq!(typed(&map, AE01, mask::LOCK, 0), Some('1'));
    // Muerta: no escribe sola, y cada una es la suya (`dead_acute`).
    assert_eq!(typed(&map, AC11, 0, 0), None);
    assert_eq!(map.lookup(AC11, 0, 0).unwrap().sym, Sym(0xFE51));
    assert_eq!(map.lookup(200, 0, 0), None);
}

#[test]
fn groups_wrap_per_key() {
    let map = map();
    assert_eq!(typed(&map, AC01, 0, 1), Some('ф'));
    assert_eq!(typed(&map, AC01, mask::SHIFT, 1), Some('Ф'));
    assert_eq!(typed(&map, AC01, mask::LOCK, 1), Some('Ф'));
    assert_eq!(typed(&map, AC01, 0, 2), Some('a'));
    assert_eq!(typed(&map, AC01, 0, 3), Some('ф'));
    // Una tecla de un solo grupo vale en todos.
    assert_eq!(typed(&map, 65, 0, 1), Some(' '));
    assert_eq!(typed(&map, AC01, 0, u32::MAX), Some('ф'));
}

#[test]
fn virtual_modifiers_become_the_real_ones_of_their_keys() {
    let map = map();
    assert_eq!((map.alt(), map.logo()), (mask::MOD1, mask::MOD4));
    // NumLock es Mod2 por la interpretacion de Num_Lock y su `modifier_map`.
    let kp = |mods| map.lookup(KP7, mods, 0).unwrap().sym;
    assert_eq!(kp(0).to_char(), None);
    assert_eq!(kp(mask::MOD2).to_char(), Some('7'));
    assert_eq!(kp(mask::SHIFT).to_char(), Some('7'));
    assert_eq!(kp(mask::SHIFT | mask::MOD2).to_char(), None);
    // El quinto nivel de Ctrl+Alt es un simbolo que no se conoce: nada.
    assert_eq!(map.lookup(FK05, mask::CONTROL | mask::MOD1, 0).unwrap().sym, Sym::OPAQUE);
    assert_eq!(map.lookup(FK05, 0, 0).unwrap().sym, Sym(0xFFC2));
}

#[test]
fn a_virtual_modifier_may_be_assigned_by_hand() {
    let text = MAP.replace("virtual_modifiers NumLock,Alt,LevelThree,Super;", "virtual_modifiers NumLock,Alt,LevelThree=Mod3,Super;");
    let map = Keymap::parse(text.as_bytes()).unwrap();
    // Se suma a lo que dan las teclas: el tipo pide ahora los dos bits a la vez.
    assert_eq!(typed(&map, AC01, mask::MOD3 | mask::MOD5, 0), Some('æ'));
    assert_eq!(typed(&map, AC01, mask::MOD5, 0), Some('a'));
}

#[test]
fn which_keys_repeat() {
    let map = map();
    for code in [AC01, AE01, 65, 111, 9, 36, KP7] {
        assert!(map.repeats(code), "{code}");
    }
    for code in [50, 62, 37, 105, 64, 66, 77, 108, 133, 200] {
        assert!(!map.repeats(code), "{code}");
    }
    let text = MAP.replace("key <SPCE> { [ space ] };", "key <SPCE> { repeat= No, [ space ] };");
    assert!(!Keymap::parse(text.as_bytes()).unwrap().repeats(65));
}

/// Una pulsacion por el codigo de evdev.
fn stroke(keyboard: &mut Keyboard, code: u32) -> Stroke {
    keyboard.key(code, true, Instant::now()).unwrap()
}

fn keyboard() -> Keyboard {
    let mut k = Keyboard::new();
    k.set_keymap(format!("{MAP}\0").as_bytes()).unwrap();
    k
}

#[test]
fn a_stroke_has_virtual_key_position_and_text() {
    let mut k = keyboard();
    let key = |k: &mut Keyboard, code| {
        let s = stroke(k, code);
        (s.vk, s.scancode, s.extended, s.text)
    };
    assert_eq!(key(&mut k, 30), (0x41, 30, false, Some('a')));
    assert_eq!(key(&mut k, 2), (0x31, 2, false, Some('1')));
    assert_eq!(key(&mut k, 39), (0xBA, 39, false, Some('ñ')));
    assert_eq!(key(&mut k, 86), (0xE2, 86, false, Some('<')));
    assert_eq!(key(&mut k, 1), (0x1B, 1, false, None));
    assert_eq!(key(&mut k, 28), (0x0D, 28, false, None));
    assert_eq!(key(&mut k, 96), (0x0D, 0x1C, true, None));
    assert_eq!(key(&mut k, 14), (0x08, 14, false, None));
    assert_eq!(key(&mut k, 15), (0x09, 15, false, None));
    assert_eq!(key(&mut k, 103), (0x26, 0x48, true, None));
    assert_eq!(key(&mut k, 63), (0x74, 63, false, None));
    assert_eq!(key(&mut k, 57), (0x20, 57, false, Some(' ')));
    assert_eq!(key(&mut k, 71), (0x24, 71, false, None));
    k.set_modifiers(0, 0, mask::MOD2, 0);
    assert_eq!(key(&mut k, 71), (0x67, 71, false, Some('7')));
    // Con mayusculas, la tecla de la cifra sigue siendo la de la cifra.
    k.set_modifiers(mask::SHIFT, 0, 0, 0);
    assert_eq!(key(&mut k, 2), (0x31, 2, false, Some('!')));
    assert_eq!(key(&mut k, 8), (0x37, 8, false, Some('/')));
    // Cirilico: la tecla virtual es la latina del otro grupo.
    k.set_modifiers(0, 0, 0, 1);
    assert_eq!(key(&mut k, 30), (0x41, 30, false, Some('ф')));
    assert_eq!(key(&mut k, 16), (0x51, 16, false, Some('й')));
    assert_eq!(key(&mut k, 39), (0xBA, 39, false, Some('ж')));
}

#[test]
fn control_alt_and_logo_write_nothing_but_altgr_does() {
    let mut k = keyboard();
    for (mods, expected) in [
        (mask::CONTROL, Mods { ctrl: true, ..Mods::default() }),
        (mask::MOD1, Mods { alt: true, ..Mods::default() }),
        (mask::MOD4, Mods { logo: true, ..Mods::default() }),
    ] {
        k.set_modifiers(mods, 0, 0, 0);
        let s = stroke(&mut k, 30);
        assert_eq!((s.vk, s.text, s.mods), (0x41, None, expected));
    }
    k.set_modifiers(mask::MOD5, 0, 0, 0);
    let s = stroke(&mut k, 16);
    // AltGr escribe y, como en Windows, llega como Ctrl+Alt.
    assert_eq!((s.text, s.mods), (Some('@'), Mods { ctrl: true, alt: true, ..Mods::default() }));
    // La suelta no escribe.
    assert_eq!(k.key(16, false, Instant::now()).unwrap().text, None);
}

#[test]
fn the_key_of_a_modifier_counts_itself() {
    let mut k = keyboard();
    let now = Instant::now();
    // El compositor manda `modifiers` despues de la tecla.
    assert!(k.key(42, true, now).unwrap().mods.shift);
    k.set_modifiers(mask::SHIFT, 0, 0, 0);
    assert!(!k.key(42, false, now).unwrap().mods.shift);
    k.set_modifiers(0, 0, 0, 0);
    assert!(k.key(29, true, now).unwrap().mods.ctrl);
}

#[test]
fn repetition_runs_on_the_clock_it_is_given() {
    let mut k = keyboard();
    let t = Instant::now();
    let ms = Duration::from_millis;
    k.set_repeat(25, 500);
    k.key(30, true, t);
    assert_eq!(k.deadline(), Some(t + ms(500)));
    assert_eq!(k.repeat(t + ms(499)), None);
    let again = k.repeat(t + ms(500)).unwrap();
    assert!(again.repeat && again.pressed);
    assert_eq!(again.text, Some('a'));
    assert_eq!(k.deadline(), Some(t + ms(540)));
    // Un modificador no quita la repeticion, y lo que repite lo tiene en cuenta.
    k.key(42, true, t + ms(510));
    k.set_modifiers(mask::SHIFT, 0, 0, 0);
    assert_eq!(k.repeat(t + ms(540)).unwrap().text, Some('A'));
    // Tras un paron sale una y se sigue desde ahi.
    assert!(k.repeat(t + ms(9000)).is_some());
    assert_eq!(k.repeat(t + ms(9000)), None);
    assert_eq!(k.deadline(), Some(t + ms(9040)));
    // Otra tecla la sustituye; soltar la primera no la para.
    k.key(2, true, t + ms(9001));
    k.key(30, false, t + ms(9002));
    assert_eq!(k.deadline(), Some(t + ms(9501)));
    k.key(2, false, t + ms(9003));
    assert_eq!(k.deadline(), None);
    k.key(30, true, t);
    k.release_all();
    assert_eq!(k.deadline(), None);
    // Ritmo fuera de rango y sin repeticion.
    k.set_repeat(1_000_000, -5);
    k.key(30, true, t);
    assert_eq!(k.deadline(), Some(t));
    k.repeat(t);
    assert_eq!(k.deadline(), Some(t + ms(10)));
    k.set_repeat(0, 500);
    assert_eq!(k.deadline(), None);
    k.key(30, true, t);
    assert_eq!(k.deadline(), None);
}

#[test]
fn without_a_map_there_are_no_keys() {
    let mut k = Keyboard::new();
    assert_eq!(k.key(30, true, Instant::now()), None);
    let mut k = keyboard();
    assert!(k.set_keymap(b"basura").is_err());
    assert_eq!(k.key(30, true, Instant::now()), None);
    let mut k = keyboard();
    assert!(k.key(u32::MAX, true, Instant::now()).is_none());
}

#[test]
fn maps_that_are_not_right_are_refused() {
    let refused = |text: &str| -> Error { Keymap::parse(text.as_bytes()).err().unwrap_or_else(|| panic!("admite {text:.80}")) };
    refused("");
    refused("xkb_keymap {};");
    refused("xkb_keymap { xkb_keycodes { <A> = 9; }; };");
    refused(&MAP.replace("<ESC> = 9;", "<ESC> = 4096;"));
    refused(&MAP.replace("map[Shift]= 2; };", "map[Shift]= 99; };"));
    refused(&MAP.replace("type= \"CTRL+ALT\"", "type= \"NADA\""));
    refused(&MAP.replace("[ Escape ]", "[ Escape "));
    refused(&MAP.replace("<ESC>  { [", "<ESC>  { [ a,a,a,a,a,a,a,a,a,a,a,a,a,a,a,a,a, "));
    refused(&"x".repeat(MAX_TEXT + 1));
    assert!(Keymap::parse(&[0xFF, 0xFE]).is_err());
    let many: String = (0..300).map(|i| format!("type \"T{i}\" {{ modifiers= none; }};")).collect();
    refused(&MAP.replace("type \"ONE_LEVEL\"", &format!("{many} type \"ONE_LEVEL\"")));
    let many: String = (0..40).map(|i| format!(",V{i}")).collect();
    refused(&MAP.replace("Super;", &format!("Super{many};")));
    assert_eq!(refused(&MAP.replace("maximum = 255;", "maximum = 255; ?")).line, 4);
}

#[test]
fn deep_nesting_is_skipped_without_recursion() {
    let deep = format!("xkb_geometry {{ {} {} }};", "{".repeat(100_000), "}".repeat(100_000));
    let text = MAP.replace("xkb_symbols", &format!("{deep}\nxkb_symbols"));
    assert!(Keymap::parse(text.as_bytes()).is_ok());
    let open = MAP.replace("xkb_symbols", &format!("xkb_geometry {{ {} }};\nxkb_symbols", "(".repeat(100_000)));
    assert!(Keymap::parse(open.as_bytes()).is_err());
}

#[test]
fn mutated_maps_never_panic() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut below = |n: usize| {
        // xorshift64: la misma serie en cada ejecucion.
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n.max(1) as u64) as usize
    };
    let pieces = ["{", "}", "[", "]", ";", ",", "<", ">", "\"", "=", "+", "0x", "99999999999", "type", "key", "<A>", "Any", "\n", "Group9", "virtualMods", "ñ"];
    let (mut read, mut refused) = (0, 0);
    for round in 0..4000 {
        let mut text = MAP.as_bytes().to_vec();
        for _ in 0..1 + round % 4 {
            let at = below(text.len());
            match below(5) {
                0 => text[at] ^= 1 << below(7),
                1 => {
                    text.splice(at..at, pieces[below(pieces.len())].bytes());
                }
                2 => {
                    text.drain(at..(at + 1 + below(30)).min(text.len()));
                }
                3 => {
                    let copy = text[at..(at + 1 + below(200)).min(text.len())].to_vec();
                    text.splice(at..at, copy);
                }
                _ => text.truncate(at + 1),
            }
        }
        match Keymap::parse(&text) {
            Ok(map) => {
                read += 1;
                for code in [AC01, AD01, KP7, FK05, 50, below(300) as u32] {
                    map.lookup(code, below(256) as u32, below(6) as u32);
                    map.base(code, below(6) as u32);
                }
            }
            Err(_) => refused += 1,
        }
    }
    assert!(read > 200 && refused > 500, "leidos {read}, rechazados {refused}");
    // Cortado por cualquier sitio.
    for end in (0..MAP.len()).step_by(7) {
        let _ = Keymap::parse(&MAP.as_bytes()[..end]);
    }
}

#[test]
fn names_of_other_scripts_and_the_casing_that_does_not_go_back() {
    let name = |n: &str| Sym::from_name(n).and_then(Sym::to_char);
    assert_eq!(name("hebrew_taw"), Some('\u{5EA}'));
    assert_eq!(name("Arabic_hamza_below"), Some('\u{655}'));
    assert_eq!(name("Farsi_9"), Some('\u{6F9}'));
    assert_eq!(name("Thai_phinthu"), Some('\u{E3A}'));
    assert_eq!(name("Thai_nikhahit"), Some('\u{E4D}'));
    assert_eq!(name("Georgian_fi"), Some('\u{10F6}'));
    assert_eq!(name("U0001F12F"), Some('\u{1F12F}'));
    assert_eq!(name("0x010000d7"), Some('\u{D7}'));
    for keeps in ['\u{B5}', '\u{131}', '\u{3C2}', '\u{10D0}'] {
        assert_eq!(Sym::from_char(keeps).upper(), Sym::from_char(keeps), "{keeps}");
    }
    assert_eq!(Sym::from_char('\u{DF}').upper(), Sym::from_char('\u{1E9E}'));
    assert!(Sym::from_char('\u{1E9E}').is_upper());
}

/// Un mapa con las secciones dadas.
fn build(codes: &str, types: &str, compat: &str, symbols: &str) -> Result<Keymap, Error> {
    let text = format!(
        "xkb_keymap {{\nxkb_keycodes \"k\" {{{codes}}};\nxkb_types \"t\" {{{types}}};\nxkb_compatibility \"c\" {{{compat}}};\nxkb_symbols \"s\" {{{symbols}}};\n}};"
    );
    Keymap::parse(text.as_bytes())
}

fn many(n: usize, one: impl Fn(usize) -> String) -> String {
    (0..n).map(one).collect()
}

#[test]
fn every_cap_takes_its_maximum_and_not_one_more() {
    let fits = |max: usize, map: &dyn Fn(usize) -> Result<Keymap, Error>| {
        assert!(map(max).is_ok(), "no cabe {max}: {:?}", map(max).err());
        assert!(map(max + 1).is_err(), "cabe {}", max + 1);
    };
    fits(24, &|n| build("", &format!("virtual_modifiers {};", (0..n).map(|i| format!("V{i}")).collect::<Vec<_>>().join(",")), "", ""));
    fits(4095, &|n| build(&format!("<A> = {n};"), "", "", ""));
    fits(4096, &|n| build(&many(n, |i| format!("<K{i}> = 9;")), "", "", ""));
    fits(4096, &|n| build(&many(n, |i| format!("alias <A{i}> = <B>;")), "", "", ""));
    fits(256, &|n| build("", &many(n, |i| format!("type \"T{i}\" {{ modifiers = none; }};")), "", ""));
    fits(64, &|n| build("", &format!("type \"T\" {{ {} preserve[Shift] = Shift; }};", many(n, |_| "map[Shift] = 2;".into())), "", ""));
    fits(64, &|n| build("", &format!("type \"T\" {{ map[Shift] = 2; {} }};", many(n, |_| "preserve[Shift] = Shift;".into())), "", ""));
    fits(16, &|n| build("", &format!("type \"T\" {{ map[Shift] = Level{n}; }};"), "", ""));
    fits(1024, &|n| build("", "", &many(n, |_| "interpret a { };".into()), ""));
    fits(4096, &|n| build("", "", "", &many(n, |i| format!("key <K{i}> {{ [ a ] }};"))));
    fits(4096, &|n| build("", "", "", &format!("modifier_map Shift {{ {} }};", many(n, |_| "<A>,".into()))));
    fits(16, &|n| build("", "", "", &format!("key <A> {{ [ {} ] }};", many(n, |_| "a,".into()))));
    fits(32, &|n| build(&format!("<{}> = 9;", "A".repeat(n)), "", "", ""));
    fits(32, &|n| build("", "", "", &format!("key <A> {{ symbols[Group{n}] = [ a ] }};")));
    let mut text = b"xkb_keymap { xkb_keycodes { }; xkb_types { }; xkb_symbols { }; };".to_vec();
    text.resize(MAX_TEXT, b' ');
    assert!(Keymap::parse(&text).is_ok());
    text.push(b' ');
    assert!(Keymap::parse(&text).is_err());
    // Del quinto grupo en adelante no se atiende ninguno.
    let map = build("<A> = 38;", "", "", "key <A> { symbols[Group4] = [ d ], symbols[Group5] = [ e ] };").unwrap();
    assert_eq!((typed(&map, 38, 0, 3), typed(&map, 38, 0, 4)), (Some('d'), None));
}

#[test]
fn comments_strings_and_key_names_end_where_they_should() {
    let map =
        build("<A>=38;<B>=39;alias <C>=<B>;", "// } \" <\n# { \"\n", "", "key <A> { [ a ] };\n\tkey <C> { [ b ] }; name[1]=\"con \\\" comillas // y barras\";")
            .unwrap();
    assert_eq!((typed(&map, 38, 0, 0), typed(&map, 39, 0, 0)), (Some('a'), Some('b')));
    for broken in ["/ comentario", "/", "\"sin cerrar", "\"acaba en barra\\", "<sin cerrar", "<A B>", "\u{e9}"] {
        assert!(build("", broken, "", "").is_err(), "{broken}");
    }
    let other = b"otra_cosa { xkb_keycodes { }; xkb_types { }; xkb_symbols { }; };";
    assert!(Keymap::parse(other).is_err());
}

#[test]
fn what_is_not_read_is_skipped_up_to_its_end_and_no_further() {
    let map = build(
        "indicator 1 = \"x\", y; <A> = 38;",
        "level_name[1] = a, b; type \"T\" { level_name[2] = a, b; modifiers = Shift; map[Shift] = 2; };",
        "indicator \"x\" { a = b, c; }; interpret Any+AnyOfOrNone(all) { action = f(a, b), g; repeat = False; };",
        "key <A> { foo[1] = bar(x, y), type = \"T\", [ a, b ] };",
    )
    .unwrap();
    assert_eq!((typed(&map, 38, 0, 0), typed(&map, 38, mask::SHIFT, 0), map.repeats(38)), (Some('a'), Some('b'), false));
}

#[test]
fn each_kind_of_interpretation_matches_as_it_says() {
    // Una tecla por caso, con `Mod1` puesto: si su interpretacion vale, su modificador virtual es `Mod1`.
    let cases = [
        ("NoneOf(Mod2)", true),
        ("NoneOf(Mod1)", false),
        ("AnyOfOrNone(Mod1)", true),
        ("AnyOfOrNone(Mod2)", false),
        ("AnyOf(Mod1+Mod2)", true),
        ("AnyOf(Mod2)", false),
        ("AllOf(Mod1)", true),
        ("AllOf(Mod1+Mod2)", false),
        ("Exactly(Mod1)", true),
        ("Exactly(Mod1+Mod2)", false),
    ];
    for (predicate, holds) in cases {
        let map = build(
            "<K> = 38; <X> = 39;",
            "virtual_modifiers V; type \"T\" { modifiers = V; map[V] = 2; };",
            &format!("interpret F20+{predicate} {{ virtualModifier = V; }};"),
            "key <K> { [ F20 ] }; key <X> { type = \"T\", [ a, b ] }; modifier_map Mod1 { <K> };",
        )
        .unwrap();
        let expected = if holds { 'b' } else { 'a' };
        assert_eq!(typed(&map, 39, mask::MOD1, 0), Some(expected), "{predicate}");
        // Sin modificador asignado la entrada no cuenta: tampoco con nada pulsado.
        assert_eq!(typed(&map, 39, 0, 0), Some('a'), "{predicate}");
    }
}

#[test]
fn a_first_level_interpretation_only_counts_on_the_first_level() {
    let types = "virtual_modifiers V; type \"T\" { modifiers = V; map[V] = 2; };";
    let compat = "interpret F21+AnyOfOrNone(all) { virtualModifier = V; useModMapMods = level1; };";
    for (keys, holds) in [("[ F21 ]", true), ("[ b, F21 ]", false), ("[ b ], [ F21 ]", false)] {
        let symbols = format!("key <K> {{ {keys} }}; key <X> {{ type = \"T\", [ a, b ] }}; modifier_map Mod3 {{ <K> }};");
        let map = build("<K> = 38; <X> = 39;", types, compat, &symbols).unwrap();
        assert_eq!(typed(&map, 39, mask::MOD3, 0), Some(if holds { 'b' } else { 'a' }), "{keys}");
    }
}

#[test]
fn a_modifier_given_by_symbol_goes_to_its_first_key() {
    let codes = "<A> = 40; <B> = 30; <C> = 50; <D> = 60;";
    let symbols = "key <A> { [ F22 ] }; key <B> { [ x, F22 ] }; key <C> { [ F22 ] }; key <D> { [ Raro ] };
        modifier_map Mod1 { F22 }; modifier_map Mod3 { OtroRaro, NoSymbol };";
    let map = build(codes, "", "", symbols).unwrap();
    assert_eq!([30, 40, 50, 60].map(|code| map.modmap(code)), [0, mask::MOD1, 0, 0]);
}

#[test]
fn preserved_modifiers_are_not_consumed_and_caps_only_acts_when_free() {
    let types = "type \"P\" { modifiers = Shift+Control; map[Shift] = 2; preserve[Shift] = Shift; };
        type \"L\" { modifiers = Shift+Lock; map[Shift] = 2; };
        type \"U\" { modifiers = none; };";
    let symbols = "key <A> { type = \"P\", [ a, b ] }; key <B> { type = \"L\", [ a, b ] }; key <C> { type = \"U\", [ a ] };";
    let map = build("<A> = 38; <B> = 39; <C> = 40;", types, "", symbols).unwrap();
    let consumed = |mods| map.lookup(38, mods, 0).unwrap().consumed;
    assert_eq!((consumed(0), consumed(mask::SHIFT)), (mask::SHIFT | mask::CONTROL, mask::CONTROL));
    assert_eq!((typed(&map, 39, 0, 0), typed(&map, 39, mask::LOCK, 0)), (Some('a'), Some('a')));
    assert_eq!((typed(&map, 40, 0, 0), typed(&map, 40, mask::LOCK, 0)), (Some('a'), Some('A')));
}

#[test]
fn keypads_redirects_numbers_and_the_names_of_alt_and_super() {
    let types = "type \"KEYPAD\" { modifiers = Mod2; map[Mod2] = 2; }; type \"TWO_LEVEL\" { modifiers = Shift; map[Shift] = 2; };";
    let symbols = "key <A> { [ Home, KP_7 ] }; key <B> { [ KP_7, Home ] };
        key <C> { symbols[1] = [ c ], symbols[2] = [ d ], groupsRedirect = Group3 }; key <D> { [ 233 ] };";
    let map = build("<A> = 38; <B> = 39; <C> = 40; <D> = 41;", types, "", symbols).unwrap();
    assert_eq!((typed(&map, 38, mask::MOD2, 0), typed(&map, 39, 0, 0)), (Some('7'), Some('7')));
    assert_eq!((typed(&map, 40, 0, 1), typed(&map, 40, 0, 2)), (Some('d'), Some('c')));
    assert_eq!(typed(&map, 41, 0, 0), Some('\u{e9}'));
    // Sin declararlos, los de siempre.
    assert_eq!((map.alt(), map.logo()), (mask::MOD1, mask::MOD4));
    let named = build("", "virtual_modifiers Alt = Mod3, Super = Mod5;", "", "").unwrap();
    assert_eq!((named.alt(), named.logo()), (mask::MOD3, mask::MOD5));
}

#[test]
fn an_interpretation_that_says_nothing_does_not_repeat_and_counts_on_any_level() {
    let types = "virtual_modifiers V; type \"T\" { modifiers = V; map[V] = 2; };";
    let compat = "interpret F21+AnyOfOrNone(all) { virtualModifier = V; };";
    let symbols = "key <K> { [ b, F21 ] }; key <R> { [ F21 ] }; key <X> { type = \"T\", [ a, b ] }; modifier_map Mod3 { <K> };";
    let map = build("<K> = 38; <X> = 39; <R> = 40;", types, compat, symbols).unwrap();
    assert_eq!(typed(&map, 39, mask::MOD3, 0), Some('b'));
    assert!(!map.repeats(40));
    // Sin ninguna que valga, si.
    assert!(map.repeats(39));
}
