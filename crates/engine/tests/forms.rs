//! Formularios nativos: edicion, casillas, listas, validacion y envio.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;
use sillar_gfx::Color;

const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, meta: false };
const SHIFT: Modifiers = Modifiers { ctrl: false, shift: true, alt: false, meta: false };

#[test]
fn typing_editing_and_undo() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><input id=i value='hola' maxlength=12><p>x</p>");
    t.click_on("i");
    assert_eq!(t.host.text_input.last(), Some(&true));
    t.key(Key::End).text(" mundo").text("\u{8}");
    assert_eq!(t.value("i"), "hola mundo");
    t.text(" y mucho mas");
    assert_eq!(t.value("i"), "hola mundo y", "maxlength");
    t.key(Key::Backspace).key_with(Key::Backspace, CTRL);
    assert_eq!(t.value("i"), "hola ");
    t.key(Key::Home).key_with(Key::Right, SHIFT).key_with(Key::Right, SHIFT).text("HO");
    assert_eq!(t.value("i"), "HOla ");
    t.page.edit(&mut t.host, EditCommand::Undo, 1, None);
    assert_eq!(t.value("i"), "hola ");
    t.page.edit(&mut t.host, EditCommand::Redo, 2, None);
    assert_eq!(t.value("i"), "HOla ");
    t.page.edit(&mut t.host, EditCommand::SelectAll, 3, None);
    t.page.edit(&mut t.host, EditCommand::Cut, 4, None);
    assert_eq!((t.value("i").as_str(), t.host.clipboard.last().map(String::as_str)), ("", Some("HOla ")));
    let pasted = Clipboard { text: Some("pega\ndo".into()), ..Clipboard::default() };
    t.page.edit(&mut t.host, EditCommand::Paste, 5, Some(&pasted));
    assert_eq!(t.value("i"), "pega do");
    // Al salir del campo, el anfitrion deja de ofrecer el IME.
    t.click(700, 500);
    assert_eq!(t.host.text_input.last(), Some(&false));
    t.text("no va a ningun sitio");
    assert_eq!(t.value("i"), "pega do");
}

#[test]
fn ime_composition() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><input id=i>");
    t.click_on("i");
    t.input(InputEvent::ImePreedit { text: "ni".into(), cursor: Some(2) });
    t.input(InputEvent::ImePreedit { text: "に".into(), cursor: None });
    assert_eq!(t.value("i"), "に");
    t.input(InputEvent::ImeCommit("日".into()));
    t.input(InputEvent::ImeEnd);
    assert_eq!(t.value("i"), "日");
    t.input(InputEvent::ImePreedit { text: "x".into(), cursor: None });
    t.input(InputEvent::ImeEnd);
    assert_eq!(t.value("i"), "日");
}

#[test]
fn textarea_lines_and_password() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><textarea id=a rows=3 cols=20>uno\ndos</textarea><input id=p type=password value=secreto>");
    t.click_on("a");
    t.page.edit(&mut t.host, EditCommand::SelectAll, 1, None);
    t.key(Key::Right).key(Key::Enter).text("tres").key(Key::Up).key(Key::Home).text(">");
    assert_eq!(t.value("a"), "uno\n>dos\ntres");
    // Una contrasena no se copia ni aparece en el menu contextual.
    t.click_on("p");
    t.page.edit(&mut t.host, EditCommand::SelectAll, 2, None);
    t.page.edit(&mut t.host, EditCommand::Copy, 3, None);
    assert!(t.host.clipboard.is_empty());
    let list = t.paint();
    assert!(glyph_runs(&list) >= 4);
}

#[test]
fn checkboxes_radios_labels_and_checked_styles() {
    let mut t = Test::new();
    t.load(
        "<!DOCTYPE html><style>:checked+span{color:red}</style>
         <label id=l><input id=c type=checkbox><span id=cs>casilla</span></label>
         <input id=r1 type=radio name=g checked><span id=s1>a</span><input id=r2 type=radio name=g><span id=s2>b</span>
         <label id=l2 for=r1>etiqueta de a</label><input id=d type=checkbox disabled>",
    );
    assert_eq!(t.style("cs", "color"), "rgb(0, 0, 0)");
    t.click_on("cs");
    assert_eq!(t.style("cs", "color"), "rgb(255, 0, 0)");
    t.click_on("c");
    assert_eq!(t.style("cs", "color"), "rgb(0, 0, 0)");
    t.click_on("r2");
    assert_eq!((t.style("s1", "color").as_str(), t.style("s2", "color").as_str()), ("rgb(0, 0, 0)", "rgb(255, 0, 0)"));
    t.click_on("l2");
    assert_eq!(t.style("s1", "color"), "rgb(255, 0, 0)");
    // Con el teclado: espacio marca y las flechas recorren el grupo.
    t.click_on("c").key(Key::Space);
    assert_eq!(t.style("cs", "color"), "rgb(0, 0, 0)");
    t.click_on("r1").key(Key::Right);
    assert_eq!(t.style("s2", "color"), "rgb(255, 0, 0)");
    t.click_on("d");
    assert!(t.host.navigations.is_empty());
}

#[test]
fn select_popup_and_keyboard() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><body style='margin:0'><form action=/s><select id=s name=s><option value=1>uno<option value=2>dos<option value=3 disabled>tres<option value=4>cuatro</select><button id=b>ir</button></form>");
    let before = t.paint().items.len();
    t.click_on("s");
    assert!(t.paint().items.len() > before + 4, "la lista se dibuja");
    let r = t.rect("s");
    // Segunda fila de la lista desplegada bajo el control.
    let row = (r[1] + r[3] + 1.0 + 28.0) as i32;
    t.move_to(10, row).click(10, row);
    assert_eq!(t.paint().items.len(), before);
    t.click_on("b");
    assert_eq!(t.host.navigations.last().unwrap().url, "https://example.test/s?s=2");
    // Las flechas saltan la opcion desactivada.
    t.click_on("s").key(Key::Escape).key(Key::Down);
    t.click_on("b");
    assert_eq!(t.host.navigations.last().unwrap().url, "https://example.test/s?s=4");
}

