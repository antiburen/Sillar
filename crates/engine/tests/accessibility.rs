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
        r#"document "Tienda" scrolls
  banner block
    heading "Hola mundo" level=1 block
      text "Hola "
      emphasis
        text "mundo"
  navigation "Secciones" block
    list block
      listitem posinset=1 setsize=1 block
        text "• "
        link "Uno" focusable
          text "Uno"
  main block
    img "Logo"
    button "Comprar ya" focusable
      text "Comprar"
      text " ya"
    html-label
      text "Nombre "
      textbox "Nombre" focusable editable
  contentinfo block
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
        r#"document scrolls
  button "c" focusable
    text "c"
  text "• "
  text "f"
  heading "g" level=2 focusable block
    text "g"
  group block
    html-summary "h" focusable expandable block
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
    assert!(out.contains("list block\n    listitem posinset=1 setsize=1 block\n      text \"movido\""), "{out}");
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

/// El nodo del elemento con ese `id`, tal como llega a quien lo recibe.
fn data_of(t: &mut Test, id: &str) -> sillar_a11y::NodeData {
    let tree = applied(t.page.accessibility_tree());
    tree.node(sillar_engine_a11y::node_id(t.id(id))).unwrap_or_else(|| panic!("{id} no entra")).data().clone()
}

#[test]
fn states_come_from_the_control_first_and_then_from_aria() {
    use sillar_a11y::{Current, HasPopup, Invalid, Live, Sort, States as S};
    let mut t = page(
        "<!DOCTYPE html><input type=checkbox id=c checked aria-checked=false><input type=checkbox id=i><div role=checkbox id=a aria-checked=mixed>x</div>\
         <button id=p aria-pressed=true>p</button><select><option id=o1 aria-selected=true>1</option><option id=o2 selected aria-selected=false>2</option></select>\
         <details open><summary id=s aria-expanded=false>s</summary></details><button id=inv popovertarget=pop>abre</button><div popover id=pop>x</div>\
         <fieldset disabled><legend><button id=leg>l</button></legend><input id=dis aria-disabled=false></fieldset>\
         <input id=ro readonly aria-readonly=false required aria-required=false><textarea id=ta aria-busy=true></textarea>\
         <input id=bad type=email aria-label=c><a id=cur href=/ aria-current=page aria-haspopup=true>x</a>\
         <table><tr><th id=th aria-sort=ascending tabindex=0>a</th></tr></table><div role=alert id=al>x</div>\
         <script>document.getElementById('i').indeterminate = true</script>",
    );
    for (id, has, lacks) in [
        ("c", S::CHECKABLE | S::CHECKED | S::FOCUSABLE, S::MIXED),
        ("i", S::CHECKABLE | S::MIXED, S::CHECKED),
        ("a", S::CHECKABLE | S::MIXED, S::CHECKED),
        ("p", S::PRESSABLE | S::PRESSED, S::CHECKABLE),
        ("o1", S::SELECTABLE, S::SELECTED),
        ("o2", S::SELECTABLE | S::SELECTED, S::DISABLED),
        ("s", S::EXPANDABLE | S::EXPANDED, S::DISABLED),
        ("inv", S::EXPANDABLE, S::EXPANDED),
        ("leg", S::FOCUSABLE, S::DISABLED),
        ("dis", S::DISABLED, S::EDITABLE),
        ("ro", S::READONLY | S::REQUIRED, S::EDITABLE),
        ("ta", S::MULTILINE | S::BUSY | S::EDITABLE, S::READONLY),
        ("th", S::FOCUSABLE, S::SELECTABLE),
        ("al", S::ATOMIC, S::BUSY),
    ] {
        let states = data_of(&mut t, id).states;
        assert!(states.contains(has), "{id}: {states:?}");
        assert!(lacks.bits() & states.bits() == 0, "{id}: {states:?}");
    }
    let cur = data_of(&mut t, "cur").states;
    assert_eq!((cur.current(), cur.has_popup()), (Current::Page, HasPopup::Menu));
    assert_eq!(data_of(&mut t, "th").states.sort(), Sort::Ascending);
    assert_eq!(data_of(&mut t, "al").states.live(), Live::Assertive);
    // La validez se dice cuando el usuario ya ha tocado el campo.
    assert_eq!(data_of(&mut t, "bad").states.invalid(), Invalid::No);
    t.js("document.getElementById('pop').showPopover()");
    t.settle();
    assert!(data_of(&mut t, "inv").states.contains(S::EXPANDED));
}

