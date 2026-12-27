use super::*;
use crate::forms::Forms;
use crate::suggest;

fn page(html: &str) -> (Document, NodeId) {
    let doc = sillar_html::parse_document(html, sillar_html::ParserOptions::default());
    let n = doc.element_by_id("d").unwrap();
    (doc, n)
}

const FRUIT: &str = "<input id=d list=l><datalist id=l>
    <option value=manzana label='Fruta roja'><option value=mango><option value=amanita>seta</option>
    <option value=pera><option disabled value=manaos><option>melon</option><option value=''>nada</option>
    <optgroup disabled><option value=mamey></optgroup></datalist>";

fn values(doc: &Document, list: &List) -> Vec<String> {
    list.suggest.as_ref().unwrap().nodes.iter().map(|&o| suggest::value(doc, o)).collect()
}

/// Como Chrome: cada palabra en el valor o en el rotulo, sin mayusculas, en el orden del
/// `<datalist>`, sin las desactivadas ni las vacias.
#[test]
fn suggestions_are_filtered_as_in_chrome() {
    let (doc, n) = page(FRUIT);
    let all = List::suggestions(&doc, n, "").unwrap();
    assert_eq!(values(&doc, &all), ["manzana", "mango", "amanita", "pera", "melon"]);
    assert_eq!(values(&doc, &List::suggestions(&doc, n, "MAN").unwrap()), ["manzana", "mango", "amanita"]);
    assert_eq!(values(&doc, &List::suggestions(&doc, n, "roja man").unwrap()), ["manzana"]);
    assert_eq!(values(&doc, &List::suggestions(&doc, n, "frutaroja").unwrap()), ["manzana"]);
    assert!(List::suggestions(&doc, n, "kiwi").is_none());
    assert_eq!(suggest::label(&doc, all.suggest.as_ref().unwrap().nodes[0]), "Fruta roja");
    assert_eq!(suggest::label(&doc, all.suggest.as_ref().unwrap().nodes[1]), "");
    // En un correo `multiple`, por lo de despues de la ultima coma.
    let (doc, n) = page("<input id=d type=email multiple list=l><datalist id=l><option value=ana@example.org><option value=bea@example.org></datalist>");
    assert_eq!(values(&doc, &List::suggestions(&doc, n, "ana@example.org, be").unwrap()), ["bea@example.org"]);
    assert_eq!(suggest::completed(&doc, n, "ana@example.org, be", "bea@example.org"), "ana@example.org,bea@example.org");
    let (doc, n) = page(FRUIT);
    assert_eq!(suggest::completed(&doc, n, "a, b", "c"), "c");
}

/// Las sugerencias y sus textos como en HTML: cualquier `<option>` de dentro, sin las
/// desactivadas por su `<optgroup>` ni el texto de los `<script>`; y el `<datalist>` es el primer
/// elemento del arbol con ese `id`.
#[test]
fn suggestions_are_those_of_the_standard() {
    let (doc, n) = page(
        "<input id=d list=l><datalist id=l><label><select><option>  uno\n  dos <script>x()</script></option></select></label>
         <optgroup disabled><div><option value=no></div></optgroup><option value=si label=''>texto</option></datalist>",
    );
    let list = List::suggestions(&doc, n, "").unwrap();
    assert_eq!(values(&doc, &list), ["uno dos", "si"]);
    let labels: Vec<String> = list.suggest.as_ref().unwrap().nodes.iter().map(|&o| suggest::label(&doc, o)).collect();
    assert_eq!(labels, ["", "texto"]);
    let (doc, n) = page("<input id=d list=l><div id=l></div><datalist id=l><option value=a></datalist>");
    assert!(!suggest::offers(&doc, n));
}