#[test]
fn the_list_of_a_select_follows_its_color_scheme() {
    let (light, dark, chosen) = (sillar_gfx::Color::rgb(25, 103, 210), sillar_gfx::Color::rgb(153, 200, 255), sillar_gfx::Color::rgb(59, 59, 59));
    for (scheme, fill, other) in [("light", light, chosen), ("dark", chosen, light)] {
        let mut t = Test::new();
        // El documento en claro: manda el `color-scheme` del campo.
        t.load(&format!("<!DOCTYPE html><body style='margin:0'><select style='color-scheme:{scheme}' id=s><option>uno<option>dos</select>"));
        t.click_on("s");
        let list = t.paint();
        assert!(has_fill(&list, fill) && !has_fill(&list, other), "{scheme}");
        assert_eq!(has_fill(&list, dark), scheme == "dark", "la fila elegida en {scheme}");
    }
}

#[test]
fn submission_get_post_and_implicit() {
    let mut t = Test::new();
    t.load(
        "<!DOCTYPE html><form id=f action='/buscar?viejo=1'><input id=q name=q value='a b'><input type=hidden name=h value='x&y'></form>
         <form method=post action=/post enctype=multipart/form-data target=_blank><input name=n value=v><input id=p type=submit name=go value=Enviar formnovalidate></form>
         <form method=post action=/url><textarea name=t>l1\nl2</textarea><button id=u name=b value=1>ok</button></form>",
    );
    // Intro en el unico campo de texto envia el formulario.
    t.click_on("q").key(Key::Enter);
    let n = t.host.navigations.last().unwrap();
    assert_eq!(
        (n.url.as_str(), n.method, n.body.is_none(), n.disposition),
        ("https://example.test/buscar?q=a+b&h=x%26y", "GET", true, Disposition::CurrentTab)
    );
    t.click_on("p");
    let n = t.host.navigations.last().unwrap();
    let body = String::from_utf8(n.body.clone().unwrap()).unwrap();
    let ct = n.content_type.clone().unwrap();
    let boundary = ct.strip_prefix("multipart/form-data; boundary=").unwrap();
    assert!(boundary.len() > 30 && body.ends_with(&format!("--{boundary}--\r\n")));
    assert!(body.contains("name=\"n\"\r\n\r\nv\r\n") && body.contains("name=\"go\"\r\n\r\nEnviar\r\n"));
    assert_eq!((n.method, n.disposition, n.url.as_str()), ("POST", Disposition::ForegroundTab, "https://example.test/post"));
    t.click_on("u");
    let n = t.host.navigations.last().unwrap();
    assert_eq!(n.body.as_deref(), Some(&b"t=l1%0D%0Al2&b=1"[..]));
    assert_eq!(n.content_type.as_deref(), Some("application/x-www-form-urlencoded"));
}

#[test]
fn validation_blocks_submission_and_styles_follow() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><style>:invalid{color:red} input:valid{color:green}</style><form action=/ok><input id=a name=a required><input id=e name=e type=email value=mal><button id=b>ir</button></form>");
    assert_eq!(t.style("a", "color"), "rgb(255, 0, 0)");
    let before = t.paint().items.len();
    t.click_on("b");
    assert!(t.host.navigations.is_empty());
    // El primer campo invalido recibe el foco y un aviso.
    assert!(t.paint().items.len() > before);
    t.text("algo");
    assert_eq!(t.style("a", "color"), "rgb(0, 128, 0)");
    t.click_on("b");
    assert!(t.host.navigations.is_empty());
    t.text("a@b.es");
    t.page.edit(&mut t.host, EditCommand::SelectAll, 1, None);
    t.text("a@b.es");
    t.click_on("b");
    assert_eq!(t.host.navigations.last().unwrap().url, "https://example.test/ok?a=algo&e=a%40b.es");
}

#[test]
fn reset_and_details() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><form><input id=i value=uno><input id=c type=checkbox checked><input id=r type=reset></form><details id=d><summary id=s>mas</summary><p id=p>oculto</p></details>");
    t.click_on("i").text("X").click_on("c");
    assert_eq!(t.value("i"), "unoX");
    t.click_on("r");
    assert_eq!(t.value("i"), "uno");
    assert!(t.page.node_rect(t.id("p")).is_none());
    t.click_on("s");
    assert!(t.rect("p")[3] > 0.0);
    t.key(Key::Enter);
    assert!(t.page.node_rect(t.id("p")).is_none());
}

/// Como Chrome: en una cuadricula los campos ocupan su celda (no su tamano propio, que se
/// saldria de ella); una imagen lo conserva.
#[test]
fn fields_fill_their_grid_area() {
    let mut t = Test::new();
    t.load(
        "<!DOCTYPE html><style>body{margin:0}.g{display:grid;width:300px;grid-template-rows:100px}input{min-width:50px}</style>\
         <div class=g><input id=a></div><div class=g><select id=b><option>x</option></select></div>\
         <div class=g><textarea id=c></textarea></div><div class=g><input id=d type=number></div>\
         <div class=g><input id=e type=image width=20 height=20></div><div class=g><input id=f style='justify-self:start'></div>\
         <div style='display:grid;width:264px;grid-template-columns:1fr 1fr;gap:4px'><input id=g><input id=h type=number></div>",
    );
    let size = |t: &mut Test, id: &str| (t.rect(id)[2], t.rect(id)[3]);
    for id in ["a", "b", "c", "d"] {
        assert_eq!(size(&mut t, id), (300.0, 100.0), "{id}");
    }
    assert_eq!(size(&mut t, "e"), (50.0, 20.0), "con su min-width");
    assert!(t.rect("f")[2] < 300.0, "con justify-self: start, su tamano");
    assert_eq!((size(&mut t, "g").0, size(&mut t, "h").0, t.rect("h")[0]), (130.0, 130.0, 134.0));
}

/// Como Chrome: el ancho propio de `meter` es la mitad que el de `progress`.
#[test]
fn meter_and_progress_natural_sizes() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><style>body{font-size:16px}meter,progress{font-size:20px}</style><meter id=m></meter><progress id=p></progress>");
    let (m, p) = (t.rect("m"), t.rect("p"));
    assert_eq!(([m[2], m[3]], [p[2], p[3]]), ([100.0, 20.0], [200.0, 20.0]));
}

