//! Paginas pequenas que no pueden costar mucho mas que lo que miden. Se cuenta la CPU del hilo
//! (RULES, regla 9) y el margen es amplio: lo que se caza crece con el cuadrado o peor.
#![forbid(unsafe_code)]

mod common;
use common::*;
use std::time::Duration;

fn cpu() -> Duration {
    sillar_sys::process::current_thread_cpu_time().unwrap()
}

fn load_within(html: &str) -> Test {
    let start = cpu();
    let mut t = Test::new();
    t.load(html);
    t.paint();
    let spent = cpu() - start;
    assert!(spent < Duration::from_secs(60), "{spent:?} de CPU para {} bytes", html.len());
    t
}

/// Cada nivel de `& > &, & &` cuadruplicaba lo que costaba indexar la regla: menos de 1 KB de hoja
/// dejaba la pestana colgada.
#[test]
fn deeply_nested_parent_selectors() {
    let sheet = format!("{}color:red{}", "& > &, & &{".repeat(14), "}".repeat(14));
    let html = format!("<!DOCTYPE html><style>div{{{sheet}}} #x{{width:123px}}</style><div id=x>x</div>");
    let mut t = load_within(&html);
    assert_eq!(t.rect("x")[2], 123.0);
}

/// Sin un punto de corte entre ellos, todos los elementos en linea caen en la misma, y buscar cada
/// caja abierta entre todas costaba el cuadrado.
#[test]
fn many_inline_boxes_on_one_line() {
    let html = format!("<!DOCTYPE html><body>{}", "<u></u>".repeat(128_000));
    load_within(&html);
}
