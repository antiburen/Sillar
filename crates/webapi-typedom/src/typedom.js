// CSS Typed OM: los valores (`CSSStyleValue` y familia), las fabricas `CSS.px()`... y
// `StylePropertyMap(ReadOnly)`. Lo que hace falta del motor (analizar un valor, el estilo
// computado) lo dan las primitivas de `natives.rs` (N); lo demas, los `CSSStyleDeclaration` del
// CSSOM, con sus metodos tomados antes que la pagina (T). Corre la primera vez que la pagina usa
// algo de aqui.
(N, O, ran, T) => {
  'use strict';
  const apply = O['Reflect.apply'], rGet = O['Reflect.get'], rSet = O['Reflect.set'], rHas = O['Reflect.has'], rKeys = O['Reflect.ownKeys'];
  const rDesc = O['Reflect.getOwnPropertyDescriptor'], rDefine = O['Reflect.defineProperty'];
  const dp = O['Object.defineProperty'], setProto = O['Object.setPrototypeOf'], getProto = O['Object.getPrototypeOf'], create = O['Object.create'];
  const TE = O.TypeError, RE = O.RangeError, DOMEx = O.DOMException, Num = O.Number;
  const WM = O.WeakMap, wmGet = O['WeakMap.get'], wmSet = O['WeakMap.set'];
  const ProxyC = O.Proxy, MatrixC = O.DOMMatrix, computedStyle = O.getComputedStyle;
  const tagKey = O.Symbol.toStringTag, iterKey = O.Symbol.iterator;
  const cos = O['Math.cos'], sin = O['Math.sin'], tan = O['Math.tan'], sqrt = O['Math.sqrt'];
  const lowerM = O['String.toLowerCase'], splitM = O['String.split'];
  const PI = 3.141592653589793;
  const lower = s => apply(lowerM, s, []);
  const words = s => apply(splitM, s, [' ']);
  // Las listas internas no tienen prototipo: la pagina no puede verlas ni meterse en ellas.
  const nil = () => setProto([], null);
  const push = (list, v) => { list[list.length] = v; };
  // Las que se le entregan a la pagina son arrays corrientes, sin pasar por sus escritores.
  const own = (list, v) => dp(list, list.length, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true });
  const hidden = (o, k, v) => dp(o, k, { __proto__: null, value: v, writable: true, configurable: true });

  // Estado de cada objeto. `is` dice de que interfaces es.
  const SV = 1, NUM = 2, UNIT = 4, MATH = 8, TC = 16, KW = 32, UNP = 64, VREF = 128, TV = 256, IMG = 512, POS = 1024, ARR = 2048, MAP = 4096, RW = 8192, ITER = 16384;
  // El estado va en un campo privado puesto al objeto y no en un `WeakMap`: una cadena larga de
  // valores (uno dentro de otro) cuesta al recolector en proporcion al cuadrado si cada eslabon es
  // una entrada debil.
  class Identity { constructor(o) { return o; } }
  class Slot extends Identity {
    #state;
    constructor(o, state) { super(o); this.#state = state; }
    static read(o) { return o !== null && (typeof o === 'object' || typeof o === 'function') && #state in o ? o.#state : undefined; }
  }
  const stateOf = Slot.read;
  const make = (o, s) => { setProto(s, null); new Slot(o, s); return o; };
  const bare = (C, s) => make(create(C.prototype), s);
  const need = (o, is) => { const s = stateOf(o); if (!s || !(s.is & is)) throw new TE('Illegal invocation'); return s; };
  const is = (o, bits) => { const s = stateOf(o); return s !== undefined && (s.is & bits) !== 0; };

  const failed = (what, on, why) => new TE("Failed to execute '" + what + "' on '" + on + "': " + why);
  const unmade = (name, why) => new TE("Failed to construct '" + name + "': " + why);
  const domSyntax = why => new DOMEx(why, 'SyntaxError');
  const required = (got, needed, prefix) => {
    if (got < needed) throw new TE(prefix + needed + (needed === 1 ? ' argument' : ' arguments') + ' required, but only ' + got + ' present.');
  };
  const asRequired = (got, needed, name) => required(got, needed, "Failed to construct '" + name + "': ");
  const inRequired = (got, needed, what, on) => required(got, needed, "Failed to execute '" + what + "' on '" + on + "': ");
  const dbl = (v, prefix) => {
    const n = +v;
    if (n - n !== 0) throw new TE(prefix + 'The provided double value is non-finite.');
    return n;
  };
  const abstract = (target, C) => { if (target === C) throw new TE('Illegal constructor'); };

  // Una pagina puede compartir operandos (`a = a.add(a)`) y lo que cuesta escribir, comparar o
  // sumar un valor crece entonces en exponencial: cada operacion tiene un tope de trabajo.
  const MAX_WORK = 1 << 20;
  const budget = () => ({ __proto__: null, left: MAX_WORK });
  const spend = (b, n) => {
    b.left -= n;
    if (b.left < 0) throw new RE('Value is too large');
  };

  // ---- unidades ----

  // Por nombre: su magnitud y lo que vale en la unidad canonica de ella (0: relativa, solo se
  // convierte en si misma).
  const UNITS = create(null);
  const unit = (name, base, factor) => { UNITS[name] = { __proto__: null, base, factor }; };
  const relative = words('em ex ch ic cap lh rem rex rch ric rcap rlh vw vh vi vb vmin vmax svw svh svi svb svmin svmax lvw lvh lvi lvb lvmin lvmax dvw dvh dvi dvb dvmin dvmax cqw cqh cqi cqb cqmin cqmax');
  for (let i = 0; i < relative.length; i++) unit(relative[i], 'length', 0);
  unit('number', 'number', 1); unit('percent', 'percent', 1);
  unit('px', 'length', 1); unit('cm', 'length', 96 / 2.54); unit('mm', 'length', 96 / 25.4); unit('q', 'length', 96 / 101.6);
  unit('in', 'length', 96); unit('pt', 'length', 96 / 72); unit('pc', 'length', 16);
  unit('deg', 'angle', 1); unit('grad', 'angle', 0.9); unit('rad', 'angle', 180 / PI); unit('turn', 'angle', 360);
  unit('s', 'time', 1); unit('ms', 'time', 1 / 1000); unit('hz', 'frequency', 1); unit('khz', 'frequency', 1000);
  unit('dppx', 'resolution', 1); unit('x', 'resolution', 1); unit('dpi', 'resolution', 1 / 96); unit('dpcm', 'resolution', 2.54 / 96);
  unit('fr', 'flex', 1);
  const CANONICAL = { __proto__: null, length: 'px', angle: 'deg', time: 's', frequency: 'hz', resolution: 'dppx' };
  const unitNamed = text => {
    const u = lower(text);
    return u === '%' ? 'percent' : UNITS[u] ? u : null;
  };
  const suffix = u => (u === 'number' ? '' : u === 'percent' ? '%' : u);

  // ---- tipos numericos ----

  // Exponentes de cada magnitud y, en `hint`, a cual se refiere el porcentaje.
  const BASES = setProto(['length', 'angle', 'time', 'frequency', 'resolution', 'flex', 'percent'], null);
  const PERCENT = 6;
  const zeroType = () => ({ __proto__: null, 0: 0, 1: 0, 2: 0, 3: 0, 4: 0, 5: 0, 6: 0, hint: -1 });
  const copyType = t => { const c = zeroType(); for (let i = 0; i < 7; i++) c[i] = t[i]; c.hint = t.hint; return c; };
  const unitType = u => {
    const t = zeroType(), base = UNITS[u].base;
    for (let i = 0; i < 7; i++) if (BASES[i] === base) t[i] = 1;
    return t;
  };
  const hintTo = (t, h) => { t[h] += t[PERCENT]; t[PERCENT] = 0; t.hint = h; };
  const sameExponents = (a, b) => { for (let i = 0; i < 7; i++) if (a[i] !== b[i]) return false; return true; };
  const otherThanPercent = t => { for (let i = 0; i < PERCENT; i++) if (t[i] !== 0) return true; return false; };
  const hinted = (a, b) => {
    if (a.hint >= 0 && b.hint >= 0 && a.hint !== b.hint) return false;
    if (a.hint >= 0) hintTo(b, a.hint);
    else if (b.hint >= 0) hintTo(a, b.hint);
    return true;
  };
  const addTypes = (x, y) => {
    const a = copyType(x), b = copyType(y);
    if (!hinted(a, b)) return null;
    if (sameExponents(a, b)) return a;
    if ((a[PERCENT] !== 0 || b[PERCENT] !== 0) && (otherThanPercent(a) || otherThanPercent(b))) {
      for (let h = 0; h < PERCENT; h++) {
        const c = copyType(a), d = copyType(b);
        hintTo(c, h); hintTo(d, h);
        if (sameExponents(c, d)) return c;
      }
    }
    return null;
  };
  const mulTypes = (x, y) => {
    const a = copyType(x), b = copyType(y);
    if (!hinted(a, b)) return null;
    for (let i = 0; i < 7; i++) a[i] += b[i];
    return a;
  };
  const invertType = t => { const c = copyType(t); for (let i = 0; i < 7; i++) c[i] = -c[i]; return c; };
  const typeOf = v => { const s = stateOf(v); return s.is & UNIT ? unitType(s.u) : s.t; };
  const foldTypes = (items, step) => {
    let t = typeOf(items[0]);
    for (let i = 1; i < items.length && t !== null; i++) t = step(t, typeOf(items[i]));
    return t;
  };

  // ---- valores numericos ----

  const mkUnit = (v, u) => bare(CSSUnitValue, { is: SV | NUM | UNIT, v, u });
  const mathClass = op => (op === 'sum' ? CSSMathSum : op === 'product' ? CSSMathProduct : op === 'negate' ? CSSMathNegate : op === 'invert' ? CSSMathInvert : op === 'min' ? CSSMathMin : op === 'max' ? CSSMathMax : CSSMathClamp);
  const mathState = (op, items, t) => ({ is: SV | NUM | MATH, op, items, t, array: null });
  const mkMath = (op, items, t) => bare(mathClass(op), mathState(op, items, t));
  const list = args => { const l = nil(); for (let i = 0; i < args.length; i++) push(l, args[i]); return l; };
  // Un `CSSNumberish`: un numero suelto es una unidad `number`.
  const numberish = (v, prefix) => (is(v, NUM) ? v : mkUnit(dbl(v, prefix), 'number'));
  const numberishes = (args, prefix) => { const l = nil(); for (let i = 0; i < args.length; i++) push(l, numberish(args[i], prefix)); return l; };
  const sameUnits = items => {
    const first = stateOf(items[0]);
    if (!(first.is & UNIT)) return null;
    for (let i = 1; i < items.length; i++) { const s = stateOf(items[i]); if (!(s.is & UNIT) || s.u !== first.u) return null; }
    return first.u;
  };
  // Los operandos de `this`: los suyos si ya es la misma operacion.
  const operands = (o, op) => {
    const s = stateOf(o);
    if (s.op !== op) return list([o]);
    const l = nil();
    for (let i = 0; i < s.items.length; i++) push(l, s.items[i]);
    return l;
  };
  const sumOf = (items, fail) => {
    const u = sameUnits(items);
    if (u !== null) {
      let v = 0;
      for (let i = 0; i < items.length; i++) v += stateOf(items[i]).v;
      return mkUnit(v, u);
    }
    const t = foldTypes(items, addTypes);
    if (t === null) throw fail();
    return mkMath('sum', items, t);
  };
  const productOf = (items, fail) => {
    let v = 1, u = 'number', plain = true;
    for (let i = 0; i < items.length && plain; i++) {
      const s = stateOf(items[i]);
      if (!(s.is & UNIT) || (s.u !== 'number' && u !== 'number')) plain = false;
      else { v *= s.v; if (s.u !== 'number') u = s.u; }
    }
    if (plain) return mkUnit(v, u);
    const t = foldTypes(items, mulTypes);
    if (t === null) throw fail();
    return mkMath('product', items, t);
  };
  const negate = o => {
    const s = stateOf(o);
    if (s.op === 'negate') return s.items[0];
    return s.is & UNIT ? mkUnit(-s.v, s.u) : mkMath('negate', list([o]), s.t);
  };
  const invert = (o, zero) => {
    const s = stateOf(o);
    if (s.op === 'invert') return s.items[0];
    if (s.is & UNIT && s.u === 'number') {
      if (s.v === 0) throw zero();
      return mkUnit(1 / s.v, 'number');
    }
    return mkMath('invert', list([o]), invertType(typeOf(o)));
  };
  const extremeOf = (op, items, fail) => {
    const u = sameUnits(items);
    if (u !== null) {
      let v = stateOf(items[0]).v;
      for (let i = 1; i < items.length; i++) {
        const w = stateOf(items[i]).v;
        if (op === 'min' ? w < v : w > v) v = w;
      }
      return mkUnit(v, u);
    }
    const t = foldTypes(items, addTypes);
    if (t === null) throw fail();
    return mkMath(op, items, t);
  };
  const sameValue = (a, b, work) => {
    spend(work, 16);
    const s = stateOf(a), o = stateOf(b);
    if (s.is & UNIT) return (o.is & UNIT) !== 0 && s.u === o.u && s.v === o.v;
    if (s.op !== o.op || s.items.length !== o.items.length) return false;
    for (let i = 0; i < s.items.length; i++) if (!sameValue(s.items[i], o.items[i], work)) return false;
    return true;
  };

  // Serializa un valor numerico: `nested` si va dentro de otra expresion y `plain` si no necesita
  // parentesis (argumentos de `min()`, `max()` y `clamp()`).
  const written = (o, nested, plain, work) => {
    spend(work, 16);
    const s = stateOf(o);
    if (s.is & UNIT) return N.number(s.v) + suffix(s.u);
    const op = s.op, items = s.items;
    if (op === 'min' || op === 'max' || op === 'clamp') {
      let out = op + '(';
      for (let i = 0; i < items.length; i++) out += (i ? ', ' : '') + written(items[i], true, true, work);
      return out + ')';
    }
    let out = plain ? '' : nested ? '(' : 'calc(';
    if (op === 'negate') out += '-' + written(items[0], true, false, work);
    else if (op === 'invert') out += '1 / ' + written(items[0], true, false, work);
    else {
      const sum = op === 'sum';
      out += written(items[0], true, false, work);
      for (let i = 1; i < items.length; i++) {
        const c = stateOf(items[i]);
        if (c.op === (sum ? 'negate' : 'invert')) out += (sum ? ' - ' : ' / ') + written(c.items[0], true, false, work);
        else out += (sum ? ' + ' : ' * ') + written(items[i], true, false, work);
      }
    }
    return plain ? out : out + ')';
  };

  // La forma de suma de productos (`to`, `toSum`, matrices): terminos `{v, units}` en unidades
  // canonicas, o `null` si no tiene esa forma.
  const MAX_TERMS = 1000;
  const sameTerm = (a, b) => {
    const x = rKeys(a), y = rKeys(b);
    if (x.length !== y.length) return false;
    for (let i = 0; i < x.length; i++) if (a[x[i]] !== b[x[i]]) return false;
    return true;
  };
  const addTerm = (terms, v, units, work) => {
    spend(work, 1 + terms.length);
    for (let i = 0; i < terms.length; i++) if (sameTerm(terms[i].units, units)) { terms[i].v += v; return; }
    push(terms, { __proto__: null, v, units });
  };
  const terms = (o, work) => {
    spend(work, 16);
    const s = stateOf(o), out = nil();
    if (s.is & UNIT) {
      const def = UNITS[s.u], units = create(null);
      let v = s.v, name = s.u;
      if (def.factor !== 0 && CANONICAL[def.base] !== undefined) { v *= def.factor; name = CANONICAL[def.base]; }
      if (name !== 'number') units[name] = 1;
      push(out, { __proto__: null, v, units });
      return out;
    }
    const op = s.op, items = s.items;
    if (op === 'sum') {
      for (let i = 0; i < items.length; i++) {
        const part = terms(items[i], work);
        if (part === null) return null;
        for (let j = 0; j < part.length; j++) addTerm(out, part[j].v, part[j].units, work);
        if (out.length > MAX_TERMS) return null;
      }
      return out;
    }
    if (op === 'product') {
      let acc = nil();
      push(acc, { __proto__: null, v: 1, units: create(null) });
      for (let i = 0; i < items.length; i++) {
        const part = terms(items[i], work);
        if (part === null || acc.length * part.length > MAX_TERMS) return null;
        const next = nil();
        for (let a = 0; a < acc.length; a++) {
          for (let b = 0; b < part.length; b++) {
            const units = create(null), x = acc[a].units, y = part[b].units;
            const xk = rKeys(x), yk = rKeys(y);
            for (let k = 0; k < xk.length; k++) units[xk[k]] = x[xk[k]];
            for (let k = 0; k < yk.length; k++) {
              const e = (units[yk[k]] || 0) + y[yk[k]];
              if (e === 0) delete units[yk[k]];
              else units[yk[k]] = e;
            }
            addTerm(next, acc[a].v * part[b].v, units, work);
          }
        }
        acc = next;
      }
      return acc;
    }
    if (op === 'negate') {
      const part = terms(items[0], work);
      if (part === null) return null;
      for (let i = 0; i < part.length; i++) part[i].v = -part[i].v;
      return part;
    }
    if (op === 'invert') {
      const part = terms(items[0], work);
      if (part === null || part.length !== 1) return null;
      const units = create(null), keys = rKeys(part[0].units);
      for (let i = 0; i < keys.length; i++) units[keys[i]] = -part[0].units[keys[i]];
      push(out, { __proto__: null, v: 1 / part[0].v, units });
      return out;
    }
    // `min`, `max` y `clamp`: cada operando, un solo termino de las mismas unidades.
    const values = nil();
    for (let i = 0; i < items.length; i++) {
      const part = terms(items[i], work);
      if (part === null || part.length !== 1 || (i > 0 && !sameTerm(part[0].units, values[0].units))) return null;
      push(values, part[0]);
    }
    let pick = values[0];
    if (op === 'clamp') {
      // Por indice: desestructurar usaria el iterador, que la pagina puede cambiar.
      const low = values[0], mid = values[1], high = values[2];
      pick = mid.v > high.v ? high : mid;
      if (pick.v < low.v) pick = low;
    } else {
      for (let i = 1; i < values.length; i++) if (op === 'min' ? values[i].v < pick.v : values[i].v > pick.v) pick = values[i];
    }
    push(out, pick);
    return out;
  };
  // La unidad de un termino (`number` si no tiene), o `null` si no es una sola con exponente 1.
  const termUnit = term => {
    const keys = rKeys(term.units);
    return keys.length === 0 ? 'number' : keys.length === 1 && term.units[keys[0]] === 1 ? keys[0] : null;
  };
  // `term`, en la unidad `u`, o `null`.
  const inUnit = (term, u) => {
    const from = termUnit(term), def = UNITS[u];
    if (from === null) return null;
    if (def.factor !== 0 && CANONICAL[def.base] === from) return term.v / def.factor;
    return from === u ? term.v : null;
  };

  // ---- analisis de un valor numerico ----

  const MATH_NAMES = { __proto__: null, calc: 1, min: 1, max: 1, clamp: 1 };
  const trimmed = nodes => {
    let a = 0, b = nodes.length;
    while (a < b && nodes[a][0] === 8) a++;
    while (b > a && nodes[b - 1][0] === 8) b--;
    const out = nil();
    for (let i = a; i < b; i++) push(out, nodes[i]);
    return out;
  };
  const commaLists = nodes => {
    const out = nil();
    let part = nil();
    for (let i = 0; i < nodes.length; i++) {
      if (nodes[i][0] === 6) { push(out, trimmed(part)); part = nil(); }
      else push(part, nodes[i]);
    }
    push(out, trimmed(part));
    return out;
  };
  // Un numero, porcentaje o dimension, o `null`.
  const literal = n => {
    if (n[0] === 1) return mkUnit(n[1], 'number');
    if (n[0] === 2) return mkUnit(n[1], 'percent');
    if (n[0] === 3) {
      const u = UNITS[n[2]];
      return u && n[2] !== 'number' && n[2] !== 'percent' ? mkUnit(n[1], n[2]) : null;
    }
    return null;
  };
  // Un operando: literal, funcion matematica o parentesis.
  const operand = (n, depth) => {
    if (depth > 32) return null;
    if (n[0] === 5) return expression(n[1], depth + 1);
    if (n[0] !== 4) return literal(n);
    const name = n[1];
    if (!MATH_NAMES[name]) return null;
    const args = commaLists(n[2]);
    if (name === 'calc') {
      if (args.length !== 1) return null;
      const e = expression(args[0], depth + 1);
      if (e === null) return null;
      const op = stateOf(e).op;
      return op === 'sum' || op === 'product' ? e : mkMath('sum', list([e]), typeOf(e));
    }
    const items = nil();
    for (let i = 0; i < args.length; i++) {
      const e = expression(args[i], depth + 1);
      if (e === null) return null;
      push(items, e);
    }
    if (name === 'clamp' && items.length !== 3) return null;
    const t = foldTypes(items, addTypes);
    return t === null ? null : mkMath(name, items, t);
  };
  // Una suma de productos, ya simplificada: los literales de la misma unidad se juntan.
  const expression = (all, depth) => {
    const nodes = trimmed(all);
    let i = 0;
    const skip = () => { while (i < nodes.length && nodes[i][0] === 8) i++; };
    const delim = set => i < nodes.length && nodes[i][0] === 7 && (nodes[i][1] === set[0] || nodes[i][1] === set[1]);
    const product = () => {
      if (i >= nodes.length) return null;
      let value = operand(nodes[i++], depth);
      if (value === null) return null;
      for (;;) {
        const back = i;
        skip();
        if (!delim('*/')) { i = back; return value; }
        const division = nodes[i++][1] === '/';
        skip();
        if (i >= nodes.length) return null;
        let next = operand(nodes[i++], depth);
        if (next === null) return null;
        const a = stateOf(value), b = stateOf(next);
        if (division) {
          if (b.is & UNIT && b.u === 'number') next = mkUnit(1 / b.v, 'number');
          else next = mkMath('invert', list([next]), invertType(typeOf(next)));
        }
        const n = stateOf(next);
        if (a.is & UNIT && n.is & UNIT && (a.u === 'number' || n.u === 'number')) value = mkUnit(a.v * n.v, a.u === 'number' ? n.u : a.u);
        else {
          const items = operands(value, 'product');
          push(items, next);
          const t = foldTypes(items, mulTypes);
          if (t === null) return null;
          value = mkMath('product', items, t);
        }
      }
    };
    const parts = nil();
    let added = false;
    const first = product();
    if (first === null) return null;
    const take = (value, minus) => {
      const s = stateOf(value);
      if (s.op === 'sum') { for (let k = 0; k < s.items.length; k++) take(s.items[k], minus); return; }
      if (s.op === 'negate') { take(s.items[0], !minus); return; }
      if (s.is & UNIT) {
        for (let k = 0; k < parts.length; k++) {
          const p = parts[k], o = stateOf(p.value);
          if (o.is & UNIT && o.u === s.u) {
            p.value = mkUnit((p.minus ? -o.v : o.v) + (minus ? -s.v : s.v), s.u);
            p.minus = false;
            return;
          }
        }
      }
      push(parts, { __proto__: null, value, minus });
    };
    let single = first;
    take(first, false);
    for (;;) {
      const before = i;
      skip();
      if (i >= nodes.length) break;
      // `+` y `-` piden espacio a los dos lados.
      if (before === i || !delim('+-')) return null;
      const minus = nodes[i++][1] === '-';
      const gap = i;
      skip();
      if (gap === i) return null;
      const next = product();
      if (next === null) return null;
      added = true;
      take(next, minus);
    }
    if (!added) return single;
    const items = nil();
    for (let k = 0; k < parts.length; k++) {
      const p = parts[k];
      push(items, p.minus ? negate(p.value) : p.value);
    }
    single = null;
    const t = foldTypes(items, addTypes);
    return t === null ? null : mkMath('sum', items, t);
  };

  // ---- interfaces de valores ----

  const textOf = o => {
    const s = stateOf(o), work = budget();
    if (s.is & NUM) return written(o, false, false, work);
    if (s.is & KW) return N.ident(s.word);
    if (s.is & UNP) return unparsedText(s, 0, work);
    if (s.is & TV) {
      let out = '';
      for (let i = 0; i < s.items.length; i++) out += (i ? ' ' : '') + componentText(s.items[i], work);
      return out;
    }
    if (s.is & POS) return written(s.x, false, false, work) + ' ' + written(s.y, false, false, work);
    return s.text;
  };

  class CSSStyleValue {
    constructor() { abstract(new.target, CSSStyleValue); }
    toString() { need(this, SV); return textOf(this); }
    static parse(property, cssText) {
      inRequired(arguments.length, 2, 'parse', 'CSSStyleValue');
      return parsed('parse', property, cssText)[0];
    }
    static parseAll(property, cssText) {
      inRequired(arguments.length, 2, 'parseAll', 'CSSStyleValue');
      return parsed('parseAll', property, cssText);
    }
  }

  const NUMERIC = "Failed to execute '";
  const onNumeric = what => NUMERIC + what + "' on 'CSSNumericValue': ";
  const incompatible = what => () => new TE(onNumeric(what) + 'Incompatible types');

  class CSSNumericValue extends CSSStyleValue {
    constructor() { super(); abstract(new.target, CSSNumericValue); }
    add(...values) {
      need(this, NUM);
      const items = operands(this, 'sum'), more = numberishes(values, onNumeric('add'));
      for (let i = 0; i < more.length; i++) push(items, more[i]);
      return sumOf(items, incompatible('add'));
    }
    sub(...values) {
      need(this, NUM);
      const items = operands(this, 'sum'), more = numberishes(values, onNumeric('sub'));
      for (let i = 0; i < more.length; i++) push(items, negate(more[i]));
      return sumOf(items, incompatible('sub'));
    }
    mul(...values) {
      need(this, NUM);
      const items = operands(this, 'product'), more = numberishes(values, onNumeric('mul'));
      for (let i = 0; i < more.length; i++) push(items, more[i]);
      return productOf(items, incompatible('mul'));
    }
    div(...values) {
      need(this, NUM);
      const items = operands(this, 'product'), more = numberishes(values, onNumeric('div'));
      for (let i = 0; i < more.length; i++) push(items, invert(more[i], () => new RE(onNumeric('div') + "Can't divide-by-zero")));
      return productOf(items, incompatible('div'));
    }
    min(...values) {
      need(this, NUM);
      const items = operands(this, 'min'), more = numberishes(values, onNumeric('min'));
      for (let i = 0; i < more.length; i++) push(items, more[i]);
      return extremeOf('min', items, incompatible('min'));
    }
    max(...values) {
      need(this, NUM);
      const items = operands(this, 'max'), more = numberishes(values, onNumeric('max'));
      for (let i = 0; i < more.length; i++) push(items, more[i]);
      return extremeOf('max', items, incompatible('max'));
    }
    equals(...values) {
      need(this, NUM);
      const others = numberishes(values, onNumeric('equals')), work = budget();
      for (let i = 0; i < others.length; i++) if (!sameValue(this, others[i], work)) return false;
      return true;
    }
    to(unit) {
      need(this, NUM);
      inRequired(arguments.length, 1, 'to', 'CSSNumericValue');
      const u = unitNamed('' + unit);
      if (u === null) throw domSyntax(onNumeric('to') + 'Invalid unit for conversion');
      const sum = terms(this, budget());
      const v = sum !== null && sum.length === 1 ? inUnit(sum[0], u) : null;
      if (v === null) throw new TE(onNumeric('to') + 'Cannot convert to ' + u);
      return mkUnit(v, u);
    }
    toSum(...units) {
      need(this, NUM);
      const wanted = nil();
      for (let i = 0; i < units.length; i++) {
        const u = unitNamed('' + units[i]);
        if (u === null) throw domSyntax(onNumeric('toSum') + 'Invalid unit for conversion');
        push(wanted, u);
      }
      const sum = terms(this, budget());
      const invalid = () => new TE(onNumeric('toSum') + 'Invalid value for conversion');
      if (sum === null) throw invalid();
      for (let i = 0; i < sum.length; i++) if (termUnit(sum[i]) === null) throw invalid();
      const items = nil();
      if (wanted.length === 0) {
        // Ordenados por unidad.
        for (let i = 0; i < sum.length; i++) {
          const u = termUnit(sum[i]), value = mkUnit(sum[i].v, u);
          let at = items.length;
          while (at > 0 && stateOf(items[at - 1]).u > u) { items[at] = items[at - 1]; at--; }
          items[at] = value;
        }
      } else {
        const used = create(null);
        for (let w = 0; w < wanted.length; w++) {
          let total = 0;
          for (let i = 0; i < sum.length; i++) {
            const v = used[i] ? null : inUnit(sum[i], wanted[w]);
            if (v !== null) { total += v; used[i] = true; }
          }
          push(items, mkUnit(total, wanted[w]));
        }
        for (let i = 0; i < sum.length; i++) {
          if (!used[i]) throw new TE(onNumeric('toSum') + 'There were leftover terms that were not converted');
        }
      }
      const t = foldTypes(items, addTypes);
      if (t === null) throw invalid();
      return mkMath('sum', items, t);
    }
    type() {
      need(this, NUM);
      const t = typeOf(this), out = {};
      const put = (k, v) => dp(out, k, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true });
      if (t[1]) put('angle', t[1]);
      if (t[5]) put('flex', t[5]);
      if (t[3]) put('frequency', t[3]);
      if (t[0]) put('length', t[0]);
      if (t[6]) put('percent', t[6]);
      if (t.hint >= 0) put('percentHint', BASES[t.hint]);
      if (t[4]) put('resolution', t[4]);
      if (t[2]) put('time', t[2]);
      return out;
    }
    static parse(cssText) {
      inRequired(arguments.length, 1, 'parse', 'CSSNumericValue');
      const nodes = N.tree('' + cssText);
      const parts = nodes === null ? null : trimmed(nodes);
      const value = parts !== null && parts.length === 1 && parts[0][0] !== 5 ? operand(parts[0], 0) : null;
      if (value === null) throw domSyntax(onNumeric('parse') + 'Invalid math expression');
      return value;
    }
  }

  class CSSUnitValue extends CSSNumericValue {
    constructor(value, unit) {
      super();
      asRequired(arguments.length, 2, 'CSSUnitValue');
      const v = dbl(value, "Failed to construct 'CSSUnitValue': ");
      const u = unitNamed('' + unit);
      if (u === null) throw unmade('CSSUnitValue', 'Invalid unit: ' + unit);
      make(this, { is: SV | NUM | UNIT, v, u });
    }
    get value() { return need(this, UNIT).v; }
    set value(v) {
      const s = need(this, UNIT);
      s.v = dbl(v, "Failed to set the 'value' property on 'CSSUnitValue': ");
    }
    get unit() { return need(this, UNIT).u; }
  }

  // Un `values` de solo lectura con indices, como el de Chrome.
  const numericArray = items => {
    const a = bare(CSSNumericArray, { is: ARR, items });
    for (let i = 0; i < items.length; i++) dp(a, i, { __proto__: null, value: items[i], enumerable: true, configurable: true });
    return a;
  };
  class CSSNumericArray {
    constructor() { abstract(new.target, CSSNumericArray); }
    get length() { return need(this, ARR).items.length; }
  }

  const mathArgs = (args, name) => {
    const items = numberishes(args, "Failed to construct '" + name + "': ");
    if (items.length === 0) throw domSyntax("Failed to construct '" + name + "': Arguments can't be empty");
    return items;
  };
  const mathNew = (o, op, items, name, step) => {
    const t = foldTypes(items, step);
    if (t === null) throw unmade(name, 'Incompatible types');
    make(o, mathState(op, items, t));
  };
  const valuesOf = o => {
    const s = need(o, MATH);
    if (s.array === null) s.array = numericArray(s.items);
    return s.array;
  };
  class CSSMathValue extends CSSNumericValue {
    constructor() { super(); abstract(new.target, CSSMathValue); }
    get operator() { return need(this, MATH).op; }
  }
  class CSSMathSum extends CSSMathValue {
    constructor(...args) { super(); mathNew(this, 'sum', mathArgs(args, 'CSSMathSum'), 'CSSMathSum', addTypes); }
    get values() { return valuesOf(this); }
  }
  class CSSMathProduct extends CSSMathValue {
    constructor(...args) { super(); mathNew(this, 'product', mathArgs(args, 'CSSMathProduct'), 'CSSMathProduct', mulTypes); }
    get values() { return valuesOf(this); }
  }
  class CSSMathMin extends CSSMathValue {
    constructor(...args) { super(); mathNew(this, 'min', mathArgs(args, 'CSSMathMin'), 'CSSMathMin', addTypes); }
    get values() { return valuesOf(this); }
  }
  class CSSMathMax extends CSSMathValue {
    constructor(...args) { super(); mathNew(this, 'max', mathArgs(args, 'CSSMathMax'), 'CSSMathMax', addTypes); }
    get values() { return valuesOf(this); }
  }
  class CSSMathNegate extends CSSMathValue {
    constructor(value) {
      super();
      asRequired(arguments.length, 1, 'CSSMathNegate');
      const items = list([numberish(value, "Failed to construct 'CSSMathNegate': ")]);
      make(this, mathState('negate', items, typeOf(items[0])));
    }
    get value() { const s = need(this, MATH); return s.items[0]; }
  }
  class CSSMathInvert extends CSSMathValue {
    constructor(value) {
      super();
      asRequired(arguments.length, 1, 'CSSMathInvert');
      const items = list([numberish(value, "Failed to construct 'CSSMathInvert': ")]);
      make(this, mathState('invert', items, invertType(typeOf(items[0]))));
    }
    get value() { const s = need(this, MATH); return s.items[0]; }
  }
  class CSSMathClamp extends CSSMathValue {
    constructor(lower, value, upper) {
      super();
      asRequired(arguments.length, 3, 'CSSMathClamp');
      mathNew(this, 'clamp', numberishes([lower, value, upper], "Failed to construct 'CSSMathClamp': "), 'CSSMathClamp', addTypes);
    }
    get lower() { return need(this, MATH).items[0]; }
    get value() { return need(this, MATH).items[1]; }
    get upper() { return need(this, MATH).items[2]; }
  }

  // ---- palabras clave, sin interpretar, imagenes y posiciones ----

  const mkKeyword = word => bare(CSSKeywordValue, { is: SV | KW, word });
  const keywordWord = (v, prefix) => {
    const word = '' + v;
    if (word === '') throw new TE(prefix + 'CSSKeywordValue does not support empty strings');
    return word;
  };
  class CSSKeywordValue extends CSSStyleValue {
    constructor(value) {
      super();
      asRequired(arguments.length, 1, 'CSSKeywordValue');
      make(this, { is: SV | KW, word: keywordWord(value, "Failed to construct 'CSSKeywordValue': ") });
    }
    get value() { return need(this, KW).word; }
    set value(v) {
      const s = need(this, KW);
      s.word = keywordWord(v, "Failed to set the 'value' property on 'CSSKeywordValue': ");
    }
  }

  // Un indice de array, o -1.
  const indexOf = key => {
    if (typeof key !== 'string' || key === '' || key.length > 9 || (key.length > 1 && key[0] === '0')) return -1;
    for (let i = 0; i < key.length; i++) if (key[i] < '0' || key[i] > '9') return -1;
    return Num(key);
  };
  // Un objeto con indices que se pueden escribir (hasta uno mas alla del final). Guarda el estado
  // el objeto y tambien su envoltura.
  const indexed = (target, state, name, accept) => {
    make(target, state);
    const put = (i, v) => {
      const n = state.items.length;
      const prefix = 'Failed to set an indexed property [' + i + "] on '" + name + "': ";
      if (i > n) throw new RE(prefix + 'The index provided (' + i + ') is outside the range [0, ' + n + '].');
      state.items[i] = accept(v, prefix);
    };
    const handler = {
      __proto__: null,
      get(t, k, r) { const i = indexOf(k); return i < 0 ? rGet(t, k, r) : i < state.items.length ? state.items[i] : undefined; },
      set(t, k, v, r) { const i = indexOf(k); if (i < 0) return rSet(t, k, v, r); put(i, v); return true; },
      has(t, k) { const i = indexOf(k); return i < 0 ? rHas(t, k) : i < state.items.length; },
      ownKeys(t) {
        const keys = [];
        for (let i = 0; i < state.items.length; i++) own(keys, '' + i);
        const rest = rKeys(t);
        for (let i = 0; i < rest.length; i++) own(keys, rest[i]);
        return keys;
      },
      // Los descriptores, sin prototipo: el motor los lee como objetos y la pagina puede haber
      // puesto `get` o `set` en `Object.prototype`.
      getOwnPropertyDescriptor(t, k) {
        const i = indexOf(k);
        if (i < 0) { const d = rDesc(t, k); return d === undefined ? d : setProto(d, null); }
        return i < state.items.length ? { __proto__: null, value: state.items[i], writable: true, enumerable: true, configurable: true } : undefined;
      },
      defineProperty(t, k, d) { return indexOf(k) < 0 && rDefine(t, k, setProto(d, null)); },
      deleteProperty(t, k) { const i = indexOf(k); return i < 0 ? delete t[k] : i >= state.items.length; }
    };
    const proxy = new ProxyC(target, handler);
    new Slot(proxy, state);
    return proxy;
  };

  const MAX_NESTING = 64;
  const nameChar = c => (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c === '-' || c === '_' || c === '\\' || c >= '\x80';
  const unparsedText = (s, depth, work) => {
    if (depth > MAX_NESTING) throw new RE('Maximum call stack size exceeded');
    let out = '';
    for (let i = 0; i < s.items.length; i++) {
      const item = s.items[i];
      let piece = item;
      if (typeof item !== 'string') {
        const v = stateOf(item);
        piece = 'var(' + v.variable + (v.fallback === null ? '' : ',' + unparsedText(stateOf(v.fallback), depth + 1, work)) + ')';
      }
      spend(work, 16 + piece.length);
      // Lo que al juntarse se leeria como una sola pieza se separa con un comentario.
      if (out !== '' && piece !== '' && nameChar(out[out.length - 1]) && (nameChar(piece[0]) || piece[0] === '(')) out += '/**/';
      out += piece;
    }
    return out;
  };
  const member = v => (is(v, VREF) ? v : '' + v);
  const mkUnparsed = items => indexed(create(CSSUnparsedValue.prototype), { is: SV | UNP, items }, 'CSSUnparsedValue', member);
  class CSSUnparsedValue extends CSSStyleValue {
    constructor(members) {
      super();
      asRequired(arguments.length, 1, 'CSSUnparsedValue');
      const items = nil();
      for (const m of members) push(items, member(m));
      return indexed(this, { is: SV | UNP, items }, 'CSSUnparsedValue', member);
    }
    get length() { return need(this, UNP).items.length; }
  }
  const variableName = (v, prefix) => {
    const name = '' + v;
    if (name.length < 3 || name[0] !== '-' || name[1] !== '-') throw new TE(prefix + 'Invalid custom property name');
    return name;
  };
  const fallbackValue = (v, prefix) => {
    if (v === null || v === undefined) return null;
    if (!is(v, UNP)) throw new TE(prefix + "Failed to convert value to 'CSSUnparsedValue'.");
    return v;
  };
  class CSSVariableReferenceValue {
    constructor(variable, fallback = null) {
      asRequired(arguments.length, 1, 'CSSVariableReferenceValue');
      const prefix = "Failed to construct 'CSSVariableReferenceValue': ";
      make(this, { is: VREF, variable: variableName(variable, prefix), fallback: fallbackValue(fallback, prefix) });
    }
    get variable() { return need(this, VREF).variable; }
    set variable(v) { const s = need(this, VREF); s.variable = variableName(v, "Failed to set the 'variable' property on 'CSSVariableReferenceValue': "); }
    get fallback() { return need(this, VREF).fallback; }
  }
  const unparsedFrom = segments => {
    const items = nil();
    for (let i = 0; i < segments.length; i++) {
      const piece = segments[i];
      if (typeof piece === 'string') push(items, piece);
      else push(items, bare(CSSVariableReferenceValue, { is: VREF, variable: piece[0], fallback: piece[1] === null ? null : unparsedFrom(piece[1]) }));
    }
    return mkUnparsed(items);
  };

  class CSSImageValue extends CSSStyleValue {
    constructor() { super(); abstract(new.target, CSSImageValue); }
  }
  const mkImage = text => bare(CSSImageValue, { is: SV | IMG, text });
  const mkGeneric = text => bare(CSSStyleValue, { is: SV, text });

  const isLengthPercent = v => {
    const t = typeOf(v);
    let other = false;
    for (let i = 1; i < PERCENT; i++) other = other || t[i] !== 0;
    return !other && t[0] + t[6] === 1;
  };
  const numericArg = (v, n, name) => {
    if (!is(v, NUM)) throw unmade(name, 'parameter ' + n + " is not of type 'CSSNumericValue'.");
    return v;
  };
  const positionPart = (v, prefix) => {
    if (!isLengthPercent(v)) throw new TE(prefix + 'Must pass length or percentage to CSSPositionValue');
    return v;
  };
  class CSSPositionValue extends CSSStyleValue {
    constructor(x, y) {
      super();
      asRequired(arguments.length, 2, 'CSSPositionValue');
      const prefix = "Failed to construct 'CSSPositionValue': ";
      make(this, { is: SV | POS, x: positionPart(numericArg(x, 1, 'CSSPositionValue'), prefix), y: positionPart(numericArg(y, 2, 'CSSPositionValue'), prefix) });
    }
    get x() { return need(this, POS).x; }
    set x(v) { const s = need(this, POS); s.x = positionPart(v, "Failed to set the 'x' property on 'CSSPositionValue': "); }
    get y() { return need(this, POS).y; }
    set y(v) { const s = need(this, POS); s.y = positionPart(v, "Failed to set the 'y' property on 'CSSPositionValue': "); }
  }

  // ---- transformaciones ----

  const WRONG_PX = 'Cannot create matrix if units are not compatible with px';
  // El valor en la unidad canonica de `base`, o `null`.
  const absolute = (v, base) => {
    const sum = terms(v, budget());
    return sum !== null && sum.length === 1 ? inUnit(sum[0], base === 'number' ? 'number' : CANONICAL[base]) : null;
  };
  const pixels = v => {
    const n = absolute(v, 'length');
    if (n === null) throw failed('toMatrix', 'CSSTransformComponent', WRONG_PX);
    return n;
  };
  const scalar = v => {
    const n = absolute(v, 'number');
    if (n === null) throw failed('toMatrix', 'CSSTransformComponent', WRONG_PX);
    return n;
  };
  const radians = v => {
    const n = absolute(v, 'angle');
    if (n === null) throw failed('toMatrix', 'CSSTransformComponent', WRONG_PX);
    return n * PI / 180;
  };
  // Matrices de 4x4 por columnas (`m11`, `m12`...).
  const identity = () => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  const times = (a, b) => {
    const o = identity();
    for (let r = 0; r < 4; r++) {
      for (let c = 0; c < 4; c++) {
        let s = 0;
        for (let k = 0; k < 4; k++) s += b[r * 4 + k] * a[k * 4 + c];
        o[r * 4 + c] = s;
      }
    }
    return o;
  };
  const matrixOf = s => {
    const m = identity(), a = s.args;
    switch (s.kind) {
      case 'translate': m[12] = pixels(a[0]); m[13] = pixels(a[1]); if (!s.flat) m[14] = pixels(a[2]); break;
      case 'scale': m[0] = scalar(a[0]); m[5] = scalar(a[1]); if (!s.flat) m[10] = scalar(a[2]); break;
      case 'skew': m[4] = tan(radians(a[0])); m[1] = tan(radians(a[1])); break;
      case 'skewX': m[4] = tan(radians(a[0])); break;
      case 'skewY': m[1] = tan(radians(a[0])); break;
      case 'rotate': {
        let x = scalar(a[0]), y = scalar(a[1]), z = scalar(a[2]);
        if (s.flat) { x = 0; y = 0; z = 1; }
        const length = sqrt(x * x + y * y + z * z), half = radians(a[3]) / 2;
        if (length === 0) break;
        x /= length; y /= length; z /= length;
        const sc = sin(half) * cos(half), sq = sin(half) * sin(half);
        m[0] = 1 - 2 * (y * y + z * z) * sq; m[1] = 2 * (x * y * sq + z * sc); m[2] = 2 * (x * z * sq - y * sc);
        m[4] = 2 * (x * y * sq - z * sc); m[5] = 1 - 2 * (x * x + z * z) * sq; m[6] = 2 * (y * z * sq + x * sc);
        m[8] = 2 * (x * z * sq + y * sc); m[9] = 2 * (y * z * sq - x * sc); m[10] = 1 - 2 * (x * x + y * y) * sq;
        break;
      }
      case 'perspective': {
        if (is(a[0], KW)) break;
        const d = pixels(a[0]);
        m[11] = -1 / (d < 1 ? 1 : d);
        break;
      }
      default: {
        const r = matrixRead(a[0]);
        if (r.length === 17) for (let i = 0; i < 16; i++) m[i] = r[i + 1];
        else { m[0] = r[1]; m[1] = r[2]; m[4] = r[3]; m[5] = r[4]; m[12] = r[5]; m[13] = r[6]; }
      }
    }
    return m;
  };
  // Sin su propio `@@iterator`, `DOMMatrix` lee la lista por indice.
  const byIndex = list => dp(list, iterKey, { __proto__: null, value: undefined, configurable: true });
  const domMatrix = (m, flat) => new MatrixC(byIndex(flat ? [m[0], m[1], m[4], m[5], m[12], m[13]] : m));
  // `[tipo, numeros...]` (6 si es plana, 16 si no) de una `DOMMatrix(ReadOnly)`, o `null`.
  const matrixRead = v => {
    const r = v !== null && typeof v === 'object' ? N.matrix(v) : null;
    return r !== null && r[0] >= 4 ? r : null;
  };
  const componentText = (o, work) => {
    const s = stateOf(o), a = s.args;
    const w = v => (is(v, KW) ? stateOf(v).word : written(v, false, false, work));
    switch (s.kind) {
      case 'translate': return s.flat ? 'translate(' + w(a[0]) + ', ' + w(a[1]) + ')' : 'translate3d(' + w(a[0]) + ', ' + w(a[1]) + ', ' + w(a[2]) + ')';
      case 'scale': return s.flat ? 'scale(' + w(a[0]) + ', ' + w(a[1]) + ')' : 'scale3d(' + w(a[0]) + ', ' + w(a[1]) + ', ' + w(a[2]) + ')';
      case 'rotate': return s.flat ? 'rotate(' + w(a[3]) + ')' : 'rotate3d(' + w(a[0]) + ', ' + w(a[1]) + ', ' + w(a[2]) + ', ' + w(a[3]) + ')';
      case 'skew': { const y = stateOf(a[1]); return y.is & UNIT && y.v === 0 ? 'skew(' + w(a[0]) + ')' : 'skew(' + w(a[0]) + ', ' + w(a[1]) + ')'; }
      case 'skewX': return 'skewX(' + w(a[0]) + ')';
      case 'skewY': return 'skewY(' + w(a[0]) + ')';
      case 'perspective': {
        const length = stateOf(a[0]);
        return 'perspective(' + (length.is & UNIT && length.v < 0 ? 'calc(' + w(a[0]) + ')' : w(a[0])) + ')';
      }
      default: {
        const m = matrixOf(s), at = s.flat ? [0, 1, 4, 5, 12, 13] : null;
        let out = '';
        const n = at ? 6 : 16;
        for (let i = 0; i < n; i++) out += (i ? ', ' : '') + N.number(m[at ? at[i] : i]);
        return (at ? 'matrix(' : 'matrix3d(') + out + ')';
      }
    }
  };

  class CSSTransformComponent {
    constructor() { abstract(new.target, CSSTransformComponent); }
    get is2D() { return need(this, TC).flat; }
    set is2D(v) {
      const s = need(this, TC);
      // Un sesgo es siempre plano y una perspectiva, nunca.
      if (s.kind !== 'skew' && s.kind !== 'skewX' && s.kind !== 'skewY' && s.kind !== 'perspective') s.flat = !!v;
    }
    toMatrix() {
      const s = need(this, TC);
      return domMatrix(matrixOf(s), s.flat);
    }
    toString() { need(this, TC); return componentText(this, budget()); }
  }
  const component = (o, kind, args, flat) => make(o, { is: TC, kind, args, flat });
  const mkComponent = (C, kind, args, flat) => component(create(C.prototype), kind, args, flat);

  const lengthArg = (v, n, name, why) => {
    numericArg(v, n, name);
    if (!isLengthPercent(v)) throw unmade(name, why);
    return v;
  };
  const isLength = v => { const t = typeOf(v); return t.hint < 0 && t[0] === 1 && t[6] === 0 && isLengthPercent(v); };
  const isAngle = v => {
    if (!is(v, NUM)) return false;
    const t = typeOf(v);
    return t[1] === 1 && !t[0] && !t[2] && !t[3] && !t[4] && !t[5] && !t[6];
  };
  const isNumber = v => { const t = typeOf(v); return !t[0] && !t[1] && !t[2] && !t[3] && !t[4] && !t[5] && !t[6]; };
  const angleArg = (v, prefix, name) => {
    if (!isAngle(v)) throw new TE(prefix + 'Must pass an angle to ' + name);
    return v;
  };
  const numberArg = (v, prefix, name) => {
    const n = numberish(v, prefix);
    if (!isNumber(n)) throw new TE(prefix + 'Must specify an number unit');
    return n;
  };
  // El lector y escritor del argumento `i` de una transformacion de la clase `C`.
  const argument = (C, key, i, check) => {
    // El nombre, ahora: la pagina puede redefinirlo.
    const owner = C.name;
    const get = { ['get ' + key]() { const s = need(this, TC); return s.args[i]; } }['get ' + key];
    const set = {
      ['set ' + key](v) {
        const s = need(this, TC);
        s.args[i] = check(v, "Failed to set the '" + key + "' property on '" + owner + "': ");
      }
    }['set ' + key];
    dp(C.prototype, key, { __proto__: null, get, set, enumerable: true, configurable: true });
  };

  class CSSTranslate extends CSSTransformComponent {
    constructor(x, y, z = undefined) {
      super();
      asRequired(arguments.length, 2, 'CSSTranslate');
      const why = 'Must pass length or percentage to X, Y and Z of CSSTranslate';
      lengthArg(x, 1, 'CSSTranslate', why);
      lengthArg(y, 2, 'CSSTranslate', why);
      if (z !== undefined && !isLength(numericArg(z, 3, 'CSSTranslate'))) throw unmade('CSSTranslate', why);
      component(this, 'translate', list([x, y, z === undefined ? mkUnit(0, 'px') : z]), z === undefined);
    }
  }
  const lengthPercentSet = (v, prefix) => {
    if (!is(v, NUM) || !isLengthPercent(v)) throw new TE(prefix + 'Must pass length or percentage to X, Y and Z of CSSTranslate');
    return v;
  };
  argument(CSSTranslate, 'x', 0, lengthPercentSet);
  argument(CSSTranslate, 'y', 1, lengthPercentSet);
  argument(CSSTranslate, 'z', 2, (v, prefix) => {
    if (!is(v, NUM) || !isLength(v)) throw new TE(prefix + 'Must pass length to Z of CSSTranslate');
    return v;
  });
  class CSSRotate extends CSSTransformComponent {
    constructor(angleOrX, y = undefined, z = undefined, angle = undefined) {
      super();
      asRequired(arguments.length, 1, 'CSSRotate');
      const prefix = "Failed to construct 'CSSRotate': ";
      if (arguments.length === 1) {
        component(this, 'rotate', list([mkUnit(0, 'number'), mkUnit(0, 'number'), mkUnit(1, 'number'), angleArg(angleOrX, prefix, 'CSSRotate')]), true);
      } else {
        asRequired(arguments.length, 4, 'CSSRotate');
        component(this, 'rotate', list([numberArg(angleOrX, prefix, 'CSSRotate'), numberArg(y, prefix, 'CSSRotate'), numberArg(z, prefix, 'CSSRotate'), angleArg(angle, prefix, 'CSSRotate')]), false);
      }
    }
  }
  argument(CSSRotate, 'angle', 3, (v, prefix) => angleArg(v, prefix, 'CSSRotate'));
  argument(CSSRotate, 'x', 0, (v, prefix) => numberArg(v, prefix, 'CSSRotate'));
  argument(CSSRotate, 'y', 1, (v, prefix) => numberArg(v, prefix, 'CSSRotate'));
  argument(CSSRotate, 'z', 2, (v, prefix) => numberArg(v, prefix, 'CSSRotate'));
  class CSSScale extends CSSTransformComponent {
    constructor(x, y, z = undefined) {
      super();
      asRequired(arguments.length, 2, 'CSSScale');
      const prefix = "Failed to construct 'CSSScale': ";
      component(this, 'scale', list([numberArg(x, prefix, 'CSSScale'), numberArg(y, prefix, 'CSSScale'), z === undefined ? mkUnit(1, 'number') : numberArg(z, prefix, 'CSSScale')]), z === undefined);
    }
  }
  argument(CSSScale, 'x', 0, (v, prefix) => numberArg(v, prefix, 'CSSScale'));
  argument(CSSScale, 'y', 1, (v, prefix) => numberArg(v, prefix, 'CSSScale'));
  argument(CSSScale, 'z', 2, (v, prefix) => numberArg(v, prefix, 'CSSScale'));
  class CSSSkew extends CSSTransformComponent {
    constructor(ax, ay) {
      super();
      asRequired(arguments.length, 2, 'CSSSkew');
      const prefix = "Failed to construct 'CSSSkew': ";
      component(this, 'skew', list([angleArg(ax, prefix, 'CSSSkew'), angleArg(ay, prefix, 'CSSSkew')]), true);
    }
  }
  argument(CSSSkew, 'ax', 0, (v, prefix) => angleArg(v, prefix, 'CSSSkew'));
  argument(CSSSkew, 'ay', 1, (v, prefix) => angleArg(v, prefix, 'CSSSkew'));
  class CSSSkewX extends CSSTransformComponent {
    constructor(ax) {
      super();
      asRequired(arguments.length, 1, 'CSSSkewX');
      component(this, 'skewX', list([angleArg(ax, "Failed to construct 'CSSSkewX': ", 'CSSSkewX')]), true);
    }
  }
  argument(CSSSkewX, 'ax', 0, (v, prefix) => angleArg(v, prefix, 'CSSSkewX'));
  class CSSSkewY extends CSSTransformComponent {
    constructor(ay) {
      super();
      asRequired(arguments.length, 1, 'CSSSkewY');
      component(this, 'skewY', list([angleArg(ay, "Failed to construct 'CSSSkewY': ", 'CSSSkewY')]), true);
    }
  }
  argument(CSSSkewY, 'ay', 0, (v, prefix) => angleArg(v, prefix, 'CSSSkewY'));
  const perspectiveArg = (v, prefix) => {
    const why = 'Must pass length or none to CSSPerspective';
    if (typeof v === 'string' || is(v, KW)) {
      const word = typeof v === 'string' ? v : stateOf(v).word;
      if (lower(word) !== 'none') throw new TE(prefix + why);
      return typeof v === 'string' ? mkKeyword(word) : v;
    }
    if (!is(v, NUM) || !isLength(v)) throw new TE(prefix + why);
    return v;
  };
  class CSSPerspective extends CSSTransformComponent {
    constructor(length) {
      super();
      asRequired(arguments.length, 1, 'CSSPerspective');
      component(this, 'perspective', list([perspectiveArg(length, "Failed to construct 'CSSPerspective': ")]), false);
    }
  }
  argument(CSSPerspective, 'length', 0, perspectiveArg);
  const matrixArg = (v, prefix) => {
    if (matrixRead(v) === null) throw new TE(prefix + "parameter 1 is not of type 'DOMMatrixReadOnly'.");
    return v;
  };
  class CSSMatrixComponent extends CSSTransformComponent {
    constructor(matrix, options = undefined) {
      super();
      asRequired(arguments.length, 1, 'CSSMatrixComponent');
      matrixArg(matrix, "Failed to construct 'CSSMatrixComponent': ");
      const given = options === null || options === undefined ? undefined : options.is2D;
      component(this, 'matrix', list([matrix]), given === undefined ? matrixRead(matrix).length === 7 : !!given);
    }
  }
  argument(CSSMatrixComponent, 'matrix', 0, matrixArg);

  const componentArg = (v, prefix) => {
    if (!is(v, TC)) throw new TE(prefix + "Failed to convert value to 'CSSTransformComponent'.");
    return v;
  };
  const mkTransform = items => indexed(create(CSSTransformValue.prototype), { is: SV | TV, items }, 'CSSTransformValue', componentArg);
  class CSSTransformValue extends CSSStyleValue {
    constructor(transforms) {
      super();
      asRequired(arguments.length, 1, 'CSSTransformValue');
      const items = nil();
      for (const t of transforms) push(items, componentArg(t, "Failed to construct 'CSSTransformValue': "));
      if (items.length === 0) throw unmade('CSSTransformValue', 'CSSTransformValue must have at least one component');
      return indexed(this, { is: SV | TV, items }, 'CSSTransformValue', componentArg);
    }
    get length() { return need(this, TV).items.length; }
    get is2D() {
      const items = need(this, TV).items;
      for (let i = 0; i < items.length; i++) if (!stateOf(items[i]).flat) return false;
      return true;
    }
    toMatrix() {
      const items = need(this, TV).items;
      let m = identity(), flat = true;
      for (let i = 0; i < items.length; i++) {
        const s = stateOf(items[i]);
        m = times(m, matrixOf(s));
        flat = flat && s.flat;
      }
      return domMatrix(m, flat);
    }
  }

  // Las funciones de una `transform` ya analizada, o `null`.
  const component1 = node => {
    if (node[0] !== 4) return null;
    const name = node[1], groups = commaLists(node[2]), args = nil();
    for (let i = 0; i < groups.length; i++) {
      const g = groups[i];
      if (g.length !== 1) return null;
      if (g[0][0] === 0 && lower(g[0][1]) === 'none') { push(args, mkKeyword('none')); continue; }
      const v = operand(g[0], 0);
      if (v === null) return null;
      push(args, v);
    }
    const n = args.length;
    // Un `0` suelto vale como longitud y como angulo.
    const length = i => { const s = stateOf(args[i]); return s.is & UNIT && s.u === 'number' && s.v === 0 ? mkUnit(0, 'px') : args[i]; };
    const angle = i => { const s = stateOf(args[i]); return s.is & UNIT && s.u === 'number' && s.v === 0 ? mkUnit(0, 'deg') : args[i]; };
    const zero = () => mkUnit(0, 'px'), one = () => mkUnit(1, 'number'), none = () => mkUnit(0, 'number');
    const translate = (x, y, z, flat) => mkComponent(CSSTranslate, 'translate', list([x, y, z]), flat);
    const scale = (x, y, z, flat) => mkComponent(CSSScale, 'scale', list([x, y, z]), flat);
    const rotate = (x, y, z, a, flat) => mkComponent(CSSRotate, 'rotate', list([x, y, z, a]), flat);
    switch (name) {
      case 'translate': return translate(length(0), n > 1 ? length(1) : zero(), zero(), true);
      case 'translatex': return translate(length(0), zero(), zero(), true);
      case 'translatey': return translate(zero(), length(0), zero(), true);
      case 'translatez': return translate(zero(), zero(), length(0), false);
      case 'translate3d': return translate(length(0), length(1), length(2), false);
      case 'scale': return scale(args[0], n > 1 ? args[1] : mkUnit(stateOf(args[0]).v, stateOf(args[0]).u), one(), true);
      case 'scalex': return scale(args[0], one(), one(), true);
      case 'scaley': return scale(one(), args[0], one(), true);
      case 'scalez': return scale(one(), one(), args[0], false);
      case 'scale3d': return scale(args[0], args[1], args[2], false);
      case 'rotate': return rotate(none(), none(), one(), angle(0), true);
      case 'rotatex': return rotate(one(), none(), none(), angle(0), false);
      case 'rotatey': return rotate(none(), one(), none(), angle(0), false);
      case 'rotatez': return rotate(none(), none(), one(), angle(0), false);
      case 'rotate3d': return rotate(args[0], args[1], args[2], angle(3), false);
      case 'skew': return mkComponent(CSSSkew, 'skew', list([angle(0), n > 1 ? angle(1) : mkUnit(0, 'deg')]), true);
      case 'skewx': return mkComponent(CSSSkewX, 'skewX', list([angle(0)]), true);
      case 'skewy': return mkComponent(CSSSkewY, 'skewY', list([angle(0)]), true);
      case 'perspective': return mkComponent(CSSPerspective, 'perspective', list([is(args[0], KW) ? args[0] : length(0)]), false);
      case 'matrix':
      case 'matrix3d': {
        const values = [];
        for (let i = 0; i < n; i++) own(values, stateOf(args[i]).v);
        return mkComponent(CSSMatrixComponent, 'matrix', list([new MatrixC(byIndex(values))]), name === 'matrix');
      }
      default: return null;
    }
  };

  // ---- de un valor declarado a sus objetos ----

  const set = text => {
    const all = words(text), out = create(null);
    for (let i = 0; i < all.length; i++) out[all[i]] = true;
    return out;
  };
  const WIDE = set('initial inherit unset revert revert-layer');
  // Las que admiten una lista separada por comas, un valor por elemento.
  const LISTS = set('animation-composition animation-delay animation-direction animation-duration animation-fill-mode animation-iteration-count animation-name animation-play-state animation-range-end animation-range-start animation-timeline animation-timing-function background-attachment background-blend-mode background-clip background-image background-origin background-size scroll-timeline-axis scroll-timeline-name timeline-scope transition-behavior transition-delay transition-duration transition-property transition-timing-function view-timeline-axis view-timeline-inset view-timeline-name');
  // Como en Chrome, las propiedades que no dan sus palabras como `CSSKeywordValue` ni sus numeros
  // como `CSSNumericValue`: quedan como `CSSStyleValue`. Las de color solo lo hacen con nombres de
  // color.
  const COLORS = set('accent-color background-color border-block-end-color border-block-start-color border-bottom-color border-inline-end-color border-inline-start-color border-left-color border-right-color border-top-color caret-color color column-rule-color fill flood-color lighting-color outline-color stop-color stroke text-decoration-color text-emphasis-color');
  const PLAIN_WORDS = set('align-content align-items align-self animation-range-end animation-range-start app-region appearance aspect-ratio background-position border-image-width color-scheme column-rule-style column-rule-width contain-intrinsic-height contain-intrinsic-width content counter-increment counter-reset counter-set font-family font-variant grid-template-columns grid-template-rows justify-content justify-items justify-self list-style-type margin-trim mask-image mask-position mask-size overscroll-behavior-block overscroll-behavior-inline position-try-fallbacks rotate scale scroll-timeline-axis scroll-timeline-name text-decoration text-emphasis-style timeline-scope transform-origin translate view-timeline-axis view-timeline-inset view-timeline-name view-transition-class will-change zoom');
  // Las excepciones: la palabra que si sale como tal.
  const KEPT_WORD = { __proto__: null, 'counter-increment': 'none', 'counter-reset': 'none', 'counter-set': 'none', 'grid-template-columns': 'none', 'grid-template-rows': 'none', 'margin-trim': 'none', 'position-try-fallbacks': 'none', 'view-transition-class': 'none', 'will-change': 'auto' };
  const PLAIN_NUMBERS = set('animation-range-end animation-range-start aspect-ratio background-position border-image-outset border-image-slice border-image-width column-rule-width contain-intrinsic-height contain-intrinsic-width grid-column-end grid-column-start grid-row-end grid-row-start grid-template-columns grid-template-rows mask-position mask-size overflow-clip-margin rotate scale stroke-dasharray text-decoration transform-origin translate view-timeline-inset zoom');
  // Geometria de SVG: un numero sin unidad no es un valor numerico suyo.
  const SVG_LENGTHS = set('baseline-shift cx cy r rx ry stroke-dashoffset stroke-width x y');
  const IMAGES = set('background-image border-image-source list-style-image shape-outside');
  const POSITIONS = set('object-position offset-anchor offset-position perspective-origin');

  const plainWord = (name, word) => {
    if (COLORS[name]) return word === 'none' ? name === 'fill' || name === 'stroke' : word !== 'currentcolor' && N.canonical('color', word) !== null;
    return PLAIN_WORDS[name] === true && KEPT_WORD[name] !== word;
  };
  const usesVar = nodes => {
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      if (n[0] === 4 && (n[1] === 'var' || usesVar(n[2]))) return true;
      if (n[0] === 5 && usesVar(n[1])) return true;
    }
    return false;
  };
  const blank = c => c === ' ' || c === '\t' || c === '\n' || c === '\r' || c === '\f';
  const strip = text => {
    let a = 0, b = text.length;
    while (a < b && blank(text[a])) a++;
    while (b > a && blank(text[b - 1])) b--;
    let out = '';
    if (a === 0 && b === text.length) return text;
    for (let i = a; i < b; i++) out += text[i];
    return out;
  };
  // Los trozos de una lista separada por comas, sin contar las de dentro de funciones y cadenas.
  const commas = text => {
    const out = nil();
    let part = '', depth = 0, quote = '';
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (quote !== '') {
        if (c === '\\') { part += i + 1 < text.length ? c + text[i + 1] : c; i++; continue; }
        if (c === quote) quote = '';
      } else if (c === '"' || c === "'") quote = c;
      else if (c === '(') depth++;
      else if (c === ')') depth--;
      else if (c === ',' && depth === 0) { push(out, strip(part)); part = ''; continue; }
      part += c;
    }
    push(out, strip(part));
    return out;
  };

  const SIDE_X = { __proto__: null, left: 0, center: 50, right: 100 };
  const SIDE_Y = { __proto__: null, top: 0, center: 50, bottom: 100 };
  const position = nodes => {
    const parts = nil();
    for (let i = 0; i < nodes.length; i++) if (nodes[i][0] !== 8) push(parts, nodes[i]);
    if (parts.length < 1 || parts.length > 2) return null;
    const word = n => (n[0] === 0 ? lower(n[1]) : null);
    const axis = (n, side) => {
      if (n === undefined) return mkUnit(50, 'percent');
      const w = word(n);
      if (w !== null) return side[w] === undefined ? null : mkUnit(side[w], 'percent');
      const v = operand(n, 0);
      if (v === null) return null;
      const s = stateOf(v);
      return s.is & UNIT && s.u === 'number' && s.v === 0 ? mkUnit(0, 'px') : isLengthPercent(v) ? v : null;
    };
    let a = parts[0], b = parts[1];
    const vertical = n => n !== undefined && (word(n) === 'top' || word(n) === 'bottom');
    const horizontal = n => n !== undefined && (word(n) === 'left' || word(n) === 'right');
    if (vertical(a) || horizontal(b)) { const t = a; a = b; b = t; }
    const x = axis(a, SIDE_X), y = axis(b, SIDE_Y);
    return x === null || y === null ? null : bare(CSSPositionValue, { is: SV | POS, x, y });
  };

  // Un valor (un elemento de la lista si la propiedad la admite). `text` es como queda declarado y
  // `shown` lo que escribiria un `CSSStyleValue` sin mas; `parsing`, si se pide con `parse()`.
  const single = (name, text, shown, parsing) => {
    const generic = () => mkGeneric(shown);
    const all = N.tree(text);
    if (all === null) return generic();
    const nodes = trimmed(all);
    if (name === 'transform' || name === '-webkit-transform') {
      const parts = nil();
      for (let i = 0; i < nodes.length; i++) {
        if (nodes[i][0] === 8) continue;
        const part = component1(nodes[i]);
        if (part === null) break;
        push(parts, part);
      }
      let functions = 0;
      for (let i = 0; i < nodes.length; i++) if (nodes[i][0] !== 8) functions++;
      if (parts.length === functions && parts.length > 0) return mkTransform(parts);
    }
    if (nodes.length === 1) {
      const n = nodes[0];
      if (n[0] === 0) {
        const word = lower(n[1]);
        if (WIDE[word]) return mkKeyword(word);
        return plainWord(name, word) ? generic() : mkKeyword(n[1]);
      }
      if ((n[0] === 4 && n[1] === 'url') || n[0] === 10) return IMAGES[name] ? mkImage(text) : generic();
      if (n[0] >= 1 && n[0] <= 4) {
        if (PLAIN_NUMBERS[name] || (n[0] === 1 && SVG_LENGTHS[name])) return generic();
        if (POSITIONS[name]) return position(nodes) || generic();
        const v = operand(n, 0);
        if (v === null) return generic();
        const s = stateOf(v);
        // `parse()` da la unidad de un `calc()` que se queda en una.
        return parsing && s.op === 'sum' && s.items.length === 1 && is(s.items[0], UNIT) && n[1] === 'calc' ? s.items[0] : v;
      }
    }
    if (POSITIONS[name]) return position(nodes) || generic();
    return generic();
  };
  // Todos los valores de `text`, que es lo declarado (o computado) de la propiedad.
  const values = (kind, name, text, shown, parsing) => {
    const out = [];
    const all = N.tree(text);
    const vars = all !== null && usesVar(all);
    if (kind === 3 || (vars && kind === 1)) {
      const segments = N.unparsed(text);
      own(out, segments === null ? mkGeneric(shown) : unparsedFrom(segments));
      return out;
    }
    const nodes = all === null ? null : trimmed(all);
    if (nodes !== null && nodes.length === 1 && nodes[0][0] === 0 && WIDE[lower(nodes[0][1])]) {
      own(out, mkKeyword(lower(nodes[0][1])));
      return out;
    }
    if (kind === 2 || vars) {
      own(out, mkGeneric(shown));
      return out;
    }
    if (LISTS[name]) {
      const parts = commas(text);
      for (let i = 0; i < parts.length; i++) own(out, single(name, parts[i], parts[i], parsing));
      return out;
    }
    own(out, single(name, text, shown, parsing));
    return out;
  };
  const parsed = (what, property, cssText) => {
    const prefix = "Failed to execute '" + what + "' on 'CSSStyleValue': ";
    const found = N.property('' + property);
    if (found === null) throw new TE(prefix + 'Invalid property name');
    const kind = found[0], name = found[1], text = '' + cssText;
    const refused = () => new TE(prefix + "The value provided ('" + text + "') could not be parsed as a '" + name + "'.");
    if (kind === 3) {
      const segments = N.unparsed(strip(text));
      if (segments === null) throw refused();
      const out = [];
      own(out, unparsedFrom(segments));
      return out;
    }
    const canonical = N.canonical(name, text);
    if (canonical === null) throw refused();
    return values(kind, name, canonical, strip(text), true);
  };

  // ---- de sus objetos a un valor declarado ----

  // Una muestra de cada magnitud: si la propiedad no la admite, un valor de ella no vale.
  const probe = u => '1' + suffix(u);
  // El texto con el que `value` (un objeto o una cadena) se declara en `name`; lanza `refuse()`.
  const declaredText = (kind, name, value, refuse) => {
    const s = value !== null && typeof value === 'object' ? stateOf(value) : undefined;
    if (s === undefined || !(s.is & SV)) {
      const text = '' + value;
      if (N.canonical(name, text) === null) throw refuse();
      return text;
    }
    const text = textOf(value);
    if (s.is & UNP) {
      const nodes = N.tree(text);
      if (!(nodes !== null && usesVar(nodes)) && N.canonical(name, text) === null) throw refuse();
      return text;
    }
    if (kind === 3) throw refuse();
    if (s.is & UNIT) {
      // Fuera de rango (un negativo, un entero con decimales) se declara dentro de `calc()`.
      if (N.canonical(name, s.u === 'number' ? '2' : probe(s.u)) === null) throw refuse();
      if (N.canonical(name, text) !== null) return text;
      const wrapped = 'calc(' + text + ')';
      if (N.canonical(name, wrapped) === null) throw refuse();
      return wrapped;
    }
    if (N.canonical(name, text) === null) throw refuse();
    return text;
  };

  // ---- StylePropertyMap ----

  const inlineStyle = [T.htmlStyle, T.svgStyle, T.mathStyle];
  // Lo que un mapa usa de su declaracion.
  const declared = decl => ({
    __proto__: null,
    value: name => apply(T.value, decl, [name]),
    names: () => {
      const n = apply(T.length, decl, []), out = nil();
      for (let i = 0; i < n; i++) push(out, apply(T.item, decl, [i]));
      return out;
    },
    write: (name, text) => { apply(T.set, decl, [name, text]); },
    remove: name => { apply(T.remove, decl, [name]); },
    clear: () => { apply(T.text, decl, ['']); }
  });
  const computedSource = element => ({
    __proto__: null,
    value: name => N.computed(element, name) || '',
    names: () => {
      const decl = apply(computedStyle, undefined, [element]);
      const n = apply(T.length, decl, []), out = nil();
      for (let i = 0; i < n; i++) push(out, apply(T.item, decl, [i]));
      return out;
    }
  });

  const READ = 'StylePropertyMapReadOnly', WRITE = 'StylePropertyMap';
  const lookup = (property, what, on, why) => {
    const text = '' + property;
    const found = N.property(text);
    if (found === null) throw failed(what, on, (why || 'Invalid propertyName: ') + text);
    return found;
  };
  const allValues = (s, kind, name) => {
    const text = s.source.value(name);
    return text === '' ? [] : values(kind, name, text, text, false);
  };

  class StylePropertyMapReadOnly {
    constructor() { abstract(new.target, StylePropertyMapReadOnly); throw new TE('Illegal constructor'); }
    get size() { return need(this, MAP).source.names().length; }
    get(property) {
      const s = need(this, MAP);
      inRequired(arguments.length, 1, 'get', READ);
      const known = lookup(property, 'get', READ), kind = known[0], name = known[1];
      const found = allValues(s, kind, name);
      return found.length === 0 ? undefined : found[0];
    }
    getAll(property) {
      const s = need(this, MAP);
      inRequired(arguments.length, 1, 'getAll', READ);
      const known = lookup(property, 'getAll', READ), kind = known[0], name = known[1];
      return allValues(s, kind, name);
    }
    has(property) {
      const s = need(this, MAP);
      inRequired(arguments.length, 1, 'has', READ);
      const found = lookup(property, 'has', READ);
      return s.source.value(found[1]) !== '';
    }
    forEach(callback, thisArg = undefined) {
      const s = need(this, MAP);
      inRequired(arguments.length, 1, 'forEach', READ);
      if (typeof callback !== 'function') throw failed('forEach', READ, "parameter 1 is not of type 'Function'.");
      const names = s.source.names();
      for (let i = 0; i < names.length; i++) {
        const found = N.property(names[i]);
        if (found !== null) apply(callback, thisArg, [allValues(s, found[0], found[1]), names[i], this]);
      }
    }
  }
  const iteratorPrototype = create(getProto(getProto((function* () {}).prototype)));
  const next = {
    next() {
      const it = need(this, ITER);
      if (it.at >= it.names.length) return { value: undefined, done: true };
      const name = it.names[it.at++];
      if (it.kind === 'keys') return { value: name, done: false };
      const found = N.property(name);
      const all = found === null ? [] : allValues(it.map, found[0], found[1]);
      return { value: it.kind === 'values' ? all : [name, all], done: false };
    }
  }.next;
  dp(iteratorPrototype, 'next', { __proto__: null, value: next, writable: true, enumerable: true, configurable: true });
  dp(iteratorPrototype, tagKey, { __proto__: null, value: 'StylePropertyMapReadOnly Iterator', configurable: true });
  const iterator = (map, kind) => {
    const s = need(map, MAP);
    return bare({ prototype: iteratorPrototype }, { is: ITER, names: s.source.names(), at: 0, kind, map: s });
  };
  const mapMethods = {
    entries() { return iterator(this, 'entries'); },
    keys() { return iterator(this, 'keys'); },
    values() { return iterator(this, 'values'); }
  };
  for (let i = 0, names = words('entries keys values'); i < names.length; i++) hidden(StylePropertyMapReadOnly.prototype, names[i], mapMethods[names[i]]);
  hidden(StylePropertyMapReadOnly.prototype, iterKey, mapMethods.entries);

  // Lo que se declara con `values`; `appending`, los que se anaden a una lista.
  const texts = (s, what, property, args) => {
    const known = lookup(property, what, WRITE), kind = known[0], name = known[1];
    const refuse = () => failed(what, WRITE, 'Invalid type for property');
    const found = nil();
    for (let i = 0; i < args.length; i++) push(found, declaredText(kind, name, args[i], refuse));
    let joined = '';
    for (let i = 0; i < found.length; i++) {
      if (found.length > 1) {
        const nodes = N.tree(found[i]);
        if (nodes === null || usesVar(nodes)) throw refuse();
      }
      joined += (i ? ', ' : '') + found[i];
    }
    return { __proto__: null, kind, name, joined, refuse };
  };
  class StylePropertyMap extends StylePropertyMapReadOnly {
    set(property, ...args) {
      const s = need(this, RW);
      inRequired(arguments.length, 1, 'set', WRITE);
      const known = lookup(property, 'set', WRITE), kind = known[0], name = known[1];
      if (args.length === 0 || (args.length > 1 && !LISTS[name])) throw failed('set', WRITE, 'Invalid type for property');
      // Una variable solo admite valores sin interpretar.
      if (kind === 3) {
        for (let i = 0; i < args.length; i++) if (typeof args[i] !== 'string' && !is(args[i], UNP)) throw failed('set', WRITE, 'Invalid type for property');
      }
      s.source.write(name, texts(s, 'set', name, args).joined);
    }
    append(property, ...args) {
      const s = need(this, RW);
      inRequired(arguments.length, 1, 'append', WRITE);
      const known = lookup(property, 'append', WRITE), kind = known[0], name = known[1];
      if (!LISTS[name] || kind !== 1) throw failed('append', WRITE, 'Property does not support multiple values');
      if (args.length === 0) return;
      const added = texts(s, 'append', name, args);
      const current = s.source.value(name);
      const before = current === '' ? null : N.tree(current), after = N.tree(added.joined);
      if ((current !== '' && (before === null || usesVar(before))) || after === null || usesVar(after)) throw added.refuse();
      s.source.write(name, current === '' ? added.joined : current + ', ' + added.joined);
    }
    delete(property) {
      const s = need(this, RW);
      inRequired(arguments.length, 1, 'delete', WRITE);
      const found = lookup(property, 'delete', WRITE, 'Invalid property name: ');
      s.source.remove(found[1]);
    }
    clear() {
      need(this, RW).source.clear();
    }
  }

  const maps = new WM();
  const mapFor = (key, C, source) => {
    let map = apply(wmGet, maps, [key]);
    if (map === undefined) {
      map = bare(C, { is: C === StylePropertyMap ? MAP | RW : MAP, source: source() });
      apply(wmSet, maps, [key, map]);
    }
    return map;
  };
  const inline = element => {
    // 1 HTML, 2 SVG y 3 MathML; los demas elementos no tienen `style`.
    const kind = N.kind(element);
    if (kind < 1 || kind > 3) throw new TE('Illegal invocation');
    return mapFor(element, StylePropertyMap, () => declared(apply(inlineStyle[kind - 1], element, [])));
  };
  const rule = r => mapFor(r, StylePropertyMap, () => declared(apply(T.ruleStyle, r, [])));
  // Un mapa por elemento para `computedStyleMap()`, aparte del de su atributo.
  const computedMaps = new WM();
  const computed = element => {
    if (N.kind(element) === 0) throw new TE('Illegal invocation');
    let map = apply(wmGet, computedMaps, [element]);
    if (map === undefined) {
      map = bare(StylePropertyMapReadOnly, { is: MAP, source: computedSource(element) });
      apply(wmSet, computedMaps, [element, map]);
    }
    return map;
  };

  // ---- forma de las interfaces ----

  const classes = [
    CSSStyleValue, CSSNumericValue, CSSUnitValue, CSSNumericArray, CSSMathValue, CSSMathSum, CSSMathProduct, CSSMathMin, CSSMathMax,
    CSSMathNegate, CSSMathInvert, CSSMathClamp, CSSKeywordValue, CSSUnparsedValue, CSSVariableReferenceValue, CSSImageValue,
    CSSPositionValue, CSSTransformComponent, CSSTranslate, CSSRotate, CSSScale, CSSSkew, CSSSkewX, CSSSkewY, CSSPerspective,
    CSSMatrixComponent, CSSTransformValue, StylePropertyMapReadOnly, StylePropertyMap
  ];
  // Las listas con indices se recorren como un array.
  const arrayMembers = [O['Array.entries'], O['Array.keys'], O['Array.values'], O['Array.forEach']];
  const arrayNames = words('entries keys values forEach');
  for (let k = 0; k < 3; k++) {
    const proto = [CSSNumericArray, CSSUnparsedValue, CSSTransformValue][k].prototype;
    for (let i = 0; i < 4; i++) hidden(proto, arrayNames[i], arrayMembers[i]);
    hidden(proto, iterKey, arrayMembers[2]);
  }
  const exposed = create(null);
  const enumerate = (o, skip) => {
    const keys = rKeys(o);
    for (let i = 0; i < keys.length; i++) {
      const k = keys[i];
      if (typeof k === 'string' && !skip[k]) dp(o, k, { __proto__: null, enumerable: true });
    }
  };
  // Los miembros en el orden en que los da Chrome, con `constructor` al final.
  const ORDER = {
    __proto__: null, CSSStyleValue: 'toString', CSSNumericValue: 'add div equals max min mul sub to toSum type',
    CSSNumericArray: 'entries keys values forEach length', CSSUnparsedValue: 'entries keys values forEach length',
    CSSTransformValue: 'entries keys values forEach length is2D toMatrix', CSSTransformComponent: 'is2D toMatrix toString',
    CSSRotate: 'angle x y z', StylePropertyMapReadOnly: 'size get getAll has entries forEach keys values',
    StylePropertyMap: 'append clear delete set'
  };
  const last = (o, name) => {
    // Sin prototipo: al volver a definirla no se lee nada de `Object.prototype`.
    const d = setProto(rDesc(o, name), null);
    delete o[name];
    rDefine(o, name, d);
  };
  for (let i = 0; i < classes.length; i++) {
    const C = classes[i];
    const order = ORDER[C.name] === undefined ? null : words(ORDER[C.name]);
    for (let k = 0; order !== null && k < order.length; k++) last(C.prototype, order[k]);
    // `constructor`, detras de todos.
    last(C.prototype, 'constructor');
    enumerate(C.prototype, set('constructor'));
    enumerate(C, set('length name prototype'));
    dp(C.prototype, tagKey, { __proto__: null, value: C.name, configurable: true });
    exposed[C.name] = C;
  }

  // Las fabricas de `CSS`.
  const units = create(null);
  const factoryNames = words('Hz Q cap ch cm cqb cqh cqi cqmax cqmin cqw deg dpcm dpi dppx dvb dvh dvi dvmax dvmin dvw em ex fr grad ic in kHz lh lvb lvh lvi lvmax lvmin lvw mm ms number pc percent pt px rad rcap rch rem rex ric rlh s svb svh svi svmax svmin svw turn vb vh vi vmax vmin vw x');
  for (let i = 0; i < factoryNames.length; i++) {
    const name = factoryNames[i], u = lower(name);
    units[name] = {
      [name](value) {
        inRequired(arguments.length, 1, name, 'CSS');
        return mkUnit(dbl(value, "Failed to execute '" + name + "' on 'CSS': "), u);
      }
    }[name];
  }
  exposed.units = units;
  exposed.inline = inline;
  exposed.rule = rule;
  exposed.computed = computed;
  ran('rsm:typedom', null);
  return exposed;
}