/// Como Chrome: la casilla y el boton de radio sin aspecto nativo son cajas corrientes, con sus
/// `::before` y `::after`, apoyadas en la linea por su borde de abajo, y sin contenido no miden
/// nada.
#[test]
fn unstyled_toggles_have_pseudo_elements() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body{margin:0;font:16px/20px Arial}div{height:50px}\
         .n{appearance:none;border:1px solid #000;width:44px;height:24px;margin:0;position:relative}\
         .n::before{content:'';position:absolute;left:22px;top:2px;width:20px;height:20px;background:#0a0}\
         .r::before{display:none}.r::after{content:'';display:block;width:10px;height:10px;background:#00c}</style>\
         <div>a <input type=checkbox id=c class=n> b</div><div>a <input type=radio id=r class='n r'> b</div>\
         <div>a <input type=checkbox id=e style='appearance:none;width:auto;height:auto;margin:0;border:1px solid'> b</div>\
         <div>a <input type=checkbox id=k> b</div>",
    );
    assert_eq!(t.rect("c")[1..], [0.0, 44.0, 24.0]);
    assert_eq!(t.rect("r")[1..], [50.0, 44.0, 24.0]);
    assert_eq!(t.rect("e")[2..], [2.0, 2.0]);
    assert_eq!(t.rect("k")[2..], [13.0, 13.0]);
    let list = t.paint();
    assert_eq!(fills(&list, Color::rgb(0, 170, 0)).len(), 1, "el ::before de la casilla");
    assert_eq!(fills(&list, Color::rgb(0, 0, 204)).len(), 1, "el ::after del boton de radio");
    // Marcada o no, sigue igual de viva.
    t.click_on("c");
    assert_eq!(t.js("c.checked"), "true");
    assert_eq!(fills(&t.paint(), Color::rgb(0, 170, 0)).len(), 1);
}

/// Como Chrome: un desplegable sin aspecto nativo no lleva flecha ni su hueco.
#[test]
fn unstyled_select_has_no_arrow() {
    let mut t = Test::new();
    t.load(
        "<!DOCTYPE html><style>body{margin:0}select{display:block;margin:0}.n{appearance:none}\
         .p{padding:6px 20px 6px 8px;border:1px solid #000}.h{line-height:30px}</style>\
         <select id=a><option>uno<option>el segundo</select><select id=n class=n><option>uno<option>el segundo</select>\
         <select id=p class='p'><option>uno<option>el segundo</select><select id=q class='n p'><option>uno<option>el segundo</select>\
         <select id=h class=h><option>uno<option>el segundo</select><select id=i class='n h'><option>uno<option>el segundo</select>\
         <select id=w class='n p' style='width:240px;background:#fff'><option>uno</select>",
    );
    let size = |t: &mut Test, id: &str| (t.rect(id)[2], t.rect(id)[3]);
    let (aw, ah) = size(&mut t, "a");
    assert_eq!(size(&mut t, "n"), (aw - 20.0, ah - 2.0));
    assert_eq!(size(&mut t, "p"), (aw + 28.0, ah + 12.0));
    assert_eq!(size(&mut t, "q"), (aw + 8.0, ah + 10.0));
    // La altura de linea solo manda sin aspecto nativo.
    assert_eq!((size(&mut t, "h").1, size(&mut t, "i").1), (ah, 32.0));
    let [x, y, w, h] = t.rect("w");
    let px = raster(&t.paint(), 300, (y + h) as u32);
    let ink = (y as u32 + 2..(y + h) as u32 - 2)
        .flat_map(|y| ((x + w) as u32 - 30..(x + w) as u32 - 2).map(move |x| (x, y)))
        .filter(|&(x, y)| pixel(&px, 300, x, y) != (255, 255, 255))
        .count();
    assert_eq!(ink, 0, "no hay flecha");
}

/// Como Chrome: los campos de texto miden su contenido con `width`, y el de busqueda (y todos en
/// modo quirks) su caja de borde.
#[test]
fn text_fields_are_content_boxes() {
    let body = "<style>body{margin:0}input,textarea{display:block;width:200px;padding:10px}</style>\
                <input id=a><input id=t type=text><input id=e type=email><input id=p type=password><input id=n type=number>\
                <input id=s type=search><textarea id=m></textarea><input id=b type=submit><input id=c type=checkbox>";
    // El area de texto lleva 1 px de borde y los campos 2.
    for (doctype, field, area) in [("<!DOCTYPE html>", 224.0, 222.0), ("", 200.0, 200.0)] {
        let mut t = Test::new();
        t.load(&format!("{doctype}{body}"));
        assert_eq!(t.rect("m")[2], area, "{doctype}");
        for id in ["a", "t", "e", "p", "n"] {
            assert_eq!(t.rect(id)[2], field, "{id} {doctype}");
        }
        for id in ["s", "b", "c"] {
            assert_eq!(t.rect(id)[2], 200.0, "{id} {doctype}");
        }
    }
}

/// Como Chrome: cerrado, un `<details>` tampoco muestra el texto suelto.
#[test]
fn closed_details_hide_bare_text() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0;font:16px/20px Arial'>\
         <details id=a><summary>s</summary>texto</details><details id=b>antes<summary>s</summary>y <b>despues</b></details>",
    );
    assert_eq!((t.rect("a")[3], t.rect("b")[3]), (20.0, 20.0));
    assert_eq!(t.js("a.innerText + '|' + b.innerText + '|' + a.textContent"), "s|s|stexto");
    // Abrir y volver a cerrar los muestra y los oculta.
    t.js("a.open = true");
    assert_eq!(t.rect("a")[3], 40.0);
    t.js("a.open = false");
    assert_eq!(t.rect("a")[3], 20.0);
}

