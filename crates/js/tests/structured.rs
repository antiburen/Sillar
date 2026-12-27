//! Clonado estructurado del motor: el recorrido (`structured_walk`) y el montaje
//! (`structured_build`), unidos como en `structuredClone`.
#![forbid(unsafe_code)]

mod common;
use common::{ev_in, runtime};
use sillar_js::{CloneBuilder, CloneSink, CloneToken, Runtime, Value};

struct Copy<'a>(&'a mut CloneBuilder);

impl CloneSink for Copy<'_> {
    fn emit(&mut self, rt: &mut Runtime, token: CloneToken) -> Result<(), Value> {
        self.0.emit(rt, token)
    }
    fn platform(&mut self, rt: &mut Runtime, _v: Value) -> Result<(), Value> {
        Err(self.data_clone_error(rt, "no"))
    }
    fn data_clone_error(&mut self, rt: &mut Runtime, message: &str) -> Value {
        rt.string(&format!("DataCloneError {message}")).unwrap()
    }
}

/// Un runtime con `copy(v)` en el global.
fn copying() -> Runtime {
    let mut rt = runtime();
    let f = rt.new_function("copy", 1, |rt, call| {
        let v = call.arg(0);
        rt.structured_build(|rt, b| rt.structured_walk(v, &mut Copy(b)))
    });
    let g = rt.global_object();
    rt.define_property(g, "copy", f, false).unwrap();
    rt
}

#[track_caller]
fn check(rt: &mut Runtime, cases: &[(&str, &str)]) {
    for &(src, want) in cases {
        assert_eq!(ev_in(rt, src), want, "{src}");
    }
}

#[test]
fn los_tipos_del_lenguaje() {
    let mut rt = copying();
    check(
        &mut rt,
        &[
            (
                "var a = {n: 1, s: 'x', b: true, z: null, u: undefined, big: 10n, h: [1, , 3]}, c = copy(a); \
                 [c !== a, JSON.stringify(Object.keys(c)), 1 in c.h, c.h.length, typeof c.big, 'u' in c].join()",
                "true,[\"n\",\"s\",\"b\",\"z\",\"u\",\"big\",\"h\"],false,3,bigint,true",
            ),
            (
                "var c = copy([new Boolean(false), new Number(-0), new String('ab'), Object(5n)]); \
                 [c.map(x => typeof x), Object.is(c[1].valueOf(), -0), c[2].length].join()",
                "object,object,object,object,true,2",
            ),
            (
                "var r = /a\\/b\\n/gimsuyd; r.lastIndex = 3; var c = copy([new Date(1234), r]); \
                 [c[0].getTime(), c[1].source, c[1].flags, c[1].lastIndex, c[1] instanceof RegExp].join()",
                "1234,a\\/b\\n,dgimsuy,0,true",
            ),
            (
                "var k = {k: 1}, m = new Map([[k, new Set([k, 2])], [NaN, m]]); var c = copy(m); \
                 var [first] = c.keys(); [c.size, c.get(first).has(first), c.get(NaN), first !== k].join()",
                "2,true,,true",
            ),
            // Las colecciones se copian como estaban al llegar a ellas.
            ("var s = new Set(); s.add({get x() { s.add('tarde'); return 1; }}); [copy(s).size, s.size].join()", "1,2"),
            ("var m = new Map(), o = {}; m.set({get x() { m.set('b', 2); return 1; }}, 'a'); copy(m).size", "1"),
            // Identidad y ciclos.
            (
                "var o = {}; o.self = o; var l = [o, o]; l.push(l); var c = copy(l); \
                 [c[0] === c[1], c[0].self === c[0], c[2] === c].join()",
                "true,true,true",
            ),
            // Solo las propiedades propias, enumerables y con nombre de cadena; `__proto__` es una mas.
            (
                "var p = JSON.parse('{\"__proto__\": 1}'); var o = Object.create({inherited: 1}); o[Symbol()] = 2; \
                 Object.defineProperty(o, 'hidden', {value: 3}); o.own = 4; \
                 [JSON.stringify(copy(o)), JSON.stringify(copy(p)), Object.getPrototypeOf(copy(p)) === Object.prototype].join()",
                "{\"own\":4},{\"__proto__\":1},true",
            ),
            ("var a = [1, 2]; a.extra = 'e'; var c = copy(a); [Array.isArray(c), c.length, c.extra].join()", "true,2,e"),
            ("var big = []; big.length = 4294967295; big[4294967294] = 1; var c = copy(big); [c.length, Object.keys(c)].join()", "4294967295,4294967294"),
        ],
    );
}

