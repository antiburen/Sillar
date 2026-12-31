use super::*;
use crate::app::tab::Transition;
use crate::history::MAX_ENTRIES;
use crate::profile::SessionFrames;
use sillar_host::Asked;
use sillar_protocol::limits;

const FRAME: FrameId = 7;

/// Lo que mostraba un marco antes de un cambio dentro de su documento.
fn shown(name: &str, url: &str) -> FrameShown {
    FrameShown { url: url.into(), key: name.into(), id: name.into(), ..Default::default() }
}

/// Un cambio dentro del documento de `left`.
fn within(left: FrameShown, url: &str, key: &str, id: &str, replace: bool) -> FrameChange {
    let new = FrameShown { url: url.into(), key: key.into(), id: id.into(), ..left.clone() };
    FrameChange { left, new, replace, restored: false, place: None, state: Vec::new(), history_state: Vec::new() }
}

fn entry(url: &str, doc: u64) -> Entry {
    Entry { url: Url::parse(url).unwrap(), title: String::new(), favicon: None, post: false, doc: Some((1, doc)), state: Default::default() }
}

/// Una pestana con esas paginas, cada una un documento, y la ultima a la vista.
fn tab(urls: &[&str]) -> Tab {
    let mut t = Tab::new(1);
    t.page = Some(1);
    for (i, u) in urls.iter().enumerate() {
        t.commit_entry(entry(u, i as u64 + 1), Transition::Typed, false);
    }
    t
}

/// El marco va a `#n`.
fn push(t: &mut Tab, n: u32) -> bool {
    change(t, FRAME, n, false)
}

fn change(t: &mut Tab, frame: FrameId, n: u32, replace: bool) -> bool {
    let left = shown("primera", "https://m.test/");
    let change = within(left, &format!("https://m.test/#{n}"), &format!("k{n}"), &format!("i{n}"), replace);
    t.frame_changed(frame, FrameChange { history_state: vec![n as u8], ..change }).is_some()
}

/// Los fragmentos de las entradas que ve el marco estando en la actual, y en cual esta.
fn column(t: &Tab) -> (Vec<String>, u32) {
    let v = t.frame_view(FRAME, t.index.unwrap()).unwrap();
    (v.entries.iter().map(|e| e.url.trim_start_matches("https://m.test/").to_string()).collect(), v.current)
}

/// Donde acaba cada atras de la interfaz desde la actual.
fn back_from_here(t: &mut Tab) -> Vec<usize> {
    let (at, mut path) = (t.index, Vec::new());
    while let Some(j) = t.interface_target(-1) {
        t.index = Some(j);
        path.push(j);
    }
    t.index = at;
    path
}

#[test]
fn what_a_frame_adds_counts_in_the_tab_and_only_the_frame_sees_it() {
    let mut t = tab(&["https://a.test/", "https://b.test/"]);
    for n in 1..=2 {
        t.user_activates();
        assert!(push(&mut t, n));
    }
    assert_eq!((t.entries.len(), t.index), (4, Some(3)));
    assert_eq!(column(&t), (vec!["".into(), "#1".into(), "#2".into()], 2));
    let top = t.history_view();
    assert_eq!((top.entries.len(), top.position, top.length), (1, 3, 4));
    // Atras: el marco vuelve a `#1` y la pagina no se entera.
    let restores = t.frame_restores(3, 2, |_| true);
    assert_eq!(restores.len(), 1);
    assert_eq!(
        (restores[0].item.url.as_str(), restores[0].view.current, restores[0].view.history_state.0.as_slice()),
        ("https://m.test/#1", 1, [1u8].as_slice())
    );
    assert!(same_item(&t.entries[3], &t.entries[2]));
    assert_eq!(t.past_unchanged(2, true, |_| true), 2);
    // Un reemplazo vale para todas las entradas que compartian ese estado.
    t.index = Some(2);
    assert!(change(&mut t, FRAME, 9, true));
    assert_eq!(column(&t), (vec!["".into(), "#9".into(), "#2".into()], 1));
    // Otro marco del mismo documento tiene su columna, sin tocar la del primero.
    let other: FrameId = 8;
    t.user_activates();
    assert!(change(&mut t, other, 5, false));
    assert_eq!((t.entries.len(), column(&t)), (4, (vec!["".into(), "#9".into()], 1)));
    assert_eq!(t.frame_view(other, 3).unwrap().current, 1);
    // Por su clave, entre las suyas.
    assert_eq!((t.frame_entry_with_key(FRAME, "primera"), t.frame_entry_with_key(FRAME, "k5")), (Some(1), None));
}

