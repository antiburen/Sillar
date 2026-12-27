//! Geometry Interfaces (`DOMPoint`, `DOMMatrix`, `DOMQuad`), con lo que Chrome 159 responde.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::WindowOptions;

fn page() -> sillar_webapi::Window {
    window_with("<!DOCTYPE html><body></body>", WindowOptions { url: "https://example.test/".into(), ..Default::default() }).0
}

const CAUGHT: &str = "const caught = f => { try { f(); return 'nada'; } catch (e) { return e.name + ': ' + e.message; } };";

#[test]
fn cuadrilateros() {
    let mut w = page();
    check(
        &mut w,
        r#"
        const flat = q => [q.p1, q.p2, q.p3, q.p4].map(p => [p.x, p.y, p.z, p.w].join(' ')).join();
        eq(flat(new DOMQuad()), '0 0 0 1,0 0 0 1,0 0 0 1,0 0 0 1');
        eq(flat(new DOMQuad({ x: 1, y: 2 }, { x: 3 }, null, { y: 4, w: 2 })), '1 2 0 1,3 0 0 1,0 0 0 1,0 4 0 2');
        eq(flat(DOMQuad.fromRect({ x: 1, y: 2, width: -3, height: 4 })), '1 2 0 1,-2 2 0 1,-2 6 0 1,1 6 0 1');
        eq(flat(DOMQuad.fromQuad({ p2: { x: 5 } })), '0 0 0 1,5 0 0 1,0 0 0 1,0 0 0 1');
        const q = DOMQuad.fromRect({ x: 1, y: 2, width: -3, height: 4 }), b = q.getBounds();
        eq([b.x, b.y, b.width, b.height, b.constructor.name].join(), '-2,2,3,4,DOMRect');
        assert(q.p1 === q.p1 && q.getBounds() !== b && q.p1 instanceof DOMPoint);
        q.p1.x = 10; eq(q.getBounds().width, 12, 'los puntos son los del cuadrilatero');
        assert(isNaN(new DOMQuad({ x: NaN }).getBounds().width));
        const bad = new DOMRect(NaN, 1, 2, 3); assert(isNaN(bad.left) && isNaN(bad.right) && bad.top === 1);
        const j = q.toJSON(); eq(Object.keys(j).join(), 'p1,p2,p3,p4'); assert(j.p1 === q.p1);
        eq(Object.prototype.toString.call(q), '[object DOMQuad]');
        eq(Object.getOwnPropertyNames(DOMQuad.prototype).join(), 'p1,p2,p3,p4,getBounds,toJSON,constructor');
        eq([DOMQuad.length, DOMQuad.fromRect.length, DOMQuad.fromQuad.length].join(), '0,0,0');
        const copy = structuredClone(new DOMQuad({ x: 1, w: 5 }, { y: 2 }, {}, { z: 3 }));
        eq(flat(copy), '1 0 0 5,0 2 0 1,0 0 0 1,0 0 3 1'); assert(copy instanceof DOMQuad);
        "#,
    );
    check(
        &mut w,
        &format!("{CAUGHT} eq(caught(() => new DOMQuad(1)), \"TypeError: Failed to construct 'DOMQuad': The provided value is not of type 'DOMPointInit'.\");"),
    );
}

#[test]
fn operaciones_de_las_matrices() {
    let mut w = page();
    check(
        &mut w,
        r#"
        const m = () => new DOMMatrix();
        // El ultimo bit del seno y el coseno de 45 grados depende de la biblioteca matematica del sistema.
        const cos = Math.cos(Math.PI / 4), sin = Math.sin(Math.PI / 4);
        eq(m().rotateFromVector(1, 1).toString(), `matrix(${cos}, ${sin}, ${-sin}, ${cos}, 0, 0)`);
        eq(m().rotateFromVector().toString(), 'matrix(1, 0, 0, 1, 0, 0)');
        eq(m().rotateFromVector(0, 5).a.toFixed(9), '0.000000000');
        const short = x => x.toString().replace(/\d+\.\d+/g, n => String(Math.round(n * 1e12) / 1e12));
        eq(short(m().rotateAxisAngle(1, 1, 0, 45)), 'matrix3d(0.853553390593, 0.146446609407, -0.5, 0, 0.146446609407, 0.853553390593, 0.5, 0, 0.5, -0.5, 0.707106781187, 0, 0, 0, 0, 1)');
        assert(m().rotateAxisAngle(0, 0, 1, 45).is2D && m().rotateAxisAngle().is2D);
        eq(m().skewX(30).skewY(10).toString(), 'matrix(1.1018024297774263, 0.17632698070846498, 0.5773502691896257, 1, 0, 0)');
        eq(m().scaleNonUniform(2, 3).toString() + m().scaleNonUniform(2).toString(), 'matrix(2, 0, 0, 3, 0, 0)matrix(2, 0, 0, 1, 0, 0)');
        const s = m(); assert(s.skewXSelf(10) === s && s.skewYSelf(1) === s && s.rotateFromVectorSelf(1, 0) === s && s.rotateAxisAngleSelf(0, 1, 0, 5) === s && !s.is2D);
        eq(DOMMatrix.fromMatrix({ is2D: false }).toString(), 'matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1)');
        assert(DOMMatrixReadOnly.fromMatrix({ a: 2 }).constructor === DOMMatrixReadOnly);
        eq(DOMMatrix.fromFloat32Array(new Float32Array([1, 2, 3, 4, 5, 6])).toString(), 'matrix(1, 2, 3, 4, 5, 6)');
        assert(!DOMMatrixReadOnly.fromFloat64Array(new Float64Array(16)).is2D);
        eq(new DOMMatrix('translate(1in, 2pt) rotate(0) scale(50%)').toString(), 'matrix(0.5, 0, 0, 0.5, 96, 2.6666667461395264)'.replace('2.6666667461395264', String(2 * 96 / 72)));
        eq(new DOMMatrix(' NONE ').toString(), 'matrix(1, 0, 0, 1, 0, 0)');
        eq(new DOMMatrix('').toString(), 'matrix(1, 0, 0, 1, 0, 0)');
        eq(new DOMMatrix('translate(calc(2 * 2.5px))/**/scale(2)').e, 5);
        eq(JSON.stringify(DOMPoint.fromPoint({ x: 1, w: 3 })) + DOMPointReadOnly.fromPoint().constructor.name, '{"x":1,"y":0,"z":0,"w":3}DOMPointReadOnly');
        eq([DOMMatrix.fromMatrix.length, DOMMatrix.fromFloat32Array.length, DOMPoint.fromPoint.length, DOMMatrix.length].join(), '0,1,0,0');
        eq(Object.keys(DOMPoint.prototype).join(), 'x,y,z,w');
        assert(Object.keys(DOMMatrix.prototype).includes('skewXSelf') && 'rotateAxisAngle' in DOMMatrixReadOnly.prototype);
        "#,
    );
}