fn element_value(data: &sillar_a11y::NodeData) -> (Option<&str>, Option<sillar_a11y::Range>) {
    match &data.content {
        Content::Element { value, range, .. } => (value.as_deref(), range.as_deref().copied()),
        _ => (None, None),
    }
}

#[test]
fn values_ranges_levels_sets_orientation_and_language() {
    use sillar_a11y::{IntKey as K, Range, States as S};
    let mut t = page(
        "<!DOCTYPE html><html lang=es><input id=text value=hola><textarea id=area>dos</textarea><select id=sel><option>a<option selected>b</select>\
         <input type=range id=r min=10 max=20 step=2 value=14 aria-valuenow=99 aria-valuetext=catorce><progress id=pr max=4 value=1></progress>\
         <div role=slider id=sl tabindex=0 aria-orientation=vertical></div><h3 id=h>t</h3><div role=heading id=h2 aria-level=5>t</div>\
         <ul><li id=li1>a</li><li id=li2>b</li></ul><div role=listbox><div role=option id=op aria-posinset=7 aria-setsize=-1>x</div></div>\
         <input type=radio name=g id=g1><p><input type=radio name=g id=g2></p><input type=radio name=otro id=g3>\
         <div role=tree><div role=treeitem id=top aria-label=a><div role=group><div role=treeitem id=leaf>b</div></div></div></div>\
         <p lang=en id=en>word</p>",
    );
    let range = |now, min, max, step| Some(Range { now, min, max, step });
    assert_eq!(element_value(&data_of(&mut t, "text")).0, Some("hola"));
    assert_eq!(element_value(&data_of(&mut t, "area")).0, Some("dos"));
    assert_eq!(element_value(&data_of(&mut t, "sel")).0, Some("b"));
    assert_eq!(element_value(&data_of(&mut t, "r")), (Some("catorce"), range(Some(14.0), Some(10.0), Some(20.0), Some(2.0))));
    assert_eq!(element_value(&data_of(&mut t, "pr")).1, range(Some(1.0), Some(0.0), Some(4.0), None));
    assert_eq!(element_value(&data_of(&mut t, "sl")).1, range(Some(50.0), Some(0.0), Some(100.0), None));
    assert!(data_of(&mut t, "sl").states.contains(S::VERTICAL));
    for (id, key, v) in [
        ("h", K::Level, Some(3)),
        ("h2", K::Level, Some(5)),
        ("li2", K::PosInSet, Some(2)),
        ("li2", K::SetSize, Some(2)),
        ("op", K::PosInSet, Some(7)),
        ("op", K::SetSize, None),
        ("g2", K::PosInSet, Some(2)),
        ("g2", K::SetSize, Some(2)),
        ("g3", K::SetSize, Some(1)),
        ("top", K::Level, Some(1)),
        ("leaf", K::Level, Some(2)),
    ] {
        assert_eq!(data_of(&mut t, id).get_int(key), v, "{id} {key:?}");
    }
    assert_eq!(data_of(&mut t, "en").get_str(StrKey::Language), Some("en"));
    assert_eq!(data_of(&mut t, "h").get_str(StrKey::Language), None);
    let tree = applied(t.page.accessibility_tree());
    assert_eq!(tree.root().unwrap().data().get_str(StrKey::Language), Some("es"));
}

/// Los `id` de los elementos a los que apunta una relacion, en orden.
fn related(t: &mut Test, id: &str, key: sillar_a11y::Relation) -> Vec<sillar_a11y::NodeId> {
    data_of(t, id).get_related(key).to_vec()
}

