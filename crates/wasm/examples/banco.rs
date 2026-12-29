//! Banco del interprete con las formas de codigo de un programa compilado desde C++.
//!
//! Uso: `cargo run --release -p sillar-wasm --example banco -- [carga ...] [--veces N]`.
//! Imprime por carga la mediana y el minimo de tiempo y el resultado. Cada vez compila e instancia de
//! nuevo detras de un hueco distinto en el monton: donde caen la pila de valores y la memoria cambia
//! el tiempo de algunas cargas (hasta un 80 %) sin que cambie el codigo, y la mediana lo promedia. Con `--features perfil`, ademas, las
//! instrucciones internas y las parejas consecutivas mas frecuentes.
#![forbid(unsafe_code)]
#![allow(dead_code)]

#[path = "wast/instr.rs"]
mod instr;
#[path = "wast/names.rs"]
mod names;
#[path = "wast/nums.rs"]
mod nums;
#[path = "wast/sexp.rs"]
mod sexp;
#[path = "wast/wat.rs"]
mod wat;

use sillar_wasm::types::{FuncType, ValType};
use sillar_wasm::{Extern, Host, Store, Trap, Val};
use std::time::Instant;

struct Anfitrion;

impl Host for Anfitrion {
    fn call(&mut self, _store: &mut Store, id: u32, args: &[Val]) -> Result<Vec<Val>, Trap> {
        let x = match args.first() {
            Some(Val::I32(x)) => *x,
            _ => 0,
        };
        Ok(if id == 0 { vec![Val::I32(x.wrapping_add(1))] } else { Vec::new() })
    }
}

/// Arbol de llamadas directas a funciones pequenas.
const LLAMADAS: &str = r"(module
  (func $min (param i32 i32) (result i32)
    (select (local.get 0) (local.get 1) (i32.lt_s (local.get 0) (local.get 1))))
  (func $mix (param i32 i32) (result i32)
    (i32.xor (i32.mul (local.get 0) (i32.const -1640531535)) (i32.shr_u (local.get 1) (i32.const 7))))
  (func $abs (param i32) (result i32) (local i32)
    (local.set 1 (i32.shr_s (local.get 0) (i32.const 31)))
    (i32.sub (i32.xor (local.get 0) (local.get 1)) (local.get 1)))
  (func $step (param i32 i32) (result i32)
    (call $mix (call $min (local.get 0) (local.get 1)) (call $abs (i32.sub (local.get 0) (local.get 1)))))
  (func $leaf (param i32) (result i32)
    (i32.add (i32.shl (local.get 0) (i32.const 3)) (i32.and (local.get 0) (i32.const 255))))
  (func $pair (param i32 i32) (result i32)
    (i32.add (call $step (local.get 0) (call $leaf (local.get 1))) (call $step (local.get 1) (call $leaf (local.get 0)))))
  (func (export 'run') (param i32) (result i32) (local i32 i32)
    (loop $l
      (local.set 2 (i32.add (local.get 2) (call $pair (local.get 1) (local.get 2))))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (local.get 2)))";

/// `call_indirect` con ocho destinos (llamadas virtuales).
const INDIRECTAS: &str = r"(module
  (type $op (func (param i32 i32) (result i32)))
  (table 8 funcref)
  (elem (i32.const 0) $a $b $c $d $e $f $g $h)
  (func $a (type $op) (i32.add (local.get 0) (local.get 1)))
  (func $b (type $op) (i32.sub (local.get 0) (local.get 1)))
  (func $c (type $op) (i32.xor (local.get 0) (i32.add (local.get 1) (i32.const 13))))
  (func $d (type $op) (i32.mul (local.get 0) (i32.const 31)))
  (func $e (type $op) (i32.or (i32.shr_u (local.get 0) (i32.const 3)) (local.get 1)))
  (func $f (type $op) (i32.add (i32.shl (local.get 0) (i32.const 1)) (local.get 1)))
  (func $g (type $op) (i32.and (local.get 0) (i32.add (local.get 1) (i32.const 65535))))
  (func $h (type $op) (i32.add (local.get 0) (i32.const 7)))
  (func (export 'run') (param i32) (result i32) (local i32 i32)
    (loop $l
      (local.set 2 (call_indirect (type $op) (local.get 2) (local.get 1)
        (i32.and (i32.add (local.get 1) (local.get 2)) (i32.const 7))))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (local.get 2)))";

