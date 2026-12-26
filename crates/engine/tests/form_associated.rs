//! Elementos personalizados de formulario (`static formAssociated`): sus avisos, lo que
//! aportan al envio y su validez, como en Chrome.
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><meta charset=utf-8><body><script>
var log = [];
const take = () => log.splice(0).join('; ');
const m = f => { try { const v = f(); return v === undefined ? 'undefined' : JSON.stringify(v); } catch (e) { return e.name + ': ' + e.message; } };
class F extends HTMLElement {
    static formAssociated = true;
    static observedAttributes = ['disabled', 'form'];
    constructor() { super(); this.i = this.attachInternals(); }
    formAssociatedCallback(f) { log.push(this.id + ' assoc ' + (f ? f.id : f)); }
    formDisabledCallback(d) { log.push(this.id + ' dis ' + d); }
    formResetCallback() { log.push(this.id + ' reset'); }
    connectedCallback() { log.push(this.id + ' conn'); }
    attributeChangedCallback(n) { log.push(this.id + ' attr ' + n); }
}
class P extends HTMLElement { constructor() { super(); this.i = this.attachInternals(); } }
document.body.innerHTML = '<form id=f><fieldset id=fs><x-f id=a name=a></x-f></fieldset><label for=a id=l>L</label></form><form id=g></form><x-p id=p></x-p>';
customElements.define('x-f', F);
customElements.define('x-p', P);
var a = document.getElementById('a'), f = document.getElementById('f'), g = document.getElementById('g');
var fs = document.getElementById('fs'), p = document.getElementById('p'), l = document.getElementById('l');
var data = () => JSON.stringify([...new FormData(f)].map(([k, v]) => [k, typeof v === 'string' ? v : v.name + ':' + v.size]));
</script>";

fn page() -> Test {
    let mut t = Test::scripted();
    t.load(PAGE);
    t
}

#[test]
fn only_a_form_associated_element_has_the_form_members() {
    let mut t = page();
    for (member, how) in [("setFormValue", "execute '"), ("setValidity", "execute '"), ("checkValidity", "execute '"), ("reportValidity", "execute '")] {
        assert_eq!(
            t.js(&format!("m(() => p.i.{member}({{}}))")),
            format!("NotSupportedError: Failed to {how}{member}' on 'ElementInternals': The target element is not a form-associated custom element.")
        );
    }
    for member in ["form", "willValidate", "validity", "validationMessage", "labels"] {
        assert_eq!(
            t.js(&format!("m(() => p.i.{member})")),
            format!(
                "NotSupportedError: Failed to read the '{member}' property from 'ElementInternals': The target element is not a form-associated custom element."
            )
        );
    }
    // Los de Chrome, en el orden de WebIDL (atributos y operaciones, cada grupo como en el IDL).
    assert_eq!(
        t.js("Object.getOwnPropertyNames(ElementInternals.prototype).filter(k => !k.startsWith('aria') && k !== 'constructor').join()"),
        "shadowRoot,form,willValidate,validity,validationMessage,labels,states,role,setFormValue,setValidity,checkValidity,reportValidity"
    );
    assert_eq!(t.js("['setFormValue', 'setValidity', 'checkValidity', 'reportValidity'].map(k => ElementInternals.prototype[k].length).join()"), "1,1,0,0");
}