/// Como Chrome: un campo de texto mide veinte veces lo que avanza la `x` de su letra (redondeado en
/// las fuentes con anchos por pixel) mas lo que le saca su caracter mas ancho; el area de texto
/// lleva un borde de 1 px.
#[test]
fn text_field_default_sizes() {
    let mut t = Test::new();
    t.load(
        "<!DOCTYPE html><style>input{padding:0;border:0;display:block}</style>\
         <input id=a style='font:10px Arial'><input id=b style='font:16px Arial'><input id=c style='font:32px Arial'>\
         <input id=d><textarea id=m></textarea>",
    );
    let widths: Vec<f32> = ["a", "b", "c"].iter().map(|id| t.rect(id)[2]).collect();
    // Fuera de Windows `Arial` es Liberation Sans, con la caja mas estrecha, y `monospace` avanza
    // 0.6 em (Consolas, 0.55).
    let (arial, input, area) = if cfg!(windows) { ([122.0, 195.0, 389.0], 169.0, 168.0) } else { ([113.0, 182.0, 363.0], 152.0, 182.0) };
    assert_eq!(widths, arial);
    assert_eq!((t.rect("d")[2], &t.rect("m")[2..]), (input, &[area, 36.0][..]));
    // El texto de al lado queda a la altura del borde de abajo del area.
    t.load("<!DOCTYPE html><body style='margin:0;font:16px/20px Arial'><span id=l>x</span><textarea></textarea>");
    assert!(t.rect("l")[1] > 18.0, "{:?}", t.rect("l"));
}

/// Como Chrome: un boton `<input>` sin texto conserva su linea, y sin `value` los de envio y
/// restablecimiento ponen el suyo en el idioma del navegador.
#[test]
fn input_button_labels() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><input type=button id=a><input type=submit id=b><input type=reset id=c><input type=submit value='' id=d>");
    // Como los da Chrome, en pixeles enteros.
    let size = |t: &mut Test, id: &str| (t.rect(id)[2].round(), t.rect(id)[3]);
    assert_eq!([size(&mut t, "a"), size(&mut t, "d")], [(16.0, 21.0); 2]);
    assert_eq!([size(&mut t, "b"), size(&mut t, "c")], [(54.0, 21.0), (87.0, 21.0)], "Enviar y Restablecer");
}

/// Como Chrome: un `<details>` sin `<summary>` lleva el del navegador, que lo abre y lo cierra, y el
/// de la pagina va arriba aunque no sea su primer hijo.
#[test]
fn details_summary_is_always_there_and_first() {
    for scripted in [false, true] {
        let mut t = if scripted { Test::scripted() } else { Test::new() };
        t.load(
            "<!DOCTYPE html><body style='margin:0;font:16px/20px Arial'><details id=a>solo texto</details>\
             <details id=b open>antes<summary id=s>s</summary>despues</details>",
        );
        assert_eq!((t.rect("a")[3], t.rect("s")[1], t.rect("b")[3]), (20.0, 20.0, 40.0), "{scripted}");
        t.click(20, 10);
        assert_eq!(t.rect("a")[3], 40.0, "se abre: {scripted}");
        // El texto ya a la vista no es el `<summary>`: no cierra.
        t.click(20, 30);
        assert_eq!(t.rect("a")[3], 40.0, "{scripted}");
        t.click(20, 10);
        assert_eq!(t.rect("a")[3], 20.0, "se cierra: {scripted}");
    }
}

/// Sin scripts tambien: un formulario GET sin campos navega a la URL con `?`, como Chrome 159.
#[test]
fn a_get_form_without_fields_keeps_the_question_mark() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><body style='margin:0'><form action='/destino?a=1'><button id=b>ir</button></form>");
    t.click_on("b");
    assert_eq!(t.host.navigations.last().unwrap().url, "https://example.test/destino?");
}

/// El `<summary>` del navegador se alcanza con Tab (o con un clic) y se abre y cierra con Intro y
/// Espacio.
#[test]
fn default_summary_works_with_the_keyboard() {
    for scripted in [false, true] {
        let mut t = if scripted { Test::scripted() } else { Test::new() };
        t.load(
            "<!DOCTYPE html><body style='margin:0;font:16px/20px Arial'><a href=#x>x</a>\
             <details id=a style='margin-top:10px'>texto<br>mas</details><a href=#y id=y>y</a>",
        );
        let h = |t: &mut Test| t.rect("a")[3];
        t.key(Key::Tab).key(Key::Tab).key(Key::Enter);
        assert_eq!(h(&mut t), 60.0, "Intro abre: {scripted}");
        t.key(Key::Space);
        assert_eq!(h(&mut t), 20.0, "Espacio cierra: {scripted}");
        // El contenido no se enfoca: detras del `<summary>` va el enlace, y antes de este, el.
        t.key(Key::Enter).key(Key::Tab).key_with(Key::Tab, SHIFT).key(Key::Enter);
        assert_eq!(h(&mut t), 20.0, "{scripted}");
        // Un clic lo enfoca; uno en el contenido, no.
        t.click(20, 40);
        t.key(Key::Enter);
        assert_eq!(h(&mut t), 20.0, "{scripted}");
        t.key(Key::Enter).click(20, 75);
        t.key(Key::Enter);
        assert_eq!(h(&mut t), 60.0, "{scripted}");
    }
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><details id=a>texto</details><script>\
         a.onclick = e => { console.log(e.target.id, document.activeElement.id); e.preventDefault(); };</script>",
    );
    t.key(Key::Tab).key(Key::Enter);
    assert_eq!(t.js("a.open"), "false");
    assert_eq!(t.logs(), ["a a"]);
}