#[test]
fn tables_give_positions_spans_and_the_headers_of_each_cell() {
    use sillar_a11y::{IntKey as K, Relation as R};
    let mut t = page(
        "<!DOCTYPE html><table id=t><tfoot><tr><th>total</th><td id=foot>f</td></tr></tfoot><thead><tr><th id=corner></th><th id=a colspan=2>A</th></tr>\
         <tr><th id=name>n</th><th id=b>B</th><th id=c>C</th></tr></thead><tbody><tr><th id=one rowspan=2>1</th><td id=x>x</td><td id=y>y</td></tr>\
         <tr><td id=z>z</td><td id=w headers='b one'>w</td></tr></tbody></table>\
         <table id=g role=grid aria-rowcount=50><tr aria-rowindex=10><td role=columnheader id=gh aria-colindex=3>h</td></tr><tr><td id=gd aria-colindex=3>d</td></tr></table>\
         <table id=plain><tr><td id=cell>maqueta</td></tr></table>",
    );
    let ids = |t: &mut Test, names: &[&str]| names.iter().map(|n| sillar_engine_a11y::node_id(t.id(n))).collect::<Vec<_>>();
    for (id, key, v) in [
        ("t", K::RowCount, Some(5)),
        ("t", K::ColumnCount, Some(3)),
        ("a", K::ColumnIndex, Some(2)),
        ("a", K::ColumnSpan, Some(2)),
        ("one", K::RowSpan, Some(2)),
        ("z", K::RowIndex, Some(4)),
        ("z", K::ColumnIndex, Some(2)),
        ("foot", K::RowIndex, Some(5)),
        ("g", K::RowCount, Some(50)),
        ("gh", K::RowIndex, Some(10)),
        ("gh", K::ColumnIndex, Some(3)),
        ("gd", K::RowIndex, Some(11)),
    ] {
        assert_eq!(data_of(&mut t, id).get_int(key), v, "{id} {key:?}");
    }
    for (id, columns, rows) in [
        ("x", &["a", "b"][..], &["one"][..]),
        ("y", &["a", "c"], &["one"]),
        ("z", &["a", "b"], &["one"]),
        ("w", &["b"], &["one"]),
        ("b", &["a"], &[]),
        ("gd", &["gh"], &[]),
    ] {
        assert_eq!(related(&mut t, id, R::ColumnHeaders), ids(&mut t, columns), "{id}");
        assert_eq!(related(&mut t, id, R::RowHeaders), ids(&mut t, rows), "{id}");
    }
    // La de maqueta no es una tabla: queda su texto.
    let (plain, cell) = (t.id("plain"), t.id("cell"));
    let tree = applied(t.page.accessibility_tree());
    assert!(tree.node(sillar_engine_a11y::node_id(plain)).is_none() && tree.node(sillar_engine_a11y::node_id(cell)).is_none());
    assert!(tree.dump(DumpOptions::default()).contains("text \"maqueta\""));
}

#[test]
fn hostile_tables_end() {
    let mut t = page(
        "<!DOCTYPE html><table id=wide></table><table id=tall></table><script>\
         wide.innerHTML = '<tr>' + '<th colspan=1000 rowspan=65534>a</th>'.repeat(200) + '</tr>' + '<tr><td colspan=1000>b</td></tr>'.repeat(200);\
         tall.innerHTML = '<tr><th>h</th></tr><tr><td>d</td></tr>'.repeat(5000);</script>",
    );
    assert!(applied(t.page.accessibility_tree()).len() > 10_000);
}