/// Recorrido de estructuras enlazadas: nodos de 16 bytes `{sig, valor, peso, veces}`.
const LISTAS: &str = r"(module
  (memory 2)
  (func $build (local i32 i32 i32)
    (loop $l
      (local.set 1 (i32.add (i32.const 16) (i32.shl (local.get 0) (i32.const 4))))
      (local.set 2 (i32.and (i32.add (local.get 0) (i32.const 1789)) (i32.const 4095)))
      (i32.store (local.get 1) (select (i32.const 0) (i32.add (i32.const 16) (i32.shl (local.get 2) (i32.const 4)))
        (i32.eqz (local.get 2))))
      (i32.store offset=4 (local.get 1) (local.get 0))
      (i32.store offset=8 (local.get 1) (i32.and (local.get 0) (i32.const 7)))
      (br_if $l (i32.lt_u (local.tee 0 (i32.add (local.get 0) (i32.const 1))) (i32.const 4096)))))
  (func $walk (param $p i32) (result i32) (local $s i32)
    (block $fin
      (br_if $fin (i32.eqz (local.get $p)))
      (loop $l
        (local.set $s (i32.add (local.get $s)
          (i32.mul (i32.load offset=4 (local.get $p)) (i32.load offset=8 (local.get $p)))))
        (i32.store offset=12 (local.get $p) (i32.add (i32.load offset=12 (local.get $p)) (i32.const 1)))
        (br_if $l (local.tee $p (i32.load (local.get $p))))))
    (local.get $s))
  (func (export 'run') (param i32) (result i32) (local i32 i32)
    (call $build)
    (loop $l
      (local.set 2 (i32.add (local.get 2) (call $walk (i32.const 16))))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (local.get 2)))";

/// Estructuras en la pila de memoria (`__stack_pointer`) pasadas por puntero.
const PILA: &str = r"(module
  (memory 2)
  (global $sp (mut i32) (i32.const 65536))
  (func $dot (param i32 i32) (result f32)
    (f32.add (f32.add
      (f32.mul (f32.load (local.get 0)) (f32.load (local.get 1)))
      (f32.mul (f32.load offset=4 (local.get 0)) (f32.load offset=4 (local.get 1))))
      (f32.mul (f32.load offset=8 (local.get 0)) (f32.load offset=8 (local.get 1)))))
  (func $set (param i32 f32 f32 f32)
    (f32.store (local.get 0) (local.get 1))
    (f32.store offset=4 (local.get 0) (local.get 2))
    (f32.store offset=8 (local.get 0) (local.get 3)))
  (func $len2 (param f32) (result f32) (local i32 f32)
    (global.set $sp (local.tee 1 (i32.sub (global.get $sp) (i32.const 32))))
    (call $set (local.get 1) (local.get 0) (f32.const 2) (f32.const 3))
    (call $set (i32.add (local.get 1) (i32.const 16)) (f32.const 0.5) (local.get 0) (f32.const 0.25))
    (local.set 2 (call $dot (local.get 1) (i32.add (local.get 1) (i32.const 16))))
    (global.set $sp (i32.add (local.get 1) (i32.const 32)))
    (local.get 2))
  (func (export 'run') (param i32) (result i32) (local i32 f32)
    (loop $l
      (local.set 2 (f32.add (local.get 2) (call $len2 (f32.convert_i32_s (i32.and (local.get 1) (i32.const 15))))))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (i32.reinterpret_f32 (local.get 2))))";

