//! La activacion de un `click` (DOM, "dispatch"): tambien la del que despacha un script, por el
//! camino del evento.
#![forbid(unsafe_code)]

mod common;
use common::*;

fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html>{body}<script>var log = []; var click = (e, init) => e.dispatchEvent(new MouseEvent('click', init));</script>"));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    t
}

fn run(t: &mut Test, code: &str) -> String {
    let out = t.js(code);
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    out
}

#[test]
fn un_click_despachado_marca_y_avisa() {
    let mut t = page("<input type=checkbox id=c><input type=radio name=r id=r><input type=checkbox id=d disabled>");
    let watch = "for (const e of [c, r, d]) for (const k of ['input', 'change']) e.addEventListener(k, () => log.push(e.id + k))";
    run(&mut t, watch);
    assert_eq!(run(&mut t, "click(c); click(r); String([c.checked, r.checked, log])"), "true,true,cinput,cchange,rinput,rchange");
    // Cancelado, vuelve a como estaba.
    assert_eq!(run(&mut t, "log = []; c.onclick = e => e.preventDefault(); click(c, { cancelable: true }); String([c.checked, log])"), "true,");
    // La desactivada tambien cambia con el de un script, pero `click()` no le hace nada.
    assert_eq!(run(&mut t, "log = []; click(d); d.click(); String([d.checked, log])"), "true,dinput,dchange");
    // Un `Event` corriente llamado `click` no activa.
    assert_eq!(run(&mut t, "c.onclick = null; c.dispatchEvent(new Event('click')); c.checked"), "true");
}

#[test]
fn cancelado_se_deshace_aunque_cambie_el_tipo() {
    let mut t = page("<input type=checkbox id=c><input type=radio name=g id=a><input type=radio name=g id=b checked>");
    run(&mut t, "for (const e of [c, a]) e.onclick = ev => { e.type = 'date'; ev.preventDefault(); }");
    assert_eq!(run(&mut t, "click(c, { cancelable: true }); click(a, { cancelable: true }); String([c.checked, a.checked, b.checked])"), "false,false,true");
}

#[test]
fn envia_formularios_solo_si_estan_en_el_documento() {
    let mut t = page("<form id=f><button id=b>b</button></form>");
    run(&mut t, "f.onsubmit = e => { log.push('f'); e.preventDefault(); }");
    assert_eq!(run(&mut t, "click(b); b.dispatchEvent(new PointerEvent('click')); String(log)"), "f,f");
    let loose = "const g = document.createElement('form'); g.innerHTML = '<button>x</button>'; g.onsubmit = e => { log.push('g'); e.preventDefault(); };
        log = []; click(g.firstChild); g.firstChild.click(); g.requestSubmit(); String(log)";
    assert_eq!(run(&mut t, loose), "");
}

#[test]
fn solo_un_evento_que_burbujea_activa_a_un_antepasado() {
    let mut t = page("<input type=checkbox id=c>");
    run(&mut t, "const s = c.appendChild(document.createElement('span'))");
    assert_eq!(run(&mut t, "click(s); c.checked"), "false");
    assert_eq!(run(&mut t, "click(s, { bubbles: true }); c.checked"), "true");
}

#[test]
fn el_camino_pasa_por_ranuras_y_sombras() {
    let mut t = page("<div id=slotted><span id=light>x</span></div><form id=f><button><span id=host></span></button></form>");
    // Un boton dentro de la sombra, con el texto ranurado.
    let inside = "const r = slotted.attachShadow({ mode: 'open' }); r.innerHTML = '<form><button><slot></slot></button></form>';
        r.firstChild.onsubmit = e => { log.push('ranura'); e.preventDefault(); }; light.click(); String(log)";
    assert_eq!(run(&mut t, inside), "ranura");
    // Algo dentro de una sombra que esta dentro de un boton.
    let outside = "log = []; f.onsubmit = e => { log.push('sombra'); e.preventDefault(); };
        const q = host.attachShadow({ mode: 'open' }); q.innerHTML = '<i>y</i>'; q.firstChild.click(); String(log)";
    assert_eq!(run(&mut t, outside), "sombra");
}
