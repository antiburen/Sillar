//! Los miembros que una clase deja para cuando se construya: lo que ve un script es lo mismo que si
//! se hubieran declarado al registrarla, y hasta entonces no se crea nada suyo.
#![forbid(unsafe_code)]

mod common;
use common::{ev_in, runtime};
use sillar_js::{ClassBuilder, ClassId, Runtime, Value};
use std::cell::Cell;
use std::rc::Rc;

fn members(b: ClassBuilder) -> ClassBuilder {
    b.method("saluda", 0, |rt, _| rt.string("hola").map_err(Value::from))
        .static_method("crea", 1, |_, call| Ok(call.arg(0)))
        .accessor("valor", |_, _| Ok(Value::from(1)), |_, _| Ok(Value::UNDEFINED))
        .getter("fijo", |_, _| Ok(Value::from(7)))
}

/// `Caja`, con sus miembros ya declarados o aplazados; devuelve cuantas veces se han pedido.
fn caja(rt: &mut Runtime, deferred: bool) -> (ClassId, Rc<Cell<u32>>) {
    let asked = Rc::new(Cell::new(0));
    let count = asked.clone();
    let base = ClassBuilder::new("Caja").branded(true);
    let builder = if deferred {
        base.deferred_members(move |b| {
            count.set(count.get() + 1);
            members(b)
        })
    } else {
        members(base)
    };
    (rt.register_class(builder), asked)
}

/// Todo lo que un script puede ver de la clase.
const LOOK: &str = "var P = Caja.prototype, o = [];\
    for (var [quien, x] of [['p', P], ['c', Caja]]) for (var k of Reflect.ownKeys(x)) {\
        var d = Object.getOwnPropertyDescriptor(x, k);\
        var f = v => typeof v === 'function' ? v.name + '/' + v.length + ' ' + String(v) : String(v);\
        o.push([quien, String(k), d.enumerable, d.configurable, d.writable, 'value' in d ? f(d.value) : f(d.get) + ' ' + f(d.set)].join(':'))\
    }\
    o.join('\\n')";

#[test]
fn a_deferred_class_looks_like_an_eager_one() {
    let see = |deferred| {
        let mut rt = runtime();
        caja(&mut rt, deferred);
        ev_in(&mut rt, LOOK)
    };
    let eager = see(false);
    assert!(eager.contains("saluda") && eager.contains("valor") && eager.contains("crea"), "{eager}");
    assert_eq!(see(true), eager);
}

#[test]
fn nothing_is_asked_until_the_class_is_built_and_only_once() {
    let mut rt = runtime();
    let (class, asked) = caja(&mut rt, true);
    // El global esta, y saberlo no construye nada.
    assert_eq!(ev_in(&mut rt, "'Caja' in globalThis && Object.getOwnPropertyNames(globalThis).includes('Caja')"), "true");
    assert_eq!(asked.get(), 0);
    let strings = rt.heap_stats().strings.0;
    let o = rt.new_host_object(class, 0);
    assert_eq!(asked.get(), 1);
    // Los nombres de sus miembros se internan entonces, no antes.
    assert!(rt.heap_stats().strings.0 > strings);
    let g = rt.global_object();
    rt.set_property(g, "caja", o).unwrap();
    assert_eq!(ev_in(&mut rt, "[caja.saluda(), caja.valor, caja.fijo, Caja.crea(3)].join()"), "hola,1,7,3");
    rt.class_prototype(class);
    assert_eq!(asked.get(), 1);
    // Las funciones piden su interfaz como las declaradas al registrar.
    assert_eq!(ev_in(&mut rt, "try { Caja.prototype.saluda.call({}) } catch (e) { e.message }"), "Illegal invocation");
}

#[test]
fn a_subclass_builds_its_deferred_parent_and_a_collection_loses_nothing() {
    let mut rt = runtime();
    rt.set_gc_stress(true);
    let (class, asked) = caja(&mut rt, true);
    rt.register_class(ClassBuilder::new("Hija").branded(true).parent(class).deferred_members(|b| b.getter("propio", |_, _| Ok(Value::from(9)))));
    rt.collect_garbage();
    assert_eq!(ev_in(&mut rt, "Object.getOwnPropertyNames(Hija.prototype).join()"), "propio,constructor");
    assert_eq!(asked.get(), 1);
    rt.collect_garbage();
    assert_eq!(ev_in(&mut rt, "Object.getOwnPropertyNames(Caja.prototype).join()"), "valor,fijo,saluda,constructor");
}