/// Tabla hash de enteros con sondeo lineal: claves en 0.., valores en 16 K...
const HASH: &str = r"(module
  (memory 2)
  (func $hash (param i32) (result i32)
    (i32.shr_u (i32.mul (local.get 0) (i32.const -1640531535)) (i32.const 20)))
  (func $add (param $k i32) (param $v i32) (local $h i32) (local $p i32) (local $x i32)
    (local.set $h (call $hash (local.get $k)))
    (block $fin
      (loop $l
        (local.set $p (i32.shl (local.get $h) (i32.const 2)))
        (local.set $x (i32.load (local.get $p)))
        (br_if $fin (i32.eqz (local.get $x)))
        (br_if $fin (i32.eq (local.get $x) (local.get $k)))
        (local.set $h (i32.and (i32.add (local.get $h) (i32.const 1)) (i32.const 4095)))
        (br $l)))
    (i32.store (local.get $p) (local.get $k))
    (i32.store offset=16384 (local.get $p) (i32.add (i32.load offset=16384 (local.get $p)) (local.get $v))))
  (func (export 'run') (param i32) (result i32) (local i32 i32)
    (loop $l
      (call $add (i32.add (i32.and (i32.mul (local.get 1) (i32.const 7919)) (i32.const 2047)) (i32.const 1)) (local.get 1))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (local.set 1 (i32.const 0))
    (loop $s
      (local.set 2 (i32.add (local.get 2) (i32.load offset=16384 (i32.shl (local.get 1) (i32.const 2)))))
      (br_if $s (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (i32.const 4096))))
    (local.get 2)))";

/// Particulas en `f64`: `pos += vel * dt` y rebote en los limites.
const DOBLES: &str = r"(module
  (memory 2)
  (func $paso (param $p i32) (param $dt f64) (local $x f64) (local $v f64)
    (local.set $v (f64.load offset=8 (local.get $p)))
    (local.set $x (f64.add (f64.load (local.get $p)) (f64.mul (local.get $v) (local.get $dt))))
    (if (f64.gt (f64.abs (local.get $x)) (f64.const 10))
      (then (f64.store offset=8 (local.get $p) (f64.neg (local.get $v)))))
    (f64.store (local.get $p) (local.get $x)))
  (func (export 'run') (param i32) (result i32) (local $i i32) (local $k i32) (local $s f64)
    (loop $i
      (f64.store offset=8 (i32.shl (local.get $i) (i32.const 4)) (f64.convert_i32_s (i32.and (local.get $i) (i32.const 31))))
      (br_if $i (i32.lt_u (local.tee $i (i32.add (local.get $i) (i32.const 1))) (i32.const 1024))))
    (loop $l
      (call $paso (i32.shl (i32.and (local.get $k) (i32.const 1023)) (i32.const 4)) (f64.const 0.0625))
      (br_if $l (i32.lt_u (local.tee $k (i32.add (local.get $k) (i32.const 1))) (local.get 0))))
    (local.set $i (i32.const 0))
    (loop $s
      (local.set $s (f64.add (local.get $s) (f64.load (i32.shl (local.get $i) (i32.const 4)))))
      (br_if $s (i32.lt_u (local.tee $i (i32.add (local.get $i) (i32.const 1))) (i32.const 1024))))
    (i32.trunc_sat_f64_s (local.get $s))))";

/// Llamadas al anfitrion: una con resultado y otra sin el.
const ANFITRION: &str = r"(module
  (import 'h' 'inc' (func $inc (param i32) (result i32)))
  (import 'h' 'nada' (func $nada (param i32 i32 f32)))
  (func (export 'run') (param i32) (result i32) (local i32 i32)
    (loop $l
      (local.set 2 (i32.add (local.get 2) (call $inc (local.get 1))))
      (call $nada (local.get 1) (local.get 2) (f32.const 1))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (local.get 2)))";

/// Control: bucle aritmetico sin llamadas ni memoria, con `i64`.
const ARITMETICA: &str = r"(module
  (func (export 'run') (param i32) (result i32) (local i32 i64)
    (loop $l
      (local.set 2 (i64.add (i64.rotl (local.get 2) (i64.const 5)) (i64.extend_i32_u (i32.mul (local.get 1) (local.get 1)))))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (i32.wrap_i64 (local.get 2))))";

