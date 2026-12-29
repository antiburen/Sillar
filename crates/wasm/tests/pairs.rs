//! Parejas y ternas fundidas al final de la traduccion (llamadas con sus copias, cargas y almacenes
//! seguidos, marco en la pila de memoria...): cada funcion se compara con la misma con un `loop end`
//! vacio entre cada dos instrucciones (emite su cobro de presupuesto, que las separa). Se comparan
//! resultado o trampa, memoria y global, con direcciones que atrapan en la primera o en la segunda
//! mitad. Con `--features perfil` ademas se exige que cada fundida se haya ejecutado.
#![forbid(unsafe_code)]
#![allow(dead_code)]

#[path = "../examples/wast/instr.rs"]
mod instr;
#[path = "../examples/wast/names.rs"]
mod names;
#[path = "../examples/wast/nums.rs"]
mod nums;
#[path = "../examples/wast/sexp.rs"]
mod sexp;
#[path = "../examples/wast/wat.rs"]
mod wat;

use sillar_wasm::{Extern, Host, Store, Trap, TrapKind, Val};

struct NoHost;

impl Host for NoHost {
    fn call(&mut self, _store: &mut Store, _id: u32, _args: &[Val]) -> Result<Vec<Val>, Trap> {
        Ok(vec![])
    }
}

/// Funciones `(i32 i32 i32) -> i32` con parametros `p` (direccion), `q` y `v` y dos locales, escritas
/// con una instruccion por elemento, separados por `;`.
const CASES: &[(&str, &str)] = &[
    ("load_pair", "local.get 0; i32.load; local.set 3; local.get 0; i32.load offset=4; local.set 4; local.get 3; local.get 4; i32.sub"),
    // La primera carga cambia la direccion: no se puede leer la ranura una sola vez.
    ("load_chain", "local.get 0; i32.load; local.set 0; local.get 0; i32.load offset=4; local.set 3; local.get 0; local.get 3; i32.xor"),
    ("store_pair", "local.get 0; local.get 1; i32.store; local.get 0; local.get 2; i32.store offset=4; i32.const 1"),
    ("inc_mem", "local.get 0; local.get 0; i32.load; i32.const 7; i32.add; i32.store; local.get 0; i32.load"),
    ("load_add_store", "local.get 0; local.get 0; i32.load offset=8; local.get 2; i32.add; i32.store offset=8; local.get 0; i32.load offset=8"),
    ("load_add_store_left", "local.get 0; local.get 2; local.get 0; i32.load; i32.add; i32.store; local.get 0; i32.load"),
    ("mul_add", "local.get 2; local.get 0; i32.load; local.get 1; i32.mul; i32.add; local.set 3; local.get 3; local.get 3; local.get 3; i32.mul; i32.add"),
    ("f32_load_mul", "local.get 2; f32.convert_i32_s; local.get 0; f32.load; f32.mul; i32.reinterpret_f32"),
    ("f32_load_mul_add", "local.get 1; f32.convert_i32_s; local.get 2; f32.convert_i32_s; local.get 0; f32.load; f32.mul; f32.add; i32.reinterpret_f32"),
    (
        "f32_dot",
        "local.get 0; f32.load; local.get 0; f32.load offset=4; f32.mul; local.get 0; f32.load offset=8; local.get 0; f32.load offset=12; \
         f32.mul; f32.add; local.get 0; f32.load offset=16; local.get 0; f32.load offset=20; f32.mul; f32.add; i32.reinterpret_f32",
    ),
    (
        "f32_dot_locals",
        "local.get 1; f32.convert_i32_s; local.set 5; local.get 2; f32.convert_i32_s; local.set 6; local.get 5; local.get 0; f32.load; f32.mul; \
         local.get 6; local.get 0; f32.load offset=4; f32.mul; f32.add; local.get 5; local.get 0; f32.load offset=8; f32.mul; f32.add; \
         local.get 6; local.get 0; f32.load offset=12; f32.mul; f32.add; i32.reinterpret_f32",
    ),
    (
        "load_br_loop",
        "block $out; local.get 0; i32.eqz; br_if $out; loop $l; local.get 3; i32.const 1; i32.add; local.set 3; \
         local.get 0; i32.load; local.set 0; local.get 0; br_if $l; end; end; local.get 3",
    ),
    (
        "frame",
        "global.get $sp; i32.const 16; i32.sub; local.set 3; local.get 3; global.set $sp; local.get 3; local.get 2; i32.store; \
         local.get 3; i32.load; local.set 4; local.get 3; i32.const 16; i32.add; global.set $sp; local.get 4",
    ),
    ("calls", "local.get 2; call $neg; local.get 1; local.get 2; call $sub; i32.add; i32.const 9; call $neg; i32.add"),
    ("indirect", "local.get 1; local.get 2; local.get 0; i32.const 1; i32.and; call_indirect (type $bin)"),
    ("indirect_one", "i32.const 40; local.get 2; local.get 0; i32.const 1; i32.and; call_indirect (type $bin)"),
    // Indice 2: otro tipo; 3: hueco; 4 o mas: fuera de la tabla.
    ("indirect_trap", "local.get 1; local.get 2; local.get 0; call_indirect (type $bin)"),
    ("deep", "local.get 0; call $down"),
    // Un salto que cae entre las dos cargas de una pareja.
    (
        "jump_between",
        "local.get 2; local.set 3; block $b; local.get 1; br_if $b; local.get 0; i32.load; local.set 3; end; \
         local.get 0; i32.load offset=4; local.get 3; i32.add",
    ),
];

