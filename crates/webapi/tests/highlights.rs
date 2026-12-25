//! `CSS.highlights`: lo que cuesta publicarlo.
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn anadir_rangos_uno_a_uno_no_copia_la_lista_cada_vez() {
    let (mut w, _s) = window_with("<!DOCTYPE html><p id=p>texto</p>", Default::default());
    check(
        &mut w,
        "var t = document.getElementById('p').firstChild, h = new Highlight();
         self.add = n => { for (let i = 0; i < n; i++) { const r = new Range(); r.setStart(t, 0); r.setEnd(t, 1); h.add(r) } };
         CSS.highlights.set('a', h); add(2000); eq(h.size, 2000);",
    );
    assert_eq!(w.highlight_work(), 0.0);
    assert_eq!(w.highlights()[0].ranges.len(), 2000);
    assert_eq!(w.highlight_work(), 2000.0);
    // Sin cambios no se rehace; con uno, una vez.
    w.highlights();
    assert_eq!(w.highlight_work(), 2000.0);
    check(&mut w, "add(1);");
    assert_eq!(w.highlights()[0].ranges.len(), 2001);
    assert_eq!(w.highlight_work(), 4001.0);
}
