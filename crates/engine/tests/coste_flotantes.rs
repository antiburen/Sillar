//! Miles de flotados con `clear`: lo que antes era cuadratico.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// `clear` de un solo lado no recorre todos los flotados anteriores.
#[test]
fn thousands_of_cleared_floats_are_not_quadratic() {
    let floats = "<i style='float:left;clear:left;width:9px;height:2px'></i>".repeat(128_000);
    let started = sillar_sys::process::current_thread_cpu_time().expect("reloj del hilo");
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><body style='margin:0'><i style='float:right;width:9px;height:7px'></i>{floats}\
         <div id=r style='clear:right;height:1px'></div><div id=l style='clear:left;height:1px'></div>"
    ));
    assert_eq!(t.js("r.offsetTop + ' ' + l.offsetTop"), "7 256000");
    let used = sillar_sys::process::current_thread_cpu_time().expect("reloj del hilo") - started;
    assert!(used.as_secs() < 40, "{used:?}");
}
