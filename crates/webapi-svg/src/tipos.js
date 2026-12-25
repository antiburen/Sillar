// `SVGPoint`, `SVGRect` y `SVGMatrix`: los tipos de SVG 1.1 que el DOM de SVG sigue usando en los
// demas navegadores (`getBBox`, `getCTM`, `points`, `viewBox`...), aparte de los de Geometry. Unos
// llevan sus numeros y otros reflejan un atributo o una transformacion. Se crean al primer uso.
(classOf, member, later, ran) => {
  'use strict';
  const g = globalThis;
  const TE = TypeError, DE = g.DOMException;
  const O = Object, dp = O.defineProperty, create = O.create, Sym = Symbol, Num = Number, isFin = Number.isFinite, { cos, sin, tan, atan2, fround, PI } = Math;
  // El estado de cada objeto: `v` sus numeros, o `load` si reflejan otra cosa; `store` avisa (o
  // escribe en lo reflejado); `ro` si es de solo lectura.
  const S = new WeakMap();
  dp(S, 'get', { __proto__: null, value: S.get }); dp(S, 'set', { __proto__: null, value: S.set });
  const read = s => s.load ? s.load() : s.v;
  const object = (C, kind, v) => { const o = create(C.prototype); S.set(o, { __proto__: null, kind, v, load: null, store: null, ro: false }); return o; };
  const copy = v => v.length === 2 ? [v[0], v[1]] : v.length === 4 ? [v[0], v[1], v[2], v[3]] : [v[0], v[1], v[2], v[3], v[4], v[5]];
  // `this` por `m`, las dos como `[a, b, c, d, e, f]`.
  const mul = (n, m) => [n[0] * m[0] + n[2] * m[1], n[1] * m[0] + n[3] * m[1], n[0] * m[2] + n[2] * m[3], n[1] * m[2] + n[3] * m[3], n[0] * m[4] + n[2] * m[5] + n[4], n[1] * m[4] + n[3] * m[5] + n[5]];
  let built;
  const loaded = () => built || (built = build());

  // Corre cuando ya ha corrido la pagina: nada de `for of`, desestructurar ni buscar metodos en
  // prototipos que ella pueda cambiar.
  const build = () => {
    const classes = { __proto__: null };
    const iface = name => {
      const C = { [name]: class { constructor() { throw new TE('Illegal constructor'); } } }[name];
      dp(C.prototype, Sym.toStringTag, { __proto__: null, value: name, configurable: true });
      classes[name] = C;
      return C;
    };
    const of = (o, kind) => { const s = S.get(o); if (!s || s.kind !== kind) throw new TE('Illegal invocation'); return s; };
    // `single`: los numeros son `float`, como en los puntos y rectangulos.
    const field = (C, kind, key, i, single) => {
      const where = "Failed to set the '" + key + "' property on '" + kind + "': ";
      dp(C.prototype, key, { __proto__: null,
        get() { return read(of(this, kind))[i]; },
        set(x) {
          const s = of(this, kind);
          let n = Num(x);
          if (!isFin(n)) throw new TE(where + 'The provided ' + (single ? 'float' : 'double') + ' value is non-finite.');
          if (single) n = fround(n);
          if (s.ro) throw new DE(where + 'This object is read-only.', 'NoModificationAllowedError');
          const v = copy(read(s));
          v[i] = n;
          if (!s.load) s.v = v;
          if (s.store) s.store(v);
        }, enumerable: true, configurable: true });
    };
    const methods = (C, from, names) => { for (let i = 0; i < names.length; i++) dp(C.prototype, names[i], { __proto__: null, value: from[names[i]], writable: true, enumerable: true, configurable: true }); };
    const failed = (method, kind) => "Failed to execute '" + method + "' on '" + kind + "': ";
    const need = (args, n, method, kind) => {
      if (args.length < n) throw new TE(failed(method, kind) + n + (n > 1 ? ' arguments' : ' argument') + ' required, but only ' + args.length + ' present.');
    };
    const float = (x, method, kind) => {
      const n = Num(x);
      if (!isFin(n)) throw new TE(failed(method, kind) + 'The provided float value is non-finite.');
      return fround(n);
    };
    // Los numeros de la `SVGMatrix` que se pasa; otra cosa, ni una `DOMMatrix`, no vale.
    const valuesOf = (m, method, kind) => {
      const s = S.get(m);
      if (!s || s.kind !== 'SVGMatrix') throw new TE(failed(method, kind) + "parameter 1 is not of type 'SVGMatrix'.");
      return read(s);
    };

    const SVGPoint = iface('SVGPoint');
    field(SVGPoint, 'SVGPoint', 'x', 0, true);
    field(SVGPoint, 'SVGPoint', 'y', 1, true);
    const point = (x, y) => object(SVGPoint, 'SVGPoint', [fround(x), fround(y)]);
    methods(SVGPoint, {
      matrixTransform(matrix) {
        const p = read(of(this, 'SVGPoint'));
        need(arguments, 1, 'matrixTransform', 'SVGPoint');
        const m = valuesOf(matrix, 'matrixTransform', 'SVGPoint');
        return point(m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]);
      },
    }, ['matrixTransform']);

    const SVGRect = iface('SVGRect');
    field(SVGRect, 'SVGRect', 'x', 0, true);
    field(SVGRect, 'SVGRect', 'y', 1, true);
    field(SVGRect, 'SVGRect', 'width', 2, true);
    field(SVGRect, 'SVGRect', 'height', 3, true);
    const rect = (x, y, w, h) => object(SVGRect, 'SVGRect', [fround(x), fround(y), fround(w), fround(h)]);

    const SVGMatrix = iface('SVGMatrix');
    const PARTS = ['a', 'b', 'c', 'd', 'e', 'f'];
    for (let i = 0; i < 6; i++) field(SVGMatrix, 'SVGMatrix', PARTS[i], i, false);
    const matrix = v => object(SVGMatrix, 'SVGMatrix', copy(v));
    const self = o => read(of(o, 'SVGMatrix'));
    const by = (v, m) => matrix(mul(v, m));
    methods(SVGMatrix, {
      flipX() { return by(self(this), [-1, 0, 0, 1, 0, 0]); },
      flipY() { return by(self(this), [1, 0, 0, -1, 0, 0]); },
      inverse() {
        const v = self(this), det = v[0] * v[3] - v[1] * v[2];
        if (!det) throw new DE(failed('inverse', 'SVGMatrix') + 'The matrix is not invertible.', 'InvalidStateError');
        return matrix([v[3] / det, -v[1] / det, -v[2] / det, v[0] / det, (v[2] * v[5] - v[3] * v[4]) / det, (v[1] * v[4] - v[0] * v[5]) / det]);
      },
      multiply(secondMatrix) {
        const v = self(this);
        need(arguments, 1, 'multiply', 'SVGMatrix');
        return by(v, valuesOf(secondMatrix, 'multiply', 'SVGMatrix'));
      },
      rotate(angle) {
        const v = self(this);
        need(arguments, 1, 'rotate', 'SVGMatrix');
        const a = float(angle, 'rotate', 'SVGMatrix') * PI / 180;
        return by(v, [cos(a), sin(a), -sin(a), cos(a), 0, 0]);
      },
      rotateFromVector(x, y) {
        const v = self(this);
        need(arguments, 2, 'rotateFromVector', 'SVGMatrix');
        x = float(x, 'rotateFromVector', 'SVGMatrix');
        y = float(y, 'rotateFromVector', 'SVGMatrix');
        if (!x || !y) throw new DE(failed('rotateFromVector', 'SVGMatrix') + 'Arguments cannot be zero.', 'InvalidAccessError');
        const a = atan2(y, x);
        return by(v, [cos(a), sin(a), -sin(a), cos(a), 0, 0]);
      },
      scale(scaleFactor) {
        const v = self(this);
        need(arguments, 1, 'scale', 'SVGMatrix');
        const k = float(scaleFactor, 'scale', 'SVGMatrix');
        return by(v, [k, 0, 0, k, 0, 0]);
      },
      scaleNonUniform(scaleFactorX, scaleFactorY) {
        const v = self(this);
        need(arguments, 2, 'scaleNonUniform', 'SVGMatrix');
        return by(v, [float(scaleFactorX, 'scaleNonUniform', 'SVGMatrix'), 0, 0, float(scaleFactorY, 'scaleNonUniform', 'SVGMatrix'), 0, 0]);
      },
      skewX(angle) {
        const v = self(this);
        need(arguments, 1, 'skewX', 'SVGMatrix');
        return by(v, [1, 0, tan(float(angle, 'skewX', 'SVGMatrix') * PI / 180), 1, 0, 0]);
      },
      skewY(angle) {
        const v = self(this);
        need(arguments, 1, 'skewY', 'SVGMatrix');
        return by(v, [1, tan(float(angle, 'skewY', 'SVGMatrix') * PI / 180), 0, 1, 0, 0]);
      },
      translate(x, y) {
        const v = self(this);
        need(arguments, 2, 'translate', 'SVGMatrix');
        return by(v, [1, 0, 0, 1, float(x, 'translate', 'SVGMatrix'), float(y, 'translate', 'SVGMatrix')]);
      },
    }, ['flipX', 'flipY', 'inverse', 'multiply', 'rotate', 'rotateFromVector', 'scale', 'scaleNonUniform', 'skewX', 'skewY', 'translate']);
    ran('tipos', classes);
    return { __proto__: null, classes, point, rect, matrix, valuesOf };
  };

  const NAMES = ['SVGPoint', 'SVGRect', 'SVGMatrix'];
  for (let i = 0; i < 3; i++) { const name = NAMES[i]; later(g, name, () => loaded().classes[name]); }
  // Fabricas de `<svg>`.
  const factory = (name, f) => member('SVGSVGElement', name, true, { [name]() {
    if (!(this instanceof classOf('SVGSVGElement'))) throw new TE('Illegal invocation');
    return f();
  } }[name]);
  factory('createSVGPoint', () => loaded().point(0, 0));
  factory('createSVGRect', () => loaded().rect(0, 0, 0, 0));
  factory('createSVGMatrix', () => loaded().matrix([1, 0, 0, 1, 0, 0]));
  // Para el anfitrion y `svgdom.js`.
  return {
    __proto__: null,
    point: (x, y) => loaded().point(x, y),
    rect: (x, y, w, h) => loaded().rect(x, y, w, h),
    matrix: v => loaded().matrix(v),
    valuesOf: (m, method, kind) => loaded().valuesOf(m, method, kind),
    state: o => S.get(o),
    mul,
  };
}