#[test]
fn a_frame_gets_one_entry_that_counts_per_gesture_and_a_later_gesture_does_not_bring_the_rest_back() {
    let mut t = tab(&["https://a.test/", "https://b.test/"]);
    t.user_activates();
    for n in 0..1000 {
        assert!(push(&mut t, n));
    }
    // De la ultima, un solo atras: a donde estaba el usuario al hacer el gesto.
    assert_eq!(back_from_here(&mut t), [1, 0]);
    t.user_activates();
    assert_eq!(back_from_here(&mut t), [1, 0]);
    assert!(t.entries.len() <= MAX_FRAME_ENTRIES + 2, "{}", t.entries.len());
    assert_eq!(t.entries[0].url.host_str(), Some("a.test"));
    // Sin ningun gesto, atras se va de la pagina.
    let mut t = tab(&["https://a.test/", "https://b.test/"]);
    t.activated = false;
    push(&mut t, 1);
    push(&mut t, 2);
    assert_eq!(back_from_here(&mut t), [0]);
}

#[test]
fn frames_never_drop_the_entries_of_the_user() {
    // La pestana llena de paginas del usuario: los marcos no hacen sitio con ellas.
    let urls: Vec<String> = (0..MAX_ENTRIES).map(|i| format!("https://p{i}.test/")).collect();
    let mut t = tab(&urls.iter().map(String::as_str).collect::<Vec<_>>());
    for n in 0..300 {
        t.user_activates();
        push(&mut t, n);
    }
    assert_eq!(t.entries.len(), MAX_ENTRIES);
    let kept: Vec<&str> = t.entries.iter().map(|e| e.url.as_str()).collect();
    assert_eq!(kept, urls.iter().map(String::as_str).collect::<Vec<_>>());
    // Sin gesto, tampoco cortan lo que el usuario tiene delante.
    let mut t = tab(&["https://a.test/", "https://b.test/", "https://c.test/"]);
    t.index = Some(1);
    t.entries[1].doc = Some((1, 2));
    push(&mut t, 1);
    assert_eq!((t.entries.len(), t.index), (3, Some(1)));
    assert_eq!(t.entries[2].url.host_str(), Some("c.test"));
}

/// Cortar entradas por delante cambia la lista de los marcos que estaban en ellas, y solo la suya.
#[test]
fn cutting_forward_entries_names_the_frames_that_lose_theirs() {
    let other: FrameId = 8;
    let mut t = tab(&["https://a.test/", "https://b.test/"]);
    t.user_activates();
    push(&mut t, 1);
    assert_eq!(t.frames_ahead(), []);
    t.index = Some(1);
    assert_eq!(t.frames_ahead(), [FRAME]);
    // Lo anade otro marco: se corta la entrada del primero.
    let push_other = within(shown("o", "https://o.test/"), "https://o.test/#1", "o1", "o1", false);
    t.user_activates();
    assert_eq!(t.frame_changed(other, push_other), Some(vec![FRAME]));
    assert_eq!(column(&t), (vec![String::new()], 0));
}