/// Los campos de fecha y hora se editan por partes, como se escriben en el idioma del usuario.
#[test]
fn dates_and_times_are_typed_part_by_part() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><form><input type=date id=d name=d><br><input type=time id=h><br>
        <input type=datetime-local id=dt><br><input type=month id=m><br><input type=week id=w><br><input type=time step=1 id=s><br>
        <input type=date id=r value=2024-03-05 readonly><br><input id=after></form>",
    );
    t.js("window.log = []; for (const e of ['input', 'change']) d.addEventListener(e, () => log.push(e + ' ' + d.value)); 0");
    let size = "[d, h, dt, m, w, s].map(e => e.offsetWidth + 'x' + e.offsetHeight).join(' ')";
    // Como los de Chrome. Las partes van en `monospace`: fuera de Windows cada letra mide 8 px y no 7.33.
    let sizes = if cfg!(windows) { "116x21 74x24 164x21 173x21 151x21 98x24" } else { "123x21 77x24 175x21 185x21 161x21 103x24" };
    assert_eq!(t.js(size), sizes);
    // Un clic al principio elige la primera parte; las cifras pasan solas a la siguiente.
    let [x, y, _, height] = t.rect("d");
    t.click(x as i32 + 6, (y + height / 2.0) as i32);
    t.text("0").text("5").text("0").text("3").text("202");
    assert_eq!(t.value("d"), "0202-03-05");
    t.text("4");
    assert_eq!(t.value("d"), "2024-03-05");
    assert_eq!(t.js("d.value"), "2024-03-05");
    assert_eq!(t.js("log.slice(-2).join()"), "input 2024-03-05,change 2024-03-05");
    // Las flechas cambian la parte elegida (el año) y pasan a otra.
    t.key(Key::Up);
    assert_eq!(t.js("d.value"), "2025-03-05");
    t.key(Key::Left).key(Key::Left).key(Key::Down);
    assert_eq!(t.js("d.value"), "2025-03-04");
    // Borrar una parte deja el campo sin valor, y escribirla lo devuelve.
    t.key(Key::Backspace);
    assert_eq!(t.js("d.value + '|' + log.at(-1)"), "|change ");
    t.text("9");
    assert_eq!(t.js("d.value"), "2025-03-09");
    // Lo que pone un script es lo que se sigue editando.
    t.js("d.value = '1999-12-31'; 0");
    t.settle();
    t.key(Key::Up);
    assert_eq!(t.js("d.value"), "1999-01-31");
    // El tabulador recorre las partes antes de salir del campo, y entra por la primera.
    t.key(Key::Tab);
    assert_eq!(t.js("document.activeElement.id"), "d");
    t.key(Key::Tab);
    assert_eq!(t.js("document.activeElement.id"), "h");
    t.text("1").text("4").text("0").text("7");
    assert_eq!(t.js("h.value"), "14:07");
    // Uno de solo lectura no cambia.
    t.js("r.focus(); 0");
    t.key(Key::Up).text("7");
    assert_eq!(t.js("r.value"), "2024-03-05");
}

/// Un campo de fecha a medias no vale: lo dice `validity` y no deja enviar el formulario.
#[test]
fn a_half_written_date_is_bad_input() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><style>input:invalid { width: 200px }</style><form id=f><input type=date id=d name=d><br>
        <input type=date id=r name=r min=2024-03-01 max=2024-03-16><br><input id=after></form>",
    );
    t.js("window.log = []; for (const e of ['input', 'change']) d.addEventListener(e, () => log.push(e + ' ' + d.validity.badInput));
          f.addEventListener('submit', e => { e.preventDefault(); log.push('submit'); });
          d.addEventListener('invalid', () => log.push('invalid')); 0");
    let state = "[d.value, d.validity.badInput, d.validity.valid, d.offsetWidth].join()";
    t.js("d.focus(); 0");
    // Un cero solo aun no es nada; al salir de la parte es el primer dia.
    t.text("0");
    let width = if cfg!(windows) { 116 } else { 123 };
    assert_eq!(t.js(state), format!(",false,true,{width}"));
    t.key(Key::Right);
    assert_eq!(t.js(state), ",true,false,205");
    assert_eq!(t.js("d.validationMessage.length > 20"), "true");
    t.js("f.requestSubmit(); 0");
    assert_eq!(t.js("log.join()"), "invalid");
    // Con las tres partes hay valor; al borrar una, `input` y `change` con el campo a medias.
    t.js("log.length = 0; 0");
    t.text("3").text("2024");
    assert_eq!(t.js(state), format!("2024-03-01,false,true,{width}"));
    t.js("log.length = 0; 0");
    t.key(Key::Backspace);
    assert_eq!(t.js("log.join()"), "input true,change true");
    // Lo que pone un script borra lo que habia a medias, aunque ponga lo mismo.
    t.js("d.value = ''; 0");
    t.settle();
    assert_eq!(t.js(state), format!(",false,true,{width}"));
    t.text("5");
    assert_eq!(t.js(state), ",true,false,205");
    t.js("f.reset(); 0");
    t.settle();
    assert_eq!(t.js(state), format!(",false,true,{width}"));

    // Las flechas no salen de `min` y `max`; lo tecleado si, y entonces no vale.
    t.js("r.value = '2024-03-15'; r.focus(); 0");
    t.settle();
    t.key(Key::Up);
    assert_eq!(t.js("r.value"), "2024-03-16");
    t.key(Key::Up);
    assert_eq!(t.js("r.value"), "2024-03-01");
    t.text("20");
    assert_eq!(t.js("[r.value, r.validity.rangeOverflow, r.matches(':out-of-range')].join()"), "2024-03-20,true,true");
    assert_eq!(t.js("r.validationMessage.includes('16')"), "true");
    t.js("r.stepDown(); 0");
    assert_eq!(t.js("[r.value, r.matches(':in-range')].join()"), "2024-03-16,true");
}

/// Sin scripts, el formulario tampoco se envia con una fecha a medias o fuera de sus limites.
#[test]
fn a_form_with_a_bad_date_is_not_sent() {
    let page = "<!DOCTYPE html><body style='margin:0'><form action='/ok'><input type=date id=d name=d max=2024-03-16></form>";
    for (keys, sent) in [("0503", false), ("20032024", false), ("05032024", true)] {
        let mut t = Test::new();
        t.load(page);
        t.key(Key::Tab);
        t.text(keys);
        t.key(Key::Enter);
        assert_eq!(!t.host.navigations.is_empty(), sent, "{keys}");
    }
}

const ALT: Modifiers = Modifiers { ctrl: false, shift: false, alt: true, meta: false };