fn module(separated: bool) -> Vec<u8> {
    let mut text = String::from(
        "(module
  (memory (export \"mem\") 1)
  (global $sp (export \"sp\") (mut i32) (i32.const 4096))
  (type $bin (func (param i32 i32) (result i32)))
  (table 4 funcref)
  (elem (i32.const 0) $sub $add $neg)
  (func $sub (type $bin) local.get 0 local.get 1 i32.sub)
  (func $add (type $bin) local.get 0 local.get 1 i32.add)
  (func $neg (param i32) (result i32) (local i32) i32.const 0 local.get 0 i32.sub local.set 1 local.get 1)
  (func $down (param i32) (result i32) local.get 0 if (result i32) local.get 0 i32.const 1 i32.sub call $down else i32.const 5 end)
",
    );
    for (name, body) in CASES {
        let sep = if separated { " loop end " } else { " " };
        let body = body.split(';').map(str::trim).collect::<Vec<_>>().join(sep);
        text += &format!("  (func (export \"{name}\") (param i32 i32 i32) (result i32) (local i32 i32 f32 f32) {body})\n");
    }
    text += ")";
    let v = sexp::parse(text.as_bytes()).expect("texto");
    wat::Module::build(&v[0].list().expect("modulo")[1..]).expect("wat")
}

/// Instancia con la memoria llena de un patron: lista enlazada en los primeros 64 bytes.
fn instance(separated: bool) -> (Store, u32) {
    let cm = sillar_wasm::compile(&module(separated)).expect("compila");
    let mut s = Store::new();
    let i = s.instantiate(&cm, &[], &mut NoHost).expect("instancia");
    let Some(Extern::Memory(m)) = s.export(i, "mem") else { panic!("sin memoria") };
    let data = s.memory_data_mut(m).expect("memoria");
    for (k, b) in data.iter_mut().enumerate() {
        *b = (k * 31 + 7) as u8;
    }
    for (at, next) in [(16u32, 24u32), (24, 40), (40, 0)] {
        data[at as usize..at as usize + 4].copy_from_slice(&next.to_le_bytes());
    }
    (s, i)
}

#[test]
fn fused_pairs_match_the_separated_instructions() {
    // Direcciones validas, en el borde (la segunda mitad no cabe) y fuera.
    let addresses = [0, 1, 2, 3, 4, 16, 24, 100, 4000, 65524, 65528, 65529, 65532, 65533, 65536, -4];
    let others = [(0, 0), (1, -3), (7, 100_000), (-1, i32::MIN)];
    for (name, _) in CASES {
        for p in addresses {
            // La lista con ciclo no terminaria.
            if *name == "load_br_loop" && ![0, 16, 24, 65533, 65536, -4].contains(&p) {
                continue;
            }
            for (q, v) in others {
                let (mut a, ia) = instance(false);
                let (mut b, ib) = instance(true);
                let args = [Val::I32(p), Val::I32(q), Val::I32(v)];
                let run = |s: &mut Store, i: u32| {
                    let Some(Extern::Func(f)) = s.export(i, name) else { panic!("sin {name}") };
                    let r = s.call(f, &args, &mut NoHost).map_err(|t| t.kind);
                    let Some(Extern::Memory(m)) = s.export(i, "mem") else { panic!("sin memoria") };
                    let Some(Extern::Global(g)) = s.export(i, "sp") else { panic!("sin global") };
                    (r, s.memory(m).expect("memoria").to_vec(), s.global_get(g))
                };
                let (x, y) = (run(&mut a, ia), run(&mut b, ib));
                assert_eq!(x.0, y.0, "{name} p={p} q={q} v={v}");
                assert!(x.1 == y.1, "{name} p={p} q={q} v={v}: memoria distinta");
                assert_eq!(x.2, y.2, "{name} p={p} q={q} v={v}: global");
            }
        }
    }
}

#[test]
fn fused_calls_keep_the_exact_traps() {
    let (mut s, i) = instance(false);
    let mut call = |name: &str, p: i32| {
        let Some(Extern::Func(f)) = s.export(i, name) else { panic!("sin {name}") };
        s.call(f, &[Val::I32(p), Val::I32(10), Val::I32(3)], &mut NoHost).map_err(|t| t.kind)
    };
    assert_eq!(call("indirect_trap", 0), Ok(vec![Val::I32(7)]));
    assert_eq!(call("indirect_trap", 2), Err(TrapKind::IndirectCallTypeMismatch));
    assert_eq!(call("indirect_trap", 3), Err(TrapKind::UninitializedElement));
    assert_eq!(call("indirect_trap", 4), Err(TrapKind::UndefinedElement));
    assert_eq!(call("deep", 40_000), Ok(vec![Val::I32(5)]));
    assert_eq!(call("deep", 60_000), Err(TrapKind::StackExhausted));
    // Tras la trampa el almacen sigue sirviendo.
    assert_eq!(call("calls", 0), Ok(vec![Val::I32(-3 + 7 - 9)]));
}

#[cfg(feature = "perfil")]
#[test]
fn every_fused_instruction_runs() {
    let mut seen = Vec::new();
    for (name, _) in CASES {
        let (mut s, i) = instance(false);
        let Some(Extern::Func(f)) = s.export(i, name) else { panic!("sin {name}") };
        let p = if *name == "indirect_trap" { 0 } else { 16 };
        s.call(f, &[Val::I32(p), Val::I32(0), Val::I32(3)], &mut NoHost).unwrap_or_else(|t| panic!("{name}: {t:?}"));
        seen.extend(s.profile().into_iter().map(|x| x.1));
    }
    for want in [
        "CallLocal ",
        "CallLocalCopy ",
        "CallLocalCopy2 ",
        "CallLocalConst ",
        "ReturnCopy ",
        "LoadPair ",
        "CallIndirectCopy ",
        "CallIndirectCopy2 ",
        "F32LoadMulAdd2 ",
        "StorePair ",
        "IncMem ",
        "LoadAddStore ",
        "MulAddI32 ",
        "F32LoadMul ",
        "F32LoadMulAdd ",
        "LoadBrNzFuel ",
        "GlobalFrame ",
        "AddIGlobalSet ",
    ] {
        assert!(seen.iter().any(|x| x.starts_with(want)), "no se ejecuto {want}: {seen:#?}");
    }
}
