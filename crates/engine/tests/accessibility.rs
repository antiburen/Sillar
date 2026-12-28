//! El arbol de accesibilidad que sale del motor: que entra, con que papel y que nombre. Todo se
//! comprueba contra `DocTree::apply`, que es lo que hara quien lo reciba.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_a11y::{Change, Content, DocTree, DumpOptions, Role, Room, StrKey};

fn page(html: &str) -> Test {
    let mut t = Test::scripted();
    t.load(html);
    t.settle();
    t
}

fn applied(changes: Vec<Change>) -> DocTree {
    let mut tree = DocTree::new();
    tree.apply(changes, Room::default()).expect("el arbol no vale");
    tree
}

fn dump(t: &mut Test) -> String {
    applied(t.page.accessibility_tree()).dump(DumpOptions::default())
}

/// El nombre del nodo del elemento con ese `id`; `None` si no entra.
fn name_of(t: &mut Test, id: &str) -> Option<String> {
    let tree = applied(t.page.accessibility_tree());
    let node = tree.node(sillar_engine_a11y::node_id(t.id(id)))?;
    Some(node.data().get_str(StrKey::Name).unwrap_or("").to_string())
}

#[test]
fn a_page_gives_its_roles_names_and_structure() {
    let mut t = page(
        "<!DOCTYPE html><title>Tienda</title><header><h1>Hola <em>mundo</em></h1></header>\
         <nav aria-label=Secciones><ul><li><a href=/a>Uno</a></li></ul></nav>\
         <main><img src=x.png alt=Logo><img src=y.png alt=''><button><span>Comprar</span> ya</button>\
         <label>Nombre <input></label></main><footer>Pie</footer>",
    );
    assert_eq!(
        dump(&mut t),
        r#"document "Tienda"
  banner
    heading "Hola mundo"
      text "Hola "
      emphasis
        text "mundo"
  navigation "Secciones"
    list
      listitem
        text "• "
        link "Uno"
          text "Uno"
  main
    img "Logo"
    button "Comprar ya"
      text "Comprar"
      text " ya"
    html-label
      text "Nombre "
      textbox "Nombre"
  contentinfo
    text "Pie"
"#
    );
}

#[test]
fn hidden_inert_and_presentational_nodes_do_not_enter() {
    let mut t = page(
        "<!DOCTYPE html><div style=display:none><button>a</button></div>\
         <div style=visibility:hidden><button>b</button><button style=visibility:visible>c</button></div>\
         <div aria-hidden=true><button>d</button></div><div inert><button>e</button></div>\
         <ul role=presentation><li>f</li></ul><h2 role=none tabindex=0>g</h2>\
         <details><summary>h</summary>i<p>j</p></details><div popover><button>k</button></div>\
         <dialog><button>l</button></dialog><button aria-hidden=true>m</button>",
    );
    // Las vinetas se siguen pintando aunque la lista no lo sea.
    assert_eq!(
        dump(&mut t),
        r#"document
  button "c"
    text "c"
  text "• "
  text "f"
  heading "g"
    text "g"
  group
    html-summary "h"
      text "h"
"#
    );
}

#[test]
fn aria_hidden_does_not_hide_the_focus_and_a_modal_dialog_leaves_the_rest_inert() {
    let mut t = page(
        "<!DOCTYPE html><div aria-hidden=true><button id=b>dentro</button></div><button id=o>fuera</button><dialog id=d><button id=i>ok</button></dialog>",
    );
    assert_eq!(name_of(&mut t, "b"), None);
    t.js("document.getElementById('b').focus()");
    assert_eq!(name_of(&mut t, "b").as_deref(), Some("dentro"));
    t.js("document.getElementById('d').showModal()");
    t.settle();
    assert_eq!(name_of(&mut t, "o"), None);
    assert_eq!(name_of(&mut t, "i").as_deref(), Some("ok"));
}

#[test]
fn shadow_slots_aria_owns_and_generated_content_follow_what_is_shown() {
    let mut t = page(
        "<!DOCTYPE html><style>#a::before{content:'[' / 'Aviso:'}#a::after{content:'!'}</style>\
         <div id=host><span>luz</span><span slot=nadie>perdido</span></div>\
         <button id=a>x</button><div role=list id=l aria-owns=o></div><div role=listitem id=o>movido</div>\
         <script>document.getElementById('host').attachShadow({mode:'closed'}).innerHTML='<button id=s>sombra <slot></slot></button>'</script>",
    );
    let out = dump(&mut t);
    assert!(out.contains("button \"sombra luz\""), "{out}");
    assert!(!out.contains("perdido"), "{out}");
    assert_eq!(name_of(&mut t, "a").as_deref(), Some("Aviso: x!"));
    assert!(out.contains("list\n    listitem\n      text \"movido\""), "{out}");
}