#[test]
fn buffers_y_vistas() {
    let mut rt = copying();
    check(
        &mut rt,
        &[
            (
                "var b = new ArrayBuffer(8), v = [new Uint16Array(b, 2, 2), new DataView(b, 1, 3), b]; new Uint8Array(b).set([1,2,3,4,5,6,7,8]); \
                 var c = copy(v); [c[0].buffer === c[2], c[1].buffer === c[2], c[2] !== b, c[0].byteOffset, c[0].length, c[1].byteLength, c[1].getUint8(0)].join()",
                "true,true,true,2,2,3,2",
            ),
            (
                "var r = new ArrayBuffer(4, {maxByteLength: 16}); var c = copy([new Uint8Array(r), new Uint8Array(r, 0, 2), r]); \
                 c[2].resize(10); [c[2].resizable, c[2].maxByteLength, c[0].length, c[1].length].join()",
                "true,16,10,2",
            ),
            (
                "var c = copy([new Float16Array([1.5]), new BigInt64Array([-1n]), new Uint8ClampedArray([9])]); \
                 c.map(x => x.constructor.name + ' ' + x[0]).join()",
                "Float16Array 1.5,BigInt64Array -1,Uint8ClampedArray 9",
            ),
            ("var d = new ArrayBuffer(4); d.transfer(); try { copy(d) } catch (e) { e }", "DataCloneError An ArrayBuffer is detached and could not be cloned."),
            (
                "var r = new ArrayBuffer(4, {maxByteLength: 8}), t = new Uint8Array(r, 0, 4); r.resize(1); try { copy(t) } catch (e) { e }",
                "DataCloneError An ArrayBufferView is out of bounds and could not be cloned.",
            ),
        ],
    );
}

#[test]
fn errores() {
    let mut rt = copying();
    check(
        &mut rt,
        &[
            (
                "var e = new TypeError('m', {cause: {n: 1}}); var c = copy(e); \
                 [c instanceof TypeError, c.message, c.cause.n, c.stack === e.stack, Object.keys(c).length].join()",
                "true,m,1,true,0",
            ),
            // Un nombre que no es de los de la norma, o que no es una cadena, queda en `Error`.
            (
                "class X extends Error { get name() { return 'X' } } var n = new Error('m'); n.name = {toString() { return 'RangeError' }}; \
                 [copy(new X()).name, copy(new X()).constructor === Error, copy(n).name].join()",
                "Error,true,Error",
            ),
            ("var e = new Error(); [Object.getOwnPropertyNames(copy(e)).includes('message'), 'cause' in copy(e)].join()", "false,false"),
            ("var e = new Error('a'); e.cause = e; var c = copy(e); c.cause === c", "true"),
        ],
    );
    // La pila de un error de otro realm del mismo origen tambien se copia.
    let other = rt.create_realm().unwrap();
    let (global, theirs) = (rt.global_object(), rt.realm_global(other).unwrap());
    rt.set_property(global, "otro", theirs).unwrap();
    check(
        &mut rt,
        &[(
            "var e = otro.eval(\"new TypeError('ajeno')\"); var c = copy(e); [typeof e.stack, c.stack === e.stack, c instanceof TypeError].join()",
            "string,true,true",
        )],
    );
}

/// Las claves de un objeto se fijan antes de leer ninguna; despues solo se mira si cada una sigue
/// siendo propia.
#[test]
fn las_claves_se_fijan_antes_de_leer() {
    let mut rt = copying();
    check(
        &mut rt,
        &[
            ("var o = {get a() { Object.defineProperty(o, 'b', {enumerable: false}); o.c = 3; return 1 }, b: 2}; JSON.stringify(copy(o))", "{\"a\":1,\"b\":2}"),
            ("var o = {get a() { delete o.b; return 1 }, b: 2, c: 3}; JSON.stringify(copy(o))", "{\"a\":1,\"c\":3}"),
            (
                "var l = [0, 0, 0]; Object.defineProperty(l, 0, {get() { l.length = 1; return 'x' }, enumerable: true, configurable: true}); \
                 var c = copy(l); [c.length, Object.keys(c)].join()",
                "3,0",
            ),
            // Los accesores se ejecutan en orden y en profundidad.
            (
                "var log = [], g = (n, v) => ({get [n]() { log.push(n); return v }}); \
                 copy([g('a', g('b', 1)), g('c', 2)]); log.join()",
                "a,b,c",
            ),
            ("try { copy({get a() { throw new Error('boom') }}) } catch (e) { e.message }", "boom"),
        ],
    );
}

#[test]
fn lo_que_no_se_clona() {
    let mut rt = copying();
    for src in [
        "() => 1",
        "Symbol()",
        "new WeakMap()",
        "new WeakRef({})",
        "Promise.resolve()",
        "new Proxy({}, {})",
        "(function () { return arguments })()",
        "globalThis",
        "({f() {}})",
        "[Object(Symbol())]",
        "[1].values()",
    ] {
        check(&mut rt, &[(&format!("try {{ copy({src}); 'copiado' }} catch (e) {{ e }}"), "DataCloneError no")]);
    }
}

