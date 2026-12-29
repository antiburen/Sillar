//! Letras compuestas (Type0/CID) y Type1 incrustadas. Cada prueba pinta una pagina de 100 x 100
//! puntos a un pixel por punto; los programas de fuente se hacen aqui. El origen de PDF esta abajo
//! a la izquierda: el punto (x, y) cae en el pixel (x, 100 - y).
#![forbid(unsafe_code)]
mod common;

use common::PdfWriter;
use common::fonts;
use common::raster::{Pixels, render_page, system_fonts};
use sillar_pdf::FontSource;

/// Dice que la prueba (o parte de ella) se omite. Por `stderr` directo: lo de `println!` y
/// `eprintln!` lo retiene el arnes y una omitida pasaria por verde. `cargo x probar` las lista.
fn omitida(motivo: impl std::fmt::Display) {
    let prueba = std::thread::current().name().unwrap_or("?").to_string();
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {prueba}: {motivo}\n").as_bytes());
}

/// Pagina con `content`, la fuente `F` en el objeto 10 y los objetos dados.
fn page(content: &str, objs: &[(u32, &str)], streams: &[(u32, &str, &[u8])]) -> Pixels {
    let mut w = PdfWriter::new("1.7");
    w.obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.obj(3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F 10 0 R >> >> >>");
    w.stream(4, "", content.as_bytes());
    for (n, o) in objs {
        w.obj(*n, o);
    }
    for (n, extra, data) in streams {
        w.stream(*n, extra, data);
    }
    let p = render_page(w.finish("/Root 1 0 R"), 0, 1.0);
    assert!(p.rendered.error.is_none(), "{:?}", p.rendered.error);
    p
}

#[track_caller]
fn black(p: &Pixels, x: u32, y: u32) {
    assert_eq!(p.rgb(x, y), (0, 0, 0), "en ({x}, {y}) habia que pintar");
}

#[track_caller]
fn white(p: &Pixels, x: u32, y: u32) {
    assert_eq!(p.rgb(x, y), (255, 255, 255), "en ({x}, {y}) no habia que pintar");
}

const TYPE0: &str = "<< /Type /Font /Subtype /Type0 /BaseFont /T /Encoding /Identity-H /DescendantFonts [11 0 R] >>";

/// El cuadrado (gid 1) en x 10..35 y el triangulo (gid 2) detras, con su anchura de 1000.
#[track_caller]
fn square_then_triangle(p: &Pixels) {
    black(p, 22, 70);
    black(p, 12, 57);
    white(p, 45, 70);
    black(p, 72, 85);
    white(p, 62, 57);
}

#[test]
fn type0_truetype_with_cid_to_gid_map_and_widths() {
    let cid = "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /T /FontDescriptor 12 0 R /CIDToGIDMap 14 0 R /DW 300 /W [5 [1000] 6 6 600] >>";
    let mut map = vec![0u8; 14];
    map[11] = 1; // CID 5 -> glifo 1
    map[13] = 2; // CID 6 -> glifo 2
    let ttf = fonts::truetype();
    let p = page(
        "BT /F 50 Tf 10 10 Td <00050006> Tj ET",
        &[(10, TYPE0), (11, cid), (12, "<< /Type /FontDescriptor /FontName /T /Flags 4 /FontFile2 13 0 R >>")],
        &[(13, "", &ttf), (14, "", &map)],
    );
    square_then_triangle(&p);
}

#[test]
fn type0_embedded_cmap_and_identity_gids() {
    let cmap = b"1 begincodespacerange <00> <FF> endcodespacerange 1 begincidrange <61> <62> 1 endcidrange";
    let ttf = fonts::truetype();
    let p = page(
        "BT /F 50 Tf 10 10 Td (ab) Tj ET",
        &[
            (10, "<< /Type /Font /Subtype /Type0 /BaseFont /T /Encoding 14 0 R /DescendantFonts [11 0 R] >>"),
            (11, "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /T /FontDescriptor 12 0 R >>"),
            (12, "<< /Type /FontDescriptor /FontName /T /Flags 4 /FontFile2 13 0 R >>"),
        ],
        &[(13, "", &ttf), (14, "/Type /CMap", cmap)],
    );
    square_then_triangle(&p);
}

/// INDEX de CFF con desplazamientos de dos bytes.
fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    out.push(2);
    let mut off = 1u16;
    out.extend_from_slice(&off.to_be_bytes());
    for it in items {
        off += it.len() as u16;
        out.extend_from_slice(&off.to_be_bytes());
    }
    items.iter().for_each(|i| out.extend_from_slice(i));
    out
}

