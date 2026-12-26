// `CustomStateSet` (HTML): un conjunto de nombres que `:state()` mira. El conjunto vive en un
// `Set` de verdad; `sync` lleva cada cambio al documento, que es lo que leen los selectores.
(function (global, sync, later, ran) {
  'use strict';
  const O = Object, DP = O.defineProperty, OC = O.create, GOPD = O.getOwnPropertyDescriptor, SPO = O.setPrototypeOf;
  const TE = TypeError, apply = Reflect.apply, SetC = Set, WM = WeakMap, TAG = Symbol.toStringTag, ITERATOR = Symbol.iterator;
  // Todo lo que se usa despues se toma ahora, antes de que corra la pagina.
  const SP = SetC.prototype, add = SP.add, del = SP.delete, has = SP.has, clear = SP.clear, values = SP.values;
  const entries = SP.entries, forEach = SP.forEach, sizeOf = GOPD(SP, 'size').get;
  const SIP = O.getPrototypeOf(apply(values, new SetC(), [])), next = SIP.next;
  const wget = WM.prototype.get, wset = WM.prototype.set;
  let make;
  // La clase no se hace hasta que la pagina la nombra o pide los estados de un elemento.
  const build = () => {
    if (make) return;
    const sets = new WM(), iterators = new WM();
    const rec = o => { const r = apply(wget, sets, [o]); if (!r) throw new TE('Illegal invocation'); return r; };
    const need = (n, m) => { if (!n) throw new TE(`Failed to execute '${m}' on 'CustomStateSet': 1 argument required, but only 0 present.`); };
    const prop = (o, k, desc) => DP(o, k, SPO(desc, null));
    const method = (o, k, value) => prop(o, k, { value, writable: true, enumerable: true, configurable: true });
    // Como en Chrome, el iterador hereda del de `Set`.
    const IP = OC(SIP);
    method(IP, 'next', ({ next() {
      const it = apply(wget, iterators, [this]);
      if (!it) throw new TE('Illegal invocation');
      return apply(next, it, []);
    } }).next);
    prop(IP, TAG, { value: 'CustomStateSet Iterator', configurable: true });
    const iterate = (o, f) => { const r = rec(o), it = OC(IP); apply(wset, iterators, [it, apply(f, r.set, [])]); return it; };
    const M = {
      add(value) {
        const r = rec(this); need(arguments.length, 'add');
        const v = `${value}`;
        if (!apply(has, r.set, [v])) { apply(add, r.set, [v]); sync(r.el, 1, v); }
      },
      clear() {
        const r = rec(this);
        if (apply(sizeOf, r.set, [])) { apply(clear, r.set, []); sync(r.el, 0, ''); }
      },
      delete(value) {
        const r = rec(this); need(arguments.length, 'delete');
        const v = `${value}`, was = apply(del, r.set, [v]);
        if (was) sync(r.el, 2, v);
        return was;
      },
      entries() { return iterate(this, entries); },
      forEach(callback) {
        const r = rec(this); need(arguments.length, 'forEach');
        if (typeof callback !== 'function') throw new TE("Failed to execute 'forEach' on 'CustomStateSet': parameter 1 is not of type 'Function'.");
        const self = this, to = arguments.length > 1 ? arguments[1] : undefined;
        apply(forEach, r.set, [v => { apply(callback, to, [v, v, self]); }]);
      },
      has(value) { const r = rec(this); need(arguments.length, 'has'); return apply(has, r.set, [`${value}`]); },
      values() { return iterate(this, values); },
    };
    // Mira `new.target`: en un guion del navegador solo asi la funcion construye y tiene `prototype`.
    function CustomStateSet() { throw new TE(new.target ? "Failed to construct 'CustomStateSet': Illegal constructor" : 'Illegal constructor'); }
    const P = CustomStateSet.prototype;
    // El orden de Chrome: `size`, los metodos, `constructor` y los simbolos.
    delete P.constructor;
    prop(CustomStateSet, 'prototype', { writable: false });
    const sizeGet = GOPD({ get size() { return apply(sizeOf, rec(this).set, []); } }, 'size').get;
    prop(P, 'size', { get: sizeGet, enumerable: true, configurable: true });
    method(P, 'add', M.add);
    method(P, 'clear', M.clear);
    method(P, 'delete', M.delete);
    method(P, 'entries', M.entries);
    method(P, 'forEach', M.forEach);
    method(P, 'has', M.has);
    // En un `setlike`, `keys` es la misma funcion que `values` (WebIDL).
    method(P, 'keys', M.values);
    method(P, 'values', M.values);
    prop(P, 'constructor', { value: CustomStateSet, writable: true, configurable: true });
    prop(P, TAG, { value: 'CustomStateSet', configurable: true });
    prop(P, ITERATOR, { value: M.values, writable: true, configurable: true });
    make = el => { const s = OC(P); apply(wset, sets, [s, { __proto__: null, set: new SetC(), el }]); return s; };
    make.class = CustomStateSet;
    ran('states');
  };
  later(global, 'CustomStateSet', () => { build(); return make.class; });
  return el => { build(); return make(el); };
})