/// Sin sitio, lo que el marco anade sustituye, y es a el a quien se le manda la lista. Una clave que
/// no tiene (inventada, de otro marco o ya quitada) se contesta con la misma lista.
#[test]
fn a_full_tab_replaces_and_every_unknown_key_gets_the_same_answer() {
    let mut t = tab(&["https://a.test/", "https://b.test/"]);
    t.max_entries = 2;
    let change = within(shown("primera", "https://m.test/"), "https://m.test/#1", "k1", "i1", false);
    t.user_activates();
    assert_eq!(t.frame_changed(FRAME, change), Some(vec![FRAME]));
    assert_eq!((t.entries.len(), column(&t)), (2, (vec!["#1".to_string()], 0)));
    assert_eq!(t.frame_entry_with_key(FRAME, "k1"), None);
    let answer = |t: &Tab, key: &str| {
        let v = t.sync_view(Some(FRAME), Some(key.into())).unwrap();
        (v.kind, v.position, v.length, v.current, v.entries.into_iter().map(|e| (e.key, e.url)).collect::<Vec<_>>(), v.from.unwrap().key)
    };
    // La de otro marco: se la anade este y aquel la pide.
    let other: FrameId = 8;
    let push_other = within(shown("ajena", "https://o.test/"), "https://o.test/#1", "o1", "o1", false);
    t.user_activates();
    assert!(t.frame_changed(other, push_other).is_some());
    assert_eq!(t.frame_entry_with_key(FRAME, "ajena"), None);
    let foreign = answer(&t, "ajena");
    let (invented, trimmed) = (answer(&t, "nada"), answer(&t, "k1"));
    assert_eq!((&foreign.0, &foreign.4, foreign.1, foreign.2, foreign.3), (&invented.0, &invented.4, invented.1, invented.2, invented.3));
    assert_eq!((&invented.0, &invented.4), (&5, &vec![("primera".to_string(), "https://m.test/#1".to_string())]));
    assert_eq!((invented.0, invented.1, invented.2, invented.3, invented.4), (trimmed.0, trimmed.1, trimmed.2, trimmed.3, trimmed.4));
    assert_eq!((invented.5.as_str(), trimmed.5.as_str()), ("nada", "k1"));
}

#[test]
fn going_back_over_a_frame_that_is_gone_does_not_leave_the_document() {
    let mut t = tab(&["https://a.test/", "https://b.test/"]);
    for n in 1..=3 {
        t.user_activates();
        push(&mut t, n);
    }
    // `history.go` gasta un paso por entrada aunque no cambie nada.
    assert_eq!(t.past_unchanged(3, false, |_| false), 3);
    // Con el marco, un paso; sin el, ninguno cambia nada y se queda en el documento.
    assert_eq!(t.past_unchanged(3, true, |_| true), 3);
    assert_eq!(t.past_unchanged(3, true, |_| false), 1);
    t.index = Some(1);
    assert_eq!(t.past_unchanged(0, true, |_| false), 0);
    // Al cargarse de nuevo el documento, las entradas que solo eran de sus marcos se juntan.
    t.entries[1].doc = Some((1, 9));
    t.settle_document();
    assert_eq!((t.entries.len(), t.index), (2, Some(1)));
}

#[test]
fn the_page_replacing_its_state_changes_the_entries_its_frames_added() {
    let mut t = tab(&["https://a.test/"]);
    t.user_activates();
    push(&mut t, 1);
    let state = EntryState { history_state: vec![5], id: "nueva".into(), ..Default::default() };
    t.commit_same_document(Url::parse("https://a.test/otra").unwrap(), true, state);
    assert!(same_item(&t.entries[0], &t.entries[1]));
    assert!(t.entries.iter().all(|e| e.url.path() == "/otra" && e.state.history_state == [5]));
    assert_eq!(column(&t), (vec!["".into(), "#1".into()], 1));
    // La pagina anade una: sus marcos siguen como estaban.
    t.commit_same_document(Url::parse("https://a.test/mas").unwrap(), false, EntryState::default());
    assert_eq!((t.history_view().entries.len(), t.history_view().position), (2, 2));
    assert_eq!(column(&t), (vec!["".into(), "#1".into()], 1));
}

/// El marco `frame`, escrito en el HTML como numero `n` dentro de `parent` y cargado desde la
/// red a peticion de `from`, anade una entrada con un gesto.
fn add(t: &mut Tab, frame: FrameId, url: &str, parent: &str, from: &str) -> bool {
    let asked = Asked { initiator: Some(Url::parse(from).unwrap().origin()), ..Asked::unknown() };
    let origin = Url::parse(url).unwrap().origin().serialize();
    let left = FrameShown { source: FrameSource::Url(Arc::new(asked)), origin, ..shown("primera", url) };
    let place = Arc::new(Place { path: vec![frame], name: String::new(), parent: parent.into() });
    let change = within(left, &format!("{url}#1"), &format!("k{frame}"), &format!("i{frame}"), false);
    t.user_activates();
    t.frame_changed(frame, FrameChange { place: Some(place), ..change }).is_some()
}