/// CFF por CID: el glifo 1 (cuadrado) es el CID 100 y el 2 (triangulo) el 200.
fn cid_cff() -> Vec<u8> {
    let num = |v: i32, out: &mut Vec<u8>| {
        out.push(29);
        out.extend_from_slice(&v.to_be_bytes());
    };
    let path = |pts: &[(i32, i32)]| {
        let mut cs = Vec::new();
        let (mut x, mut y) = (0, 0);
        for (i, p) in pts.iter().enumerate() {
            for v in [p.0 - x, p.1 - y] {
                cs.push(28);
                cs.extend_from_slice(&(v as i16).to_be_bytes());
            }
            cs.push(if i == 0 { 21 } else { 5 });
            (x, y) = *p;
        }
        cs.push(14);
        cs
    };
    let charstrings = index(&[vec![14], path(&[(0, 0), (500, 0), (500, 700), (0, 700)]), path(&[(0, 0), (500, 0), (250, 700)])]);
    let charset = [0u8, 0, 100, 0, 200];
    let names = index(&[b"T".to_vec()]);
    let strings = index(&[b"Adobe".to_vec(), b"Identity".to_vec()]);
    let gsubrs = index(&[]);
    // ROS (3 numeros), charset, CharStrings, FDArray, FDSelect.
    let top_len = (3 * 5 + 2) + (5 + 1) + (5 + 1) + (5 + 2) + (5 + 2);
    let charset_off = 4 + names.len() + (2 + 1 + 4 + top_len) + strings.len() + gsubrs.len();
    let cs_off = charset_off + charset.len();
    let select_off = cs_off + charstrings.len();
    let select = [0u8, 0, 0, 0];
    let array_off = select_off + select.len();
    let mut fd = Vec::new();
    num(0, &mut fd);
    num(0, &mut fd);
    fd.push(18);
    let mut top = Vec::new();
    num(391, &mut top);
    num(392, &mut top);
    num(0, &mut top);
    top.extend([12, 30]);
    num(charset_off as i32, &mut top);
    top.push(15);
    num(cs_off as i32, &mut top);
    top.push(17);
    num(array_off as i32, &mut top);
    top.extend([12, 36]);
    num(select_off as i32, &mut top);
    top.extend([12, 37]);
    assert_eq!(top.len(), top_len);
    let mut out = vec![1, 0, 4, 2];
    out.extend(names);
    out.extend(index(&[top]));
    out.extend(strings);
    out.extend(gsubrs);
    assert_eq!(out.len(), charset_off);
    out.extend(charset);
    out.extend(charstrings);
    out.extend(select);
    out.extend(index(&[fd]));
    out
}

#[test]
fn type0_cff_by_cid() {
    let cff = cid_cff();
    let p = page(
        "BT /F 50 Tf 10 10 Td <006400C8> Tj ET",
        &[
            (10, TYPE0),
            (11, "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /T /FontDescriptor 12 0 R >>"),
            (12, "<< /Type /FontDescriptor /FontName /T /Flags 4 /FontFile3 13 0 R >>"),
        ],
        &[(13, "/Subtype /CIDFontType0C", &cff)],
    );
    square_then_triangle(&p);
}

#[test]
fn type0_vertical_writing() {
    let ttf = fonts::truetype();
    let p = page(
        "BT /F 40 Tf 50 90 Td <00010001> Tj ET",
        &[
            (10, "<< /Type /Font /Subtype /Type0 /BaseFont /T /Encoding /Identity-V /DescendantFonts [11 0 R] >>"),
            (11, "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /T /FontDescriptor 12 0 R >>"),
            (12, "<< /Type /FontDescriptor /FontName /T /Flags 4 /FontFile2 13 0 R >>"),
        ],
        &[(13, "", &ttf)],
    );
    // Origen de cada glifo en (x - 20, y - 35,2) y avance de 40 hacia abajo.
    black(&p, 40, 30);
    black(&p, 40, 70);
    white(&p, 60, 30);
    white(&p, 40, 50);
}

#[test]
fn type0_not_embedded_uses_system_font_by_unicode() {
    if system_fonts().font("Arial", false, false).is_none() {
        return omitida("sin Arial del sistema");
    }
    let font = |enc: &str, extra: &str| format!("<< /Type /Font /Subtype /Type0 /BaseFont /Arial /Encoding /{enc} /DescendantFonts [11 0 R] {extra} >>");
    let cid = "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Arial >>";
    let tounicode = b"1 begincodespacerange <0000> <FFFF> endcodespacerange 1 beginbfchar <0007> <004D> endbfchar";
    let ink = |p: &Pixels| p.ink(0, 0, 100, 100);
    let a = page("BT /F 60 Tf 10 30 Td <00070007> Tj ET", &[(10, &font("Identity-H", "/ToUnicode 13 0 R")), (11, cid)], &[(13, "", tounicode)]);
    assert!(ink(&a) > 300, "con ToUnicode: {}", ink(&a));
    let b = page("BT /F 60 Tf 10 30 Td <004D004D> Tj ET", &[(10, &font("UniJIS-UCS2-H", "")), (11, cid)], &[]);
    assert!(ink(&b) > 300, "con UniJIS: {}", ink(&b));
    // Sin ToUnicode no se sabe que caracter es cada CID, y un CMap de Adobe sin tabla se salta.
    let c = page("BT /F 60 Tf 10 30 Td <00070007> Tj ET", &[(10, &font("Identity-H", "")), (11, cid)], &[]);
    assert_eq!(ink(&c), 0);
    let d = page("BT /F 60 Tf 10 30 Td <8140> Tj ET", &[(10, &font("90ms-RKSJ-H", "")), (11, cid)], &[]);
    assert_eq!((ink(&d), d.rendered.skipped), (0, 1));
}