/// Una pagina con un campo de fecha arriba a la izquierda, que anota en `log` sus `input` y
/// `change` y en `seen` todo lo que la pagina ve del teclado y del raton.
fn picking() -> Test {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><input type=date id=d value=2024-03-15><br>
         <input type=time id=h value=10:00><input id=after><p id=under style='height:300px;margin:0'>debajo</p>",
    );
    t.js("window.log = []; window.seen = [];
          for (const e of ['input', 'change']) for (const f of [d, h]) f.addEventListener(e, () => log.push(e + ' ' + f.value));
          for (const e of ['keydown', 'keypress', 'keyup', 'pointerdown', 'pointerup', 'pointermove', 'pointerover', 'mousedown',
                           'mouseup', 'mousemove', 'mouseover', 'click', 'dblclick', 'auxclick', 'contextmenu', 'wheel'])
              addEventListener(e, ev => seen.push(ev.type), true); 0");
    t
}

/// El centro de la casilla de la fila y columna dadas del calendario de `#d`.
fn day_cell(t: &mut Test, row: i32, column: i32) -> (i32, i32) {
    let r = t.rect("d");
    (r[0] as i32 + 8 + column * 30 + 15, (r[1] + r[3]) as i32 + 8 + 28 + 20 + row * 26 + 13)
}

/// `log` y `seen`, que se vacian.
fn heard(t: &mut Test) -> (String, String) {
    let out = (t.js("log.join()"), t.js("[...new Set(seen)].join()"));
    t.js("log.length = 0; seen.length = 0; 0");
    out
}

/// El calendario se abre con Espacio y Alt+Abajo (no con Intro), se maneja con el teclado y la
/// pagina no ve las teclas: solo `input` al moverse y `change` al elegir.
#[test]
fn date_picker_with_the_keyboard() {
    let mut t = picking();
    t.js("d.focus(); 0");
    t.key(Key::Space);
    assert_eq!(heard(&mut t), (String::new(), "keydown".into()), "solo la tecla que lo abre");
    t.text(" ");
    t.key(Key::Right).key(Key::Down).key(Key::PageDown).key(Key::Home).key(Key::End).key(Key::Left).key(Key::Up);
    t.text("7");
    let (log, seen) = heard(&mut t);
    assert_eq!(log, "input 2024-03-16,input 2024-03-23,input 2024-04-23,input 2024-04-01,input 2024-04-30,input 2024-04-29,input 2024-04-22");
    assert_eq!(seen, "");
    t.key(Key::Enter);
    assert_eq!(heard(&mut t), ("change 2024-04-22".into(), String::new()));
    // Cerrado, las teclas vuelven al campo.
    t.key(Key::Up);
    assert_eq!(heard(&mut t).1, "keydown,keyup");
    assert_eq!(t.js("d.value"), "2024-04-23");

    // Escape deja el valor de antes, sin `change`.
    t.key_with(Key::Down, ALT);
    heard(&mut t);
    t.key(Key::Right).key(Key::Escape);
    assert_eq!(heard(&mut t), ("input 2024-04-24,input 2024-04-23".into(), String::new()));
    // Intro no lo abre.
    t.key(Key::Enter).key(Key::Right);
    assert_eq!(t.js("d.value"), "2024-04-23");
    heard(&mut t);
    // Espacio sobre el calendario no hace nada: sigue abierto.
    t.key(Key::Space);
    heard(&mut t);
    t.key(Key::Down).key(Key::Space).key(Key::Right).key(Key::Enter);
    assert_eq!(heard(&mut t), ("input 2024-04-30,input 2024-05-01,change 2024-05-01".into(), String::new()));

    // La hora: izquierda y derecha cambian de columna, arriba y abajo de numero.
    t.js("h.focus(); 0");
    t.key(Key::Space);
    t.key(Key::Down).key(Key::Right).key(Key::Down).key(Key::Down).key(Key::Left).key(Key::Up).key(Key::Enter);
    assert_eq!(heard(&mut t).0, "input 11:00,input 11:01,input 11:02,input 10:02,change 10:02");
}

/// Ni el raton sobre el calendario llega a la pagina, ni `elementFromPoint` lo ve.
#[test]
fn the_page_sees_nothing_of_the_picker() {
    let mut t = picking();
    let r = t.rect("d");
    let icon = ((r[0] + r[2]) as i32 - 8, (r[1] + r[3] / 2.0) as i32);
    let closed = t.paint().items.len();
    t.click(icon.0, icon.1);
    assert!(t.paint().items.len() > closed + 30, "el calendario se dibuja");
    heard(&mut t);

    let (x, y) = day_cell(&mut t, 3, 0);
    t.move_to(x, y).click_with(x, y, MouseButton::Right, Modifiers::default()).click_with(x, y, MouseButton::Middle, Modifiers::default());
    assert_eq!(t.js(&format!("document.elementFromPoint({x}, {y}).id")), "under");
    assert_eq!(t.js("under.matches(':hover')"), "false");
    assert_eq!(heard(&mut t), (String::new(), String::new()));
    // La rueda pasa de mes sin cambiar el valor: la misma casilla es ahora de abril.
    t.input(InputEvent::Wheel { x, y, dx: 0.0, dy: -1.0, precise: false, mods: Modifiers::default() });
    assert_eq!(heard(&mut t), (String::new(), String::new()));
    t.click(x, y);
    assert_eq!(heard(&mut t), ("input 2024-04-22,change 2024-04-22".into(), String::new()));
    assert!(t.paint().items.len() < closed + 10, "elegir un dia lo cierra");

    // Las flechas de la cabecera: como en Chrome, pasar de mes lleva el valor consigo.
    t.click(icon.0, icon.1);
    heard(&mut t);
    let head = (r[1] + r[3]) as i32 + 8 + 14;
    t.click(r[0] as i32 + 8 + 7 * 30 - 14, head);
    assert_eq!(heard(&mut t), ("input 2024-05-22".into(), String::new()));
    let (x, y) = day_cell(&mut t, 0, 2);
    t.click(x, y);
    assert_eq!(heard(&mut t).0, "input 2024-05-01,change 2024-05-01");

    // Un clic fuera lo cierra y no llega a la pagina.
    t.click(icon.0, icon.1);
    heard(&mut t);
    t.click(700, 500);
    assert_eq!(heard(&mut t), (String::new(), String::new()));
    assert!(t.paint().items.len() < closed + 10);
}