#[test]
fn a_password_never_leaves_the_engine() {
    let mut t = page(
        "<!DOCTYPE html><input type=password id=p value=SECRETO1 aria-label=Clave><button id=b aria-labelledby='p'>x</button>\
         <label>Con <input type=password value=SECRETO2></label><input id=m value=SECRETO3 style='-webkit-text-security:disc'>\
         <h1 aria-labelledby='p m'>t</h1><h2><input type=password value=SECRETO4></h2>",
    );
    let changes = t.page.accessibility_tree();
    assert!(!format!("{changes:?}").contains("SECRETO"), "{changes:?}");
    let secret = changes.iter().filter(|c| matches!(c, Change::Node(_, d) if matches!(d.content, Content::Secret { chars: 8 }))).count();
    assert_eq!(secret, 4);
    // Mostrada como texto, sigue sin decirse en el nombre de otro.
    t.js("document.getElementById('p').type = 'text'");
    t.settle();
    let changes = t.page.accessibility_tree();
    assert!(!format!("{changes:?}").contains("SECRETO"), "{changes:?}");
    // Un campo que se hace boton tampoco la ensena.
    t.js("document.getElementById('p').type = 'button'");
    t.settle();
    let changes = t.page.accessibility_tree();
    assert!(!format!("{changes:?}").contains("SECRETO"), "{changes:?}");
}

#[test]
fn cycles_and_deep_documents_end_and_stay_within_the_limits() {
    let mut t = page(
        "<!DOCTYPE html><div id=a aria-labelledby='b a' role=button>A</div><div id=b aria-labelledby=a role=button>B</div>\
         <div id=c aria-owns=d role=group><div id=d aria-owns=c role=group>d</div></div>\
         <script>let at = document.body; for (let i = 0; i < 1500; i++) { const x = document.createElement('div'); x.setAttribute('role', 'group'); at.appendChild(x); at = x } at.textContent = 'fondo'</script>",
    );
    let out = dump(&mut t);
    assert!(out.contains("button \"B A\""), "{out}");
    assert!(out.contains("fondo"));
    assert!(out.lines().all(|l| l.len() - l.trim_start().len() <= 2 * sillar_a11y::limits::MAX_DEPTH));
}

#[test]
fn names_that_each_read_the_whole_page_are_cut_by_a_shared_budget() {
    let mut t = page(
        "<!DOCTYPE html><div id=big></div><div id=many></div><script>\
         big.innerHTML = '<span>palabra </span>'.repeat(3000);\
         many.innerHTML = '<input aria-labelledby=big>'.repeat(3000);</script>",
    );
    let tree = applied(t.page.accessibility_tree());
    let names: Vec<usize> = t
        .page
        .accessibility_tree()
        .iter()
        .filter_map(|c| match c {
            Change::Node(_, d) if d.role == Role::TextBox => Some(d.get_str(StrKey::Name).map_or(0, str::len)),
            _ => None,
        })
        .collect();
    assert_eq!(names.len(), 3000);
    assert!(tree.len() > 3000);
    // Sin el presupuesto serian 3000 nombres de 24 000 bytes (nueve millones de nodos leidos).
    assert!(names.iter().sum::<usize>() < 2_000_000, "{}", names.iter().sum::<usize>());
    assert!(names[0] > 20_000);
}

#[test]
fn a_page_cannot_read_computed_roles_or_names() {
    let mut t = page("<!DOCTYPE html><button id=b aria-label=Secreto>x</button>");
    // Lo calculado existe para quien incrusta el motor...
    let tree = t.page.accessibility_tree();
    assert!(format!("{tree:?}").contains("Secreto"));
    // ...y la pagina no tiene por donde pedirlo, ni despues de calcularse.
    let found = t.js("['computedRole', 'computedName', 'computedLabel', 'ariaNode', 'accessibleNode'].filter(k => k in Element.prototype)\
        .concat(['getComputedAccessibleNode', 'computedAccessibility', 'test_driver_internal', '__asks', '__path'].filter(k => k in window))\
        .join(',')");
    assert_eq!(found, "");
}

/// Lo que contesta el corredor de pruebas sobre el elemento con ese `id`: papel, nombre y
/// descripcion.
fn computed(t: &mut Test, id: &str) -> (&'static str, String, String) {
    let path = t.js(&format!(
        "{{ let n = document.getElementById('{id}'), p = []; while (n !== document) {{ p.unshift(Array.prototype.indexOf.call(n.parentNode.childNodes, n)); n = n.parentNode }} p.join('.') }}"
    ));
    let path: Vec<Option<usize>> = path.trim_matches('"').split('.').map(|s| s.parse().ok()).collect();
    let c = t.page.computed_accessibility(&path);
    (c.role, c.name, c.description)
}

