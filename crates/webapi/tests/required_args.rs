//! Web IDL: una operacion llamada con menos argumentos que los obligatorios lanza `TypeError` sin
//! correr; la que devuelve una promesa la rechaza.
#![forbid(unsafe_code)]

mod common;
use common::threads::*;
use common::*;

#[test]
fn sin_los_argumentos_obligatorios_no_corre() {
    let (mut w, _) = page("https://a.example/");
    let code = r#"(() => { const d = document.createElement('div');
      return [() => d.contains(), () => d.isEqualNode(), () => d.lookupPrefix(), () => d.childNodes.item(), () => d.getAttributeNS(null),
        () => new Range().comparePoint(d), () => CSS.supports(), () => URL.canParse(), () => URL.parse(), () => Response.redirect(), () => Response.json(),
        () => HTMLScriptElement.supports()].map(f => { try { f(); return 'corre'; } catch (e) { return e.name; } }).join(); })()"#;
    assert_eq!(js(&mut w, code), ["TypeError"; 12].join(","));
    // Con ellos, aunque sean `null` o `undefined`, corre.
    assert_eq!(
        js(&mut w, "[document.contains(null), document.isEqualNode(undefined), document.childNodes.item(undefined).nodeName].join()"),
        "false,false,html"
    );
}

#[test]
fn un_this_ajeno_se_mira_antes_que_los_argumentos() {
    let (mut w, _) = page("https://a.example/");
    let code = "(() => { try { Node.prototype.contains.call({}); return 'corre'; } catch (e) { return e.message; } })()";
    assert_eq!(js(&mut w, code), "Illegal invocation");
}

#[test]
fn la_que_da_una_promesa_la_rechaza() {
    let (mut w, _) = page("https://a.example/");
    js(&mut w, "var got = []; const p = customElements.whenDefined(); got.push(p instanceof Promise); p.catch(e => got.push(e.name))");
    assert_eq!(js(&mut w, "got.join()"), "true,TypeError");
}