#[test]
fn every_node_has_its_rectangle_and_every_text_its_lines() {
    use sillar_a11y::{Rect, States as S};
    let mut t = page(
        "<!DOCTYPE html><style>body{margin:0;font:16px/20px monospace}#p{width:12ch;margin:0;text-transform:uppercase}#s{height:40px;width:100px;overflow:auto}\
         #s div{height:30px}#c{width:50px;overflow:hidden}#c p{width:300px;margin:0}#m{transform:translate(30px,0);width:10px;height:10px}\
         #v{writing-mode:vertical-rl;height:5ch;margin:0}#f{position:fixed;left:7px;top:9px}</style>\
         <p id=p>uno   dos tres cuatro</p><div id=s><div id=a>a</div><div id=b role=group>b</div></div><div id=c><p id=clip>largo</p></div>\
         <div id=m role=group></div><p id=v>abc def</p><button id=f>f</button><div style=height:3000px></div>",
    );
    t.js("document.getElementById('s').scrollTop = 10; scrollTo(0, 25)");
    t.settle();
    let tree = applied(t.page.accessibility_tree());
    let ids = ["p", "s", "b", "clip", "m", "v", "f"].map(|id| sillar_engine_a11y::node_id(t.id(id)));
    let [p, s, b, clip, m, v, f] = ids.map(|id| tree.node(id).unwrap());
    assert_eq!(tree.scroll(sillar_a11y::NodeId::ROOT), (0.0, 25.0));
    assert!(p.states().contains(S::BLOCK));
    let text = |n: &sillar_a11y::Node| match &tree.node(n.children()[0]).unwrap().data().content {
        Content::Text(run) => run.clone(),
        _ => panic!("sin texto"),
    };
    let run = text(p);
    let lines: Vec<_> = run.lines.iter().map(|l| (&run.text[l.start as usize..l.end as usize], l.new_line, l.rect.y)).collect();
    assert_eq!(lines, [("UNO DOS TRES ", true, 0.0), ("CUATRO", true, 20.0)]);
    assert!(s.states().contains(S::SCROLLS));
    assert_eq!(tree.scroll(ids[1]), (0.0, 10.0));
    // Respecto a quien desplaza y sin su desplazamiento.
    assert_eq!(b.rect(), Rect::new(0.0, 30.0, b.rect().width, 30.0));
    assert_eq!(clip.rect().width, 50.0);
    assert_eq!(m.rect().x, 30.0);
    let run = text(v);
    assert_eq!(run.lines.len(), 2);
    assert!(run.lines.iter().all(|l| l.rect.height > l.rect.width) && run.lines[1].rect.x < run.lines[0].rect.x, "{:?}", run.lines);
    assert!(f.states().contains(S::FIXED));
    assert_eq!((f.rect().x, f.rect().y), (7.0, 9.0));
}

/// Aplica a `tree` lo que cambio y devuelve lo anunciado.
fn heard(t: &mut Test, memory: &mut sillar_engine_a11y::Memory, tree: &mut DocTree) -> Vec<(bool, String)> {
    t.settle();
    let changes = t.page.accessibility_changes(memory);
    assert!(!format!("{changes:?}").contains("SECRETO"), "{changes:?}");
    let applied = tree.apply(changes, Room::default()).expect("el cambio no vale");
    applied.announcements.iter().map(|a| (a.politeness == sillar_a11y::Politeness::Assertive, a.text.to_string())).collect()
}