#[test]
fn the_columns_of_frames_that_never_came_back_make_room_for_new_ones() {
    let mut t = tab(&["https://a.test/"]);
    for frame in 1..=MAX_SUBFRAMES as FrameId {
        assert!(add(&mut t, frame, "https://m.test/", "", "https://a.test/"));
    }
    // Se vuelve al documento y ninguno de sus marcos vuelve.
    for e in &mut t.entries {
        e.state.subframes.set_aside();
    }
    // Los de ahora siguen anadiendo entradas, aunque sean tantos como columnas caben.
    for frame in 101..=100 + MAX_SUBFRAMES as FrameId {
        assert!(add(&mut t, frame, "https://m.test/", "", "https://a.test/"), "marco {frame}");
        assert_eq!(t.entries[t.index.unwrap()].state.subframes.get(frame).map(|i| i.url.as_str()), Some("https://m.test/#1"));
    }
    // Con todas de marcos de la pagina ya no cabe otra.
    assert!(!add(&mut t, 200, "https://m.test/", "", "https://a.test/"));
}

/// Lo que se escribiria de la entrada actual de cada pestana, con su distancia a la actual.
fn saved_frames(tabs: &[(&Tab, u32)], room: usize, forgotten: &dyn Fn(&str) -> bool) -> Vec<SessionFrames> {
    let wanted = tabs.iter().enumerate().map(|(i, &(tab, far))| {
        let saved = SessionFrames { window: 0, tab: i as u32, url: "https://a.test/".into(), entry: 0, steps: Vec::new(), current: 0 };
        Wanted { tab, at: tab.index.unwrap(), far, saved }
    });
    frames_for_disk(wanted.collect(), room, forgotten)
}

#[test]
fn the_frames_of_forgotten_sites_do_not_reach_the_disk_and_the_others_do_not_name_them() {
    let mut t = tab(&["https://a.test/"]);
    assert!(add(&mut t, 1, "https://m.test/", "", "https://b.test/"));
    assert!(add(&mut t, 2, "https://www.b.test/secreto", "", "https://a.test/"));
    assert!(add(&mut t, 3, "https://m.test/dentro", "https://b.test/p", "https://a.test/"));
    let got = saved_frames(&[(&t, 0)], 1 << 20, &|h| h.ends_with("b.test"));
    let frames: Vec<_> = got.iter().flat_map(|s| s.steps.iter().flatten()).collect();
    assert!(!frames.is_empty());
    assert!(frames.iter().all(|f| f.url.starts_with("https://m.test/#") || f.url == "https://m.test/"), "{frames:?}");
    assert!(frames.iter().all(|f| f.asked.initiator.as_deref() == Some("null") && !format!("{f:?}").contains("b.test")));
    // Al restaurar, quien los pidio es un origen opaco, no el navegador.
    for (_, item) in run_from_disk(&got[0].steps, 0).iter().flat_map(|c| &c.0) {
        let FrameSource::Url(asked) = &item.source else { panic!("{:?}", item.source) };
        assert!(asked.initiator.as_ref().is_some_and(|o| o.is_opaque()));
    }
}

/// Una sesion de una version que guardaba nombres mas largos: el lugar tiene que salir igual que el
/// que se calcula al volver a la pagina, o el marco no se repone.
#[test]
fn a_long_name_saved_by_an_older_version_gives_the_same_place_as_the_page() {
    let mut t = tab(&["https://a.test/"]);
    assert!(add(&mut t, 1, "https://m.test/", "", "https://a.test/"));
    let mut got = saved_frames(&[(&t, 0)], 1 << 20, &|_| false);
    let long = "n".repeat(limits::MAX_FRAME_NAME + 1);
    got[0].steps.iter_mut().flatten().for_each(|f| f.name = long.clone());
    let frame = got[0].steps.iter().flatten().next().unwrap();
    let place = Place::new(frame.path.clone(), &long, frame.parent.clone());
    let back = run_from_disk(&got[0].steps, 0);
    let places: Vec<_> = back.iter().flat_map(|c| &c.0).map(|(_, item)| item.place.as_deref()).collect();
    assert!(!places.is_empty() && places.iter().all(|p| *p == Some(&place)), "{places:?}");
}

