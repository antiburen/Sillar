//! Muchos hilos a la vez y arboles que nadie mandaria de buena fe.

use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

#[test]
fn many_threads_ask_while_the_tree_changes_and_the_window_goes() {
    let (el, window) = hidden_window();
    let mut tab = tab();
    let (mut uia, actions) = ready(&window, &tab);
    let top = object(&uia, Element::Window);
    let kept = walk(&top);
    let stop = Arc::new(AtomicBool::new(false));
    let (started, all_started) = std::sync::mpsc::channel();
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let (top, kept, stop, started) = (top.clone(), kept.clone(), stop.clone(), started.clone());
            std::thread::spawn(move || {
                let mut rounds = 0;
                let allowed = |hr: HRESULT| [0, UIA_E_ELEMENTNOTAVAILABLE, UIA_E_ELEMENTNOTENABLED, UIA_E_INVALIDOPERATION].contains(&hr);
                while !stop.load(Ordering::Relaxed) || rounds < 3 {
                    for p in &kept {
                        for id in [NAME, FRAMEWORK_ID, IS_OFFSCREEN, HAS_KEYBOARD_FOCUS, VALUE_VALUE, CONTROL_TYPE] {
                            assert!(property(p, id).err().is_none_or(allowed));
                        }
                        let _ = navigate(p, NEXT);
                        let _ = navigate(p, PARENT);
                        let _ = rect(p);
                        assert!(allowed(call(&as_interface(p, &IID_INVOKE), 3)));
                    }
                    let mut next = from_point(&top, 100.0, 100.0).ok().flatten();
                    next = next.or_else(|| navigate(&top, FIRST).ok().flatten());
                    while let Some(p) = next {
                        next = navigate(&p, FIRST).ok().flatten();
                    }
                    if rounds == 0 {
                        started.send(()).unwrap();
                    }
                    rounds += 1;
                }
            })
        })
        .collect();
    for _ in &threads {
        all_started.recv().unwrap();
    }
    for i in 0..300u32 {
        let kids: &[u32] = if i % 2 == 0 { &[4, 5, 6] } else { &[3, 4, 5, 6] };
        let mut changes = vec![node(2, element(Role::Toolbar, (0.0, 0.0, 400.0, 40.0), kids).name(&format!("Barra {i}")))];
        if i % 2 == 1 {
            changes.push(node(3, element(Role::Button, (0.0, 0.0, 40.0, 40.0), &[]).name("Atras").state(States::CLICKABLE)));
        }
        changes.push(Change::Focus(Some(NodeId(4))));
        let changes = tab.apply(UI, changes, u64::from(i)).unwrap();
        uia.update(&tab, UI, &changes);
        el.pump();
    }
    // La ventana se va con los hilos preguntando.
    drop(window);
    el.pump();
    stop.store(true, Ordering::Relaxed);
    for t in threads {
        t.join().unwrap();
    }
    for p in &kept {
        assert_gone(p);
    }
    drop(uia);
    drop(actions);
}

#[test]
fn a_deep_wide_tree_with_odd_strings() {
    let (_el, window) = hidden_window();
    let depth = sillar_a11y::limits::MAX_DEPTH as u32;
    let wide = 20_000u32;
    let mut changes = vec![node(1, element(Role::Document, (0.0, 0.0, 100.0, 100.0), &[2, 100_000]))];
    // Una cadena hasta el tope de hondura.
    for id in 2..depth {
        changes.push(node(id, element(Role::Group, (0.0, 0.0, 100.0, 100.0), &[id + 1])));
    }
    let odd = "a\0b\u{FFFF}\u{1F600};=\\";
    changes.push(node(depth, element(Role::Button, (0.0, 0.0, 10.0, 10.0), &[]).name(odd).str(StrKey::Placeholder, odd)));
    let many: Vec<u32> = (100_001..100_001 + wide).collect();
    changes.push(node(100_000, element(Role::List, (-1e6, -1e6, 1.0, 1.0), &many)));
    let long = "x".repeat(32 * 1024);
    changes.extend(many.iter().map(|&id| {
        let data = if id == 100_001 { NodeData::text(&long) } else { element(Role::ListItem, (1e6, 1e6, 1e6, 1e6), &[]) };
        node(id, data)
    }));
    let mut tab = TabTree::new();
    tab.add_document(PAGE);
    tab.set_main(PAGE);
    tab.apply(PAGE, changes, 0).unwrap();
    let (uia, _) = ready(&window, &tab);
    let top = object(&uia, Element::Window);
    let mut deepest = top.clone();
    let mut levels = 0;
    while let Some(child) = navigate(&deepest, FIRST).unwrap() {
        (deepest, levels) = (child, levels + 1);
    }
    assert_eq!(levels, depth);
    assert_eq!(property(&deepest, NAME).unwrap(), Got::Str(odd.into()));
    assert_eq!(string(&deepest, ARIA_PROPERTIES), "placeholder=a\0b\u{FFFF}\u{1F600}\\;\\=\\\\;");
    let (x, y) = window.client_to_screen(1, 1);
    assert_eq!(string(&from_point(&top, f64::from(x), f64::from(y)).unwrap().unwrap(), NAME), odd);
    let list = navigate(&navigate(&top, FIRST).unwrap().unwrap(), LAST).unwrap().unwrap();
    let mut item = navigate(&list, FIRST).unwrap().unwrap();
    assert_eq!(string(&item, NAME).len(), long.len());
    let mut count = 1;
    while let Some(next) = navigate(&item, NEXT).unwrap() {
        (item, count) = (next, count + 1);
    }
    assert_eq!(count, wide);
    rect(&item).unwrap();
}
