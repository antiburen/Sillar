use crate::effect::suggested;
use crate::page::{State, items, offset_without, without};
use crate::session::{EVERY, PATIENCE, Send, Session};
use crate::source::{Kind, find};
use crate::target::{Context, Dropped, Event, Target, Tree};
use crate::{Allowed, Effect, MAX_BYTES, MAX_ITEMS, Mods, Offer, edge};
use std::time::{Duration, Instant};

#[test]
fn effects_follow_the_keys_and_what_the_source_allows() {
    let all = Allowed::from_name("all");
    let none = Mods::default();
    let ctrl = Mods { ctrl: true, ..none };
    let shift = Mods { shift: true, ..none };
    let both = Mods { ctrl: true, shift: true, alt: false };
    assert_eq!(suggested(all, none, false), Effect::Copy);
    assert_eq!(suggested(all, none, true), Effect::Move);
    assert_eq!(suggested(all, ctrl, true), Effect::Copy);
    assert_eq!(suggested(all, shift, false), Effect::Move);
    assert_eq!(suggested(all, both, false), Effect::Link);
    assert_eq!(suggested(Allowed::from_name("link"), none, false), Effect::Link);
    assert_eq!(suggested(Allowed::from_name("copy"), shift, false), Effect::None);
    assert_eq!(suggested(Allowed::from_name("none"), none, false), Effect::None);
    assert_eq!(Allowed::from_name("copyMove").chosen(Effect::Link), Effect::None);
    assert_eq!(Allowed::from_name("nada"), Allowed::default());
    assert_eq!(Allowed::default().name(), "uninitialized");
    assert_eq!(Allowed::from_code(200), Allowed::default());
}

#[test]
fn what_a_drag_carries_is_bounded() {
    let big = "x".repeat(MAX_BYTES / 2 + 1);
    let mut items = vec![("a".to_string(), big.clone()), ("b".to_string(), big), ("c".to_string(), "c".into())];
    items.push(("t".repeat(300), "largo".into()));
    items.extend((0..100).map(|i| (i.to_string(), String::new())));
    let offer = Offer { items, ..Offer::default() }.bounded();
    assert_eq!(offer.items.len(), MAX_ITEMS);
    assert_eq!(offer.items[1].0, "c");
    assert!(offer.items.iter().all(|i| i.0.len() < 300));
    assert!(offer.kinds().iter().all(|i| i.1.is_empty()));
}

#[test]
fn only_the_belt_near_an_edge_scrolls() {
    let r = (0.0, 0.0, 200.0, 40.0);
    assert_eq!(edge::velocity(r, (100.0, 20.0)), (0.0, 0.0));
    assert_eq!(edge::velocity(r, (5.0, 20.0)), (-edge::STEP, 0.0));
    assert_eq!(edge::velocity(r, (199.0, 39.0)), (edge::STEP, edge::STEP));
    // En una caja estrecha la franja es un cuarto.
    assert_eq!(edge::velocity(r, (100.0, 12.0)), (0.0, 0.0));
    assert_eq!(edge::velocity(r, (-1.0, 20.0)), (0.0, 0.0));
}

#[test]
fn a_press_drags_links_images_and_draggable_elements_but_not_what_is_written_in() {
    let doc = sillar_html::parse_document(
        "<div draggable=true id=d><span id=s>uno</span><button id=b>dos</button><input id=i></div>\
         <a href=x id=a><img src=y id=g><b id=n>n</b></a><a href=x draggable=false id=no>no</a><p id=p>tres</p>\
         <div draggable=true><div contenteditable id=e>cuatro</div></div><img id=vacia><select draggable=true id=sel></select>\
         <div contenteditable draggable=true id=ed>cinco</div>",
        sillar_html::ParserOptions::default(),
    );
    let at =
        |id: &str| find(&doc, doc.element_by_id(id).unwrap(), false, &|_| None).map(|(n, k)| (doc.element(n).unwrap().attr("id").unwrap_or("").to_string(), k));
    let d = |k| Some(("d".to_string(), k));
    assert_eq!(at("s"), d(Kind::Element));
    assert_eq!(at("b"), d(Kind::Element));
    assert_eq!(at("i"), None);
    assert_eq!(at("g"), Some(("g".into(), Kind::Image)));
    assert_eq!(at("n"), Some(("a".into(), Kind::Link)));
    assert_eq!(at("no"), None);
    assert_eq!(at("p"), None);
    assert_eq!(at("e"), None);
    assert_eq!(at("vacia"), None);
    assert_eq!(at("sel"), None);
    assert_eq!(at("ed"), None);
    let p = doc.element_by_id("p").unwrap();
    assert_eq!(find(&doc, p, true, &|_| None), Some((p, Kind::Selection)));
}