/// Ni la profundidad ni el numero de valores tienen tope propio: el de la memoria de la pagina. Los
/// objetos que crea un accesor mientras se recorre siguen vivos (tambien con el recolector en estres,
/// con menos).
#[test]
fn profundo_y_grande() {
    let mut rt = copying();
    let (depth, many, made) = if std::env::var_os("SILLAR_JS_ESTRES").is_some() { (3000, 3000, 100) } else { (200_000, 1_200_000, 20_000) };
    let src = format!("var d = null; for (let i = 0; i < {depth}; i++) d = [d]; let c = copy(d), n = 0; while (c) {{ c = c[0]; n++ }} n");
    assert_eq!(ev_in(&mut rt, &src), depth.to_string());
    let src = format!("var l = Array.from({{length: {many}}}, (_, i) => i); copy(l).length + ',' + copy(l)[{many} - 1]");
    assert_eq!(ev_in(&mut rt, &src), format!("{many},{}", many - 1));
    let src = format!(
        "var o = Array.from({{length: {made}}}, (_, i) => ({{get v() {{ return {{s: 'v' + i, l: [i]}} }}, get w() {{ new Array(50).fill({{}}); return new Map([['k' + i, {{i}}]]) }}}})); \
         copy(o).every((x, i) => x.v.s === 'v' + i && x.v.l[0] === i && x.w.get('k' + i).i === i)"
    );
    assert_eq!(ev_in(&mut rt, &src), "true");
}

/// Un accesor que crea objetos sin fin acaba en el error de memoria del monton, no en la pila.
#[test]
fn sin_fin_acaba_por_memoria() {
    let mut rt = Runtime::new(sillar_js::Limits { heap_bytes: 8 << 20, ..Default::default() });
    let f = rt.new_function("copy", 1, |rt, call| {
        let v = call.arg(0);
        rt.structured_build(|rt, b| rt.structured_walk(v, &mut Copy(b)))
    });
    let g = rt.global_object();
    rt.define_property(g, "copy", f, false).unwrap();
    let r = ev_in(&mut rt, "const next = () => ({get next() { return next() }}); try { copy(next()); 'copiado' } catch (e) { e.name }");
    assert_eq!(r, "RangeError");
}

/// Piezas que no encajan son un error, no un fallo: llegan de mensajes de otro proceso.
#[test]
fn piezas_hostiles() {
    let mut rt = runtime();
    let number = Value::number(1.0);
    let cases: Vec<Vec<CloneToken>> = vec![
        vec![],
        vec![CloneToken::Close],
        vec![CloneToken::Ref(0)],
        vec![CloneToken::Object],
        vec![CloneToken::Object, CloneToken::Primitive(number)],
        vec![CloneToken::Object, CloneToken::Key(number)],
        vec![CloneToken::Key(Value::UNDEFINED)],
        vec![CloneToken::Primitive(number), CloneToken::Primitive(number)],
        vec![CloneToken::Boxed(Value::NULL)],
        vec![CloneToken::Array(u32::MAX), CloneToken::Index(u32::MAX), CloneToken::Primitive(number), CloneToken::Close],
        vec![CloneToken::Map(usize::MAX), CloneToken::Primitive(number), CloneToken::Close],
        vec![CloneToken::Set(usize::MAX)],
        vec![CloneToken::ViewEnd { offset: 0, length: None }],
        vec![CloneToken::View("Uint8Array"), CloneToken::Primitive(number), CloneToken::ViewEnd { offset: 0, length: None }],
        vec![CloneToken::View("Uint8Array"), CloneToken::Ref(0), CloneToken::ViewEnd { offset: 0, length: None }],
        vec![CloneToken::Buffer { object: number, max: None }],
        vec![CloneToken::RegExp { source: number, flags: number }],
        vec![CloneToken::Error { name: "Error", message: number, stack: Value::UNDEFINED, cause: false }, CloneToken::Close],
    ];
    for tokens in cases {
        let shown = format!("{tokens:?}");
        let r = rt.structured_build(|rt, b| tokens.into_iter().try_for_each(|t| b.emit(rt, t)));
        // El unico que es valido: un indice que no es de array queda como propiedad corriente.
        assert_eq!(r.is_ok(), shown.starts_with("[Array(4294967295), Index"), "{shown}");
    }
    // Vistas que no caben en su buffer, o con posicion o longitud que desbordan.
    for (offset, length) in [(0, Some(usize::MAX)), (usize::MAX, Some(1)), (usize::MAX, None), (9, None), (1, Some(2)), (0, None)] {
        for name in ["Uint32Array", "DataView"] {
            let buffer = rt.array_buffer(&[0; 8]).unwrap();
            let r = rt.structured_build(|rt, b| {
                b.emit(rt, CloneToken::View(if name == "DataView" { "DataView" } else { "Uint32Array" }))?;
                b.emit(rt, CloneToken::Made(buffer))?;
                b.emit(rt, CloneToken::ViewEnd { offset, length })
            });
            assert_eq!(r.is_ok(), name == "DataView" && (offset, length) == (1, Some(2)), "{name} {offset} {length:?}");
        }
    }
}