// ---- Type1 ----

/// Numero de un charstring de Type1.
fn num(v: i32, out: &mut Vec<u8>) {
    match v {
        -107..=107 => out.push((v + 139) as u8),
        108..=1131 => out.extend([((v - 108) / 256 + 247) as u8, ((v - 108) % 256) as u8]),
        -1131..=-108 => out.extend([((-v - 108) / 256 + 251) as u8, ((-v - 108) % 256) as u8]),
        _ => {
            out.push(255);
            out.extend(v.to_be_bytes());
        }
    }
}

/// Charstring desde texto: numeros y nombres de operador.
fn cs(src: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for w in src.split_whitespace() {
        let op: &[u8] = match w {
            "vmoveto" => &[4],
            "rlineto" => &[5],
            "hlineto" => &[6],
            "vlineto" => &[7],
            "closepath" => &[9],
            "callsubr" => &[10],
            "return" => &[11],
            "hsbw" => &[13],
            "endchar" => &[14],
            "rmoveto" => &[21],
            "hmoveto" => &[22],
            "seac" => &[12, 6],
            "div" => &[12, 12],
            "callothersubr" => &[12, 16],
            "pop" => &[12, 17],
            "setcurrentpoint" => &[12, 33],
            n => {
                num(n.parse().unwrap(), &mut out);
                continue;
            }
        };
        out.extend(op);
    }
    out
}

fn encrypt(plain: &[u8], mut r: u16) -> Vec<u8> {
    let mut all = vec![b'x'; 4];
    all.extend_from_slice(plain);
    all.iter()
        .map(|&p| {
            let c = p ^ (r >> 8) as u8;
            r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
            c
        })
        .collect()
}

/// Programa Type1 con esos glifos y subrutinas; la codificacion propia da `A` a `square`.
fn type1(glyphs: &[(&str, &str)], subrs: &[&str]) -> Vec<u8> {
    let mut private = b"dup /Private 8 dict dup begin\n/RD {string currentfile exch readstring pop} executeonly def\n/lenIV 4 def\n".to_vec();
    private.extend(format!("/Subrs {} array\n", subrs.len()).bytes());
    for (i, s) in subrs.iter().enumerate() {
        let c = encrypt(&cs(s), 4330);
        private.extend(format!("dup {i} {} RD ", c.len()).bytes());
        private.extend(c);
        private.extend(b" NP\n");
    }
    private.extend(format!("ND\n2 index /CharStrings {} dict dup begin\n", glyphs.len()).bytes());
    for (name, s) in glyphs {
        let c = encrypt(&cs(s), 4330);
        private.extend(format!("/{name} {} -| ", c.len()).bytes());
        private.extend(c);
        private.extend(b" |-\n");
    }
    private.extend(b"end\nend\n");
    let mut out = b"%!PS-AdobeFont-1.0\n12 dict begin\n/FontMatrix [0.001 0 0 0.001 0 0] readonly def\n\
        /Encoding 256 array\n0 1 255 {1 index exch /.notdef put} for\ndup 65 /square put\nreadonly def\ncurrentdict end\ncurrentfile eexec\n"
        .to_vec();
    out.extend(encrypt(&private, 55665));
    out.extend(b"\n0000000000000000\ncleartomark\n");
    out
}

const SQUARE: &str = "0 600 hsbw 0 0 rmoveto 500 hlineto 700 vlineto -500 hlineto closepath endchar";

fn t1_page(text: &str, program: &[u8], widths: &str) -> Pixels {
    let font = format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /T /FontDescriptor 12 0 R /Encoding << /Differences [66 /other /flexed /accented /sub /broken] >> {widths} >>"
    );
    page(
        &format!("BT /F 50 Tf 10 10 Td ({text}) Tj ET"),
        &[(10, &font), (12, "<< /Type /FontDescriptor /FontName /T /Flags 4 /FontFile 13 0 R >>")],
        &[(13, "", program)],
    )
}