#[test]
fn live_regions_announce_what_changes_once_and_never_a_password() {
    let mut t = page(
        "<!DOCTYPE html><div id=polite aria-live=polite><p>viejo</p></div><div role=status id=st aria-label=Estado>listo</div>\
         <div role=log id=log><p>uno</p></div><div aria-live=assertive aria-relevant=removals id=gone><p id=bye>adios</p></div>\
         <div aria-live=polite aria-busy=true id=busy></div><div id=host></div>\
         <div aria-live=polite id=secret><input type=password id=pw value=SECRETO1><span id=mask style='-webkit-text-security:disc'></span></div>",
    );
    let (mut memory, mut tree) = (sillar_engine_a11y::Memory::default(), DocTree::new());
    let mut step = |t: &mut Test, js: &str| {
        t.js(js);
        heard(t, &mut memory, &mut tree)
    };
    let polite = |s: &str| (false, s.to_string());
    let loud = |s: &str| (true, s.to_string());
    assert_eq!(step(&mut t, "0"), []);
    assert_eq!(step(&mut t, "polite.insertAdjacentHTML('beforeend', '<p>nuevo <b>texto</b></p>')"), [polite("nuevo texto")]);
    // Lo mismo vuelto a pintar no se repite, y quitar no es relevante.
    assert_eq!(step(&mut t, "polite.innerHTML = polite.innerHTML"), []);
    assert_eq!(step(&mut t, "polite.lastChild.remove()"), []);
    // `status` se dice entero y con su nombre.
    assert_eq!(step(&mut t, "st.firstChild.data = 'guardado'"), [polite("Estado guardado")]);
    assert_eq!(step(&mut t, "log.insertAdjacentHTML('beforeend', '<p>dos</p>')"), [polite("dos")]);
    assert_eq!(step(&mut t, "bye.remove()"), [loud("adios")]);
    // Mientras esta ocupada calla; al acabar dice lo nuevo.
    assert_eq!(step(&mut t, "busy.textContent = 'medio'"), []);
    assert_eq!(step(&mut t, "busy.textContent = 'entero'; busy.removeAttribute('aria-busy')"), [polite("entero")]);
    assert_eq!(step(&mut t, "host.innerHTML = '<div role=alert>fallo</div>'"), [loud("fallo")]);
    assert_eq!(step(&mut t, "0"), []);
    // Ni mostrada ni tapada con puntos.
    assert_eq!(step(&mut t, "pw.value = 'SECRETO2'; mask.textContent = 'SECRETO3'"), [polite("••••••••")]);
    let spoken = step(&mut t, "pw.type = 'text'; secret.append('fin')");
    assert_eq!(spoken, [polite("fin")]);
}

#[test]
fn announcements_are_capped() {
    let mut t = page("<!DOCTYPE html><div id=all></div><script>all.innerHTML = '<div aria-live=polite></div>'.repeat(200)</script>");
    let (mut memory, mut tree) = (sillar_engine_a11y::Memory::default(), DocTree::new());
    assert_eq!(heard(&mut t, &mut memory, &mut tree), []);
    t.js("[...all.children].forEach((d, i) => d.textContent = 'palabra '.repeat(i ? 2 : 2000) + i)");
    let said = heard(&mut t, &mut memory, &mut tree);
    assert_eq!(said.len(), 10);
    assert!(said.iter().all(|a| a.1.len() <= sillar_a11y::limits::MAX_ANNOUNCEMENT));
}

/// Compara nodo a nodo lo que se tiene tras los cambios con el arbol entero.
fn same(kept: &DocTree, whole: &DocTree, step: &str) {
    let mut stack = vec![sillar_a11y::NodeId::ROOT];
    while let Some(id) = stack.pop() {
        let (a, b) = (kept.node(id), whole.node(id));
        let (Some(a), Some(b)) = (a, b) else { panic!("{step}: {id:?} {} {}", a.is_some(), b.is_some()) };
        assert_eq!(a.data(), b.data(), "{step}: {id:?}");
        assert_eq!(a.children(), b.children(), "{step}: {id:?} {:?}", a.data());
        assert_eq!(kept.scroll(id), whole.scroll(id), "{step}: {id:?}");
        stack.extend(a.children());
    }
    assert_eq!((kept.len(), kept.focus()), (whole.len(), whole.focus()), "{step}");
}