/// Control: `br_table` y bytes en memoria.
const SALTOS: &str = r"(module
  (memory 1)
  (func (export 'run') (param i32) (result i32) (local i32 i32)
    (loop $l
      (block $d (block $c (block $b (block $a
        (br_table $a $b $c $d (i32.and (i32.load8_u (i32.and (local.get 1) (i32.const 65535))) (i32.const 3))))
        (local.set 2 (i32.add (local.get 2) (i32.const 1)))
        (br $d))
       (local.set 2 (i32.xor (local.get 2) (local.get 1)))
       (br $d))
      (local.set 2 (i32.rotl (local.get 2) (i32.const 3))))
      (i32.store8 (i32.and (local.get 1) (i32.const 65535)) (local.get 2))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (local.get 2)))";

/// Control: SIMD.
const SIMD: &str = r"(module
  (memory 1)
  (func (export 'run') (param i32) (result i32) (local i32 v128)
    (loop $l
      (local.set 2 (i32x4.add (local.get 2) (i32x4.mul (v128.load (i32.and (local.get 1) (i32.const 1023))) (i32x4.splat (local.get 1)))))
      (v128.store offset=2048 (i32.and (local.get 1) (i32.const 1023)) (local.get 2))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (i32x4.extract_lane 0 (local.get 2))))";

/// Control: recursion (llamadas sin argumentos que copiar).
const RECURSION: &str = r"(module
  (func $fib (param i32) (result i32)
    (if (result i32) (i32.lt_u (local.get 0) (i32.const 2))
      (then (local.get 0))
      (else (i32.add (call $fib (i32.sub (local.get 0) (i32.const 1))) (call $fib (i32.sub (local.get 0) (i32.const 2)))))))
  (func (export 'run') (param i32) (result i32) (call $fib (local.get 0))))";

/// Control: CRC32 por tabla (bytes, indices leidos de memoria).
const CRC: &str = r"(module
  (memory 2)
  (func (export 'run') (param i32) (result i32) (local i32 i32 i32)
    (loop $t
      (local.set 2 (local.get 1))
      (local.set 3 (i32.const 8))
      (loop $b
        (local.set 2 (i32.xor (i32.shr_u (local.get 2) (i32.const 1))
          (i32.and (i32.const -306674912) (i32.sub (i32.const 0) (i32.and (local.get 2) (i32.const 1))))))
        (br_if $b (local.tee 3 (i32.sub (local.get 3) (i32.const 1)))))
      (i32.store (i32.shl (local.get 1) (i32.const 2)) (local.get 2))
      (br_if $t (i32.ne (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (i32.const 256))))
    (local.set 1 (i32.const 0))
    (local.set 2 (i32.const -1))
    (loop $l
      (local.set 2 (i32.xor
        (i32.load (i32.shl (i32.and (i32.xor (local.get 2) (i32.load8_u offset=4096 (i32.and (local.get 1) (i32.const 65535)))) (i32.const 255)) (i32.const 2)))
        (i32.shr_u (local.get 2) (i32.const 8))))
      (br_if $l (i32.lt_u (local.tee 1 (i32.add (local.get 1) (i32.const 1))) (local.get 0))))
    (local.get 2)))";

/// Producto de matrices 4x4 `f32`, con el bucle interior desenrollado como lo deja el compilador.
fn matrices() -> String {
    let mut body = String::new();
    for k in 0..4 {
        body += &format!("(local.set {} (f32.load offset={} (local.get $a)))", 4 + k, 4 * k);
    }
    for j in 0..4 {
        let t = |k: u32| format!("(f32.mul (local.get {}) (f32.load offset={} (local.get $b)))", 4 + k, 16 * k + 4 * j);
        body += &format!("(f32.store offset={} (local.get $d) (f32.add (f32.add (f32.add {} {}) {}) {}))", 4 * j, t(0), t(1), t(2), t(3));
    }
    format!(
        "(module
  (memory 1)
  (func $mul (param $d i32) (param $a i32) (param $b i32) (local $i i32) (local f32 f32 f32 f32)
    (loop $l
      {body}
      (local.set $a (i32.add (local.get $a) (i32.const 16)))
      (local.set $d (i32.add (local.get $d) (i32.const 16)))
      (br_if $l (i32.ne (local.tee $i (i32.add (local.get $i) (i32.const 1))) (i32.const 4)))))
  (func (export 'run') (param i32) (result i32) (local $k i32)
    (loop $i
      (f32.store (i32.shl (local.get $k) (i32.const 2)) (f32.const 0.25))
      (br_if $i (i32.lt_u (local.tee $k (i32.add (local.get $k) (i32.const 1))) (i32.const 48))))
    (local.set $k (i32.const 0))
    (loop $l
      (call $mul (i32.const 128) (i32.const 0) (i32.const 64))
      (call $mul (i32.const 0) (i32.const 128) (i32.const 64))
      (br_if $l (i32.lt_u (local.tee $k (i32.add (local.get $k) (i32.const 1))) (local.get 0))))
    (i32.load (i32.const 0))))"
    )
}