#[test]
fn it_belongs_to_the_form_and_is_told_so() {
    let mut t = page();
    assert_eq!(t.js("take()"), "a conn; a assoc f");
    assert_eq!(t.js("[f.elements.length, f.length, f.elements[1].id, f.elements.a.id, f.a.id, fs.elements.length].join()"), "2,2,a,a,a,1");
    assert_eq!(t.js("[a.i.form.id, a.i.labels.length, a.i.labels === a.i.labels, l.control.id, l.form.id].join()"), "f,1,true,a,f");

    assert_eq!(t.js("fs.disabled = true; take()"), "a dis true");
    assert_eq!(t.js("a.setAttribute('disabled', ''); take()"), "a attr disabled");
    assert_eq!(t.js("fs.disabled = false; take()"), "");
    assert_eq!(t.js("a.removeAttribute('disabled'); take()"), "a attr disabled; a dis false");

    assert_eq!(t.js("a.setAttribute('form', 'g'); take()"), "a attr form; a assoc g");
    assert_eq!(t.js("[a.i.form.id, g.elements.length, f.elements.length].join()"), "g,1,1");
    assert_eq!(t.js("g.remove(); take()"), "a assoc null");
    assert_eq!(t.js("document.body.append(g); take()"), "a assoc g");
    assert_eq!(t.js("g.id = 'g2'; take()"), "a assoc null");
    assert_eq!(t.js("g.id = 'g'; take()"), "a assoc g");
    assert_eq!(t.js("a.removeAttribute('form'); take()"), "a attr form; a assoc f");
    assert_eq!(t.js("f.reset(); take()"), "a reset");
    assert_eq!(t.js("a.remove(); take()"), "a assoc null");
    assert_eq!(t.js("fs.disabled = true; fs.append(a); take()"), "a conn; a assoc f; a dis true");
    assert_eq!(t.js("a.remove(); take()"), "a assoc null; a dis false");

    t.js("var d = document.createElement('x-f'); d.id = 'd'; 0");
    assert_eq!(t.js("d.setAttribute('disabled', ''); take()"), "d attr disabled; d dis true");
    assert_eq!(t.js("g.append(d); take()"), "d conn; d assoc g");
    assert_eq!(t.js("d.remove(); take()"), "d assoc null");
}