#[test]
fn only_a_datalist_with_something_to_offer_counts() {
    for (html, offers) in [
        ("<input id=d list=l><datalist id=l><option value=a></datalist>", true),
        ("<input id=d list=l><datalist id=l></datalist>", false),
        ("<input id=d list=l><datalist id=l><option disabled value=a><option value=''></datalist>", false),
        ("<input id=d list=l><select id=l><option value=a></select>", false),
        ("<input id=d list=no><datalist id=l><option value=a></datalist>", false),
        ("<input id=d><datalist id=l><option value=a></datalist>", false),
    ] {
        let (doc, n) = page(html);
        assert_eq!(suggest::offers(&doc, n), offers, "{html}");
    }
}

#[test]
fn the_keys_of_a_suggestion_list() {
    let stay = Step::STAY;
    let chosen = |row, pass| Step { choose: Some(row), close: true, pass };
    let (doc, n) = page(FRUIT);
    let mut list = List::suggestions(&doc, n, "man").unwrap();
    let press = |list: &mut List, p: Option<Press>| (list.press(&doc, n, p, 8), list.hover);
    let down = Some(Press::Move(Move::Down));
    let up = Some(Press::Move(Move::Up));
    // Sin nada señalado, Intro y el tabulador siguen su camino.
    assert_eq!(press(&mut list, Some(Press::Enter)), (Step::PASS_AND_CLOSE, None));
    assert_eq!(press(&mut list, None), (Step::PASS, None));
    // Las flechas dan la vuelta.
    assert_eq!(press(&mut list, down), (stay, Some(0)));
    assert_eq!(press(&mut list, up), (stay, Some(2)));
    assert_eq!(press(&mut list, down), (stay, Some(0)));
    assert_eq!(press(&mut list, Some(Press::Move(Move::PageDown))), (stay, Some(2)));
    assert_eq!(press(&mut list, Some(Press::Move(Move::PageUp))), (stay, Some(0)));
    assert_eq!(press(&mut list, Some(Press::Move(Move::Home))), (Step::PASS, Some(0)));
    assert_eq!(press(&mut list, Some(Press::Enter)), (chosen(0, false), Some(0)));
    assert_eq!(press(&mut list, Some(Press::Tab { back: false })), (chosen(0, true), Some(0)));
    assert_eq!(press(&mut list, Some(Press::Escape)), (Step::CLOSE, Some(0)));
}

#[test]
fn a_select_list_keeps_every_key() {
    let (doc, n) = page("<select id=d><option>a<option disabled>b<optgroup label=g><option>c</optgroup></select>");
    let mut list = List::select(Some(0));
    let mut press = |p| (list.press(&doc, n, p, 20), list.hover);
    // La desactivada y el titulo del grupo se saltan, y no da la vuelta.
    assert_eq!(press(Some(Press::Move(Move::Down))), (Step::STAY, Some(3)));
    assert_eq!(press(Some(Press::Move(Move::Down))), (Step::STAY, Some(3)));
    assert_eq!(press(Some(Press::Move(Move::Up))), (Step::STAY, Some(0)));
    assert_eq!(press(Some(Press::Space)), (Step { choose: Some(0), ..Step::CLOSE }, Some(0)));
    assert_eq!(press(None), (Step::CLOSE, Some(0)));
}

/// Escape y el tabulador se quedan con la fila a la que llego el teclado, no con la del raton.
#[test]
fn escape_and_tab_keep_what_the_keyboard_chose() {
    let (doc, n) = page("<select id=d><option>a<option>b<option>c</select>");
    let mut list = List::select(Some(0));
    assert_eq!(list.press(&doc, n, Some(Press::Escape), 20), Step::CLOSE);
    list.press(&doc, n, Some(Press::Move(Move::Down)), 20);
    list.point_at(2);
    let kept = Step { choose: Some(1), ..Step::CLOSE };
    assert_eq!(list.press(&doc, n, Some(Press::Escape), 20), kept);
    assert_eq!(list.press(&doc, n, Some(Press::Tab { back: false }), 20), kept);
    list.key_to(2);
    assert_eq!((list.hover, list.keyed), (Some(2), Some(2)));
}

