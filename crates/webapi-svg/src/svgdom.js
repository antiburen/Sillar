// Valores animables de SVG: `SVGAnimatedLength`, numeros, enumeraciones, listas y
// transformaciones, todos sobre el atributo (leer lo interpreta, escribir lo cambia). Sin
// animaciones SMIL, `animVal` es lo mismo que `baseVal`, de solo lectura.
// Las listas estan vivas (SVG 2): cambiar un elemento cambia el atributo, y lo que ya esta en una
// lista entra en otra como copia. Los puntos, rectangulos y matrices son los de `tipos.js`.
// De los filtros solo estan las primitivas que se pintan (`FILTERS` en `lib.rs`).
(viewport, animString, later, ran, classOf, member, constantsOf, capture, types, zoom) => {
  'use strict';
  const g = globalThis;
  const getAttr = Element.prototype.getAttribute, setAttr = Element.prototype.setAttribute, delAttr = Element.prototype.removeAttribute;
  const TE = TypeError, DE = g.DOMException, apply = Reflect.apply;
  // Los miembros se llaman cuando ya ha corrido la pagina: lo que usan se toma ahora, y los estados
  // y las listas internas no pasan por nada que ella pueda cambiar.
  const call = f => (o, ...a) => apply(f, o, a);
  const O = Object, dp = O.defineProperty, create = O.create, gopd = O.getOwnPropertyDescriptor, setProto = O.setPrototypeOf, keysOf = O.keys, Sym = Symbol;
  const Num = Number, Str = String, isFin = Number.isFinite, { cos, sin, tan, sqrt, min, fround, PI } = Math, parseF = parseFloat;
  const toPrecision = call(Num.prototype.toPrecision), lower = call(Str.prototype.toLowerCase), upper = call(Str.prototype.toUpperCase), codeAt = call(Str.prototype.charCodeAt), slice = call(Str.prototype.slice), trim = call(Str.prototype.trim);
  const exec = call(RegExp.prototype.exec), values$ = Array.prototype.values, { get: get$, set: set$, has: has$, ownKeys: ownKeys$, defineProperty: define$ } = Reflect, MapC = Map, mapGet = call(Map.prototype.get), mapSet = call(Map.prototype.set), P$ = Proxy;
  const bare = () => setProto([], null);
  const each = (a, f) => { for (let i = 0; i < a.length; i++) f(a[i], i); };
  const push = (a, x) => { a[a.length] = x; };
  const indexOf = (a, x) => { for (let i = 0; i < a.length; i++) if (a[i] === x) return i; return -1; };
  const insert = (a, i, x) => { for (let j = a.length; j > i; j--) a[j] = a[j - 1]; a[i] = x; };
  const removeAt = (a, i) => { for (let j = i; j < a.length - 1; j++) a[j] = a[j + 1]; a.length -= 1; };
  const keep = m => { dp(m, 'get', { __proto__: null, value: m.get }); dp(m, 'set', { __proto__: null, value: m.set }); dp(m, 'has', { __proto__: null, value: m.has }); return m; };
  const space = c => c === 32 || (c >= 9 && c <= 13) || c === 160;
  // Las palabras de `s`, separadas por espacios o comas.
  const words = s => {
    const out = bare();
    let from = -1;
    for (let i = 0; i <= s.length; i++) {
      const c = i < s.length ? codeAt(s, i) : 32;
      if (space(c) || c === 44) { if (from >= 0) push(out, slice(s, from, i)); from = -1; } else if (from < 0) from = i;
    }
    return out;
  };
  const blank = s => words(s).length === 0;
  const attr = (el, n) => apply(getAttr, el, [n]);
  const fail = (name, msg) => { throw new DE(msg, name); };
  const readOnly = () => fail('NoModificationAllowedError', 'This object is read-only.');
  const finite = v => { v = Num(v); if (!isFin(v)) throw new TE('The provided float value is non-finite.'); return v; };
  // Como los `float` de los demas navegadores: 6 cifras.
  const fmt = v => Str(Num(toPrecision(fround(v), 6)) || 0);
  const method = (o, name, f) => dp(o, name, { __proto__: null, value: f, writable: true, enumerable: true, configurable: true });
  // El nombre que pide WebIDL (`get x`, `set x`).
  const named = (f, kind, name) => dp(f, 'name', { __proto__: null, value: kind + name, configurable: true });
  const getter = (o, name, get, set) => {
    named(get, 'get ', name);
    if (set) named(set, 'set ', name);
    dp(o, name, { __proto__: null, get, set, enumerable: true, configurable: true });
  };
  const constants = (C, values) => {
    if (!C) return;
    const names = keysOf(values), owners = [C, C.prototype];
    for (let i = 0; i < names.length; i++) {
      for (let j = 0; j < 2; j++) dp(owners[j], names[i], { __proto__: null, value: values[names[i]], enumerable: true });
    }
  };
  // Estado de cada objeto de valor; `of` rechaza los que no lo son.
  const S = keep(new WeakMap());
  const of = (o, C) => { const s = S.get(o); if (!s || !(o instanceof C)) throw new TE('Illegal invocation'); return s; };
  const make = (C, state) => { const o = create(C.prototype); S.set(o, state); return o; };
  // Un objeto por elemento y propiedad, el mismo en cada lectura.
  const CACHE = keep(new WeakMap());
  const cached = (el, key, f) => {
    let m = CACHE.get(el);
    if (!m) CACHE.set(el, m = new MapC());
    let v = mapGet(m, key);
    if (v === undefined) mapSet(m, key, v = f());
    return v;
  };

  // Las interfaces propias. Con sus prototipos se crean al primer uso de cualquiera (ver `build`):
  // estan en el global desde ahora, en este orden.
  const NAMES = ['SVGLength', 'SVGNumber', 'SVGAnimatedLength', 'SVGAnimatedNumber', 'SVGAnimatedEnumeration', 'SVGPreserveAspectRatio',
    'SVGAnimatedPreserveAspectRatio', 'SVGLengthList', 'SVGNumberList', 'SVGTransform', 'SVGTransformList', 'SVGAnimatedLengthList',
    'SVGAnimatedNumberList', 'SVGAnimatedTransformList', 'SVGAnimatedInteger', 'SVGAnimatedBoolean', 'SVGPointList', 'SVGAnimatedRect', 'SVGUnitTypes', 'SVGAngle', 'SVGAnimatedAngle', 'SVGStringList'];
  let built;
  const loaded = () => built || (built = build());
  each(NAMES, name => later(g, name, () => loaded()[name]));

  // Las clases. Corre cuando ya ha corrido la pagina: nada de `for of`, desestructurar ni buscar
  // metodos en prototipos que ella pueda cambiar.
  const build = () => {
    const classes = { __proto__: null };
    const iface = name => {
      const C = { [name]: class { constructor() { throw new TE('Illegal constructor'); } } }[name];
      dp(C.prototype, Sym.toStringTag, { __proto__: null, value: name, configurable: true });
      classes[name] = C;
      return C;
    };
    const AnimatedBoolean = iface('SVGAnimatedBoolean');
    const animatedBoolean = function () {
      const s = of(this, AnimatedBoolean);
      return attr(s.el, s.name) === 'true';
    };
    getter(AnimatedBoolean.prototype, 'baseVal', animatedBoolean, function (v) {
      const s = of(this, AnimatedBoolean);
      apply(setAttr, s.el, [s.name, v ? 'true' : 'false']);
    });
    getter(AnimatedBoolean.prototype, 'animVal', function () { return apply(animatedBoolean, this, []); });
    // --- Longitudes ---
    const UNITS = ['', '', '%', 'em', 'ex', 'px', 'cm', 'mm', 'in', 'pt', 'pc'];
    const LENGTH = /^\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%|em|ex|px|cm|mm|in|pt|pc)?\s*$/i;
    // Valor y unidad de una longitud escrita.
    const parseLength = s => {
      const m = exec(LENGTH, s);
      if (!m) return null;
      let unit = 1;
      if (m[2]) { const u = lower(m[2]); for (unit = 2; UNITS[unit] !== u; unit++); }
      return { __proto__: null, n: Num(m[1]), u: unit };
    };
    // Pixeles por unidad; los porcentajes van contra el viewport en la direccion `dir`.
    const factor = (s, unit) => {
      if (unit === 1 || unit === 5) return 1;
      if (unit >= 6) return [96 / 2.54, 96 / 25.4, 96, 96 / 72, 16][unit - 6];
      const box = s.el ? viewport(s.el) : null, w = box ? box[0] : 0, h = box ? box[1] : 0, em = box ? box[2] : 16;
      if (unit === 3) return em;
      if (unit === 4) return em / 2;
      return (s.dir === 'x' ? w : s.dir === 'y' ? h : sqrt((w * w + h * h) / 2)) / 100;
    };
    const SVGLength = iface('SVGLength');
    const LP = SVGLength.prototype;
    const ZERO = { __proto__: null, n: 0, u: 1 };
    const current = s => parseLength(s.read()) || ZERO;
    const write = (s, text) => { if (s.ro) readOnly(); s.write(text); };
    getter(LP, 'unitType', function () { return current(of(this, SVGLength)).u; });
    getter(LP, 'value', function () {
      const s = of(this, SVGLength), c = current(s);
      return fround(c.n * factor(s, c.u));
    }, function (v) {
      const s = of(this, SVGLength), u = current(s).u, f = factor(s, u);
      v = finite(v);
      write(s, fmt(f ? v / f : 0) + UNITS[u]);
    });
    getter(LP, 'valueInSpecifiedUnits', function () { return fround(current(of(this, SVGLength)).n); },
      function (v) { const s = of(this, SVGLength); write(s, fmt(finite(v)) + UNITS[current(s).u]); });
    const asString = function () { const c = current(of(this, SVGLength)); return fmt(c.n) + UNITS[c.u]; };
    getter(LP, 'valueAsString', asString, function (v) {
      const s = of(this, SVGLength), p = parseLength(Str(v));
      if (!p) fail('SyntaxError', "The value provided ('" + v + "') is invalid.");
      write(s, fmt(p.n) + UNITS[p.u]);
    });
    const unitArg = u => { u = Num(u) >>> 0; if (u < 1 || u > 10) fail('NotSupportedError', 'Cannot set value with unknown or invalid units (' + u + ').'); return u; };
    method(LP, 'newValueSpecifiedUnits', function newValueSpecifiedUnits(unit, v) {
      const s = of(this, SVGLength);
      if (arguments.length < 2) throw new TE('2 arguments required.');
      const u = unitArg(unit);
      write(s, fmt(finite(v)) + UNITS[u]);
    });
    method(LP, 'convertToSpecifiedUnits', function convertToSpecifiedUnits(unit) {
      const s = of(this, SVGLength), u = unitArg(unit), c = current(s), f = factor(s, u);
      write(s, fmt(f ? c.n * factor(s, c.u) / f : 0) + UNITS[u]);
    });
    constants(SVGLength, { __proto__: null, SVG_LENGTHTYPE_UNKNOWN: 0, SVG_LENGTHTYPE_NUMBER: 1, SVG_LENGTHTYPE_PERCENTAGE: 2, SVG_LENGTHTYPE_EMS: 3, SVG_LENGTHTYPE_EXS: 4,
      SVG_LENGTHTYPE_PX: 5, SVG_LENGTHTYPE_CM: 6, SVG_LENGTHTYPE_MM: 7, SVG_LENGTHTYPE_IN: 8, SVG_LENGTHTYPE_PT: 9, SVG_LENGTHTYPE_PC: 10 });

    // --- Numeros ---
    const numberOf = text => {
      const t = trim(text), n = parseF(t);
      return isFin(n) ? fround(t.length && t[t.length - 1] === '%' ? n / 100 : n) : 0;
    };
    const SVGNumber = iface('SVGNumber');
    getter(SVGNumber.prototype, 'value', function () { return numberOf(of(this, SVGNumber).read()); },
      function (v) { write(of(this, SVGNumber), fmt(finite(v))); });

    // --- Pares `baseVal`/`animVal` de un valor ---
    const pair = (name, build) => {
      const C = iface(name);
      getter(C.prototype, 'baseVal', function () { const s = of(this, C); return s.base || (s.base = build(s, false)); });
      getter(C.prototype, 'animVal', function () { const s = of(this, C); return s.anim || (s.anim = build(s, true)); });
      return C;
    };
    const backed = (el, name, def, dir, ro) => ({
      __proto__: null, el, dir, ro, owner: null,
      read: () => { const v = attr(el, name); return v === null || !parseLength(v) ? def(el) : v; },
      write: t => apply(setAttr, el, [name, t]),
    });
    const AnimatedLength = pair('SVGAnimatedLength', (s, ro) => make(SVGLength, backed(s.el, s.name, s.def, s.dir, ro)));
    const AnimatedNumber = iface('SVGAnimatedNumber');
    // Con `part`, un atributo de filtro: un numero (-1) o la primera o segunda de `x [y]`; si
    // falta o no se entiende vale `def`, como al pintar.
    const pairOf = s => {
      const raw = attr(s.el, s.name), all = raw === null ? null : numbers(raw);
      if (!all || !all.length || all.length > (s.part < 0 ? 1 : 2)) return [s.def, s.def];
      return [fround(all[0]), fround(all.length > 1 ? all[1] : all[0])];
    };
    const animatedNumber = function () {
      const s = of(this, AnimatedNumber);
      return s.part === undefined ? numberOf(attr(s.el, s.name) || '') : pairOf(s)[s.part > 0 ? 1 : 0];
    };
    getter(AnimatedNumber.prototype, 'baseVal', animatedNumber, function (v) {
      const s = of(this, AnimatedNumber);
      v = finite(v);
      let text = fmt(v);
      if (s.part >= 0) {
        const both = pairOf(s);
        both[s.part] = v;
        text = fmt(both[0]) + ' ' + fmt(both[1]);
      }
      apply(setAttr, s.el, [s.name, text]);
    });
    getter(AnimatedNumber.prototype, 'animVal', function () { return apply(animatedNumber, this, []); });
    // Enteros de un atributo de filtro: uno (`part` -1) o el primero o el segundo de `x [y]`.
    const AnimatedInteger = iface('SVGAnimatedInteger');
    const DECIMAL = /[.e]/i;
    const integersOf = s => {
      const raw = attr(s.el, s.name), all = raw === null || exec(DECIMAL, raw) ? null : numbers(raw);
      if (!all || !all.length || all.length > (s.part < 0 ? 1 : 2)) return [s.def, s.def];
      return [all[0] | 0, (all.length > 1 ? all[1] : all[0]) | 0];
    };
    const animatedInteger = function () {
      const s = of(this, AnimatedInteger);
      return integersOf(s)[s.part > 0 ? 1 : 0];
    };
    getter(AnimatedInteger.prototype, 'baseVal', animatedInteger, function (v) {
      const s = of(this, AnimatedInteger);
      v = Num(v) | 0;
      let text = Str(v);
      if (s.part >= 0) {
        const both = integersOf(s);
        both[s.part] = v;
        text = both[0] + ' ' + both[1];
      }
      apply(setAttr, s.el, [s.name, text]);
    });
    getter(AnimatedInteger.prototype, 'animVal', function () { return apply(animatedInteger, this, []); });
    const AnimatedEnum = iface('SVGAnimatedEnumeration');
    const animatedEnum = function () {
      const s = of(this, AnimatedEnum);
      if (s.read) return s.read();
      const i = indexOf(s.values, attr(s.el, s.name));
      return i > 0 ? i : s.def;
    };
    // Los textos de error de los demas navegadores.
    const enumValue = (v, max) => {
      const i = Num(v) & 0xffff, head = "Failed to set the 'baseVal' property on 'SVGAnimatedEnumeration': The enumeration value provided ";
      if (!i) throw new TE(head + 'is 0, which is not settable.');
      if (i > max) throw new TE(head + '(' + i + ') is larger than the largest allowed value (' + max + ').');
      return i;
    };
    getter(AnimatedEnum.prototype, 'baseVal', animatedEnum, function (v) {
      const s = of(this, AnimatedEnum);
      if (s.write) return s.write(enumValue(v, s.values.length - 1));
      apply(setAttr, s.el, [s.name, s.values[enumValue(v, s.values.length - 1)]]);
    });
    getter(AnimatedEnum.prototype, 'animVal', function () { return apply(animatedEnum, this, []); });

    // --- `preserveAspectRatio` ---
    const ALIGN = ['', 'none', 'xMinYMin', 'xMidYMin', 'xMaxYMin', 'xMinYMid', 'xMidYMid', 'xMaxYMid', 'xMinYMax', 'xMidYMax', 'xMaxYMax'];
    const MEET = ['', 'meet', 'slice'];
    const AspectRatio = iface('SVGPreserveAspectRatio');
    // `<align> [meet|slice]`; lo que no se entiende es el valor por omision.
    const aspect = s => {
      const words = (attr(s.el, 'preserveAspectRatio') || '').trim().split(/[\t\n\f\r ]+/);
      const align = ALIGN.indexOf(words[0]), meet = words.length > 1 ? MEET.indexOf(words[1]) : 1;
      return words.length <= 2 && align > 0 && meet > 0 ? [align, meet] : [6, 1];
    };
    const aspectPart = (name, index, values, what) => getter(AspectRatio.prototype, name, function () {
      return aspect(of(this, AspectRatio))[index];
    }, function (v) {
      const s = of(this, AspectRatio), i = Number(v) >>> 0;
      if (s.ro) readOnly();
      if (i < 1 || i >= values.length) fail('NotSupportedError', 'The ' + what + ' provided (' + i + ') is invalid.');
      const parts = aspect(s);
      parts[index] = i;
      apply(setAttr, s.el, ['preserveAspectRatio', ALIGN[parts[0]] + ' ' + MEET[parts[1]]]);
    });
    aspectPart('align', 0, ALIGN, 'alignment');
    aspectPart('meetOrSlice', 1, MEET, 'meetOrSlice');
    const aspectConstants = { __proto__: null, SVG_PRESERVEASPECTRATIO_UNKNOWN: 0, SVG_MEETORSLICE_UNKNOWN: 0, SVG_MEETORSLICE_MEET: 1, SVG_MEETORSLICE_SLICE: 2 };
    for (let i = 1; i < ALIGN.length; i++) aspectConstants['SVG_PRESERVEASPECTRATIO_' + upper(ALIGN[i])] = i;
    constants(AspectRatio, aspectConstants);
    const AnimatedAspectRatio = pair('SVGAnimatedPreserveAspectRatio', (s, ro) => make(AspectRatio, { el: s.el, ro }));

    // --- Listas ---
    // Cada elemento de lista tiene un estado en `S`: su lista (`owner`), su texto en el atributo y
    // `attach`, que lo une a ella. La lista se vuelve a leer cuando el atributo cambia por otra via.
    const sync = list => {
      const raw = attr(list.el, list.name);
      if (raw === list.raw) return;
      each(list.items, item => { S.get(item).owner = null; });
      list.raw = raw;
      list.items = raw === null ? bare() : list.type.parse(raw, list);
      each(list.items, item => { S.get(item).owner = list; });
    };
    const commit = list => {
      if (list.items.length) {
        let raw = S.get(list.items[0]).text();
        for (let i = 1; i < list.items.length; i++) raw += ' ' + S.get(list.items[i]).text();
        list.raw = raw;
        apply(setAttr, list.el, [list.name, raw]);
      } else {
        list.raw = null;
        apply(delAttr, list.el, [list.name]);
      }
    };
    const only = item => { const a = bare(); a[0] = item; return a; };
    // `DOMMatrix2DInit` convertido y completado (la identidad si no se da nada), como lista.
    const matrix2d = (init, method, name) => {
      const out = bare();
      each([1, 0, 0, 1, 0, 0], (v, i) => { out[i] = v; });
      if (init === undefined || init === null) return out;
      const bad = why => { throw new TE(failed(method, name) + why); };
      if (typeof init !== 'object' && typeof init !== 'function') bad("parameter 1 is not of type 'DOMMatrix2DInit'.");
      // Los miembros se leen en orden alfabetico; los dos nombres de cada valor, si estan, coinciden.
      const num = v => (v === undefined ? undefined : +v);
      const short = [num(init.a), num(init.b), num(init.c), num(init.d), num(init.e), num(init.f)];
      const long = [num(init.m11), num(init.m12), num(init.m21), num(init.m22), num(init.m41), num(init.m42)];
      for (let i = 0; i < 6; i++) {
        const x = short[i], y = long[i];
        if (x !== undefined && y !== undefined && !(x === y || (x !== x && y !== y))) bad('The dictionary members of a matrix do not match.');
        out[i] = finite(y !== undefined ? y : x !== undefined ? x : out[i]);
      }
      return out;
    };
    const failed = (method, name) => "Failed to execute '" + method + "' on '" + name + "': ";
    const need = (args, n, method, name) => {
      if (args.length < n) throw new TE(failed(method, name) + n + (n > 1 ? ' arguments' : ' argument') + ' required, but only ' + args.length + ' present.');
    };
    // Como lo dicen los demas navegadores: justo en el limite, "or equal to".
    const outside = (i, len) => 'The index provided (' + i + ') is greater than ' + (i === len ? 'or equal to ' : '') + 'the maximum bound (' + len + ').';
    const INDEX = /^(0|[1-9]\d*)$/;
    const indexOfKey = k => typeof k === 'string' && exec(INDEX, k) ? Num(k) : -1;
    // Las trampas del acceso por indice: `items()` da la lista al dia y `put` cambia un elemento.
    const indexed = (name, items, put) => ({
      __proto__: null,
      get(t, k, r) {
        const i = indexOfKey(k);
        if (i < 0) return get$(t, k, r);
        const all = items();
        return i < all.length ? all[i] : undefined;
      },
      set(t, k, v, r) {
        const i = indexOfKey(k);
        if (i < 0) return set$(t, k, v, r);
        const all = items();
        if (i >= all.length) fail('IndexSizeError', 'Failed to set an indexed property [' + i + "] on '" + name + "': " + outside(i, all.length));
        put(all, i, v);
        return true;
      },
      has(t, k) {
        const i = indexOfKey(k);
        return i < 0 ? has$(t, k) : i < items().length;
      },
      ownKeys(t) {
        const n = items().length, out = bare(), own = ownKeys$(t);
        for (let i = 0; i < n; i++) push(out, Str(i));
        for (let i = 0; i < own.length; i++) push(out, own[i]);
        return out;
      },
      getOwnPropertyDescriptor(t, k) {
        const i = indexOfKey(k);
        if (i < 0) return gopd(t, k);
        const all = items();
        return i < all.length ? { __proto__: null, value: all[i], writable: true, enumerable: true, configurable: true } : undefined;
      },
      defineProperty(t, k, d) { return indexOfKey(k) < 0 && define$(t, k, d); },
    });
    // `kind` dice que son sus elementos: `name` su interfaz, `state(x)` el estado de uno (`null` si
    // no es de la clase) y `copy(x)` uno suelto con su valor.
    const listType = (name, kind, parse) => {
      const C = iface(name), P = C.prototype, type = { __proto__: null, C, parse };
      const read = o => { const s = of(o, C); sync(s); return s; };
      const change = o => { const s = read(o); if (s.ro) readOnly(); return s; };
      const index = (s, i, method) => {
        i = Num(i) >>> 0;
        if (i >= s.items.length) fail('IndexSizeError', failed(method, name) + outside(i, s.items.length));
        return i;
      };
      // Un valor que ya esta en una lista, o que refleja un atributo, entra como copia.
      const adopt = (s, item, method) => {
        let t = kind.state(item);
        if (!t) throw new TE(failed(method, name) + "parameter 1 is not of type '" + kind.name + "'.");
        if (t.owner || !t.text) { item = kind.copy(item); t = kind.state(item); }
        t.owner = s;
        t.attach(s);
        return item;
      };
      const release = item => { S.get(item).owner = null; };
      const replace = (s, at, item, method) => {
        item = adopt(s, item, method);
        release(s.items[at]);
        s.items[at] = item;
        commit(s);
        return item;
      };
      const length = function () { return read(this).items.length; };
      getter(P, 'numberOfItems', length);
      getter(P, 'length', function () { return apply(length, this, []); });
      method(P, 'appendItem', function appendItem(newItem) {
        const s = change(this);
        need(arguments, 1, 'appendItem', name);
        const item = adopt(s, newItem, 'appendItem');
        push(s.items, item);
        commit(s);
        return item;
      });
      method(P, 'clear', function clear() {
        const s = change(this);
        each(s.items, release);
        s.items = bare();
        commit(s);
      });
      method(P, 'getItem', function getItem(index_) {
        const s = read(this);
        need(arguments, 1, 'getItem', name);
        return s.items[index(s, index_, 'getItem')];
      });
      method(P, 'initialize', function initialize(newItem) {
        const s = change(this);
        need(arguments, 1, 'initialize', name);
        const item = adopt(s, newItem, 'initialize');
        each(s.items, release);
        s.items = only(item);
        commit(s);
        return item;
      });
      method(P, 'insertItemBefore', function insertItemBefore(newItem, index_) {
        const s = change(this);
        need(arguments, 2, 'insertItemBefore', name);
        const item = adopt(s, newItem, 'insertItemBefore');
        insert(s.items, min(Num(index_) >>> 0, s.items.length), item);
        commit(s);
        return item;
      });
      method(P, 'removeItem', function removeItem(index_) {
        const s = change(this);
        need(arguments, 1, 'removeItem', name);
        const at = index(s, index_, 'removeItem'), item = s.items[at];
        removeAt(s.items, at);
        release(item);
        commit(s);
        return item;
      });
      method(P, 'replaceItem', function replaceItem(newItem, index_) {
        const s = change(this);
        need(arguments, 2, 'replaceItem', name);
        return replace(s, index(s, index_, 'replaceItem'), newItem, 'replaceItem');
      });
      // La pagina recorre una copia, con su propio iterador.
      method(P, Sym.iterator, function values() {
        const items = read(this).items, out = [];
        each(items, (item, i) => dp(out, i, { __proto__: null, value: item, writable: true, enumerable: true, configurable: true }));
        return apply(values$, out, []);
      });
      // Los elementos se leen y se cambian tambien por indice.
      type.create = (el, attribute, ro, dir) => {
        const state = { __proto__: null, el, name: attribute, ro, dir, raw: null, items: bare(), type };
        const list = new P$(create(P), indexed(name, () => { sync(state); return state.items; }, (all, i, v) => {
          if (state.ro) readOnly();
          replace(state, i, v, 'replaceItem');
        }));
        S.set(list, state);
        return list;
      };
      type.kind = kind;
      return type;
    };
    // Un elemento de lista de longitud o numero: guarda su texto y avisa a su lista al cambiar.
    const textItem = (Item, text, list) => {
      const s = { __proto__: null, owner: null, ro: list ? list.ro : false, el: list ? list.el : null, dir: list ? list.dir : 'x', value: text };
      s.read = () => s.value;
      s.write = t => { s.value = t; if (s.owner) commit(s.owner); };
      s.text = s.read;
      s.attach = l => { s.el = l.el; s.dir = l.dir; s.ro = false; };
      return make(Item, s);
    };
    const stateIf = (x, Item) => S.has(x) && x instanceof Item ? S.get(x) : null;
    // Numeros separados por espacios o por una coma; `1-2` son dos. `null` si algo no lo es.
    const NUMBER = /[+-]?(?:\d*\.\d+|\d+\.?)(?:e[+-]?\d+)?/iy;
    const numbers = raw => {
      const out = bare();
      let i = 0;
      const skip = () => { while (i < raw.length && space(codeAt(raw, i))) i++; };
      skip();
      while (i < raw.length) {
        NUMBER.lastIndex = i;
        const m = exec(NUMBER, raw);
        if (!m) return null;
        push(out, Num(m[0]));
        i = NUMBER.lastIndex;
        skip();
        if (raw[i] === ',') { i++; skip(); if (raw[i] === ',') return null; }
      }
      return out;
    };
    // Una coma sin nada delante, o dos seguidas, invalidan la lista.
    const EMPTY_ITEM = /^\s*,|,\s*,/;
    const lengthList = listType('SVGLengthList', {
      __proto__: null, name: 'SVGLength', state: x => stateIf(x, SVGLength),
      copy: x => textItem(SVGLength, apply(asString, x, []), null),
    }, (raw, list) => {
      const out = bare();
      if (exec(EMPTY_ITEM, raw)) return out;
      const all = words(raw);
      for (let i = 0; i < all.length; i++) {
        if (!parseLength(all[i])) return bare();
        push(out, textItem(SVGLength, all[i], list));
      }
      return out;
    });
    const numberList = listType('SVGNumberList', {
      __proto__: null, name: 'SVGNumber', state: x => stateIf(x, SVGNumber),
      copy: x => textItem(SVGNumber, S.get(x).read(), null),
    }, (raw, list) => {
      const all = numbers(raw), out = bare();
      for (let i = 0; all && i < all.length; i++) push(out, textItem(SVGNumber, fmt(all[i]), list));
      return out;
    });
    // Los puntos son `SVGPoint`: sus numeros los lleva `tipos.js`; aqui, su lista.
    const pointItem = (p, t) => {
      const s = { __proto__: null, owner: null };
      s.text = () => fmt(t.v[0]) + ' ' + fmt(t.v[1]);
      s.attach = l => { t.ro = l.ro; };
      t.store = () => { if (s.owner) commit(s.owner); };
      S.set(p, s);
      return s;
    };
    const pointState = p => {
      const t = types.state(p);
      if (!t || t.kind !== 'SVGPoint') return null;
      return S.get(p) || pointItem(p, t);
    };
    const pointList = listType('SVGPointList', {
      __proto__: null, name: 'SVGPoint', state: pointState,
      copy: p => { const v = types.state(p).v; return types.point(v[0], v[1]); },
    }, (raw, list) => {
      // Una pareja sin acabar no cuenta; cualquier otra cosa deja la lista vacia.
      const all = numbers(raw), out = bare();
      for (let i = 0; all && i + 1 < all.length; i += 2) {
        const p = types.point(all[i], all[i + 1]);
        pointState(p).attach(list);
        push(out, p);
      }
      return out;
    });

    // --- Transformaciones ---
    const KINDS = ['', 'matrix', 'translate', 'scale', 'rotate', 'skewX', 'skewY'];
    const ARITY = [[], [6], [1, 2], [1, 2], [1, 3], [1], [1]];
    const SVGTransform = iface('SVGTransform');
    const TP = SVGTransform.prototype;
    constants(SVGTransform, { __proto__: null, SVG_TRANSFORM_UNKNOWN: 0, SVG_TRANSFORM_MATRIX: 1, SVG_TRANSFORM_TRANSLATE: 2, SVG_TRANSFORM_SCALE: 3,
      SVG_TRANSFORM_ROTATE: 4, SVG_TRANSFORM_SKEWX: 5, SVG_TRANSFORM_SKEWY: 6 });
    const rad = d => d * PI / 180;
    const values = (type, a) => {
      if (type === 1) return [a[0], a[1], a[2], a[3], a[4], a[5]];
      if (type === 2) return [1, 0, 0, 1, a[0], a.length > 1 && a[1] ? a[1] : 0];
      if (type === 3) return [a[0], 0, 0, a.length > 1 ? a[1] : a[0], 0, 0];
      if (type === 4) {
        const c = cos(rad(a[0])), s = sin(rad(a[0])), x = a.length > 2 ? a[1] || 0 : 0, y = a.length > 2 ? a[2] || 0 : 0;
        return [c, s, -s, c, x - c * x + s * y, y - s * x - c * y];
      }
      return type === 5 ? [1, 0, tan(rad(a[0])), 1, 0, 0] : [1, tan(rad(a[0])), 0, 1, 0, 0];
    };
    const list = a => { const out = bare(); for (let i = 0; i < a.length; i++) out[i] = a[i]; return out; };
    const transformText = s => {
      let out = KINDS[s.type] + '(';
      for (let i = 0; i < s.args.length; i++) out += (i ? ' ' : '') + fmt(s.args[i]);
      return out + ')';
    };
    const newTransform = (type, args, owner) => {
      const s = { __proto__: null, owner: null, ro: owner ? owner.ro : false, type, args: list(args), matrix: null, live: null };
      s.text = () => transformText(s);
      s.attach = () => { s.ro = false; if (s.live) s.live.ro = false; };
      return make(SVGTransform, s);
    };
    getter(TP, 'type', function () { return of(this, SVGTransform).type; });
    getter(TP, 'angle', function () { const s = of(this, SVGTransform); return s.type >= 4 ? fround(s.args[0]) : 0; });
    // `matrix` es viva: cambiar `a`..`f` la convierte en una transformacion `matrix`.
    getter(TP, 'matrix', function () {
      const s = of(this, SVGTransform);
      if (s.matrix) return s.matrix;
      const m = types.matrix(values(s.type, s.args)), live = types.state(m);
      live.load = () => values(s.type, s.args);
      live.store = v => { s.type = 1; s.args = list(v); if (s.owner) commit(s.owner); };
      live.ro = s.ro;
      s.live = live;
      return s.matrix = m;
    });
    const assign = (self, type, args) => {
      const s = of(self, SVGTransform);
      if (s.ro) readOnly();
      s.type = type;
      s.args = list(args);
      if (s.owner) commit(s.owner);
    };
    method(TP, 'setMatrix', function setMatrix(matrix = undefined) {
      assign(this, 1, matrix2d(matrix, 'setMatrix', 'SVGTransform'));
    });
    method(TP, 'setTranslate', function setTranslate(x, y) { need(arguments, 2, 'setTranslate', 'SVGTransform'); assign(this, 2, [finite(x), finite(y)]); });
    method(TP, 'setScale', function setScale(x, y) { need(arguments, 2, 'setScale', 'SVGTransform'); assign(this, 3, [finite(x), finite(y)]); });
    method(TP, 'setRotate', function setRotate(a, x, y) { need(arguments, 3, 'setRotate', 'SVGTransform'); assign(this, 4, [finite(a), finite(x), finite(y)]); });
    method(TP, 'setSkewX', function setSkewX(a) { need(arguments, 1, 'setSkewX', 'SVGTransform'); assign(this, 5, [finite(a)]); });
    method(TP, 'setSkewY', function setSkewY(a) { need(arguments, 1, 'setSkewY', 'SVGTransform'); assign(this, 6, [finite(a)]); });
    const TRANSFORM = /[\s,]*(matrix|translate|scale|rotate|skewX|skewY)\s*\(([^)]*)\)/y;
    // `translate(1-2)` separa los numeros sin espacio.
    const spaced = s => {
      let out = '';
      for (let i = 0; i < s.length; i++) out += s[i] === '-' && i && s[i - 1] >= '0' && s[i - 1] <= '9' ? ' -' : s[i];
      return out;
    };
    const transformList = listType('SVGTransformList', {
      __proto__: null, name: 'SVGTransform', state: x => stateIf(x, SVGTransform),
      copy: x => { const s = S.get(x); return newTransform(s.type, s.args, null); },
    }, (raw, owner) => {
      const out = bare();
      TRANSFORM.lastIndex = 0;
      let end = 0;
      for (let m; (m = exec(TRANSFORM, raw)); end = TRANSFORM.lastIndex) {
        const type = indexOf(KINDS, m[1]), args = words(spaced(m[2]));
        let ok = type === 4 ? args.length === 1 || args.length === 3 : indexOf(ARITY[type], args.length) >= 0;
        for (let i = 0; i < args.length; i++) { args[i] = Num(args[i]); if (!isFin(args[i])) ok = false; }
        if (!ok) return bare();
        push(out, newTransform(type, args, owner));
      }
      // Lo que no se entienda invalida el atributo entero.
      return blank(slice(raw, end)) ? out : bare();
    });
    const TL = transformList.C.prototype;
    method(TL, 'createSVGTransformFromMatrix', function createSVGTransformFromMatrix(matrix = undefined) {
      of(this, transformList.C);
      return newTransform(1, matrix2d(matrix, 'createSVGTransformFromMatrix', 'SVGTransformList'), null);
    });
    method(TL, 'consolidate', function consolidate() {
      const owner = of(this, transformList.C);
      sync(owner);
      if (owner.ro) readOnly();
      if (!owner.items.length) return null;
      let m = [1, 0, 0, 1, 0, 0];
      each(owner.items, item => { const s = S.get(item); m = types.mul(m, values(s.type, s.args)); s.owner = null; });
      const one = newTransform(1, m, owner);
      S.get(one).owner = owner;
      owner.items = only(one);
      commit(owner);
      return one;
    });
    const animatedList = (name, type) => pair(name, (s, ro) => type.create(s.el, s.name, ro, s.dir));
    const AnimatedLengthList = animatedList('SVGAnimatedLengthList', lengthList);
    const AnimatedNumberList = animatedList('SVGAnimatedNumberList', numberList);
    const AnimatedTransformList = animatedList('SVGAnimatedTransformList', transformList);

    // `viewBox`: un `SVGRect` que refleja el atributo; sin un `viewBox` valido, todo ceros.
    const viewBoxOf = el => {
      const w = words(attr(el, 'viewBox') || ''), none = [0, 0, 0, 0];
      if (w.length !== 4) return none;
      const p = [fround(Num(w[0])), fround(Num(w[1])), fround(Num(w[2])), fround(Num(w[3]))];
      return isFin(p[0]) && isFin(p[1]) && isFin(p[2]) && isFin(p[3]) && p[2] >= 0 && p[3] >= 0 ? p : none;
    };
    const AnimatedRect = pair('SVGAnimatedRect', (s, ro) => {
      const rect = types.rect(0, 0, 0, 0), live = types.state(rect);
      live.load = () => viewBoxOf(s.el);
      live.store = v => apply(setAttr, s.el, ['viewBox', fmt(v[0]) + ' ' + fmt(v[1]) + ' ' + fmt(v[2]) + ' ' + fmt(v[3])]);
      live.ro = ro;
      return rect;
    });

    // --- Angulos y `marker.orient` ---
    const ANGLES = ['', '', 'deg', 'rad', 'grad'], DEGREES = [0, 1, 1, 180 / PI, 0.9];
    const ANGLE = /^\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)(deg|rad|grad)?\s*$/;
    const parseAngle = s => {
      const m = exec(ANGLE, s);
      return m && { __proto__: null, n: Num(m[1]), u: m[2] ? indexOf(ANGLES, m[2]) : 1 };
    };
    const Angle = iface('SVGAngle');
    const AP = Angle.prototype;
    const setAngle = (s, n, u, what) => {
      if (s.ro) fail('NoModificationAllowedError', "Failed to set the '" + what + "' property on 'SVGAngle': This object is read-only.");
      s.write(n, u);
    };
    getter(AP, 'unitType', function () { return of(this, Angle).read().u; });
    getter(AP, 'value', function () { const c = of(this, Angle).read(); return fround(c.n * DEGREES[c.u]); },
      function (v) { const s = of(this, Angle), u = s.read().u; setAngle(s, finite(v) / DEGREES[u], u, 'value'); });
    getter(AP, 'valueInSpecifiedUnits', function () { return fround(of(this, Angle).read().n); },
      function (v) { const s = of(this, Angle); setAngle(s, finite(v), s.read().u, 'valueInSpecifiedUnits'); });
    const angleText = c => fmt(c.n) + ANGLES[c.u];
    getter(AP, 'valueAsString', function () { return angleText(of(this, Angle).read()); }, function (v) {
      const s = of(this, Angle), p = parseAngle(Str(v));
      if (!p) fail('SyntaxError', "Failed to set the 'valueAsString' property on 'SVGAngle': The value provided ('" + v + "') is invalid.");
      setAngle(s, p.n, p.u, 'valueAsString');
    });
    const angleUnit = (u, what) => {
      u = Num(u) & 0xffff;
      if (u < 1 || u > 4) fail('NotSupportedError', "Failed to execute '" + what + "' on 'SVGAngle': Cannot set value with unknown or invalid units (" + u + ').');
      return u;
    };
    constants(Angle, { __proto__: null, SVG_ANGLETYPE_UNKNOWN: 0, SVG_ANGLETYPE_UNSPECIFIED: 1, SVG_ANGLETYPE_DEG: 2, SVG_ANGLETYPE_RAD: 3, SVG_ANGLETYPE_GRAD: 4 });
    method(AP, 'convertToSpecifiedUnits', function convertToSpecifiedUnits(unit) {
      const s = of(this, Angle);
      need(arguments, 1, 'convertToSpecifiedUnits', 'SVGAngle');
      const u = angleUnit(unit, 'convertToSpecifiedUnits'), c = s.read();
      setAngle(s, c.n * DEGREES[c.u] / DEGREES[u], u, 'unitType');
    });
    method(AP, 'newValueSpecifiedUnits', function newValueSpecifiedUnits(unit, v) {
      const s = of(this, Angle);
      need(arguments, 2, 'newValueSpecifiedUnits', 'SVGAngle');
      setAngle(s, finite(v), angleUnit(unit, 'newValueSpecifiedUnits'), 'unitType');
    });
    // Un `SVGAngle` suelto, el de `createSVGAngle`.
    const looseAngle = () => {
      let held = { __proto__: null, n: 0, u: 1 };
      return make(Angle, { __proto__: null, ro: false, read: () => held, write: (n, u) => { held = { __proto__: null, n, u }; } });
    };
    // `orient`: `auto` (1), un angulo (2) o `auto-start-reverse` (3).
    const orientType = el => { const v = attr(el, 'orient'); return v === 'auto' ? 1 : v === 'auto-start-reverse' ? 3 : 2; };
    const orientAngle = el => parseAngle(attr(el, 'orient') || '') || { __proto__: null, n: 0, u: 1 };
    const orient = (el, v) => apply(setAttr, el, ['orient', v]);
    const AnimatedAngle = pair('SVGAnimatedAngle', (s, ro) => make(Angle, { __proto__: null, ro, read: () => orientAngle(s.el), write: (n, u) => orient(s.el, angleText({ __proto__: null, n, u })) }));

    // --- Listas de palabras (`requiredExtensions`, `systemLanguage`) ---
    // Las palabras son cadenas: se leen del atributo cada vez. Las extensiones se separan por
    // espacios; los idiomas, por comas (y una coma sola deja uno vacio).
    const Strings = iface('SVGStringList');
    const SP = Strings.prototype;
    const stringsOf = s => {
      const raw = attr(s.el, s.name);
      if (raw === null || !s.comma) return raw === null ? bare() : words(raw);
      const out = bare();
      let from = 0;
      for (let i = 0; i <= raw.length; i++) if (i === raw.length || codeAt(raw, i) === 44) { push(out, trim(slice(raw, from, i))); from = i + 1; }
      if (out.length === 1 && !out[0]) out.length = 0;
      return out;
    };
    const storeStrings = (s, all) => {
      if (!all.length) return apply(delAttr, s.el, [s.name]);
      let text = all[0];
      for (let i = 1; i < all.length; i++) text += (s.comma ? ',' : ' ') + all[i];
      apply(setAttr, s.el, [s.name, text]);
    };
    const stringAt = (all, i, method) => {
      i = Num(i) >>> 0;
      if (i >= all.length) fail('IndexSizeError', failed(method, 'SVGStringList') + outside(i, all.length));
      return i;
    };
    const stringCount = function () { return stringsOf(of(this, Strings)).length; };
    getter(SP, 'length', stringCount);
    getter(SP, 'numberOfItems', function () { return apply(stringCount, this, []); });
    // `at(all, args)` cambia la lista y dice que devolver.
    const stringMethod = (name, arity, change) => {
      const f = { [name]() {
        const s = of(this, Strings);
        need(arguments, arity, name, 'SVGStringList');
        const all = stringsOf(s);
        return change(s, all, arguments);
      } }[name];
      dp(f, 'length', { __proto__: null, value: arity, configurable: true });
      method(SP, name, f);
    };
    stringMethod('appendItem', 1, (s, all, a) => { const v = `${a[0]}`; push(all, v); storeStrings(s, all); return v; });
    stringMethod('clear', 0, (s, all) => { all.length = 0; storeStrings(s, all); });
    stringMethod('getItem', 1, (s, all, a) => all[stringAt(all, a[0], 'getItem')]);
    stringMethod('initialize', 1, (s, all, a) => { const v = `${a[0]}`; storeStrings(s, only(v)); return v; });
    stringMethod('insertItemBefore', 2, (s, all, a) => { const v = `${a[0]}`; insert(all, min(Num(a[1]) >>> 0, all.length), v); storeStrings(s, all); return v; });
    stringMethod('removeItem', 1, (s, all, a) => {
      const i = stringAt(all, a[0], 'removeItem'), v = all[i];
      removeAt(all, i);
      storeStrings(s, all);
      return v;
    });
    stringMethod('replaceItem', 2, (s, all, a) => { const v = `${a[0]}`; all[stringAt(all, a[1], 'replaceItem')] = v; storeStrings(s, all); return v; });
    method(SP, Sym.iterator, function values() {
      const all = stringsOf(of(this, Strings)), out = [];
      each(all, (v, i) => dp(out, i, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true }));
      return apply(values$, out, []);
    });
    const stringList = (el, name, comma) => {
      const state = { __proto__: null, el, name, comma };
      const list = new P$(create(SP), indexed('SVGStringList', () => stringsOf(state), (all, i, v) => { all[i] = `${v}`; storeStrings(state, all); }));
      S.set(list, state);
      return list;
    };

    const units = iface('SVGUnitTypes');
    constants(units, { __proto__: null, SVG_UNIT_TYPE_UNKNOWN: 0, SVG_UNIT_TYPE_USERSPACEONUSE: 1, SVG_UNIT_TYPE_OBJECTBOUNDINGBOX: 2 });
    // Para las fabricas de `<svg>`.
    classes.number = () => textItem(SVGNumber, '0', null);
    classes.length = () => textItem(SVGLength, '0', null);
    classes.transform = () => newTransform(1, [1, 0, 0, 1, 0, 0], null);
    classes.fromMatrix = m => newTransform(1, matrix2d(m, 'createSVGTransformFromMatrix', 'SVGSVGElement'), null);
    classes.points = (el, ro) => pointList.create(el, 'points', ro);
    classes.angle = looseAngle;
    classes.strings = stringList;
    classes.orientType = el => make(AnimatedEnum, {
      __proto__: null, values: ['', 'auto', 'angle', 'auto-start-reverse'], read: () => orientType(el),
      write: i => orient(el, i === 1 ? 'auto' : i === 3 ? 'auto-start-reverse' : angleText(orientAngle(el))),
    });
    classes.orientAngle = el => make(AnimatedAngle, { __proto__: null, el, base: null, anim: null });
    classes.orientAuto = el => orient(el, 'auto');
    classes.orientTo = (el, angle) => {
      const s = stateIf(angle, Angle);
      if (!s) throw new TE("Failed to execute 'setOrientToAngle' on 'SVGMarkerElement': parameter 1 is not of type 'SVGAngle'.");
      orient(el, angleText(s.read()));
    };
    ran('svgdom', classes);
    return classes;
  };

  // --- Propiedades de cada elemento ---
  // Las interfaces de elemento no se construyen aqui (ver `completers`).
  const on = (name, prop, f) => {
    const get = function () {
      if (!(this instanceof classOf(name))) throw new TE('Illegal invocation');
      return cached(this, prop, () => f(this));
    };
    named(get, 'get ', prop);
    member(name, prop, false, get);
  };
  const lengths = (name, list) => {
    for (const [prop, dir, def] of list) {
      const fallback = typeof def === 'function' ? def : () => def;
      on(name, prop, el => make(loaded().SVGAnimatedLength, { __proto__: null, el, name: prop, dir, def: fallback, base: null, anim: null }));
    }
  };
  const box = (w, h, x = '0', y = '0') => [['x', 'x', x], ['y', 'y', y], ['width', 'x', w], ['height', 'y', h]];
  lengths('SVGSVGElement', box('100%', '100%'));
  lengths('SVGRectElement', [...box('0', '0'), ['rx', 'x', '0'], ['ry', 'y', '0']]);
  for (const n of ['SVGImageElement', 'SVGUseElement', 'SVGForeignObjectElement', 'SVGPatternElement']) lengths(n, box('0', '0'));
  for (const n of ['SVGMaskElement', 'SVGFilterElement']) lengths(n, box('120%', '120%', '-10%', '-10%'));
  lengths('SVGCircleElement', [['cx', 'x', '0'], ['cy', 'y', '0'], ['r', 'o', '0']]);
  lengths('SVGEllipseElement', [['cx', 'x', '0'], ['cy', 'y', '0'], ['rx', 'x', '0'], ['ry', 'y', '0']]);
  lengths('SVGLineElement', [['x1', 'x', '0'], ['y1', 'y', '0'], ['x2', 'x', '0'], ['y2', 'y', '0']]);
  lengths('SVGLinearGradientElement', [['x1', 'x', '0%'], ['y1', 'y', '0%'], ['x2', 'x', '100%'], ['y2', 'y', '0%']]);
  lengths('SVGRadialGradientElement', [['cx', 'x', '50%'], ['cy', 'y', '50%'], ['r', 'o', '50%'],
    ['fx', 'x', el => attr(el, 'cx') || '50%'], ['fy', 'y', el => attr(el, 'cy') || '50%'], ['fr', 'o', '0%']]);
  lengths('SVGMarkerElement', [['refX', 'x', '0'], ['refY', 'y', '0'], ['markerWidth', 'x', '3'], ['markerHeight', 'y', '3']]);
  // Sin `textLength`, la longitud que tiene el texto.
  const own = { __proto__: null };
  capture('SVGTextContentElement', 'getComputedTextLength', own, 'measure');
  lengths('SVGTextContentElement', [['textLength', 'x', el => Str(apply(own.measure, el, []))]]);
  const enumeration = (name, prop, values, def) => on(name, prop, el => make(loaded().SVGAnimatedEnumeration, { __proto__: null, el, name: prop, values, def }));
  const UNIT = ['', 'userSpaceOnUse', 'objectBoundingBox'];
  enumeration('SVGTextContentElement', 'lengthAdjust', ['', 'spacing', 'spacingAndGlyphs'], 1);
  enumeration('SVGGradientElement', 'gradientUnits', UNIT, 2);
  enumeration('SVGGradientElement', 'spreadMethod', ['', 'pad', 'reflect', 'repeat'], 1);
  enumeration('SVGPatternElement', 'patternUnits', UNIT, 2);
  enumeration('SVGPatternElement', 'patternContentUnits', UNIT, 1);
  enumeration('SVGMaskElement', 'maskUnits', UNIT, 2);
  enumeration('SVGMaskElement', 'maskContentUnits', UNIT, 1);
  enumeration('SVGClipPathElement', 'clipPathUnits', UNIT, 1);
  enumeration('SVGFilterElement', 'filterUnits', UNIT, 2);
  enumeration('SVGFilterElement', 'primitiveUnits', UNIT, 1);
  enumeration('SVGMarkerElement', 'markerUnits', ['', 'userSpaceOnUse', 'strokeWidth'], 2);
  for (const n of ['SVGSVGElement', 'SVGSymbolElement', 'SVGMarkerElement', 'SVGPatternElement', 'SVGImageElement', 'SVGViewElement', 'SVGFEImageElement']) {
    on(n, 'preserveAspectRatio', el => make(loaded().SVGAnimatedPreserveAspectRatio, { __proto__: null, el }));
  }
  const numbers = (name, prop) => on(name, prop, el => make(loaded().SVGAnimatedNumber, { __proto__: null, el, name: prop }));
  numbers('SVGGeometryElement', 'pathLength');
  numbers('SVGStopElement', 'offset');
  const lists = (name, prop, C, dir, source = prop) => on(name, prop, el => make(loaded()[C], { __proto__: null, el, name: source, dir, base: null, anim: null }));
  lists('SVGTextPositioningElement', 'x', 'SVGAnimatedLengthList', 'x');
  lists('SVGTextPositioningElement', 'y', 'SVGAnimatedLengthList', 'y');
  lists('SVGTextPositioningElement', 'dx', 'SVGAnimatedLengthList', 'x');
  lists('SVGTextPositioningElement', 'dy', 'SVGAnimatedLengthList', 'y');
  lists('SVGTextPositioningElement', 'rotate', 'SVGAnimatedNumberList', 'o');
  lists('SVGGraphicsElement', 'transform', 'SVGAnimatedTransformList', 'o');
  lists('SVGGradientElement', 'gradientTransform', 'SVGAnimatedTransformList', 'o');
  lists('SVGPatternElement', 'patternTransform', 'SVGAnimatedTransformList', 'o');
  for (const n of ['SVGGradientElement', 'SVGPatternElement', 'SVGUseElement', 'SVGImageElement', 'SVGAElement',
    'SVGMPathElement', 'SVGAnimationElement', 'SVGScriptElement', 'SVGFilterElement']) on(n, 'href', el => animString(el, 'href'));
  on('SVGAElement', 'target', el => animString(el, 'target'));
  for (const n of ['SVGSVGElement', 'SVGSymbolElement', 'SVGMarkerElement', 'SVGPatternElement', 'SVGViewElement']) {
    on(n, 'viewBox', el => make(loaded().SVGAnimatedRect, { __proto__: null, el, base: null, anim: null }));
  }
  for (const n of ['SVGPolylineElement', 'SVGPolygonElement']) {
    on(n, 'points', el => loaded().points(el, false));
    on(n, 'animatedPoints', el => loaded().points(el, true));
  }
  for (const n of ['SVGGraphicsElement', 'SVGAnimationElement', 'SVGPatternElement', 'SVGMaskElement']) {
    on(n, 'requiredExtensions', el => loaded().strings(el, 'requiredExtensions', false));
    on(n, 'systemLanguage', el => loaded().strings(el, 'systemLanguage', true));
  }

  // --- `marker.orient` ---
  on('SVGMarkerElement', 'orientType', el => loaded().orientType(el));
  on('SVGMarkerElement', 'orientAngle', el => loaded().orientAngle(el));
  constantsOf('SVGMarkerElement', { SVG_MARKERUNITS_UNKNOWN: 0, SVG_MARKERUNITS_USERSPACEONUSE: 1, SVG_MARKERUNITS_STROKEWIDTH: 2,
    SVG_MARKER_ORIENT_UNKNOWN: 0, SVG_MARKER_ORIENT_AUTO: 1, SVG_MARKER_ORIENT_ANGLE: 2, SVG_MARKER_ORIENT_AUTO_START_REVERSE: 3 });
  const marker = el => { if (!(el instanceof classOf('SVGMarkerElement'))) throw new TE('Illegal invocation'); return el; };
  member('SVGMarkerElement', 'setOrientToAngle', true, function setOrientToAngle(angle) {
    marker(this);
    if (!arguments.length) throw new TE("Failed to execute 'setOrientToAngle' on 'SVGMarkerElement': 1 argument required, but only 0 present.");
    loaded().orientTo(this, angle);
  });
  member('SVGMarkerElement', 'setOrientToAuto', true, function setOrientToAuto() { loaded().orientAuto(marker(this)); });

  // --- Filtros ---
  const animated = (n, prop, source) => on(n, prop, el => animString(el, source));
  const region = n => { lengths(n, box('100%', '100%', '0%', '0%')); animated(n, 'result', 'result'); };
  const value = (n, prop, source, def, part) => on(n, prop, el => make(loaded().SVGAnimatedNumber, { __proto__: null, el, name: source, def, part }));
  const both = (n, source, def) => { value(n, source + 'X', source, def, 0); value(n, source + 'Y', source, def, 1); };
  const integer = (n, prop, def, source = prop, part = -1) => on(n, prop, el => make(loaded().SVGAnimatedInteger, { __proto__: null, el, name: source, def, part }));
  // Las constantes de una enumeracion: `prefijo` y el nombre de cada valor, tras `UNKNOWN`.
  const numbered = (n, prefix, names) => {
    const out = { __proto__: null };
    out[prefix + 'UNKNOWN'] = 0;
    for (let i = 0; i < names.length; i++) out[prefix + names[i]] = i + 1;
    constantsOf(n, out);
  };
  const deviation = n => member(n, 'setStdDeviation', true, function setStdDeviation(x, y) {
    if (!(this instanceof classOf(n))) throw new TE('Illegal invocation');
    const head = "Failed to execute 'setStdDeviation' on '" + n + "': ";
    if (arguments.length < 2) throw new TE(head + '2 arguments required, but only ' + arguments.length + ' present.');
    x = Num(x); y = Num(y);
    if (!isFin(x) || !isFin(y)) throw new TE(head + 'The provided float value is non-finite.');
    apply(setAttr, this, ['stdDeviation', fmt(x) + ' ' + fmt(y)]);
  });

  let n = 'SVGFEBlendElement';
  animated(n, 'in1', 'in'); animated(n, 'in2', 'in2');
  enumeration(n, 'mode', ['', 'normal', 'multiply', 'screen', 'darken', 'lighten', 'overlay', 'color-dodge', 'color-burn', 'hard-light', 'soft-light',
    'difference', 'exclusion', 'hue', 'saturation', 'color', 'luminosity'], 1);
  region(n);
  numbered(n, 'SVG_FEBLEND_MODE_', ['NORMAL', 'MULTIPLY', 'SCREEN', 'DARKEN', 'LIGHTEN', 'OVERLAY', 'COLOR_DODGE', 'COLOR_BURN', 'HARD_LIGHT', 'SOFT_LIGHT',
    'DIFFERENCE', 'EXCLUSION', 'HUE', 'SATURATION', 'COLOR', 'LUMINOSITY']);
  n = 'SVGFEColorMatrixElement';
  animated(n, 'in1', 'in');
  enumeration(n, 'type', ['', 'matrix', 'saturate', 'hueRotate', 'luminanceToAlpha'], 1);
  lists(n, 'values', 'SVGAnimatedNumberList', 'o');
  region(n);
  numbered(n, 'SVG_FECOLORMATRIX_TYPE_', ['MATRIX', 'SATURATE', 'HUEROTATE', 'LUMINANCETOALPHA']);
  n = 'SVGFEComponentTransferElement';
  animated(n, 'in1', 'in'); region(n);
  n = 'SVGFECompositeElement';
  animated(n, 'in2', 'in2'); animated(n, 'in1', 'in');
  enumeration(n, 'operator', ['', 'over', 'in', 'out', 'atop', 'xor', 'arithmetic'], 1);
  for (const k of ['k1', 'k2', 'k3', 'k4']) value(n, k, k, 0, -1);
  region(n);
  numbered(n, 'SVG_FECOMPOSITE_OPERATOR_', ['OVER', 'IN', 'OUT', 'ATOP', 'XOR', 'ARITHMETIC']);
  n = 'SVGFEDropShadowElement';
  animated(n, 'in1', 'in'); value(n, 'dx', 'dx', 2, -1); value(n, 'dy', 'dy', 2, -1);
  value(n, 'stdDeviationX', 'stdDeviation', 2, 0); value(n, 'stdDeviationY', 'stdDeviation', 2, 1);
  region(n); deviation(n);
  region('SVGFEFloodElement');
  region('SVGFEImageElement'); on('SVGFEImageElement', 'href', el => animString(el, 'href'));
  animated('SVGFETileElement', 'in1', 'in'); region('SVGFETileElement');
  n = 'SVGFETurbulenceElement';
  value(n, 'baseFrequencyX', 'baseFrequency', 0, 0); value(n, 'baseFrequencyY', 'baseFrequency', 0, 1);
  integer(n, 'numOctaves', 1); value(n, 'seed', 'seed', 0, -1);
  enumeration(n, 'stitchTiles', ['', 'stitch', 'noStitch'], 2);
  enumeration(n, 'type', ['', 'fractalNoise', 'turbulence'], 2);
  region(n);
  constantsOf(n, { SVG_TURBULENCE_TYPE_UNKNOWN: 0, SVG_TURBULENCE_TYPE_FRACTALNOISE: 1, SVG_TURBULENCE_TYPE_TURBULENCE: 2,
    SVG_STITCHTYPE_UNKNOWN: 0, SVG_STITCHTYPE_STITCH: 1, SVG_STITCHTYPE_NOSTITCH: 2 });
  n = 'SVGTextPathElement';
  lengths(n, [['startOffset', 'x', '0']]);
  enumeration(n, 'method', ['', 'align', 'stretch'], 1);
  enumeration(n, 'spacing', ['', 'auto', 'exact'], 2);
  on(n, 'href', el => animString(el, 'href'));
  numbered(n, 'TEXTPATH_METHODTYPE_', ['ALIGN', 'STRETCH']);
  numbered(n, 'TEXTPATH_SPACINGTYPE_', ['AUTO', 'EXACT']);
  numbered(n, 'TEXTPATH_SIDETYPE_', ['LEFT', 'RIGHT']);
  enumeration(n, 'side', ['', 'left', 'right'], 1);
  n = 'SVGFEConvolveMatrixElement';
  animated(n, 'in1', 'in');
  integer(n, 'orderX', 3, 'order', 0); integer(n, 'orderY', 3, 'order', 1);
  lists(n, 'kernelMatrix', 'SVGAnimatedNumberList', 'o');
  value(n, 'divisor', 'divisor', 1, -1); value(n, 'bias', 'bias', 0, -1);
  integer(n, 'targetX', 0); integer(n, 'targetY', 0);
  enumeration(n, 'edgeMode', ['', 'duplicate', 'wrap', 'none'], 1);
  value(n, 'kernelUnitLengthX', 'kernelUnitLength', 0, 0); value(n, 'kernelUnitLengthY', 'kernelUnitLength', 0, 1);
  on(n, 'preserveAlpha', el => make(loaded().SVGAnimatedBoolean, { __proto__: null, el, name: 'preserveAlpha' }));
  region(n);
  numbered(n, 'SVG_EDGEMODE_', ['DUPLICATE', 'WRAP', 'NONE']);
  const plain = (n, defs) => { for (let i = 0; i < defs.length; i++) value(n, defs[i][0], defs[i][0], defs[i][1], -1); };
  const lit = (n, more) => {
    animated(n, 'in1', 'in'); plain(n, more);
    value(n, 'kernelUnitLengthX', 'kernelUnitLength', 0, 0); value(n, 'kernelUnitLengthY', 'kernelUnitLength', 0, 1);
    region(n);
  };
  lit('SVGFEDiffuseLightingElement', [['surfaceScale', 1], ['diffuseConstant', 1]]);
  lit('SVGFESpecularLightingElement', [['surfaceScale', 1], ['specularConstant', 1], ['specularExponent', 1]]);
  plain('SVGFEDistantLightElement', [['azimuth', 0], ['elevation', 0]]);
  plain('SVGFEPointLightElement', [['x', 0], ['y', 0], ['z', 0]]);
  plain('SVGFESpotLightElement', [['x', 0], ['y', 0], ['z', 0], ['pointsAtX', 0], ['pointsAtY', 0], ['pointsAtZ', 0], ['specularExponent', 1],
    ['limitingConeAngle', 0]]);
  n = 'SVGFEDisplacementMapElement';
  animated(n, 'in1', 'in'); animated(n, 'in2', 'in2'); value(n, 'scale', 'scale', 0, -1);
  enumeration(n, 'xChannelSelector', ['', 'R', 'G', 'B', 'A'], 4);
  enumeration(n, 'yChannelSelector', ['', 'R', 'G', 'B', 'A'], 4);
  region(n);
  numbered(n, 'SVG_CHANNEL_', ['R', 'G', 'B', 'A']);
  n = 'SVGFEGaussianBlurElement';
  animated(n, 'in1', 'in'); both(n, 'stdDeviation', 0); region(n); deviation(n);
  numbered(n, 'SVG_EDGEMODE_', ['DUPLICATE', 'WRAP', 'NONE']);
  region('SVGFEMergeElement');
  animated('SVGFEMergeNodeElement', 'in1', 'in');
  n = 'SVGFEMorphologyElement';
  animated(n, 'in1', 'in');
  enumeration(n, 'operator', ['', 'erode', 'dilate'], 1);
  both(n, 'radius', 0); region(n);
  numbered(n, 'SVG_MORPHOLOGY_OPERATOR_', ['ERODE', 'DILATE']);
  n = 'SVGFEOffsetElement';
  animated(n, 'in1', 'in'); value(n, 'dx', 'dx', 0, -1); value(n, 'dy', 'dy', 0, -1); region(n);
  n = 'SVGComponentTransferFunctionElement';
  enumeration(n, 'type', ['', 'identity', 'table', 'discrete', 'linear', 'gamma'], 1);
  lists(n, 'tableValues', 'SVGAnimatedNumberList', 'o');
  value(n, 'slope', 'slope', 1, -1); value(n, 'intercept', 'intercept', 0, -1); value(n, 'amplitude', 'amplitude', 1, -1);
  value(n, 'exponent', 'exponent', 1, -1); value(n, 'offset', 'offset', 0, -1);
  numbered(n, 'SVG_FECOMPONENTTRANSFER_TYPE_', ['IDENTITY', 'TABLE', 'DISCRETE', 'LINEAR', 'GAMMA']);

  // El `<svg>` que da el viewport; `null` en el mas externo.
  const parentOf = gopd(g.Node.prototype, 'parentElement') || gopd(g.Element.prototype, 'parentElement');
  member('SVGElement', 'viewportElement', false, function () {
    if (!(this instanceof classOf('SVGElement'))) throw new TE('Illegal invocation');
    for (let e = apply(parentOf.get, this, []); e; e = apply(parentOf.get, e, [])) if (e instanceof classOf('SVGSVGElement')) return e;
    return null;
  });
  constantsOf('SVGTextContentElement', { LENGTHADJUST_UNKNOWN: 0, LENGTHADJUST_SPACING: 1, LENGTHADJUST_SPACINGANDGLYPHS: 2 });
  constantsOf('SVGGradientElement', { SVG_SPREADMETHOD_UNKNOWN: 0, SVG_SPREADMETHOD_PAD: 1, SVG_SPREADMETHOD_REFLECT: 2, SVG_SPREADMETHOD_REPEAT: 3 });
  // El aumento y el desplazamiento del `<svg>` mas externo (SVG 2): en uno de dentro valen 1 y
  // (0, 0) y no se cambian.
  const translations = keep(new WeakMap());
  member('SVGSVGElement', 'currentScale', false, function () { return zoom(this)[1]; }, function (value) {
    const n = Num(value);
    if (!isFin(n)) throw new TE("Failed to set the 'currentScale' property on 'SVGSVGElement': The provided float value is non-finite.");
    zoom(this, fround(n));
  });
  member('SVGSVGElement', 'currentTranslate', false, function () {
    const el = this;
    zoom(el);
    let point = translations.get(el);
    if (!point) {
      point = types.point(0, 0);
      const s = types.state(point);
      s.load = () => { const v = zoom(el); return [v[2], v[3]]; };
      s.store = v => { zoom(el, undefined, v[0], v[1]); };
      dp(s, 'ro', { __proto__: null, get: () => !zoom(el)[0] });
      translations.set(el, point);
    }
    return point;
  });
  // Fabricas de `<svg>`.
  const factory = (name, f) => member('SVGSVGElement', name, true, f);
  factory('createSVGNumber', function createSVGNumber() { return loaded().number(); });
  factory('createSVGLength', function createSVGLength() { return loaded().length(); });
  factory('createSVGAngle', function createSVGAngle() { return loaded().angle(); });
  factory('createSVGTransform', function createSVGTransform() { return loaded().transform(); });
  factory('createSVGTransformFromMatrix', function createSVGTransformFromMatrix(matrix = undefined) {
    return loaded().fromMatrix(matrix);
  });
}