/// Una pagina con de todo lo que hace depender a un nodo de otro, y quien la cambia al azar.
const MUTABLE: &str = r##"<!DOCTYPE html><style>
.h{display:none}.v{visibility:hidden}.u{text-transform:uppercase}.i{counter-increment:c}.b::before{content:counter(c) " "}
.a::after{content:"!" / "ojo"}.s{-webkit-text-security:disc}.sc{overflow:auto;height:30px;width:90px}.d{display:block}.f{position:fixed;top:0}
</style><main id=n0><h2 id=n1>Titulo <span id=n2>uno</span></h2><label id=n3>Nombre <input id=n4 value=v></label><label for=n6 id=n5>Clave</label>
<input type=password id=n6 value=SECRETO><button id=n7 aria-labelledby="n1 n8">b</button><p id=n8 class=b>texto <em id=n9>dos</em></p>
<table id=n10><caption id=n11>Cap</caption><tr id=n12><th id=n13>A</th><th id=n14>B</th></tr><tr id=n15><th id=n16>f</th><td id=n17>1</td></tr></table>
<ul id=n18><li id=n19 class=i>x</li><li id=n20 class=i>y</li></ul><select id=n21><option id=n22>o1</option><option id=n23>o2</option></select>
<figure id=n24><img id=n25 src=x.png><figcaption id=n26>pie</figcaption></figure><fieldset id=n27><legend id=n28>L</legend><input type=checkbox id=n29>
<input type=radio name=r id=n30><input type=radio name=r id=n31></fieldset><details id=n32><summary id=n33>s</summary><div id=n34>dentro</div></details>
<div id=n35 role=group aria-describedby=n9>g</div><div id=n36 aria-live=polite>vivo</div><svg id=n37><g id=n38><title id=n39>T</title><rect width=5 height=5 /></g></svg>
<div id=host><span id=n40>luz</span></div><div id=n41 class=sc><p>uno</p><p>dos</p><p id=n42>tres</p></div><a id=n43 href=/x><span id=n44>enlace</span></a></main>
<div style=height:2000px></div><script>
const root = host.attachShadow({mode: 'open'});
root.innerHTML = '<button id=in>s <slot></slot></button><p aria-labelledby=in role=group>p</p>';
let state = 1;
const top_ = document.querySelector('main');
const rnd = n => { state = (state + 0x6D2B79F5) | 0; let t = Math.imul(state ^ state >>> 15, 1 | state);
  t ^= t + Math.imul(t ^ t >>> 7, 61 | t); return ((t ^ t >>> 14) >>> 0) % n };
const pick = list => list[rnd(list.length)];
const all = () => [top_, ...top_.querySelectorAll('*'), ...root.querySelectorAll('*')];
const texts = () => { const out = [], w = document.createTreeWalker(top_, NodeFilter.SHOW_TEXT); while (w.nextNode()) out.push(w.currentNode); return out };
const some = () => 'n' + rnd(45);
const word = () => pick(['', ' ', 'si', 'no tal', 'Guardar', 'z '.repeat(9)]);
const attrs = {
  'aria-label': word, title: word, alt: word, id: some, for: some, value: word, lang: () => pick(['es', 'en']),
  role: () => pick(['button', 'none', 'group', 'table', 'list', 'listitem', 'heading', 'textbox', 'combobox', 'option', 'alert', 'cell', 'tree', 'treeitem', 'img']),
  'aria-labelledby': () => some() + ' ' + some(), 'aria-describedby': some, 'aria-owns': some, 'aria-hidden': () => 'true',
  inert: () => '', disabled: () => '', hidden: () => '', open: () => '', tabindex: () => '0', checked: () => '', required: () => '', readonly: () => '',
  'aria-expanded': () => pick(['true', 'false']), 'aria-selected': () => 'true', 'aria-checked': () => pick(['true', 'mixed']),
  'aria-atomic': () => 'true', 'aria-live': () => pick(['polite', 'off']), colspan: () => '2', rowspan: () => '0', headers: some, scope: () => pick(['row', 'col']),
  'aria-level': () => '4', contenteditable: () => '', multiple: () => '', href: () => '/y', type: () => pick(['text', 'password', 'checkbox', 'radio', 'range']),
};
const made = ['<p>nuevo</p>', '<button>nuevo</button>', '<li class=i>li</li>', '<label>e <input></label>', '<img alt=foto src=y.png>', '<figcaption>otro pie</figcaption>',
  '<caption>Otra</caption>', '<legend>M</legend>', '<td>td</td>', '<div role=status>ya</div>', '<summary>otra</summary>', '<option>o3</option>', '<title>U</title>', 'suelto'];