/// Lo que le pasa al campo con el calendario abierto: se cierra y las teclas vuelven a la pagina.
#[test]
fn the_picker_closes_with_its_field() {
    for change in [
        "d.remove()",
        "d.style.display = 'none'",
        "d.style.visibility = 'hidden'",
        "d.disabled = true",
        "d.readOnly = true",
        "d.type = 'text'",
        "d.type = 'month'",
        "h.focus()",
    ] {
        let mut t = picking();
        t.js("window.field = d; d.focus(); 0");
        t.key(Key::Space);
        t.js(&format!("{change}; 0"));
        t.settle();
        let value = t.js("field.value");
        heard(&mut t);
        t.key(Key::Right);
        assert_eq!(heard(&mut t).1, "keydown,keyup", "{change}");
        assert_eq!(t.js("field.value"), value, "{change}");
    }
    // Lo que se quita desde el propio `input`, y otro documento.
    let mut t = picking();
    t.js("d.addEventListener('input', () => d.remove()); d.focus(); 0");
    t.key(Key::Space).key(Key::Right);
    heard(&mut t);
    t.key(Key::Right);
    assert_eq!(heard(&mut t).1, "keydown,keyup");
    let mut t = picking();
    t.js("d.focus(); 0");
    t.key(Key::Space);
    t.load("<!DOCTYPE html><input id=otra><script>window.seen = []; addEventListener('keydown', e => seen.push(e.key))</script>");
    t.key(Key::Right);
    assert_eq!(t.js("seen.join()"), "ArrowRight");
}

/// `showPicker()` abre el calendario con un gesto del usuario; en un marco de otro origen que la
/// pestaña, `SecurityError`.
#[test]
fn show_picker_opens_it() {
    let page = "<!DOCTYPE html><body style='margin:0'><input type=date id=d value=2024-03-15><button id=b>abrir</button>
        <script>window.log = []; b.onclick = () => { try { d.showPicker(); log.push('abre') } catch (e) { log.push(e.name) } };
        d.oninput = () => log.push(d.value)</script>";
    let mut t = Test::scripted();
    t.load(page);
    assert_eq!(t.js("try { d.showPicker(); 'abre' } catch (e) { e.name }"), "NotAllowedError");
    t.click_on("b");
    t.key(Key::Right);
    assert_eq!(t.js("log.join()"), "abre,2024-03-16");

    for (top, said) in [("https://otra.test", "SecurityError,"), ("https://example.test", "abre,2024-03-16")] {
        let mut t = Test::scripted();
        t.page.set_frame(FrameOptions { depth: 1, origin: "https://example.test".into(), ancestor_origins: vec![top.into()], ..FrameOptions::default() });
        t.load(page);
        t.click_on("b");
        t.key(Key::Right);
        assert_eq!(t.js("log.join() + (log.length == 1 ? ',' : '')"), said);
    }
}

/// Donde no cabe no se abre, y el teclado sigue en el campo; en una esquina se queda dentro.
#[test]
fn the_picker_stays_inside_the_viewport() {
    let mut t = Test::sized(100, 50, 1.0);
    t.load("<!DOCTYPE html><body style='margin:0'><input type=date id=d value=2024-03-15><input id=after>");
    t.key(Key::Tab);
    let shown = t.paint().items.len();
    t.key(Key::Space);
    t.key_with(Key::Down, ALT);
    assert_eq!(t.paint().items.len(), shown);
    t.key(Key::Tab).key(Key::Tab).key(Key::Tab).text("x");
    assert_eq!(t.value("after"), "x");

    let mut t = Test::new();
    t.load("<!DOCTYPE html><body style='margin:0'><input type=date id=d value=2024-03-15 style='position:absolute;right:0;bottom:0'>");
    let closed = t.paint().items.len();
    t.key(Key::Tab).key(Key::Space);
    assert!(t.paint().items.len() > closed + 30);
    let r = t.rect("d");
    // Encima del campo y pegado al borde derecho: 226 x 250.
    let (x, y) = (800 - 226 + 8 + 15, r[1] as i32 - 250 + 8 + 28 + 20 + 13);
    t.click(x, y);
    assert_eq!(t.value("d"), "2024-02-26");
}

/// El selector sigue `color-scheme` del campo.
#[test]
fn the_picker_follows_the_colour_scheme() {
    for (scheme, paper) in [("light", Color::WHITE), ("dark", Color::rgb(41, 42, 45))] {
        let mut t = Test::new();
        t.load(&format!("<!DOCTYPE html><input type=week id=d style='color-scheme:{scheme}'>"));
        t.key(Key::Tab).key(Key::Space);
        let drawn = format!("{:?}", t.paint().items);
        assert!(drawn.contains(&format!("{paper:?}")), "{scheme}");
    }
}

/// `:in-range` pide un `min` o un `max` que se entienda, y lo que quedaba a medias se completa
/// tambien cuando es un script quien se lleva el foco.
#[test]
fn ranges_need_a_readable_limit_and_scripts_leave_fields() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><input type=date id=d value=2024-03-15><input type=date id=z min=zz><input type=number id=n min=1>
         <input id=x min=1><input type=date id=m max=2024-01-01 value=2023-01-01><input type=range id=r>",
    );
    let both = "[z, n, x, m, r].map(e => (e.matches(':in-range') ? 'i' : '') + (e.matches(':out-of-range') ? 'o' : '')).join()";
    assert_eq!(t.js(both), ",i,,i,i");
    t.js("n.value = '0'; m.value = '2025-01-01'; 0");
    assert_eq!(t.js(both), ",o,,o,i");

    t.js("d.focus(); 0");
    t.text("0");
    assert_eq!(t.js("d.value"), "");
    t.js("z.focus(); 0");
    t.settle();
    assert_eq!(t.js("d.value"), "2024-03-01");
}