#[test]
fn what_does_not_fit_on_disk_is_the_frames_of_the_entries_farthest_from_the_current_one() {
    let (mut near, mut far) = (tab(&["https://a.test/"]), tab(&["https://a.test/"]));
    assert!(add(&mut near, 1, "https://cerca.test/", "", "https://a.test/"));
    assert!(add(&mut far, 1, "https://lejos.test/", "", "https://a.test/"));
    let all = saved_frames(&[(&far, 1), (&near, 0)], 1 << 20, &|_| false);
    assert_eq!(all.iter().map(|s| s.tab).collect::<Vec<_>>(), [1, 0]);
    let one = saved_frames(&[(&far, 1), (&near, 0)], 400, &|_| false);
    assert_eq!(one.iter().map(|s| s.tab).collect::<Vec<_>>(), [1]);
    assert!(saved_frames(&[(&near, 0)], 40, &|_| false).is_empty());
    // Lo restaurado de dos entradas no comparte documentos ni columnas.
    let (a, b) = (run_from_disk(&all[0].steps, 0), run_from_disk(&all[0].steps, 1));
    assert!(a[0].0[0].0 != b[0].0[0].0 && a[0].0[0].1.doc != b[0].0[0].1.doc);
}

#[test]
fn deleting_the_data_of_a_site_removes_its_frames_from_every_entry() {
    let mut t = tab(&["https://a.test/"]);
    assert!(add(&mut t, 1, "https://m.test/", "", "https://a.test/"));
    assert!(add(&mut t, 2, "https://b.test/", "", "https://a.test/"));
    assert!(add(&mut t, 3, "https://m.test/dentro", "https://b.test/p", "https://a.test/"));
    for e in &mut t.entries {
        e.state.subframes.forget_sites(&|u| u.host_str() == Some("b.test"));
    }
    let left: Vec<FrameId> = t.entries.iter().flat_map(|e| e.state.subframes.0.iter().map(|(f, _)| *f)).collect();
    assert!(!left.is_empty() && left.iter().all(|&f| f == 1), "{left:?}");
}

/// El marco `frame`, escrito en el HTML dentro de `parent`, pasa de `from`, visitada en `then`,
/// a `to`, visitada en `now`, con una entrada nueva o sustituyendo.
fn visit(t: &mut Tab, frame: FrameId, (from, then): (&str, i64), (to, now): (&str, i64), parent: &str, replace: bool) {
    let source = FrameSource::Url(Arc::new(Asked::unknown()));
    let left = FrameShown { source, visited: then, ..shown(from, from) };
    let mut change = within(left, to, to, to, replace);
    change.new.visited = now;
    change.place = Some(Arc::new(Place { path: vec![frame], name: String::new(), parent: parent.into() }));
    t.user_activates();
    assert!(t.frame_changed(frame, change).is_some());
    if !replace {
        let at = t.index.unwrap();
        t.entries[at].state.visited = now;
    }
}

/// Las direcciones de `frame` en cada entrada de la pestana ("-" donde no tiene columna).
fn seen(t: &Tab, frame: FrameId) -> Vec<String> {
    t.entries.iter().map(|e| e.state.subframes.get(frame).map_or_else(|| "-".into(), |i| i.url.clone())).collect()
}

/// Las direcciones de marcos, y las de quien los contiene, que se escribirian.
fn on_disk(t: &Tab) -> Vec<String> {
    let got = saved_frames(&[(t, 0)], 1 << 20, &|_| false);
    got.iter().flat_map(|s| s.steps.iter().flatten()).flat_map(|f| [f.url.clone(), f.parent.clone()]).collect()
}