#[test]
fn errores_de_las_matrices() {
    let mut w = page();
    check(
        &mut w,
        &format!(
            r#"{CAUGHT}
        const mismatch = 'Property mismatch on matrix initialization.';
        eq(caught(() => DOMMatrix.fromMatrix({{ a: 1, m11: 2 }})), "TypeError: Failed to execute 'fromMatrix' on 'DOMMatrix': " + mismatch);
        eq(caught(() => DOMMatrix.fromMatrix({{ is2D: true, m33: 2 }})), "TypeError: Failed to execute 'fromMatrix' on 'DOMMatrix': The is2D member is set to true but the input matrix is a 3d matrix.");
        eq(caught(() => new DOMMatrix().multiply({{ a: 1, m11: 2 }})), "TypeError: Failed to execute 'multiply' on 'DOMMatrixReadOnly': " + mismatch);
        eq(caught(() => new DOMPoint().matrixTransform({{ a: 1, m11: 2 }})), "TypeError: Failed to execute 'matrixTransform' on 'DOMPointReadOnly': " + mismatch);
        const size = 'The sequence must contain 6 elements for a 2D matrix or 16 elements for a 3D matrix.';
        eq(caught(() => DOMMatrix.fromFloat32Array(new Float32Array(5))), "TypeError: Failed to execute 'fromFloat32Array' on 'DOMMatrix': " + size);
        eq(caught(() => DOMMatrix.fromFloat32Array([1, 2, 3, 4, 5, 6])), "TypeError: Failed to execute 'fromFloat32Array' on 'DOMMatrix': parameter 1 is not of type 'Float32Array'.");
        eq(caught(() => new DOMMatrix([1, 2, 3])), "TypeError: Failed to construct 'DOMMatrix': " + size);
        eq(caught(() => new DOMMatrix('translate(1em)')), "SyntaxError: Failed to construct 'DOMMatrix': Values must be resolvable at parse time");
        for (const bad of ['scale(2 2)', 'scale (2)', 'scale(1), scale(1)', 'translate(1)', 'rotate(45)', 'rotate(5deg, 5, 5)', 'inherit', ' ', '/**/', 'translate(10%)', 'matrix(1,0,0,1,0)', 'scale(' + 'calc('.repeat(100)])
            assert(caught(() => new DOMMatrix(bad)).startsWith('SyntaxError: '), bad);
        "#
        ),
    );
}

/// Lo que una pagina cambie en los prototipos no llega a las clases, que se crean al primer uso.
#[test]
fn las_clases_no_pasan_por_lo_de_la_pagina() {
    let mut w = page();
    check(
        &mut w,
        r#"
        let seen = 0;
        const hit = () => { seen++; };
        const trap = (o, k, d) => Object.defineProperty(o, k, Object.assign(Object.create(null), d, { configurable: true }));
        trap(Object.prototype, 'get', { get: hit });
        trap(Object.prototype, 'value', { get: hit });
        trap(Array.prototype, '0', { set: hit });
        Array.prototype.forEach = hit; Array.prototype[Symbol.iterator] = hit;
        const m = new DOMMatrix('translate(2px, 3px)');
        const e = m.e, f = DOMPoint.fromPoint({ x: 1 }).matrixTransform(m).y, w = DOMQuad.fromRect({ width: 4 }).getBounds().width;
        delete Object.prototype.get; delete Object.prototype.value; delete Array.prototype['0'];
        eq([e, f, w, seen].join(), '2,3,4,0');
        "#,
    );
}