/// Nombre, texto y argumento de cada carga.
fn cargas() -> Vec<(&'static str, String, i32)> {
    vec![
        ("llamadas", LLAMADAS.into(), 1_000_000),
        ("indirectas", INDIRECTAS.into(), 5_000_000),
        ("listas", LISTAS.into(), 2_000),
        ("pila", PILA.into(), 1_500_000),
        ("matrices", matrices(), 300_000),
        ("hash", HASH.into(), 2_000_000),
        ("dobles", DOBLES.into(), 3_000_000),
        ("anfitrion", ANFITRION.into(), 1_000_000),
        ("aritmetica", ARITMETICA.into(), 20_000_000),
        ("saltos", SALTOS.into(), 8_000_000),
        ("simd", SIMD.into(), 3_000_000),
        ("recursion", RECURSION.into(), 27),
        ("crc", CRC.into(), 5_000_000),
    ]
}

fn main() {
    let mut veces = 15u32;
    let mut pedidas = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--veces" {
            veces = args.next().and_then(|x| x.parse().ok()).unwrap_or(veces);
        } else {
            pedidas.push(a);
        }
    }
    for (nombre, texto, n) in cargas() {
        if !pedidas.is_empty() && !pedidas.iter().any(|p| p == nombre) {
            continue;
        }
        let v = sexp::parse(texto.replace('\'', "\"").as_bytes()).expect("texto");
        let bytes = wat::Module::build(&v[0].list().expect("modulo")[1..]).expect("wat");
        let mut tiempos = Vec::new();
        let mut huecos = Vec::new();
        let mut res = String::new();
        // Contando instrucciones basta una.
        let repeticiones = if cfg!(feature = "perfil") { 1 } else { veces.max(1) as usize };
        for vez in 0..repeticiones {
            huecos.push(vec![1u8; 16 + (vez * 37 % 64) * 208]);
            let cm = sillar_wasm::compile(&bytes).expect("compila");
            let mut store = Store::new();
            let mut imports = Vec::new();
            if nombre == "anfitrion" {
                let inc = FuncType { params: vec![ValType::I32], results: vec![ValType::I32] };
                let nada = FuncType { params: vec![ValType::I32, ValType::I32, ValType::F32], results: vec![] };
                imports.push(Extern::Func(store.alloc_host_func(&inc, 0)));
                imports.push(Extern::Func(store.alloc_host_func(&nada, 1)));
            }
            let inst = store.instantiate(&cm, &imports, &mut Anfitrion).expect("instancia");
            let Some(Extern::Func(f)) = store.export(inst, "run") else { panic!("sin run") };
            let t = Instant::now();
            let r = store.call(f, &[Val::I32(n)], &mut Anfitrion);
            tiempos.push(t.elapsed().as_secs_f64() * 1000.0);
            res = format!("{r:?}");
            #[cfg(feature = "perfil")]
            {
                let p = store.profile();
                let total: u64 = p.iter().map(|x| x.0).sum();
                println!("== {nombre}: instrucciones {total}");
                for (c, i) in p.iter().take(14) {
                    println!("{:5.1}% {i}", *c as f64 * 100.0 / total as f64);
                }
                for (c, i) in store.profile_pairs().iter().take(10) {
                    println!("  par {:5.1}% {i}", *c as f64 * 100.0 / total as f64);
                }
            }
        }
        tiempos.sort_by(f64::total_cmp);
        let (med, min) = (tiempos[tiempos.len() / 2], tiempos[0]);
        println!("{nombre:12} {med:9.1} ms  min {min:9.1}  {res}");
    }
}