#[test]
fn deleting_a_period_of_history_takes_what_the_frames_visited_in_it() {
    let mut t = tab(&["https://a.test/"]);
    t.entries[0].state.visited = 100;
    visit(&mut t, 1, ("a0", 100), ("a1", 200), "", false);
    visit(&mut t, 2, ("b0", 100), ("b1", 300), "", false);
    // El primero sustituye: la entrada a la vista y la anterior comparten lo nuevo, y el segundo
    // esta dentro de un documento de esa direccion.
    visit(&mut t, 1, ("a1", 200), ("reciente", 2000), "", true);
    assert_eq!(seen(&t, 1), ["a0", "reciente", "reciente"]);
    assert!(on_disk(&t).contains(&"reciente".to_string()));
    t.forget_since(1000);
    assert_eq!(t.index, Some(2));
    assert_eq!(seen(&t, 1), ["a0", "-", "reciente"], "lo anterior sigue, lo del periodo solo a la vista");
    assert_eq!(seen(&t, 2), ["b0", "b0", "b1"]);
    let disk = on_disk(&t);
    assert!(!disk.iter().any(|u| u == "reciente") && disk.iter().any(|u| u == "b1"), "{disk:?}");
    // Lo que el marco anade despues no la devuelve a las entradas anteriores ni al disco.
    let later = crate::profile::now() + 10;
    visit(&mut t, 1, ("reciente", 2000), ("despues", later), "", false);
    assert_eq!(seen(&t, 1), ["a0", "-", "reciente", "despues"]);
    let disk = on_disk(&t);
    assert!(!disk.iter().any(|u| u == "reciente") && disk.iter().any(|u| u == "despues"), "{disk:?}");
    // Un marco que aun no tenia columna y estaba en algo de aquel periodo: solo la entrada que
    // deja la lleva.
    visit(&mut t, 3, ("tambien", 2000), ("c1", later), "", false);
    assert_eq!(seen(&t, 3), ["-", "-", "-", "tambien", "c1"]);
    assert!(!on_disk(&t).contains(&"tambien".to_string()));
}

#[test]
fn a_frame_inside_a_document_whose_address_was_deleted_goes_with_it() {
    let mut t = tab(&["https://a.test/"]);
    t.entries[0].state.visited = 100;
    visit(&mut t, 1, ("p0", 100), ("p1", 200), "", false);
    visit(&mut t, 2, ("h0", 100), ("h1", 200), "secreto", false);
    visit(&mut t, 1, ("p1", 200), ("secreto", 2000), "", true);
    visit(&mut t, 3, ("m0", 100), ("m1", 200), "", false);
    t.forget_since(1000);
    let here = t.index.unwrap();
    assert!(seen(&t, 2)[..here].iter().all(|u| u == "-"), "{:?}", seen(&t, 2));
    assert!(!on_disk(&t).contains(&"secreto".to_string()), "{:?}", on_disk(&t));
}

#[test]
fn a_traversal_does_not_count_as_a_visit_and_the_time_goes_to_disk() {
    let mut t = tab(&["https://a.test/"]);
    visit(&mut t, 1, ("a0", 100), ("a1", 200), "", false);
    let at = t.index.unwrap();
    let item = t.entries[at].state.subframes.get(1).unwrap().clone();
    let again = |url: &str| {
        let new = FrameShown { url: url.into(), visited: 5000, ..item.shown() };
        FrameChange { left: item.shown(), new, replace: true, restored: true, place: None, state: Vec::new(), history_state: Vec::new() }
    };
    t.frame_changed(1, again("a1"));
    assert_eq!(t.entries[at].state.subframes.get(1).map(|i| i.visited), Some(200));
    let saved = saved_frames(&[(&t, 0)], 1 << 20, &|_| false);
    let back = run_from_disk(&saved[0].steps, 0);
    assert_eq!(back.iter().map(|c| c.0[0].1.visited).collect::<Vec<_>>(), [100, 200]);
    // Si llega otra cosa (una redireccion), esa si se visita ahora.
    t.frame_changed(1, again("otra"));
    assert_eq!(t.entries[at].state.subframes.get(1).map(|i| (i.url.as_str(), i.visited)), Some(("otra", 5000)));
}