/// El tabulador recorre lo del selector sin cerrarlo y sin mover el foco de la pagina, que no
/// recibe nada; la flecha de la cabecera y «Today» se activan con Espacio o Intro.
#[test]
fn tab_stays_inside_the_picker() {
    let mut t = picking();
    t.js("window.moved = []; for (const e of ['focus', 'blur', 'focusin', 'focusout']) addEventListener(e, () => moved.push(e), true); d.focus(); moved.length = 0; 0");
    t.key(Key::Space);
    heard(&mut t);
    let back = Modifiers { shift: true, ..Modifiers::default() };
    let before = t.paint().items.len();
    // Borrar, Today, el titulo, las dos flechas y otra vez el calendario.
    for _ in 0..6 {
        t.key(Key::Tab);
        assert_eq!(t.paint().items.len(), before, "sigue abierto");
    }
    for _ in 0..6 {
        t.key_with(Key::Tab, back);
    }
    assert_eq!(heard(&mut t), (String::new(), String::new()));
    assert_eq!(t.js("[document.activeElement.id, moved.join()].join()"), "d,");
    // La flecha del mes anterior, con Mayus+Tab: un mes atras, y sigue ahi.
    t.key_with(Key::Tab, back).key_with(Key::Tab, back).key(Key::Space).key(Key::Enter);
    assert_eq!(heard(&mut t), ("input 2024-02-15,input 2024-01-15".into(), String::new()));
    // Escape devuelve el valor de antes.
    t.key(Key::Escape);
    assert_eq!(heard(&mut t), ("input 2024-03-15".into(), String::new()));
    // Today: el dia de hoy, `input` y `change`, y se cierra.
    let today = t.js("new Date(Date.now() - new Date().getTimezoneOffset() * 60000).toISOString().slice(0, 10)");
    t.key(Key::Space).key(Key::Tab).key(Key::Tab).key(Key::Enter);
    assert_eq!(heard(&mut t).0, format!("input {today},change {today}"));
    t.key(Key::Right);
    assert_eq!(heard(&mut t).1, "keydown,keyup");
}

/// «Clear» vacia tambien un campo `required`, que deja de valer y no deja enviar el formulario.
#[test]
fn clear_empties_a_required_field() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><form id=f><input type=date id=d value=2024-03-15 required></form>");
    t.js("window.log = []; for (const e of ['input', 'change', 'invalid']) d.addEventListener(e, () => log.push(e + ' ' + d.value));
          f.addEventListener('submit', e => { log.push('submit'); e.preventDefault(); }); d.focus(); 0");
    t.key(Key::Space).key(Key::Tab).key(Key::Space);
    assert_eq!(t.js("log.join()"), "input ,change ");
    assert_eq!(t.js("[d.value, d.validity.valueMissing, d.matches(':invalid'), d.matches(':valid')].join()"), ",true,true,false");
    assert_eq!(t.js("log.length = 0; f.requestSubmit(); log.join()"), "invalid ");
}

/// Con el raton: el titulo abre los doce meses de un año, se elige uno y vuelve el calendario;
/// «Clear» vacia el campo.
#[test]
fn the_month_list_and_the_buttons_with_the_mouse() {
    let mut t = picking();
    let r = t.rect("d");
    let icon = ((r[0] + r[2]) as i32 - 8, (r[1] + r[3] / 2.0) as i32);
    let top = (r[1] + r[3]) as i32 + 8;
    t.click(icon.0, icon.1);
    heard(&mut t);
    let open = t.paint().items.len();
    t.click(r[0] as i32 + 40, top + 14);
    assert!(t.paint().items.len() + 20 < open, "doce meses, no las seis semanas");
    assert_eq!(heard(&mut t), (String::new(), String::new()));
    // Julio: tercera casilla de la segunda fila.
    t.click(r[0] as i32 + 8 + 2 * 52 + 26, top + 28 + 34 + 17);
    assert_eq!(heard(&mut t), ("input 2024-07-15".into(), String::new()));
    // «Clear», abajo a la izquierda, bajo las seis semanas.
    t.click(r[0] as i32 + 8 + 36, top + 28 + 20 + 6 * 26 + 15);
    assert_eq!(heard(&mut t), ("input ,change ".into(), String::new()));
}

/// El boton que se quedo el selector se recuerda aunque se pulse otro antes de soltarlo: la
/// pagina no recibe un soltar sin su pulsacion.
#[test]
fn a_second_button_does_not_free_the_first() {
    let mut t = picking();
    t.js("window.buttons = []; for (const e of ['mousedown', 'mouseup', 'contextmenu']) addEventListener(e, ev => buttons.push(ev.type + ev.button), true);
          d.focus(); 0");
    t.key(Key::Space);
    heard(&mut t);
    let (x, y) = (700, 500);
    let mods = Modifiers::default();
    let down = |button| InputEvent::MouseDown { x, y, button, clicks: 1, mods };
    let up = |button| InputEvent::MouseUp { x, y, button, mods };
    t.input(down(MouseButton::Left)).input(down(MouseButton::Right)).input(up(MouseButton::Right)).input(up(MouseButton::Left));
    // Del izquierdo no llega ni el soltar.
    assert_eq!(t.js("buttons.join()"), "mousedown2,mouseup2,contextmenu2");
    // Y el siguiente clic ya es de la pagina.
    t.js("buttons.length = 0; 0");
    t.click(x, y);
    assert_eq!(t.js("buttons.join()"), "mousedown0,mouseup0");
}

#[test]
fn a_select_opens_with_one_click_when_the_page_has_scripts() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><select id=s><option>uno</option><option>dos</option></select><input id=x><script>0</script>");
    let closed = t.paint().items.len();
    t.click_on("s").settle();
    assert!(t.paint().items.len() > closed, "la lista sigue abierta");
    // Las flechas la recorren: nada se elige hasta Intro.
    t.key(Key::Down).settle();
    assert_eq!(t.js("s.value"), "uno");
    t.key(Key::Enter).settle();
    assert_eq!(t.js("s.value"), "dos");
    // Si el foco se va, la lista se cierra: se pinta lo mismo que sin haberla abierto, que con el foco
    // en `x` son ademas su borde y su cursor.
    let items = |t: &mut Test| format!("{:?}", t.paint().items);
    t.js("x.focus(); 0");
    t.settle();
    let unopened = items(&mut t);
    t.js("x.blur(); 0");
    t.settle();
    let blurred = t.paint().items.len();
    t.click_on("s").settle();
    assert!(t.paint().items.len() > blurred, "la lista se abre otra vez");
    t.js("x.focus(); 0");
    t.settle();
    assert_eq!(items(&mut t), unopened);
}