#[test]
fn roles_depend_on_the_context_and_on_what_the_author_got_wrong() {
    let mut t = page(
        "<!DOCTYPE html><article><header id=h>x</header></article><section id=s>x</section><section id=n aria-label=N>x</section>\
         <div id=r role='region foo button'>x</div><ul role=none><li id=li>x</li></ul><button id=b role=none>x</button>\
         <table><tr><th id=col>a</th><th id=col2>b</th></tr><tr><th id=row>c</th><td id=td>d</td></tr></table>\
         <table role=grid><tr><td id=cell>d</td></tr></table><img id=img alt=' '><div id=doc role='doc-chapter'>x</div>\
         <svg><circle id=c r=1></circle><circle id=d r=1><title>Punto</title></circle></svg>",
    );
    for (id, role) in [
        ("h", "sectionheader"),
        ("s", "generic"),
        ("n", "region"),
        ("r", "button"),
        ("li", "generic"),
        ("b", "button"),
        ("col", "columnheader"),
        ("col2", "columnheader"),
        ("row", "rowheader"),
        ("td", "cell"),
        ("cell", "gridcell"),
        ("img", "none"),
        ("doc", "doc-chapter"),
        ("c", "generic"),
        ("d", "graphics-symbol"),
    ] {
        assert_eq!(computed(&mut t, id).0, role, "{id}");
    }
}

#[test]
fn names_and_descriptions_follow_accname() {
    let mut t = page(
        "<!DOCTYPE html><style>.n{counter-reset:n 7}.n::before{content:'' / counter(n)}p{text-transform:uppercase}</style>\
         <label><input type=checkbox id=check> Parpadear <span role=combobox tabindex=0 aria-label=veces>3</span> veces</label>\
         <button id=alt class=n>filas</button><button id=ref aria-labelledby=check2>x</button><input type=checkbox id=check2><label for=check2>Casilla</label>\
         <map name=m><area id=area href=/ alt='' title=no></map><img usemap=#m src=x.png alt=Mapa>\
         <dialog id=dialog aria-label=Aviso></dialog><p id=why>Por  esto</p><button id=desc aria-describedby=why title=Titulo>ok</button>\
         <button id=same title=ok>ok</button><button id=gap>dos<span><span> </span></span>palabras</button><fieldset id=set><legend>Datos</legend></fieldset><table id=tab><caption hidden>Antes</caption><caption>Precios</caption></table>",
    );
    for (id, name) in [
        ("check", "Parpadear 3 veces"),
        ("alt", "7 filas"),
        ("ref", "Casilla"),
        ("area", ""),
        ("dialog", "Aviso"),
        ("set", "Datos"),
        ("tab", "Precios"),
        ("gap", "dos palabras"),
    ] {
        assert_eq!(computed(&mut t, id).1, name, "{id}");
    }
    assert_eq!(computed(&mut t, "desc"), ("button", "ok".to_string(), "POR ESTO".to_string()));
    assert_eq!(computed(&mut t, "same").2, "");
}

#[test]
fn a_large_honest_page_keeps_every_name() {
    // Lo mas caro de una pagina corriente: filas, celdas y enlaces anidados, que leen su contenido.
    let mut t = page(
        "<!DOCTYPE html><table id=t></table><ul id=u></ul><script>\
         t.innerHTML = '<tr><td><a href=/a title=a><span><b>uno</b></span></a></td><td><button aria-label=dos><i></i></button></td></tr>'.repeat(3000);\
         u.innerHTML = '<li><h2><a href=/b><span>tres</span> <img alt=cuatro src=x.png></a></h2></li>'.repeat(3000) + '<li><a id=z href=/z>final</a></li>';</script>",
    );
    assert_eq!(name_of(&mut t, "z").as_deref(), Some("final"));
    let changes = t.page.accessibility_tree();
    let named = |role: Role| {
        changes.iter().filter(|c| matches!(c, Change::Node(_, d) if d.role == role && d.get_str(StrKey::Name).is_some_and(|n| !n.is_empty()))).count()
    };
    assert_eq!((named(Role::Link), named(Role::Cell), named(Role::Heading), named(Role::Row)), (6001, 6000, 3000, 3000));
}

#[test]
fn hostile_shapes_end_without_a_quadratic_cost() {
    // Blancos anidados, un `<select>` sin opciones nombrado muchas veces y muchos `<summary>`: cada
    // uno se leeria entero una y otra vez si no pagara del presupuesto o se recordara.
    let mut t = page(
        "<!DOCTYPE html><div id=deep></div><label id=l><select id=s></select></label><details id=d open></details><script>\
         let at = deep; for (let i = 0; i < 400; i++) { const b = document.createElement('span'); b.append(' '.repeat(200)); at.appendChild(b); at = b }\
         for (let i = 0; i < 20000; i++) s.appendChild(document.createElement('b'));\
         document.body.insertAdjacentHTML('beforeend', '<button aria-labelledby=\"deep l\">x</button>'.repeat(2000) + '<button id=ok aria-label=fin>x</button>');\
         d.innerHTML = '<p></p>'.repeat(20000) + '<summary>s</summary>'.repeat(20000);</script>",
    );
    let tree = applied(t.page.accessibility_tree());
    assert!(tree.len() > 20_000);
    assert_eq!(computed(&mut t, "ok").1, "fin");
}
