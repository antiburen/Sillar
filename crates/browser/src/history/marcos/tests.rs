use super::*;
use crate::app::tab::Transition;
use crate::history::MAX_ENTRIES;
use rsm_host::FrameLeft;

const FRAME: FrameDoc = FrameDoc { page: 7, doc: 70 };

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

fn change(t: &mut Tab, frame: FrameDoc, n: u32, replace: bool) -> bool {
    let left = FrameLeft { key: "primera".into(), id: "primera".into(), url: "https://m.test/".into() };
    let url = format!("https://m.test/#{n}");
    let (key, id) = (format!("k{n}"), format!("i{n}"));
    t.frame_changed(frame, FrameChange { url, replace, key, id, state: Vec::new(), history_state: vec![n as u8], left }).is_some()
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
    assert_eq!((restores[0].url.as_str(), restores[0].index, restores[0].view.history_state.0.as_slice()), ("https://m.test/#1", 1, [1u8].as_slice()));
    assert!(same_item(&t.entries[3], &t.entries[2]));
    assert_eq!(t.past_unchanged(2, true, |_| true), 2);
    // Un reemplazo vale para todas las entradas que compartian ese estado.
    t.index = Some(2);
    assert!(change(&mut t, FRAME, 9, true));
    assert_eq!(column(&t), (vec!["".into(), "#9".into(), "#2".into()], 1));
    // Otro marco del mismo documento tiene su columna, sin tocar la del primero.
    let other = FrameDoc { page: 8, doc: 80 };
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
    let other = FrameDoc { page: 8, doc: 80 };
    let mut t = tab(&["https://a.test/", "https://b.test/"]);
    t.user_activates();
    push(&mut t, 1);
    assert_eq!(t.frames_ahead(), []);
    t.index = Some(1);
    assert_eq!(t.frames_ahead(), [FRAME]);
    // Lo anade otro marco: se corta la entrada del primero.
    let left = FrameLeft { key: "o".into(), id: "o".into(), url: "https://o.test/".into() };
    let push_other =
        FrameChange { url: "https://o.test/#1".into(), replace: false, key: "o1".into(), id: "o1".into(), state: Vec::new(), history_state: Vec::new(), left };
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
    let left = FrameLeft { key: "primera".into(), id: "primera".into(), url: "https://m.test/".into() };
    let change =
        FrameChange { url: "https://m.test/#1".into(), replace: false, key: "k1".into(), id: "i1".into(), state: Vec::new(), history_state: Vec::new(), left };
    t.user_activates();
    assert_eq!(t.frame_changed(FRAME, change), Some(vec![FRAME]));
    assert_eq!((t.entries.len(), column(&t)), (2, (vec!["#1".to_string()], 0)));
    assert_eq!(t.frame_entry_with_key(FRAME, "k1"), None);
    let answer = |t: &Tab, key: &str| {
        let v = t.sync_view(Some(FRAME), Some(key.into())).unwrap();
        (v.kind, v.position, v.length, v.current, v.entries.into_iter().map(|e| (e.key, e.url)).collect::<Vec<_>>(), v.from.unwrap().key)
    };
    // La de otro marco: se la anade este y aquel la pide.
    let other = FrameDoc { page: 8, doc: 80 };
    let left = FrameLeft { key: "ajena".into(), id: "ajena".into(), url: "https://o.test/".into() };
    let push_other =
        FrameChange { url: "https://o.test/#1".into(), replace: false, key: "o1".into(), id: "o1".into(), state: Vec::new(), history_state: Vec::new(), left };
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
