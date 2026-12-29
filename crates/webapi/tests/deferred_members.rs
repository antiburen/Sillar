//! Una ventana no crea los miembros de una clase hasta que la construye: la pagina los ve como
//! siempre.
#![forbid(unsafe_code)]

mod common;
use common::window;

#[test]
fn a_class_nobody_touched_gets_its_members_when_it_is_first_used() {
    let (mut w, _) = window();
    let mut run = |src: &str| w.eval(src, "t").unwrap_or_else(|e| e);
    // Mirar que el nombre esta no la construye.
    assert_eq!(run("String('XMLSerializer' in window)"), "true");
    assert_eq!(run("Object.getOwnPropertyNames(XMLSerializer.prototype).join()"), "serializeToString,constructor");
    assert_eq!(
        run("var d = Object.getOwnPropertyDescriptor(XMLSerializer.prototype, 'serializeToString');\
             [d.enumerable, d.writable, d.configurable, d.value.name, d.value.length].join()"),
        "true,true,true,serializeToString,1"
    );
    // Las comprobaciones de `this` y de argumentos, que van en lo que se crea al construir.
    assert_eq!(run("try { XMLSerializer.prototype.serializeToString.call({}, document) } catch (e) { e.message }"), "Illegal invocation");
    assert_eq!(
        run("try { new Headers().append() } catch (e) { e.message }"),
        "Failed to execute 'append' on 'Headers': 2 arguments required, but only 0 present."
    );
}

#[test]
fn the_classes_a_window_never_uses_are_not_built() {
    let (mut w, _) = window();
    let before = w.runtime().built_classes();
    let declared = w.runtime().host_class_slots();
    // Cientos declaradas y unas pocas construidas: lo demas no ha costado nada.
    assert!(declared > 300 && before < declared / 3, "{before} de {declared}");
    w.eval("XMLSerializer.prototype; DOMParser.prototype", "t").expect("lectura");
    assert_eq!(w.runtime().built_classes(), before + 2);
}