/// Con 50.000 opciones solo se construyen las filas que se ven, y la señalada queda a la vista.
#[test]
fn only_the_rows_in_view_are_built() {
    let html = format!("<input id=d list=l><datalist id=l>{}</datalist>", (0..50_000).map(|i| format!("<option value=v{i}>")).collect::<String>());
    let (doc, n) = page(&html);
    let mut list = List::suggestions(&doc, n, "").unwrap();
    let forms = Forms::default();
    let field = Rect::new(10.0, 10.0, 200.0, 20.0);
    let show = |list: &List, height| list.show(&doc, n, field, (800.0, height, 20.0), &forms, &|t| t.len() as f32 * 7.0);
    let shown = show(&list, 600.0).unwrap();
    assert_eq!((shown.items.len(), shown.bar), (PAGE, Some([20.0, 50_000.0, 0.0])));
    assert_eq!((shown.rect.y, shown.rect.w), (30.0, 200.0));
    list.press(&doc, n, Some(Press::Move(Move::PageDown)), PAGE);
    let shown = show(&list, 600.0).unwrap();
    assert_eq!(shown.items.last().map(|i| (i.text.as_str(), i.selected)), Some(("v49999", true)));
    list.wheel(&doc, n, false, PAGE);
    assert_eq!(show(&list, 600.0).unwrap().items[0].text, "v49977");
    // Sin sitio debajo para todas, las que quepan; y encima si alli hay mas.
    assert_eq!(show(&list, 135.0).unwrap().items.len(), 5);
    let low = Rect::new(10.0, 500.0, 200.0, 20.0);
    let shown = list.show(&doc, n, low, (800.0, 600.0, 20.0), &forms, &|_| 0.0).unwrap();
    assert_eq!((shown.items.len(), shown.rect.bottom()), (PAGE, 500.0));
    // Donde no cabe ni una fila no hay lista.
    assert!(list.show(&doc, n, Rect::new(0.0, 0.0, 50.0, 20.0), (60.0, 30.0, 20.0), &forms, &|_| 0.0).is_none());
}

#[test]
fn a_change_of_the_document_or_of_the_text_searches_again() {
    let (mut doc, n) = page("<input id=d list=l><datalist id=l><option value=ab><option value=abc></datalist>");
    let mut list = List::suggestions(&doc, n, "a").unwrap();
    list.press(&doc, n, Some(Press::Move(Move::Down)), 8);
    assert!(list.refresh(&doc, n, "abc"));
    assert_eq!((values(&doc, &list), list.hover), (vec!["abc".into()], None));
    let option = list.suggest.as_ref().unwrap().nodes[0];
    doc.set_attr(option, "value", "xyz");
    assert!(!list.refresh(&doc, n, "abc"));
}

#[test]
fn marks_of_a_range() {
    let (doc, n) = page(
        "<input type=range id=d list=l><datalist id=l><option value=0><option value=25><option value=73><option value=300><option value=abc><option disabled value=10></datalist>",
    );
    assert_eq!(suggest::marks(&doc, n), [0.0, 0.25, 0.73]);
    // Con el raton a 5 px o menos de una marca (216 px de ancho: 200 de recorrido), a ella.
    let mut forms = Forms::default();
    forms.register(&doc, n);
    for (at, value) in [(24.0, 25.0), (75.0, 73.0), (70.0, 70.0), (99.0, 99.0)] {
        suggest::drag_range(&mut forms, &doc, n, 8.0 + 2.0 * at, 216.0);
        assert_eq!(forms.range_value(&doc, n), value, "{at}");
    }
}

#[test]
fn accepting_writes_the_value() {
    let (doc, n) = page("<input id=d list=l maxlength=4 value=ab><datalist id=l><option value=abcdef></datalist>");
    let mut forms = Forms::default();
    forms.register(&doc, n);
    let option = List::suggestions(&doc, n, "ab").unwrap().option(&doc, n, 0).unwrap();
    assert!(suggest::accept(&mut forms, &doc, n, option));
    assert_eq!(forms.text(n).as_deref(), Some("abcd"));
}