function mutate() {
  const list = all();
  if (list.length < 8) top_.insertAdjacentHTML('beforeend', pick(made) + pick(made));
  const e = pick(list);
  try {
    switch (rnd(12)) {
      case 0: { const t = pick(texts()); if (t) t.data = word() + rnd(9); break }
      case 1: e.classList.toggle(pick(['h', 'v', 'u', 'i', 'b', 'a', 's', 'sc', 'd', 'f'])); break;
      case 2: case 3: { const name = pick(Object.keys(attrs)); if (e.hasAttribute(name) && rnd(2)) e.removeAttribute(name); else e.setAttribute(name, attrs[name]()); break }
      case 4: e.appendChild(pick(list)); break;
      case 5: if (rnd(2)) { if (e !== top_) e.remove() } else e.before(pick(list)); break;
      case 6: case 7: e.insertAdjacentHTML(pick(['beforeend', 'afterbegin', 'afterend']), pick(made)); break;
      case 8: e.focus(); break;
      case 9: { const c = pick(list.filter(x => x.matches('input, select, textarea'))); if (!c) break;
        if (c.matches('select')) c.selectedIndex = rnd(3); else if (c.type === 'checkbox' || c.type === 'radio') c.checked = !c.checked; else if (c.type !== 'password') c.value = word(); break }
      case 10: scrollTo(0, rnd(3) * 40); for (const s of list) if (s.classList.contains('sc')) s.scrollTop = rnd(3) * 9; break;
      default: if (rnd(2)) top_.insertAdjacentHTML('beforeend', pick(made)); else root.appendChild(e);
    }
  } catch (ignored) {}
}
</script>"##;

#[test]
fn after_random_changes_the_updates_give_the_same_tree_as_computing_it_whole() {
    let (mut computed, mut elements) = (0, 0);
    for seed in 1..=6 {
        let mut t = page(MUTABLE);
        t.js(&format!("state = {seed}"));
        let (mut memory, mut tree) = (sillar_engine_a11y::Memory::default(), DocTree::new());
        heard(&mut t, &mut memory, &mut tree);
        for step in 0..150 {
            // La mayoria de las veces un solo cambio, que es lo que mas pone a prueba lo guardado.
            t.js(if step % 5 == 0 { "mutate(); mutate(); mutate()" } else { "mutate()" });
            heard(&mut t, &mut memory, &mut tree);
            computed += memory.computed();
            let whole = applied(t.page.accessibility_tree());
            elements += whole.len();
            same(&tree, &whole, &format!("semilla {seed}, paso {step}"));
        }
    }
    // Se ha reutilizado: muchos menos nombres calculados que nodos.
    assert!(computed * 4 < elements, "{computed} de {elements}");
}

#[test]
fn a_small_change_recomputes_only_the_names_it_can_touch() {
    let mut t = page(
        "<!DOCTYPE html><div id=list></div><button aria-labelledby=far>x</button><p id=far>lejos</p>\
         <script>list.innerHTML = '<div role=group><button>b</button></div>'.repeat(500)</script>",
    );
    let (mut memory, mut tree) = (sillar_engine_a11y::Memory::default(), DocTree::new());
    heard(&mut t, &mut memory, &mut tree);
    assert!(memory.computed() > 1000);
    // Sin cambios no se calcula nada ni se manda mas que el foco.
    assert_eq!(t.page.accessibility_changes(&mut memory), [Change::Focus(None)]);
    assert_eq!(memory.computed(), 0);
    t.js("far.firstChild.data = 'cerca'");
    heard(&mut t, &mut memory, &mut tree);
    // El parrafo y quien lo nombra.
    assert!(memory.computed() <= 3, "{}", memory.computed());
    same(&tree, &applied(t.page.accessibility_tree()), "tras el cambio");
}