/// Elementos que son numeros: los pares cancelan `dragenter`, `dragover` y `drop` (el 6, no el
/// `drop`) y el 9 es un campo.
#[derive(Default)]
struct Page(Vec<String>);

impl Tree for Page {
    type Node = u32;

    fn fire(&mut self, event: Event, node: &u32, related: Option<&u32>, effect: Effect) -> (bool, Effect) {
        let related = related.map_or_else(|| "-".to_string(), u32::to_string);
        self.0.push(format!("{} {node} {related} {}", event.name(), effect.name()));
        (node.is_multiple_of(2) && !(event == Event::Drop && *node == 6), effect)
    }

    fn takes_text(&mut self, node: &u32) -> bool {
        *node == 9
    }
}

#[test]
fn the_target_changes_in_the_order_of_the_standard() {
    let mut page = Page::default();
    let mut target = Target::default();
    let cx = Context { has_text: true, ..Context::default() };
    let take = |page: &mut Page| std::mem::take(&mut page.0).join(", ");

    assert_eq!(target.over(&mut page, Some(2), &cx), Effect::Copy);
    assert_eq!(take(&mut page), "dragenter 2 - copy, dragover 2 - copy");
    // Quieto, solo `dragover`.
    target.over(&mut page, Some(2), &cx);
    assert_eq!(take(&mut page), "dragover 2 - copy");
    // El destino es lo que hay debajo aunque no cancele nada.
    assert_eq!(target.over(&mut page, Some(3), &cx), Effect::None);
    assert_eq!(take(&mut page), "dragenter 3 2 copy, dragleave 2 3 none, dragover 3 - copy");
    assert_eq!(target.current(), Some(&3));
    // Un campo admite texto sin que la pagina haga nada.
    assert_eq!(target.over(&mut page, Some(9), &cx), Effect::Copy);
    assert_eq!(take(&mut page), "dragenter 9 3 copy, dragleave 3 9 none, dragover 9 - copy");
    assert_eq!(target.drop(&mut page, &cx), Dropped { effect: Effect::Copy, insert: Some(9) });
    assert_eq!(take(&mut page), "drop 9 - copy");
    assert_eq!(target.current(), None);
    // Sin efecto no hay `drop`.
    target.over(&mut page, Some(3), &cx);
    take(&mut page);
    assert_eq!(target.drop(&mut page, &cx), Dropped { effect: Effect::None, insert: None });
    assert_eq!(take(&mut page), "dragleave 3 - none");
    target.over(&mut page, Some(4), &cx);
    take(&mut page);
    target.over(&mut page, None, &cx);
    assert_eq!(take(&mut page), "dragleave 4 - none");
}

#[test]
fn an_unhandled_drop_keeps_the_effect_unless_it_would_lose_moved_text() {
    let mut page = Page::default();
    let mut target = Target::default();
    // Se acepto en `dragover` y nadie cancela `drop`.
    let cx = Context { has_text: true, ..Context::default() };
    target.over(&mut page, Some(6), &cx);
    assert_eq!(target.drop(&mut page, &cx), Dropped { effect: Effect::Copy, insert: None });
    let cx = Context { movable: true, ..cx };
    assert_eq!(target.over(&mut page, Some(6), &cx), Effect::Move);
    assert_eq!(target.drop(&mut page, &cx), Dropped { effect: Effect::None, insert: None });
}

