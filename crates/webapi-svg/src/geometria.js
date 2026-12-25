// Geometry Interfaces: `DOMPoint`, `DOMMatrix` y `DOMQuad` (y sus versiones de solo lectura). Son
// calculo puro, sin estado del anfitrion. En un worker no hay cadenas CSS: ni el constructor las
// admite ni estan `setMatrixValue` ni `toString`, como manda la norma. Las clases se crean al
// primer uso: una ventana que no las toca no las paga.
(function (classOf, member, later, ran, isWorker) {
  'use strict';
  const g = globalThis;
  const K = ['m11', 'm12', 'm13', 'm14', 'm21', 'm22', 'm23', 'm24', 'm31', 'm32', 'm33', 'm34', 'm41', 'm42', 'm43', 'm44'];
  const ID = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  // Los metodos se llaman cuando ya ha corrido la pagina: lo que usan se toma ahora, y ni los
  // estados ni las listas internas pasan por nada que ella pueda cambiar.
  const apply = Reflect.apply, ownKeys = Reflect.ownKeys, O = Object, create = O.create, setProto = O.setPrototypeOf, dp = O.defineProperty, gopd = O.getOwnPropertyDescriptor;
  const TE = TypeError, DE = g.DOMException, Sym = Symbol;
  const Num = Number, Str = String, num = parseFloat, finite = isFinite, F32 = Float32Array, F64 = Float64Array;
  const { cos, sin, tan, atan2, sqrt, PI, min, max } = Math;
  const call = f => (o, ...a) => apply(f, o, a);
  const lower = call(Str.prototype.toLowerCase), codeAt = call(Str.prototype.charCodeAt), slice = call(Str.prototype.slice), exec = call(RegExp.prototype.exec), indexOf = call(Str.prototype.indexOf);
  const typedTag = gopd(O.getPrototypeOf(F32.prototype), Sym.toStringTag).get;
  const ArrayFrom = Array.from, ArrayC = Array;
  const space = c => c === 32 || c === 9 || c === 10 || c === 12 || c === 13;
  // El estado de cada punto, matriz (`S`) y cuadrilatero (`Q`), y los que se pueden escribir
  // (`DOMPoint`, `DOMMatrix`: al clonar, cada uno sale de su interfaz). Se crean al instalar: despues,
  // la pagina puede haber cambiado sus metodos.
  const own = (map, names) => { for (let i = 0; i < names.length; i++) dp(map, names[i], { __proto__: null, value: map[names[i]] }); return map; };
  const S = own(new WeakMap(), ['get', 'set']), Q = own(new WeakMap(), ['get', 'set']), MUTABLE = own(new WeakSet(), ['add', 'has']);
  let built;
  const load = () => built || (built = build());
  // Corre cuando ya ha corrido la pagina: nada de `for of`, desestructurar, descriptores con
  // prototipo ni escribir en huecos de una lista.
  const build = () => {
  // Al crearse, no al instalar: entonces un worker todavia es una ventana.
  const inWorker = isWorker();
  const get = m => { const v = S.get(m); if (!v) throw new TE('Illegal invocation'); return v; };
  const copy = v => [v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11], v[12], v[13], v[14], v[15]];
  const state = (v, flat) => ({ __proto__: null, v, flat });
  const mul = (a, b) => { const o = copy(ID); for (let r = 0; r < 4; r++) for (let c = 0; c < 4; c++) { let s = 0; for (let k = 0; k < 4; k++) s += b[r * 4 + k] * a[k * 4 + c]; o[r * 4 + c] = s; } return o; };
  const from6 = v => [v[0], v[1], 0, 0, v[2], v[3], 0, 0, 0, 0, 1, 0, v[4], v[5], 0, 1];
  const rot = a => { const c = cos(a), s = sin(a); return [c, s, 0, 0, -s, c, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]; };
  // Giro de `a` radianes sobre el eje (x, y, z); un eje nulo no gira.
  const rot3 = (x, y, z, a) => {
    const l = sqrt(x * x + y * y + z * z);
    if (!(l > 0)) return copy(ID);
    x /= l; y /= l; z /= l;
    const s = sin(a / 2), c = cos(a / 2), sc_ = s * c, sq = s * s;
    return [1 - 2 * (y * y + z * z) * sq, 2 * (x * y * sq + z * sc_), 2 * (x * z * sq - y * sc_), 0,
      2 * (x * y * sq - z * sc_), 1 - 2 * (x * x + z * z) * sq, 2 * (y * z * sq + x * sc_), 0,
      2 * (x * z * sq + y * sc_), 2 * (y * z * sq - x * sc_), 1 - 2 * (x * x + y * y) * sq, 0, 0, 0, 0, 1];
  };
  const tr = (x, y, z) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1];
  const sc = (x, y, z) => [x, 0, 0, 0, 0, y, 0, 0, 0, 0, z, 0, 0, 0, 0, 1];
  const rad = d => d * PI / 180;

  // --- La cadena de `transform` de CSS ---
  // Solo valores que se resuelven sin un elemento: unidades absolutas, angulos y `calc()` de ellos.
  const UNITS = { __proto__: null, px: ['l', 1], cm: ['l', 96 / 2.54], mm: ['l', 96 / 25.4], q: ['l', 96 / 101.6], in: ['l', 96], pt: ['l', 96 / 72], pc: ['l', 16],
    deg: ['a', PI / 180], rad: ['a', 1], grad: ['a', PI / 200], turn: ['a', 2 * PI], '%': ['p', 0.01], '': ['n', 1] };
  const RELATIVE = /^(?:em|ex|ch|rem|lh|rlh|cap|ic|vw|vh|vi|vb|vmin|vmax|svw|svh|lvw|lvh|dvw|dvh|cqw|cqh|cqi|cqb|cqmin|cqmax)$/;
  const NUMBER = /^[+-]?(?:\d*\.\d+|\d+)(?:e[+-]?\d+)?/i, IDENT = /^[a-z%][a-z0-9]*|^%/i;
  const MAX_TEXT = 65536, MAX_NESTING = 32;
  function parse(input, where) {
    const bad = message => { throw new DE(where + (message || "Failed to parse '" + slice(input, 0, 64) + "'."), 'SyntaxError'); };
    if (input === '') return state(copy(ID), true);
    if (input.length > MAX_TEXT) bad();
    // Los comentarios valen como un espacio.
    let t = '';
    for (let i = 0; i < input.length;) {
      const open = indexOf(input, '/*', i);
      if (open < 0) { t += slice(input, i); break; }
      const close = indexOf(input, '*/', open + 2);
      t += slice(input, i, open) + ' ';
      i = close < 0 ? input.length : close + 2;
    }
    let at = 0;
    const skip = () => { while (at < t.length && space(codeAt(t, at))) at++; };
    const eat = c => { if (t[at] !== c) return false; at++; return true; };
    const word = re => { const m = exec(re, slice(t, at)); if (!m) return ''; at += m[0].length; return m[0]; };
    // Un valor es `{ k: tipo, n }`: numero, longitud en px, angulo en radianes o porcentaje.
    const primary = depth => {
      if (depth > MAX_NESTING) bad();
      skip();
      if (eat('(')) { const v = sum(depth + 1); if (!eat(')')) bad(); return v; }
      const text = word(NUMBER);
      if (text) {
        const unit = lower(word(IDENT));
        if (exec(RELATIVE, unit)) bad('Values must be resolvable at parse time');
        const u = UNITS[unit];
        if (!u) bad();
        return { __proto__: null, k: u[0], n: Num(text) * u[1] };
      }
      if (lower(word(IDENT)) !== 'calc' || !eat('(')) bad();
      const v = sum(depth + 1);
      if (!eat(')')) bad();
      return v;
    };
    const product = depth => {
      let v = primary(depth);
      for (;;) {
        skip();
        if (eat('*')) {
          const w = primary(depth);
          if (v.k !== 'n' && w.k !== 'n') bad();
          v = { __proto__: null, k: v.k === 'n' ? w.k : v.k, n: v.n * w.n };
        } else if (eat('/')) {
          const w = primary(depth);
          if (w.k !== 'n' || w.n === 0) bad();
          v = { __proto__: null, k: v.k, n: v.n / w.n };
        } else return v;
      }
    };
    const sum = depth => {
      let v = product(depth);
      for (;;) {
        skip();
        const sign = eat('+') ? 1 : eat('-') ? -1 : 0;
        if (!sign) return v;
        const w = product(depth);
        if (v.k !== w.k) bad();
        v = { __proto__: null, k: v.k, n: v.n + sign * w.n };
      }
    };
    // Los argumentos, separados por comas; `kinds` dice de que tipo es cada uno.
    const args = (least, kinds) => {
      const out = [];
      for (let i = 0; i < kinds.length; i++) {
        skip();
        if (i && !eat(',')) break;
        skip();
        const v = sum(0), k = kinds[i];
        // Un cero sin unidad vale como longitud o angulo; un porcentaje, como factor de escala.
        const fits = v.k === k || (v.k === 'n' && v.n === 0 && (k === 'l' || k === 'a')) || (k === 's' && (v.k === 'n' || v.k === 'p'));
        if (!fits) bad();
        dp(out, i, { __proto__: null, value: v.n, writable: true, enumerable: true, configurable: true });
      }
      skip();
      if (!eat(')') || out.length < least) bad();
      return out;
    };
    let m = copy(ID), flat = true, first = true;
    for (;;) {
      skip();
      if (at >= t.length) break;
      const name = lower(word(IDENT));
      if (!name) bad();
      if (first && name === 'none') { skip(); if (at < t.length) bad(); return state(m, true); }
      first = false;
      if (!eat('(')) bad();
      let x, a;
      switch (name) {
        case 'matrix': x = from6(args(6, 'nnnnnn')); break;
        case 'matrix3d': x = copy(args(16, 'nnnnnnnnnnnnnnnn')); flat = false; break;
        case 'translate': a = args(1, 'll'); x = tr(a[0], a.length > 1 ? a[1] : 0, 0); break;
        case 'translatex': a = args(1, 'l'); x = tr(a[0], 0, 0); break;
        case 'translatey': a = args(1, 'l'); x = tr(0, a[0], 0); break;
        case 'translatez': a = args(1, 'l'); x = tr(0, 0, a[0]); flat = false; break;
        case 'translate3d': a = args(3, 'lll'); x = tr(a[0], a[1], a[2]); flat = false; break;
        case 'scale': a = args(1, 'ss'); x = sc(a[0], a.length > 1 ? a[1] : a[0], 1); break;
        case 'scalex': a = args(1, 's'); x = sc(a[0], 1, 1); break;
        case 'scaley': a = args(1, 's'); x = sc(1, a[0], 1); break;
        case 'scalez': a = args(1, 's'); x = sc(1, 1, a[0]); flat = false; break;
        case 'scale3d': a = args(3, 'sss'); x = sc(a[0], a[1], a[2]); flat = false; break;
        case 'rotate': x = rot(args(1, 'a')[0]); break;
        case 'rotatez': x = rot(args(1, 'a')[0]); flat = false; break;
        case 'rotatex': x = rot3(1, 0, 0, args(1, 'a')[0]); flat = false; break;
        case 'rotatey': x = rot3(0, 1, 0, args(1, 'a')[0]); flat = false; break;
        case 'rotate3d': a = args(4, 'nnna'); x = rot3(a[0], a[1], a[2], a[3]); flat = false; break;
        case 'skewx': x = copy(ID); x[4] = tan(args(1, 'a')[0]); break;
        case 'skewy': x = copy(ID); x[1] = tan(args(1, 'a')[0]); break;
        case 'skew': a = args(1, 'aa'); x = copy(ID); x[4] = tan(a[0]); x[1] = a.length > 1 ? tan(a[1]) : 0; break;
        case 'perspective': {
          x = copy(ID); flat = false;
          skip();
          const save = at;
          if (lower(word(IDENT)) !== 'none') {
            at = save;
            a = args(1, 'l');
            if (a[0] < 0) bad();
            x[11] = -1 / max(a[0], 1);
          } else { skip(); if (!eat(')')) bad(); }
          break;
        }
        default: bad();
      }
      m = mul(m, x);
    }
    // Ni espacios solos ni comentarios solos.
    if (first) bad();
    return state(m, flat);
  }

  const flatOf = v => v[2] === 0 && v[3] === 0 && v[6] === 0 && v[7] === 0 && v[8] === 0 && v[9] === 0 && v[10] === 1 && v[11] === 0 && v[14] === 0 && v[15] === 1;
  const SIZE = 'The sequence must contain 6 elements for a 2D matrix or 16 elements for a 3D matrix.';
  // De una lista de 6 o 16 numeros.
  const fromList = (l, where) => {
    if (l.length === 6) return state(from6(l), true);
    if (l.length === 16) return state(copy(l), false);
    throw new TE(where + SIZE);
  };
  function init(self, a, name) {
    let s;
    const where = "Failed to construct '" + name + "': ";
    if (a === undefined) s = state(copy(ID), true);
    else if (a !== null && typeof a === 'object' && a[Sym.iterator] !== undefined) s = fromList(apply(ArrayFrom, ArrayC, [a, Num]), where);
    else {
      if (inWorker) throw new TE(where + name + " can't be constructed with strings on workers.");
      s = parse(Str(a), where);
    }
    S.set(self, s);
  }
  // Los nombres de `a`..`f` y el elemento de la matriz que es cada uno.
  const TWO = [['a', 0, 'm11'], ['b', 1, 'm12'], ['c', 4, 'm21'], ['d', 5, 'm22'], ['e', 12, 'm41'], ['f', 13, 'm42']];
  const same = (a, b) => a === b || (a !== a && b !== b);
  // `DOMMatrixInit`, ya validado y completado: `{ v, flat }`.
  const dict = (o, where) => {
    const known = typeof o === 'object' && o !== null ? S.get(o) : undefined;
    if (known && known.v.length === 16) return known;
    if (o !== undefined && o !== null && typeof o !== 'object' && typeof o !== 'function') throw new TE(where + "The provided value is not of type 'DOMMatrixInit'.");
    o = o || { __proto__: null };
    const v = copy(ID);
    // Un bit por cada `m11`..`m44` que viene.
    let given = 0;
    for (let i = 0; i < 16; i++) { const x = o[K[i]]; if (x !== undefined) { v[i] = Num(x); given |= 1 << i; } }
    for (let i = 0; i < 6; i++) {
      const x = o[TWO[i][0]], p = TWO[i][1];
      if (x === undefined) continue;
      const n = Num(x);
      if (given & 1 << p && !same(n, v[p])) throw new TE(where + 'Property mismatch on matrix initialization.');
      if (!(given & 1 << p)) v[p] = n;
    }
    const given2d = o.is2D, deep = !flatOf(v);
    if (given2d !== undefined && given2d && deep) throw new TE(where + 'The is2D member is set to true but the input matrix is a 3d matrix.');
    return state(v, given2d === undefined ? !deep : !!given2d);
  };
  const inv = m => {
    const o = copy(ID);
    const c = (r0, r1, r2, c0, c1, c2) => m[r0 * 4 + c0] * (m[r1 * 4 + c1] * m[r2 * 4 + c2] - m[r1 * 4 + c2] * m[r2 * 4 + c1]) - m[r0 * 4 + c1] * (m[r1 * 4 + c0] * m[r2 * 4 + c2] - m[r1 * 4 + c2] * m[r2 * 4 + c0]) + m[r0 * 4 + c2] * (m[r1 * 4 + c0] * m[r2 * 4 + c1] - m[r1 * 4 + c1] * m[r2 * 4 + c0]);
    // Las tres filas o columnas que quedan al quitar una.
    const without = x => [x === 0 ? 1 : 0, x <= 1 ? 2 : 1, x <= 2 ? 3 : 2];
    let det = 0;
    for (let r = 0; r < 4; r++) for (let k = 0; k < 4; k++) { const rs = without(r), cs = without(k); const cof = ((r + k) % 2 ? -1 : 1) * c(rs[0], rs[1], rs[2], cs[0], cs[1], cs[2]); o[k * 4 + r] = cof; if (r === 0) det += m[k] * cof; }
    if (det === 0) return null;
    for (let i = 0; i < 16; i++) o[i] /= det;
    return o;
  };
  const failed = (method, C) => "Failed to execute '" + method + "' on '" + C + "': ";
  // `C` es la interfaz que se nombra en el error.
  const times = (self, o, method, C) => { const s = get(self), b = dict(o, failed(method, C)); s.v = mul(s.v, b.v); s.flat = s.flat && b.flat; return self; };
  const before = (self, o) => { const s = get(self), b = dict(o, failed('preMultiplySelf', 'DOMMatrix')); s.v = mul(b.v, s.v); s.flat = s.flat && b.flat; return self; };
  const move = (self, x, y, z) => { const s = get(self); s.v = mul(s.v, tr(+x, +y, +z)); if (+z) s.flat = false; return self; };
  const grow = (self, x, y, z, ox, oy, oz) => { if (y === undefined) y = x; const s = get(self); s.v = mul(mul(mul(s.v, tr(+ox, +oy, +oz)), sc(+x, +y, +z)), tr(-ox, -oy, -oz)); if (+z !== 1 || +oz) s.flat = false; return self; };
  const turn = (self, x, y, z) => {
    if (y === undefined && z === undefined) { z = x; x = 0; y = 0; }
    x = +x; y = y === undefined ? 0 : +y; z = z === undefined ? 0 : +z;
    const s = get(self);
    s.v = mul(s.v, rot(rad(z)));
    if (x || y) {
      s.flat = false;
      s.v = mul(mul(s.v, rot3(0, 1, 0, rad(y))), rot3(1, 0, 0, rad(x)));
    }
    return self;
  };
  const about = (self, x, y, z, angle) => {
    const s = get(self);
    x = +x; y = +y; z = +z;
    s.v = mul(s.v, rot3(x, y, z, rad(+angle)));
    if (x || y) s.flat = false;
    return self;
  };
  const toVector = (self, x, y) => {
    const s = get(self);
    x = +x; y = +y;
    s.v = mul(s.v, rot(x === 0 && y === 0 ? 0 : atan2(y, x)));
    return self;
  };
  const shear = (self, at, degrees) => { const s = get(self), m = copy(ID); m[at] = tan(rad(+degrees)); s.v = mul(s.v, m); return self; };
  const invert = self => { const s = get(self), i = inv(s.v); if (i) s.v = i; else { const n = copy(ID); for (let k = 0; k < 16; k++) n[k] = 0 / 0; s.v = n; s.flat = false; } return self; };

  // `DOMPointInit`: sus cuatro numeros.
  const pointInit = (p, where) => {
    if (p !== undefined && p !== null && typeof p !== 'object' && typeof p !== 'function') throw new TE(where + "The provided value is not of type 'DOMPointInit'.");
    p = p || { __proto__: null };
    const w = p.w, x = p.x, y = p.y, z = p.z;
    return [x === undefined ? 0 : +x, y === undefined ? 0 : +y, z === undefined ? 0 : +z, w === undefined ? 1 : +w];
  };
  const made = (C, st, mutable) => { const o = create(C.prototype); S.set(o, st); if (mutable) MUTABLE.add(o); return o; };
  const point = (m, p) => {
    const x = p[0], y = p[1], z = p[2], w = p[3];
    return made(DOMPoint, state([m[0] * x + m[4] * y + m[8] * z + m[12] * w, m[1] * x + m[5] * y + m[9] * z + m[13] * w, m[2] * x + m[6] * y + m[10] * z + m[14] * w, m[3] * x + m[7] * y + m[11] * z + m[15] * w], true), true);
  };
  const fill = (a, v) => { for (let i = 0; i < 16; i++) a[i] = v[i]; return a; };
  const set = (o, k, v) => dp(o, k, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true });
  const NAMES = ['a', 'b', 'c', 'd', 'e', 'f', 'm11', 'm12', 'm13', 'm14', 'm21', 'm22', 'm23', 'm24', 'm31', 'm32', 'm33', 'm34', 'm41', 'm42', 'm43', 'm44'];
  // Las tres fabricas, estaticas en las dos clases de matrices.
  const factories = {
    fromMatrix(other = undefined) {
      const b = dict(other, "Failed to execute 'fromMatrix' on '" + this.name + "': ");
      return made(this, state(copy(b.v), b.flat), this === DOMMatrix);
    },
    fromFloat32Array(array) { return typed(this, arguments, 'Float32Array', 'fromFloat32Array'); },
    fromFloat64Array(array) { return typed(this, arguments, 'Float64Array', 'fromFloat64Array'); },
  };
  const typed = (C, a, type, method) => {
    const where = "Failed to execute '" + method + "' on '" + C.name + "': ";
    if (!a.length) throw new TE(where + '1 argument required, but only 0 present.');
    if (apply(typedTag, a[0], []) !== type) throw new TE(where + "parameter 1 is not of type '" + type + "'.");
    const l = [];
    for (let i = 0; i < a[0].length && i < 17; i++) dp(l, i, { __proto__: null, value: a[0][i], writable: true, enumerable: true, configurable: true });
    return made(C, fromList(l, where), C === DOMMatrix);
  };

  class DOMMatrixReadOnly {
    constructor(a = undefined) { init(this, a, new.target === DOMMatrix ? 'DOMMatrix' : 'DOMMatrixReadOnly'); }
    get is2D() { return get(this).flat; }
    get isIdentity() { const v = get(this).v; for (let i = 0; i < 16; i++) if (v[i] !== ID[i]) return false; return true; }
    flipX() { const s = get(this); return made(DOMMatrix, state(mul(s.v, from6([-1, 0, 0, 1, 0, 0])), s.flat), true); }
    flipY() { const s = get(this); return made(DOMMatrix, state(mul(s.v, from6([1, 0, 0, -1, 0, 0])), s.flat), true); }
    inverse() { return invert(dup(this)); }
    multiply(other = undefined) { return times(dup(this), other, 'multiply', 'DOMMatrixReadOnly'); }
    rotate(rotX = 0, rotY = undefined, rotZ = undefined) { return turn(dup(this), rotX, rotY, rotZ); }
    rotateAxisAngle(x = 0, y = 0, z = 0, angle = 0) { return about(dup(this), x, y, z, angle); }
    rotateFromVector(x = 0, y = 0) { return toVector(dup(this), x, y); }
    scale(scaleX = 1, scaleY = undefined, scaleZ = 1, originX = 0, originY = 0, originZ = 0) { return grow(dup(this), scaleX, scaleY, scaleZ, originX, originY, originZ); }
    scale3d(scale = 1, originX = 0, originY = 0, originZ = 0) { return grow(dup(this), scale, scale, scale, originX, originY, originZ); }
    scaleNonUniform(scaleX = 1, scaleY = 1) { return grow(dup(this), scaleX, scaleY, 1, 0, 0, 0); }
    skewX(sx = 0) { return shear(dup(this), 4, sx); }
    skewY(sy = 0) { return shear(dup(this), 1, sy); }
    toFloat32Array() { return fill(new F32(16), get(this).v); }
    toFloat64Array() { return fill(new F64(16), get(this).v); }
    toJSON() {
      const s = get(this), o = {};
      for (let i = 0; i < 6; i++) set(o, NAMES[i], s.v[TWO[i][1]]);
      for (let i = 0; i < 16; i++) set(o, K[i], s.v[i]);
      set(o, 'is2D', s.flat);
      let identity = true;
      for (let i = 0; i < 16; i++) if (s.v[i] !== ID[i]) identity = false;
      set(o, 'isIdentity', identity);
      return o;
    }
    transformPoint(point_ = undefined) { return point(get(this).v, pointInit(point_, failed('transformPoint', 'DOMMatrixReadOnly'))); }
    translate(tx = 0, ty = 0, tz = 0) { return move(dup(this), tx, ty, tz); }
    toString() {
      const s = get(this), v = s.v;
      for (let i = 0; i < 16; i++) if (!finite(v[i])) throw new DE('The matrix has non-finite values.', 'InvalidStateError');
      if (s.flat) return 'matrix(' + v[0] + ', ' + v[1] + ', ' + v[4] + ', ' + v[5] + ', ' + v[12] + ', ' + v[13] + ')';
      let out = 'matrix3d(' + v[0];
      for (let i = 1; i < 16; i++) out += ', ' + v[i];
      return out + ')';
    }
  }
  const dup = m => { const s = get(m); return made(DOMMatrix, state(copy(s.v), s.flat), true); };
  class DOMMatrix extends DOMMatrixReadOnly {
    constructor(a = undefined) {
      const s = typeof a === 'object' && a !== null ? S.get(a) : undefined;
      if (s && s.v.length === 16) { super(); S.set(this, state(copy(s.v), s.flat)); } else super(a);
      MUTABLE.add(this);
    }
    invertSelf() { return invert(this); }
    multiplySelf(other = undefined) { return times(this, other, 'multiplySelf', 'DOMMatrix'); }
    preMultiplySelf(other = undefined) { return before(this, other); }
    rotateAxisAngleSelf(x = 0, y = 0, z = 0, angle = 0) { return about(this, x, y, z, angle); }
    rotateFromVectorSelf(x = 0, y = 0) { return toVector(this, x, y); }
    rotateSelf(rotX = 0, rotY = undefined, rotZ = undefined) { return turn(this, rotX, rotY, rotZ); }
    scale3dSelf(scale = 1, originX = 0, originY = 0, originZ = 0) { return grow(this, scale, scale, scale, originX, originY, originZ); }
    scaleSelf(scaleX = 1, scaleY = undefined, scaleZ = 1, originX = 0, originY = 0, originZ = 0) { return grow(this, scaleX, scaleY, scaleZ, originX, originY, originZ); }
    skewXSelf(sx = 0) { return shear(this, 4, sx); }
    skewYSelf(sy = 0) { return shear(this, 1, sy); }
    translateSelf(tx = 0, ty = 0, tz = 0) { return move(this, tx, ty, tz); }
    setMatrixValue(transformList) {
      if (!MUTABLE.has(this)) throw new TE('Illegal invocation');
      S.set(this, parse(Str(transformList), failed('setMatrixValue', 'DOMMatrix')));
      return this;
    }
  }
  if (inWorker) { delete DOMMatrixReadOnly.prototype.toString; delete DOMMatrix.prototype.setMatrixValue; }
  const statics = (C, from, names) => { for (let i = 0; i < names.length; i++) dp(C, names[i], { __proto__: null, value: from[names[i]], writable: true, enumerable: true, configurable: true }); };
  statics(DOMMatrixReadOnly, factories, ['fromFloat32Array', 'fromFloat64Array', 'fromMatrix']);
  statics(DOMMatrix, factories, ['fromFloat32Array', 'fromFloat64Array', 'fromMatrix']);
  // Los accesores van delante de los metodos, como los enumeran los demas navegadores. `names` son
  // los de la interfaz y `slot` dice que hueco del estado es cada uno.
  const reorder = (C, names, slot, write) => {
    const P = C.prototype, keys = ownKeys(P), later = create(null);
    for (let i = 0; i < keys.length; i++) if (keys[i] !== 'constructor') { later[keys[i]] = gopd(P, keys[i]); delete P[keys[i]]; }
    for (let i = 0; i < names.length; i++) {
      const at = slot(i);
      dp(P, names[i], { __proto__: null, get() { return get(this).v[at]; }, set: write ? function (x) { const s = get(this); s.v[at] = Num(x); if (s.v.length === 16 && !flatOf(s.v)) s.flat = false; } : undefined, enumerable: true, configurable: true });
    }
    for (let i = 0; i < keys.length; i++) {
      if (keys[i] === 'constructor') continue;
      const d = setProto(later[keys[i]], null);
      d.enumerable = true;
      dp(P, keys[i], d);
    }
  };
  const matrixSlot = i => i < 6 ? TWO[i][1] : i - 6;
  reorder(DOMMatrixReadOnly, NAMES, matrixSlot, false);
  reorder(DOMMatrix, NAMES, matrixSlot, true);

  class DOMPointReadOnly {
    constructor(x = 0, y = 0, z = 0, w = 1) { S.set(this, state([+x, +y, +z, +w], true)); }
    matrixTransform(matrix = undefined) { const v = get(this).v; return point(dict(matrix, failed('matrixTransform', 'DOMPointReadOnly')).v, v); }
    toJSON() { const v = get(this).v, o = {}; set(o, 'x', v[0]); set(o, 'y', v[1]); set(o, 'z', v[2]); set(o, 'w', v[3]); return o; }
  }
  class DOMPoint extends DOMPointReadOnly {
    constructor(x = 0, y = 0, z = 0, w = 1) { super(x, y, z, w); MUTABLE.add(this); }
  }
  const fromPoint = { fromPoint(other = undefined) { return made(this, state(pointInit(other, "Failed to execute 'fromPoint' on '" + this.name + "': "), true), this === DOMPoint); } }.fromPoint;
  statics(DOMPointReadOnly, { __proto__: null, fromPoint }, ['fromPoint']);
  statics(DOMPoint, { __proto__: null, fromPoint }, ['fromPoint']);
  reorder(DOMPointReadOnly, ['x', 'y', 'z', 'w'], i => i, false);
  reorder(DOMPoint, ['x', 'y', 'z', 'w'], i => i, true);

  // --- DOMQuad ---
  // Sus cuatro puntos son `DOMPoint` de verdad: cambiarlos cambia la caja.
  const quad = o => { const q = Q.get(o); if (!q) throw new TE('Illegal invocation'); return q; };
  const fourth = v => made(DOMPoint, state(v, true), true);
  const least = (a, b, c, d) => a !== a || b !== b || c !== c || d !== d ? 0 / 0 : min(a, b, c, d);
  const most = (a, b, c, d) => a !== a || b !== b || c !== c || d !== d ? 0 / 0 : max(a, b, c, d);
  const rectQuad = (o, x, y, w, h) => { Q.set(o, [fourth([x, y, 0, 1]), fourth([x + w, y, 0, 1]), fourth([x + w, y + h, 0, 1]), fourth([x, y + h, 0, 1])]); return o; };
  class DOMQuad {
    constructor(p1 = undefined, p2 = undefined, p3 = undefined, p4 = undefined) {
      const where = "Failed to construct 'DOMQuad': ";
      Q.set(this, [fourth(pointInit(p1, where)), fourth(pointInit(p2, where)), fourth(pointInit(p3, where)), fourth(pointInit(p4, where))]);
    }
    getBounds() {
      const q = quad(this), a = S.get(q[0]).v, b = S.get(q[1]).v, c = S.get(q[2]).v, d = S.get(q[3]).v;
      const left = least(a[0], b[0], c[0], d[0]), top = least(a[1], b[1], c[1], d[1]);
      return new (classOf('DOMRect'))(left, top, most(a[0], b[0], c[0], d[0]) - left, most(a[1], b[1], c[1], d[1]) - top);
    }
    toJSON() { const q = quad(this), o = {}; set(o, 'p1', q[0]); set(o, 'p2', q[1]); set(o, 'p3', q[2]); set(o, 'p4', q[3]); return o; }
  }
  const quadStatics = {
    fromRect(other = undefined) {
      other = other || { __proto__: null };
      const n = x => x === undefined ? 0 : +x;
      return rectQuad(create(DOMQuad.prototype), n(other.x), n(other.y), n(other.width), n(other.height));
    },
    fromQuad(other = undefined) {
      other = other || { __proto__: null };
      const o = create(DOMQuad.prototype), where = "Failed to execute 'fromQuad' on 'DOMQuad': ";
      Q.set(o, [fourth(pointInit(other.p1, where)), fourth(pointInit(other.p2, where)), fourth(pointInit(other.p3, where)), fourth(pointInit(other.p4, where))]);
      return o;
    },
  };
  statics(DOMQuad, quadStatics, ['fromQuad', 'fromRect']);
  {
    const P = DOMQuad.prototype, getBounds = setProto(gopd(P, 'getBounds'), null), toJSON = setProto(gopd(P, 'toJSON'), null);
    delete P.getBounds; delete P.toJSON;
    const corner = i => dp(P, 'p' + (i + 1), { __proto__: null, get() { return quad(this)[i]; }, enumerable: true, configurable: true });
    for (let i = 0; i < 4; i++) corner(i);
    getBounds.enumerable = true; toJSON.enumerable = true;
    dp(P, 'getBounds', getBounds); dp(P, 'toJSON', toJSON);
  }

  const classes = { __proto__: null, DOMMatrixReadOnly, DOMMatrix, DOMPointReadOnly, DOMPoint, DOMQuad };
  const names = ownKeys(classes);
  for (let i = 0; i < names.length; i++) dp(classes[names[i]].prototype, Sym.toStringTag, { __proto__: null, value: names[i], configurable: true });
  ran('matrix', classes);
  // Para lo que devuelve el anfitrion (`getCTM`, `getPointAtLength`): sin buscar las clases en la
  // ventana ni recorrer sus numeros con un iterador.
  return {
    __proto__: null,
    classes,
    matrix: v => made(DOMMatrix, v.length === 6 ? state(from6(v), true) : state(copy(v), false), true),
    // Escribe los 16 de `v` en una `DOMMatrix` que se pueda cambiar (`populateMatrix`).
    write: (o, v) => { const s = S.get(o); if (!s || !MUTABLE.has(o) || s.v.length !== 16) return false; s.v = copy(v); s.flat = false; return true; },
    point: (x, y) => new DOMPoint(x, y),
    // Para clonar (ver `geometry::Kind`): lo que viaja de un punto, una matriz o un cuadrilatero, y
    // al reves.
    read: o => {
      const q = Q.get(o);
      if (q) {
        const out = [6];
        let n = 1;
        for (let i = 0; i < 4; i++) { const v = S.get(q[i]).v; for (let j = 0; j < 4; j++) dp(out, n++, { __proto__: null, value: v[j] }); }
        return out;
      }
      const s = S.get(o);
      if (!s) return;
      const v = s.v;
      if (v.length === 4) return [MUTABLE.has(o) ? 2 : 3, v[0], v[1], v[2], v[3]];
      const k = MUTABLE.has(o) ? 4 : 5;
      return s.flat ? [k, v[0], v[1], v[4], v[5], v[12], v[13]] : [k, v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11], v[12], v[13], v[14], v[15]];
    },
    make: (k, v) => {
      if (k === 6) {
        const o = create(DOMQuad.prototype), p = i => fourth([v[i], v[i + 1], v[i + 2], v[i + 3]]);
        Q.set(o, [p(0), p(4), p(8), p(12)]);
        return o;
      }
      return k === 2 || k === 3 ? made(k === 2 ? DOMPoint : DOMPointReadOnly, state([v[0], v[1], v[2], v[3]], true), k === 2)
        : made(k === 4 ? DOMMatrix : DOMMatrixReadOnly, v.length === 6 ? state(from6(v), true) : state(copy(v), false), k === 4);
    },
  };
  };
  // Los nombres estan en el global desde ahora; las clases, al leer uno.
  for (const name of ['DOMMatrixReadOnly', 'DOMMatrix', 'DOMPointReadOnly', 'DOMPoint', 'DOMQuad']) later(g, name, () => load().classes[name]);
  // En un worker se quita despues, con lo demas que no tiene.
  later(g, 'WebKitCSSMatrix', () => load().classes.DOMMatrix);
  // Fabricas de `<svg>`: SVGRect es DOMRect, SVGPoint es DOMPoint y SVGMatrix es DOMMatrix.
  for (const [k, f] of [['createSVGRect', () => new (classOf('DOMRect'))()], ['createSVGPoint', () => new (load().classes.DOMPoint)()], ['createSVGMatrix', () => new (load().classes.DOMMatrix)()]])
    member('SVGSVGElement', k, true, { [k]() { return f(); } }[k]);
  // `viewBox`: SVGAnimatedRect con `baseVal` vivo (lee y escribe el atributo) y `animVal` de solo
  // lectura (no hay animaciones de SVG). Sin `viewBox` valido, todo es 0.
  const VB = new WeakMap(), getA = Element.prototype.getAttribute, setA = Element.prototype.setAttribute;
  dp(VB, 'get', { __proto__: null, value: VB.get }); dp(VB, 'set', { __proto__: null, value: VB.set });
  // Las palabras de `s`, separadas por espacios o comas.
  const words = s => {
    const out = [];
    let from = -1, n = 0;
    for (let i = 0; i <= s.length; i++) {
      const c = i < s.length ? codeAt(s, i) : 32;
      if (c === 44 || space(c)) {
        if (from >= 0) dp(out, n++, { __proto__: null, value: slice(s, from, i), writable: true, enumerable: true, configurable: true });
        from = -1;
      } else if (from < 0) from = i;
    }
    return out;
  };
  const parseVB = el => {
    const s = apply(getA, el, ['viewBox']);
    const w = s === null ? [] : words(Str(s));
    if (w.length !== 4) return [0, 0, 0, 0];
    const p = [Num(w[0]), Num(w[1]), Num(w[2]), Num(w[3])];
    return finite(p[0]) && finite(p[1]) && finite(p[2]) && finite(p[3]) && p[2] >= 0 && p[3] >= 0 ? p : [0, 0, 0, 0];
  };
  const rectProto = (ro) => {
    const o = {};
    ['x', 'y', 'width', 'height'].forEach((k, i) => dp(o, k, {
      get() { return parseVB(VB.get(this))[i]; },
      set(v) {
        if (ro) throw new DE('The object is read-only.', 'NoModificationAllowedError');
        const p = parseVB(VB.get(this)); p[i] = Num(v); apply(setA, VB.get(this), ['viewBox', p[0] + ' ' + p[1] + ' ' + p[2] + ' ' + p[3]]);
      }, enumerable: true, configurable: true }));
    return o;
  };
  const BASE = rectProto(false), ANIM = rectProto(true);
  class SVGAnimatedRect { constructor() { throw new TE('Illegal constructor'); } }
  const AR = SVGAnimatedRect.prototype;
  for (const [k, P] of [['baseVal', BASE], ['animVal', ANIM]]) dp(AR, k, { get() {
    const s = VB.get(this); if (!s) throw new TE('Illegal invocation');
    if (!s[k]) { s[k] = create(P); VB.set(s[k], s.el); }
    return s[k];
  }, enumerable: true, configurable: true });
  dp(AR, Sym.toStringTag, { value: 'SVGAnimatedRect', configurable: true });
  dp(g, 'SVGAnimatedRect', { value: SVGAnimatedRect, writable: true, configurable: true });
  for (const n of ['SVGSVGElement', 'SVGSymbolElement', 'SVGMarkerElement', 'SVGPatternElement', 'SVGViewElement']) {
    member(n, 'viewBox', false, { get() {
      if (!(this instanceof classOf(n))) throw new TE('Illegal invocation');
      let a = VB.get(this);
      if (!a) { a = create(AR); VB.set(a, { __proto__: null, el: this, baseVal: undefined, animVal: undefined }); VB.set(this, a); }
      return a;
    } }.get);
  }
  // Para lo que pide el anfitrion (`getCTM`, `getPointAtLength`, el clonado). Lo que no se ha
  // creado no puede tener objetos.
  return {
    __proto__: null,
    // Las clases, para `svgdom.js`.
    classes: () => load().classes,
    matrix: v => load().matrix(v),
    write: (o, v) => built !== undefined && built.write(o, v),
    point: (x, y) => load().point(x, y),
    read: o => built === undefined ? undefined : built.read(o),
    make: (k, v) => load().make(k, v),
  };
})