#[test]
fn updates_cut_names_like_the_whole_tree_when_the_budget_runs_out() {
    let mut t = page(
        "<!DOCTYPE html><div id=big></div><div id=many></div><p id=other>a</p><script>\
         big.innerHTML = '<span>palabra </span>'.repeat(600);\
         many.innerHTML = '<input aria-labelledby=big>'.repeat(600);</script>",
    );
    let (mut memory, mut tree) = (sillar_engine_a11y::Memory::default(), DocTree::new());
    heard(&mut t, &mut memory, &mut tree);
    for js in ["other.textContent = 'b'", "many.firstChild.remove()", "big.firstChild.textContent = 'z '", "other.title = 't'"] {
        t.js(js);
        heard(&mut t, &mut memory, &mut tree);
        same(&tree, &applied(t.page.accessibility_tree()), js);
    }
}

#[test]
fn a_referenced_node_hidden_by_an_ancestor_is_named_again() {
    let mut t = page("<!DOCTYPE html><div id=wrap><p id=ref>a <span aria-hidden=true>b</span></p></div><button aria-labelledby=ref id=x>x</button>");
    let (mut memory, mut tree) = (sillar_engine_a11y::Memory::default(), DocTree::new());
    heard(&mut t, &mut memory, &mut tree);
    // Solo cambia el antepasado: ni el parrafo ni el boton.
    for (js, name) in [("wrap.setAttribute('aria-hidden', 'true')", "a b"), ("wrap.removeAttribute('aria-hidden')", "a")] {
        t.js(js);
        heard(&mut t, &mut memory, &mut tree);
        assert_eq!(tree.node(sillar_engine_a11y::node_id(t.id("x"))).unwrap().data().get_str(StrKey::Name), Some(name));
        same(&tree, &applied(t.page.accessibility_tree()), js);
    }
}

#[test]
fn an_empty_labelledby_does_not_make_a_decorative_image_an_image() {
    let mut t = page(
        "<!DOCTYPE html><style>#g::before{content:'x'}</style><div id=empty></div><div id=blank> </div><div id=full>f</div><div id=g></div>\
         <img id=a src=x.png alt='' aria-labelledby=empty><img id=b src=x.png alt=' ' aria-labelledby=blank><img id=c src=x.png alt='' aria-labelledby=full>\
         <img id=d src=x.png alt='' aria-labelledby=g><img id=e src=x.png aria-labelledby=empty><img id=self src=x.png alt='' aria-labelledby=self>\
         <div id=h><img id=i src=x.png alt='' aria-labelledby=j></div><div id=j><img src=x.png alt='' aria-labelledby=h></div>",
    );
    for (id, role) in [("a", "none"), ("b", "none"), ("c", "image"), ("d", "image"), ("e", "image"), ("self", "none"), ("i", "none")] {
        assert_eq!(computed(&mut t, id).0, role, "{id}");
    }
}

#[test]
fn a_fieldset_disables_by_the_dom_and_authors_can_say_the_set() {
    use sillar_a11y::{IntKey as K, States as S};
    let mut t = page(
        "<!DOCTYPE html><fieldset disabled><legend><input id=a></legend><div><input id=b></div></fieldset>\
         <fieldset disabled aria-owns=moved></fieldset><button id=moved>x</button>\
         <table role=grid><tr id=row aria-posinset=3 aria-setsize=9><td>c</td></tr></table>",
    );
    assert!(!data_of(&mut t, "a").states.contains(S::DISABLED));
    assert!(data_of(&mut t, "b").states.contains(S::DISABLED));
    assert!(!data_of(&mut t, "b").states.contains(S::FOCUSABLE));
    assert!(data_of(&mut t, "moved").states.contains(S::FOCUSABLE) && !data_of(&mut t, "moved").states.contains(S::DISABLED));
    assert_eq!((data_of(&mut t, "row").get_int(K::PosInSet), data_of(&mut t, "row").get_int(K::SetSize)), (Some(3), Some(9)));
}