#[test]
fn type1_own_encoding_differences_and_widths_from_hsbw() {
    // El triangulo empieza en su margen izquierdo (100) y mide lo que dice `div`.
    let tri = "100 1000 2 div hsbw 0 0 rmoveto 400 hlineto -200 700 rlineto closepath endchar";
    let p = t1_page("AB", &type1(&[(".notdef", "0 0 hsbw endchar"), ("square", SQUARE), ("other", tri)], &[]), "");
    black(&p, 22, 70);
    black(&p, 12, 57);
    // La anchura de `square` (600) pone el segundo en x = 40; su margen, en 45.
    white(&p, 42, 85);
    black(&p, 55, 85);
    white(&p, 47, 57);
}

#[test]
fn type1_flex_and_subroutines() {
    // Un lado inferior con flex (dos curvas rectas), escrito como lo hacen las herramientas: las
    // subrutinas 0 a 2 llaman a OtherSubrs y la 3 lleva un lado.
    let flexed = "0 600 hsbw 0 0 rmoveto 1 callsubr \
        250 0 rmoveto 2 callsubr -150 0 rmoveto 2 callsubr 50 0 rmoveto 2 callsubr 100 0 rmoveto 2 callsubr \
        100 0 rmoveto 2 callsubr 50 0 rmoveto 2 callsubr 100 0 rmoveto 2 callsubr 50 500 0 0 callsubr \
        3 1 3 callothersubr pop callsubr -500 hlineto closepath endchar";
    let subrs = ["3 0 callothersubr pop pop setcurrentpoint return", "0 1 callothersubr return", "0 2 callothersubr return", "700 vlineto return"];
    let p = t1_page("C", &type1(&[("square", SQUARE), ("flexed", flexed)], &subrs), "");
    black(&p, 22, 70);
    black(&p, 33, 88);
    black(&p, 12, 57);
    white(&p, 45, 70);
}

#[test]
fn type1_seac() {
    let glyphs = [
        ("square", SQUARE),
        ("A", "0 600 hsbw 0 0 rmoveto 300 hlineto 300 vlineto -300 hlineto closepath endchar"),
        ("acute", "50 300 hsbw 0 0 rmoveto 200 hlineto 200 vlineto -200 hlineto closepath endchar"),
        // asb 50, el acento en (400, 600): su contorno queda en x 400..600.
        ("accented", "0 600 hsbw 50 400 600 65 194 seac"),
    ];
    let p = t1_page("D", &type1(&glyphs, &[]), "");
    black(&p, 15, 85);
    black(&p, 35, 55);
    white(&p, 35, 70);
    white(&p, 15, 55);
}

#[test]
fn type1_hostile_programs_are_bounded() {
    // Una subrutina que se llama a si misma, otra que se llama muchas veces (crece sin fin), un
    // `seac` de si mismo y una pila imposible: no se pintan y no detienen la pagina.
    let many = "1 callsubr ".repeat(200);
    let glyphs = [
        ("square", SQUARE),
        ("other", "0 600 hsbw 0 callsubr endchar"),
        ("flexed", "0 600 hsbw 2 callsubr endchar"),
        ("accented", "0 600 hsbw 0 0 0 39 39 seac"),
        ("quoteright", "0 600 hsbw 0 0 0 39 39 seac"),
        ("sub", "1 2 99999 3 callothersubr endchar"),
    ];
    let p = t1_page(&"BCDEF".repeat(400), &type1(&glyphs, &["0 callsubr", "return", &many.replace('1', "3"), &many]), "");
    assert_eq!(p.ink(0, 0, 100, 100), 0);
}

#[test]
fn hostile_composite_fonts_do_not_panic() {
    let ttf = fonts::truetype();
    for (cid, cmap) in [
        ("/W [0 2000000000 500 7 [1 2 3] 5] /W2 [0 [1]] /DW2 [1]", &b"1 begincidrange <00> <FFFFFFFF> 65535 endcidrange"[..]),
        ("/CIDToGIDMap 13 0 R /W [1 2]", b"1 begincodespacerange <00000000> <FFFFFFFF> endcodespacerange"),
        ("", b""),
    ] {
        let cid = format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /T /FontDescriptor 12 0 R {cid} >>");
        page(
            "BT /F 50 Tf 10 10 Td <FFFFFFFFFF> Tj (a) Tj ET",
            &[
                (10, "<< /Type /Font /Subtype /Type0 /BaseFont /T /Encoding 14 0 R /DescendantFonts [11 0 R] >>"),
                (11, &cid),
                (12, "<< /Type /FontDescriptor /FontName /T /Flags 4 /FontFile2 13 0 R >>"),
            ],
            &[(13, "", &ttf), (14, "", cmap)],
        );
    }
}