fn sent(out: &mut Vec<Send<u32>>) -> String {
    std::mem::take(out)
        .into_iter()
        .map(|s| match s {
            Send::Step { to, seq, source, over } => format!("step {to} {seq}{}{}", if source { " s" } else { "" }, if over { " o" } else { "" }),
            Send::Leave { to } => format!("leave {to}"),
            Send::Drop { to, seq, effect } => format!("drop {to} {seq} {}", effect.name()),
            Send::End { to, effect } => format!("end {to} {}", effect.name()),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn session(now: Instant) -> (Session<u32>, Vec<Send<u32>>) {
    let offer = Offer { allowed: Allowed::from_name("copyMove"), ..Offer::default() };
    let mut s = Session::new(1, offer, (0, 0), Mods::default(), now);
    let mut out = Vec::new();
    s.tick(now, &mut out);
    (s, out)
}

#[test]
fn a_session_keeps_one_step_in_flight_and_drops_where_it_was_accepted() {
    let t = Instant::now();
    let (mut s, mut out) = session(t);
    assert_eq!(sent(&mut out), "step 1 1 s o");
    // Con uno en vuelo no sale otro, ni por tiempo ni por moverse.
    s.moved((5, 0), Mods::default(), Some(1), t + EVERY, &mut out);
    assert_eq!(sent(&mut out), "");
    s.answered(1, 1, Effect::Move, t + EVERY, &mut out);
    assert_eq!(sent(&mut out), "step 1 2 s o");
    s.answered(1, 2, Effect::Move, t + EVERY, &mut out);
    assert_eq!(sent(&mut out), "");
    // Quieto, se repite.
    s.tick(t + EVERY * 2, &mut out);
    assert_eq!(sent(&mut out), "step 1 3 s o");
    // Una respuesta atrasada o de otro no cuenta.
    s.answered(1, 2, Effect::Copy, t, &mut out);
    s.answered(2, 3, Effect::Copy, t, &mut out);
    assert_eq!(sent(&mut out), "");
    s.answered(1, 3, Effect::Move, t + EVERY * 2, &mut out);
    // A otro documento: el origen lo deja, lanza `drag` y despues le toca al nuevo.
    s.moved((50, 0), Mods::default(), Some(2), t + EVERY * 3, &mut out);
    assert_eq!(sent(&mut out), "leave 1, step 1 4 s");
    s.answered(1, 4, Effect::Copy, t + EVERY * 3, &mut out);
    assert_eq!(sent(&mut out), "step 2 5 o");
    s.answered(2, 5, Effect::Copy, t + EVERY * 3, &mut out);
    s.release(t + EVERY * 3, &mut out);
    assert_eq!(sent(&mut out), "drop 2 6 copy");
    s.answered(2, 6, Effect::Copy, t + EVERY * 3, &mut out);
    assert_eq!(sent(&mut out), "end 1 copy");
    assert!(s.done());
}

#[test]
fn an_effect_the_source_does_not_allow_does_not_drop() {
    let t = Instant::now();
    let (mut s, mut out) = session(t);
    out.clear();
    s.answered(1, 1, Effect::Link, t, &mut out);
    s.release(t, &mut out);
    assert_eq!(sent(&mut out), "leave 1, end 1 none");
}

#[test]
fn releasing_over_a_hung_document_cancels_in_a_second_and_escape_at_once() {
    let t = Instant::now();
    let (mut s, mut out) = session(t);
    out.clear();
    s.release(t + Duration::from_millis(100), &mut out);
    assert_eq!(sent(&mut out), "");
    assert_eq!(s.deadline(), Some(t + PATIENCE));
    s.tick(t + PATIENCE, &mut out);
    assert_eq!(sent(&mut out), "leave 1, end 1 none");
    assert!(s.done() && s.deadline().is_none());

    let (mut s, mut out) = session(t);
    out.clear();
    s.cancel(&mut out);
    assert_eq!(sent(&mut out), "leave 1, end 1 none");

    // Pasado el plazo sin soltar no se le manda nada mas; al pasar a otro, se sigue.
    let (mut s, mut out) = session(t);
    out.clear();
    s.tick(t + PATIENCE, &mut out);
    s.tick(t + PATIENCE * 2, &mut out);
    assert_eq!((sent(&mut out).as_str(), s.deadline()), ("", None));
    s.moved((9, 9), Mods::default(), Some(2), t + PATIENCE * 2, &mut out);
    assert_eq!(sent(&mut out), "leave 1, step 1 2 s");
}

#[test]
fn releasing_after_moving_takes_one_more_step_there() {
    let t = Instant::now();
    let (mut s, mut out) = session(t);
    s.answered(1, 1, Effect::Copy, t, &mut out);
    s.tick(t + EVERY, &mut out);
    s.moved((7, 0), Mods::default(), Some(2), t + EVERY, &mut out);
    s.release(t + EVERY, &mut out);
    out.clear();
    s.answered(1, 2, Effect::Copy, t + EVERY, &mut out);
    assert_eq!(sent(&mut out), "leave 1, step 1 3 s");
    s.answered(1, 3, Effect::None, t + EVERY, &mut out);
    s.answered(2, 4, Effect::Move, t + EVERY, &mut out);
    assert_eq!(sent(&mut out), "step 2 4 o, drop 2 5 move");
}

#[test]
fn a_document_that_goes_away_leaves_the_session() {
    let t = Instant::now();
    let (mut s, mut out) = session(t);
    s.answered(1, 1, Effect::None, t, &mut out);
    s.moved((7, 0), Mods::default(), Some(2), t + EVERY, &mut out);
    s.answered(1, 2, Effect::None, t + EVERY, &mut out);
    out.clear();
    s.gone(2, &mut out);
    assert_eq!(sent(&mut out), "");
    assert!(!s.done());
    s.gone(1, &mut out);
    assert!(s.done());

    let (mut s, mut out) = session(t);
    s.answered(1, 1, Effect::None, t, &mut out);
    s.moved((7, 0), Mods::default(), Some(2), t + EVERY, &mut out);
    s.answered(1, 2, Effect::None, t + EVERY, &mut out);
    s.release(t + EVERY, &mut out);
    out.clear();
    s.gone(2, &mut out);
    assert_eq!(sent(&mut out), "end 1 none");
}

#[test]
fn a_press_becomes_a_drag_at_four_pixels() {
    let mut page = State::<u32, ()>::default();
    page.pressed(true);
    page.at = (10.0, 10.0);
    page.arm(7, Kind::Link);
    page.at = (13.0, 10.0);
    assert_eq!(page.moved(true), None);
    page.at = (10.0, 14.0);
    assert_eq!(page.moved(true), Some((7, Kind::Link)));
    assert_eq!(page.released(), None);
    // Sin el boton ya no.
    page.arm(7, Kind::Link);
    page.at = (40.0, 15.0);
    assert_eq!((page.moved(false), page.moved(true)), (None, None));
    page.arm(7, Kind::Selection);
    assert_eq!(page.released(), Some((7, Kind::Selection)));
}

#[test]
fn what_a_link_an_image_and_a_selection_carry() {
    let kinds = |items: Vec<(String, String)>| items.into_iter().map(|(k, d)| format!("{k}={d}")).collect::<Vec<_>>().join(" ");
    assert_eq!(kinds(items(Kind::Link, Some("http://a/"), None, None, None)), "text/uri-list=http://a/ text/plain=http://a/");
    let image = items(Kind::Image, Some("http://a/i?b&\"c"), Some("http://a/i?b&\"c"), None, None);
    assert_eq!(image[2], ("text/html".into(), "<img src=\"http://a/i?b&amp;&quot;c\">".into()));
    assert_eq!(kinds(items(Kind::Selection, None, None, Some("a".into()), Some("<b>a</b>".into()))), "text/plain=a text/html=<b>a</b>");
    assert!(items(Kind::Element, None, None, None, None).is_empty());
}

#[test]
fn moved_text_leaves_the_place_where_it_was() {
    assert_eq!(without(1, &(2..5)), Some(1));
    assert_eq!(without(8, &(2..5)), Some(5));
    assert_eq!([without(2, &(2..5)), without(5, &(2..5))], [None, None]);
    assert_eq!(offset_without(9, Some(2), 5), 6);
    assert_eq!(offset_without(9, None, 5), 4);
    assert_eq!(offset_without(1, Some(2), 5), 1);
}