#[test]
fn its_value_goes_with_the_form() {
    let mut t = page();
    assert_eq!(t.js("data()"), "[]");
    assert_eq!(t.js("a.i.setFormValue('v1'); data()"), r#"[["a","v1"]]"#);
    assert_eq!(t.js("a.i.setFormValue(null); data()"), "[]");
    assert_eq!(t.js("a.i.setFormValue(12); data()"), r#"[["a","12"]]"#);
    assert_eq!(t.js("a.i.setFormValue(undefined); data()"), "[]");
    assert_eq!(t.js("a.i.setFormValue(new File(['q'], 'q.bin')); data()"), r#"[["a","q.bin:1"]]"#);
    assert_eq!(t.js("a.i.setFormValue(new Blob(['qq'])); data()"), r#"[["a","[object Blob]"]]"#);
    t.js("var fd = new FormData(); fd.append('x', '1'); fd.append('y', new Blob(['z']), 'n.txt'); fd.append('', 'e'); a.i.setFormValue(fd); fd.append('late', '1'); 0");
    assert_eq!(t.js("data()"), r#"[["x","1"],["y","n.txt:1"],["","e"]]"#);
    // Sin nombre, solo lo que trae el suyo.
    assert_eq!(t.js("a.removeAttribute('name'); data()"), r#"[["x","1"],["y","n.txt:1"],["","e"]]"#);
    assert_eq!(t.js("a.i.setFormValue('s'); data()"), "[]");
    assert_eq!(t.js("a.setAttribute('name', 'a'); a.setAttribute('readonly', ''); data()"), r#"[["a","s"]]"#);
    assert_eq!(t.js("a.removeAttribute('readonly'); fs.disabled = true; data()"), "[]");
    assert_eq!(
        t.js("try { a.i.setFormValue(); 'ok' } catch (e) { e.message }"),
        "Failed to execute 'setFormValue' on 'ElementInternals': 1 argument required, but only 0 present."
    );
}

#[test]
fn its_validity_counts_like_that_of_a_control() {
    let mut t = page();
    t.js("var inv = []; a.addEventListener('invalid', e => inv.push([e.cancelable, e.bubbles].join())); 0");
    assert_eq!(t.js("[a.i.willValidate, a.i.validity.valid, a.i.validationMessage, a.i.checkValidity(), a.matches(':valid'), a.matches(':invalid'), a.matches(':enabled'), a.matches(':disabled')].join()"), "true,true,,true,true,false,true,false");
    assert_eq!(t.js("a.i.setValidity({ valueMissing: true }, 'falta'); [a.i.willValidate, a.i.validity.valid, a.i.validity.valueMissing, a.i.validationMessage, a.matches(':valid'), a.matches(':invalid')].join()"), "true,false,true,falta,false,true");
    assert_eq!(t.js("[a.i.checkValidity(), f.checkValidity(), inv.join(' '), a.i.validity === a.i.validity].join()"), "false,false,true,false true,false,true");
    let need = "TypeError: Failed to execute 'setValidity' on 'ElementInternals': The second argument should not be empty if one or more flags in the first argument are true.";
    assert_eq!(t.js("m(() => a.i.setValidity({ customError: true }))"), need);
    assert_eq!(t.js("m(() => a.i.setValidity({ customError: true }, ''))"), need);
    assert_eq!(t.js("a.i.setValidity({}); [a.i.validationMessage, a.i.validity.valid, a.matches(':valid')].join()"), ",true,true");
    assert_eq!(t.js("a.i.setValidity({ valueMissing: false }, 'x'); [a.i.validationMessage, a.i.validity.valid].join()"), ",true");
    assert_eq!(
        t.js("m(() => a.i.setValidity({ badInput: true }, 'm', document.body))"),
        "NotFoundError: Failed to execute 'setValidity' on 'ElementInternals': The Element argument should be a shadow-including inclusive descendant of the target element."
    );
    assert_eq!(t.js("var sh = a.attachShadow({ mode: 'open' }); sh.innerHTML = '<input>'; a.i.setValidity({ tooLong: 1 }, 'm', sh.firstChild); [a.i.validity.tooLong, a.i.validity.badInput].join()"), "true,false");
    // Los saltos de linea del mensaje, como los de cualquier campo.
    assert_eq!(t.js("a.i.setValidity({ customError: true }, 'a\\rb\\r\\nc'); JSON.stringify(a.i.validationMessage)"), "\"a\\nb\\nc\"");
    assert_eq!(t.js("a.i.setValidity(null); a.i.validity.valid"), "true");

    // Lo que no se valida conserva sus indicadores y su mensaje, como en Chrome.
    let barred = "[a.i.willValidate, a.i.validity.valid, a.i.validationMessage, a.i.checkValidity(), a.matches(':invalid'), a.matches(':valid')].join()";
    assert_eq!(t.js(&format!("a.i.setValidity({{ customError: true }}, 'c'); fs.disabled = true; {barred}")), "false,false,c,true,false,true");
    assert_eq!(t.js("[a.matches(':disabled'), a.matches(':enabled')].join()"), "true,false");
    assert_eq!(t.js(&format!("fs.disabled = false; a.setAttribute('readonly', ''); {barred}")), "false,false,c,true,false,true");
}

#[test]
fn an_invalid_element_stops_the_submission() {
    let mut t = page();
    t.js("var sent = 0, inv = 0; f.addEventListener('submit', e => { sent++; e.preventDefault(); }); a.addEventListener('invalid', () => inv++); a.i.setValidity({ customError: true }, 'c'); 0");
    assert_eq!(t.js("f.requestSubmit(); [sent, inv].join()"), "0,1");
    assert_eq!(t.js("a.i.setValidity({}); f.requestSubmit(); [sent, inv].join()"), "1,1");
}

#[test]
fn a_change_of_first_legend_tells_whom_it_disables() {
    let mut t = page();
    t.js("fs.innerHTML = '<legend><x-f id=c></x-f></legend>'; fs.disabled = true; take(); var nl = document.createElement('legend'); 0");
    assert_eq!(t.js("fs.prepend(nl); [take(), c.matches(':disabled')].join()"), "c dis true,true");
    assert_eq!(t.js("nl.remove(); [take(), c.matches(':disabled')].join()"), "c dis false,false");
}

#[test]
fn a_form_named_by_id_is_followed_as_ids_come_and_go() {
    let mut t = page();
    t.js("a.setAttribute('form', 'z'); take(); 0");
    assert_eq!(t.js("g.id = 'z'; take()"), "a assoc z");
    assert_eq!(t.js("g.id = 'g'; take()"), "a assoc null");
    assert_eq!(t.js("var h = document.createElement('form'); h.id = 'z'; document.body.append(h); take()"), "a assoc z");
    assert_eq!(t.js("h.remove(); take()"), "a assoc null");
    // Dentro de lo que entra, el formulario puede ir delante o detras de quien lo nombra.
    t.js("var box = document.createElement('div'); box.innerHTML = '<x-f id=d form=y></x-f><form id=y></form>'; take()");
    // Suelto no tiene formulario aunque su `id` este al lado.
    assert_eq!(t.js("[box.firstChild.i.form, box.firstChild.getAttribute('form')].join()"), ",y");
    assert_eq!(t.js("document.body.append(box); take()"), "d conn; d assoc y");
    assert_eq!(t.js("a.removeAttribute('form'); d.removeAttribute('form'); take()"), "a attr form; a assoc f; d attr form; d assoc null");
}

#[test]
fn an_upgrade_reaches_the_collections_the_style_and_the_focus() {
    let mut t = page();
    t.js("var st = document.createElement('style'); st.textContent = 'x-late:valid { color: rgb(0, 128, 0) }'; document.head.append(st); \
          fs.insertAdjacentHTML('beforeend', '<x-late id=n tabindex=0></x-late>'); var els = fs.elements, all = f.elements; var color = () => getComputedStyle(n).color; 0");
    assert_eq!(t.js("[els.length, all.length, color()].join(';')"), "1;2;rgb(0, 0, 0)");
    t.js("var during; customElements.define('x-late', class extends HTMLElement { static formAssociated = true; constructor() { super(); during = [els.length, all.length].join(); } }); 0");
    assert_eq!(t.js("[during, els.length, all.length, color()].join(';')"), "1,2;2;3;rgb(0, 128, 0)");
    assert_eq!(t.js("n.focus(); document.activeElement.id"), "n");
    assert_eq!(t.js("n.blur(); n.setAttribute('disabled', ''); n.focus(); document.activeElement === document.body"), "true");
    assert_eq!(t.js("n.removeAttribute('disabled'); fs.disabled = true; n.focus(); document.activeElement === document.body"), "true");
}

/// Lo que se pinta con `:invalid`, no solo lo que responde `matches`.
#[test]
fn the_validity_of_an_element_reaches_the_style() {
    let mut t = page();
    t.js("var st = document.createElement('style'); st.textContent = 'x-i { color: rgb(0, 0, 1) } x-i:invalid { color: rgb(255, 0, 0) } form { color: rgb(0, 0, 2) } form:invalid { color: rgb(0, 255, 0) }'; document.head.append(st); \
          document.body.insertAdjacentHTML('beforeend', '<form id=h><fieldset id=hs><x-i id=n></x-i></fieldset></form>'); var it; 0");
    let colors = "[n, h, hs].slice(0, 2).map(e => getComputedStyle(e).color).join(';')";
    assert_eq!(t.js(colors), "rgb(0, 0, 1);rgb(0, 0, 2)");
    t.js("customElements.define('x-i', class extends HTMLElement { static formAssociated = true; constructor() { super(); it = this.attachInternals(); it.setValidity({ valueMissing: true }, 'r'); getComputedStyle(this).color; } }); 0");
    assert_eq!(t.js(colors), "rgb(255, 0, 0);rgb(0, 255, 0)");
    assert_eq!(t.js(&format!("hs.disabled = true; {colors}")), "rgb(0, 0, 1);rgb(0, 0, 2)");
    assert_eq!(t.js(&format!("hs.disabled = false; {colors}")), "rgb(255, 0, 0);rgb(0, 255, 0)");
    assert_eq!(t.js(&format!("n.setAttribute('readonly', ''); {colors}")), "rgb(0, 0, 1);rgb(0, 0, 2)");
    assert_eq!(t.js(&format!("n.removeAttribute('readonly'); it.setValidity({{}}); {colors}")), "rgb(0, 0, 1);rgb(0, 0, 2)");
}
