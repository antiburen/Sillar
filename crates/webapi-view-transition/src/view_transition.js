// `document.startViewTransition` y `ViewTransition` sobre las primitivas de `lib.rs` (N): aqui
// estan las fases y las promesas; capturar y pintar, en el motor. `W` son las funciones de fabrica
// (`originals.rs`).
(function (N, W) {
  'use strict';
  const apply = W['Reflect.apply'], setProto = W['Object.setPrototypeOf'];
  const TE = W.TypeError, DE = W.DOMException, P = W.Promise, reject = W['Promise.reject'];
  const WM = W.WeakMap, wmGet = W['WeakMap.get'], wmSet = W['WeakMap.set'];
  const tagSym = W.Symbol.toStringTag;
  const dp = (o, k, d) => W['Object.defineProperty'](o, k, setProto(d, null));

  const D = new WM();
  const of = o => o !== null && typeof o === 'object' ? apply(wmGet, D, [o]) : undefined;
  // Una promesa de otro receptor se rechaza, no lanza.
  const promise = (o, name) => {
    const x = of(o);
    return x === undefined ? apply(reject, P, [new TE("Failed to read the '" + name + "' property from 'ViewTransition': Illegal invocation")]) : x[name].promise;
  };
  const rootOf = W['Document.documentElement'];
  let making = null;

  // `ViewTransitionTypeSet`: las cadenas que mira `:active-view-transition-type()`.
  const SetC = W.Set, sizeOf = W['Set.size'], sAdd = W['Set.add'], sHas = W['Set.has'], sDelete = W['Set.delete'];
  const sClear = W['Set.clear'], sValues = W['Set.values'], sEntries = W['Set.entries'], sForEach = W['Set.forEach'];
  const next = W['SetIterator.next'], create = W['Object.create'], protoOf = W['Object.getPrototypeOf'];
  const ITERATOR = W.Symbol.iterator;
  const T = new WM(), I = new WM();
  const state = o => {
    const x = o !== null && typeof o === 'object' ? apply(wmGet, T, [o]) : undefined;
    if (x === undefined) throw new TE('Illegal invocation');
    return x;
  };
  const need = (n, m) => { if (!n) throw new TE("Failed to execute '" + m + "' on 'ViewTransitionTypeSet': 1 argument required, but only 0 present."); };
  // Como en Chrome, el iterador hereda del de `Set`.
  const IP = create(protoOf(apply(sValues, new SetC(), [])));
  dp(IP, 'next', { value: ({ next() {
    const it = apply(wmGet, I, [this]);
    if (it === undefined) throw new TE('Illegal invocation');
    return apply(next, it, []);
  } }).next, writable: true, enumerable: true, configurable: true });
  dp(IP, tagSym, { value: 'ViewTransitionTypeSet Iterator', configurable: true });
  const iterate = (o, f) => {
    const x = state(o), it = create(IP);
    apply(wmSet, I, [it, apply(f, x.types, [])]);
    return it;
  };
  let makingSet = null;

  class ViewTransitionTypeSet {
    constructor() {
      const x = makingSet;
      if (x === null) throw new TE("Failed to construct 'ViewTransitionTypeSet': Illegal constructor");
      makingSet = null;
      apply(wmSet, T, [this, x]);
    }
    get size() { return apply(sizeOf, state(this).types, []); }
    // Como en Chrome, `add` no devuelve el conjunto.
    add(value) {
      const x = state(this); need(arguments.length, 'add');
      const v = `${value}`;
      apply(sAdd, x.types, [v]);
      if (current === x) N.mark(2, v);
    }
    clear() {
      const x = state(this);
      apply(sClear, x.types, []);
      if (current === x) N.mark(1);
    }
    delete(value) {
      const x = state(this); need(arguments.length, 'delete');
      const v = `${value}`, was = apply(sDelete, x.types, [v]);
      if (was && current === x) N.mark(3, v);
      return was;
    }
    entries() { return iterate(this, sEntries); }
    forEach(callback) {
      const x = state(this); need(arguments.length, 'forEach');
      if (typeof callback !== 'function') throw new TE("Failed to execute 'forEach' on 'ViewTransitionTypeSet': parameter 1 is not of type 'Function'.");
      const self = this, to = arguments.length > 1 ? arguments[1] : undefined;
      apply(sForEach, x.types, [v => { apply(callback, to, [v, v, self]); }]);
    }
    has(value) { const x = state(this); need(arguments.length, 'has'); return apply(sHas, x.types, [`${value}`]); }
    values() { return iterate(this, sValues); }
  }
  // En un `setlike`, `keys` es la misma funcion que `values` (WebIDL).
  dp(ViewTransitionTypeSet.prototype, 'keys', { value: ViewTransitionTypeSet.prototype.values, writable: true, configurable: true });
  delete ViewTransitionTypeSet.prototype.constructor;
  dp(ViewTransitionTypeSet.prototype, 'constructor', { value: ViewTransitionTypeSet, writable: true, configurable: true });
  dp(ViewTransitionTypeSet.prototype, tagSym, { value: 'ViewTransitionTypeSet', configurable: true });
  dp(ViewTransitionTypeSet.prototype, ITERATOR, { value: ViewTransitionTypeSet.prototype.values, writable: true, configurable: true });

  // Lo que mira la cascada de la transicion `s` al empezar.
  const mark = s => {
    N.mark(1);
    apply(sForEach, s.types, [v => { N.mark(2, v); }]);
  };

  // El argumento de `startViewTransition`: el cambio, o `{ types, update }`, leidos en ese orden.
  const options = (arg, types) => {
    const where = "Failed to execute 'startViewTransition' on 'Document': ";
    if (typeof arg === 'function') return arg;
    if (arg === undefined || arg === null) return null;
    if (typeof arg !== 'object') throw new TE(where + 'Overload resolution failed.');
    const read = "Failed to read the '";
    const list = arg.types;
    if (list !== undefined && list !== null) {
      if (typeof list !== 'object' && typeof list !== 'function' || typeof list[ITERATOR] !== 'function') {
        throw new TE(where + read + "types' property from 'ViewTransitionOptions': The provided value cannot be converted to a sequence.");
      }
      for (const t of list) apply(sAdd, types, [`${t}`]);
    }
    const update = arg.update;
    if (update === undefined || update === null) return null;
    if (typeof update !== 'function') throw new TE(where + read + "update' property from 'ViewTransitionOptions': The given value is not a function.");
    return update;
  };

  class ViewTransition {
    constructor() {
      const x = making;
      if (x === null) throw new TE("Failed to construct 'ViewTransition': Illegal constructor");
      making = null;
      apply(wmSet, D, [this, x]);
    }
    get finished() { return promise(this, 'finished'); }
    get ready() { return promise(this, 'ready'); }
    get updateCallbackDone() { return promise(this, 'updateCallbackDone'); }
    get types() {
      const x = of(this);
      if (x === undefined) throw new TE('Illegal invocation');
      return x.typeSet;
    }
    get transitionRoot() {
      const x = of(this);
      if (x === undefined) throw new TE('Illegal invocation');
      return apply(rootOf, x.doc, []);
    }
    skipTransition() {
      const x = of(this);
      if (x === undefined) throw new TE('Illegal invocation');
      skip(x, abort('skipTransition() called'));
    }
    waitUntil(promise) {
      const x = of(this);
      if (x === undefined) throw new TE('Illegal invocation');
      if (arguments.length === 0) throw new TE("Failed to execute 'waitUntil' on 'ViewTransition': 1 argument required, but only 0 present.");
      // Acabada o saltada, ya no retiene nada.
      if (x.phase !== 'done') hold(x, promise);
    }
  }
  // `constructor`, detras de los miembros, como en Chrome.
  delete ViewTransition.prototype.constructor;
  dp(ViewTransition.prototype, 'constructor', { value: ViewTransition, writable: true, configurable: true });
  dp(ViewTransition.prototype, tagSym, { value: 'ViewTransition', configurable: true });

  const abort = why => new DE('Transition was skipped. ' + why, 'AbortError');
  const invalid = why => new DE('Transition was aborted because of invalid state' + why, 'InvalidStateError');
  const timeout = () => new DE('Transition was aborted because of timeout in DOM update. DOM update timed out', 'TimeoutError');

  const deferred = () => {
    const d = setProto({ promise: undefined, resolve: undefined, reject: undefined }, null);
    d.promise = new P((resolve, reject) => { d.resolve = resolve; d.reject = reject; });
    return d;
  };
  // `finished` de una saltada acaba como acabe el cambio del documento. Se apunta aqui y no con un
  // `then` sobre `updateCallbackDone`, que dejaria de contar como rechazo sin atender.
  const settle = s => {
    const o = s.outcome;
    if (!s.skipped || o === null) return;
    if (o.failed) s.finished.reject(o.why);
    else s.finished.resolve();
  };

  // `waitUntil`: el arbol se queda hasta que todas acaben, bien o mal.
  const hold = async (s, promise) => {
    if (s.waits++ === 0) N.hold(s.id, true);
    try { await promise; }
    catch (e) { /* Un rechazo tambien la suelta. */ }
    if (--s.waits === 0) N.hold(s.id, false);
  };

  // La que esta en marcha, el numero de la ultima y los cambios de las saltadas sin hacer.
  let current = null, last = 0, owed = 0;

  const end = s => {
    s.phase = 'done';
    if (current !== s) return;
    current = null;
    N.mark(0);
  };

  // El cambio del documento, una sola vez. Con `await` y no con `then`, que buscaria la especie en
  // lo de la pagina.
  const callUpdate = async s => {
    if (s.called) return;
    s.called = true;
    let failed = false, why;
    try { await (s.update === null ? undefined : apply(s.update, undefined, [])); }
    catch (e) { failed = true; why = e; }
    s.outcome = setProto({ failed, why }, null);
    if (failed) s.updateCallbackDone.reject(why);
    else s.updateCallbackDone.resolve();
    if (s.phase === 'done') settle(s);
    else if (failed) skip(s, why);
    else { s.phase = 'activating'; N.updated(s.id); }
  };

  const skip = (s, reason) => {
    if (s.phase === 'done') return;
    if (current === s) N.skip(s.id);
    const late = s.phase === 'capture' || s.phase === 'captured';
    end(s);
    // Aunque no haya transicion, el documento cambia.
    if (late) {
      owed++;
      N.later(() => { owed--; callUpdate(s); });
    }
    s.skipped = true;
    s.ready.reject(reason);
    settle(s);
  };

  // El objeto que ve la pagina y su conjunto de tipos.
  const make = s => {
    makingSet = s;
    s.typeSet = new ViewTransitionTypeSet();
    making = s;
    return new ViewTransition();
  };

  const start = (arg, hidden, doc) => {
    const types = new SetC(), update = options(arg, types);
    const s = setProto({ id: ++last, phase: 'capture', update, types, doc, typeSet: null, waits: 0, called: false, skipped: false, outcome: null, outbound: false, updateCallbackDone: deferred(), ready: deferred(), finished: deferred() }, null);
    const transition = make(s);
    // Tras `pageswap`, una del mismo documento no llega a empezar.
    if (current !== null && current.outbound) {
      skip(s, invalid(''));
      return transition;
    }
    if (current !== null) skip(current, abort('New ViewTransition started'));
    current = s;
    if (hidden) {
      skip(s, invalid(''));
    } else {
      // Antes de capturar: la pagina pone nombres solo mientras dura.
      mark(s);
      // Lo de antes se captura con los cambios de las saltadas ya hechos: sus tareas van delante.
      if (owed === 0) N.start(s.id);
      else N.later(() => { if (current === s) N.start(s.id); });
    }
    return transition;
  };

  // La del documento que se deja por otro: captura sin cambio que hacer y sigue hasta que este se
  // oculte.
  const leave = (types, doc) => {
    const s = setProto({ id: ++last, phase: 'capture', update: null, types: new SetC(), doc, typeSet: null, waits: 0, called: false, skipped: false, outcome: null, outbound: true, updateCallbackDone: deferred(), ready: deferred(), finished: deferred() }, null);
    for (let i = 0; i < types.length; i++) apply(sAdd, s.types, [types[i]]);
    const transition = make(s);
    if (current !== null) skip(current, abort('Navigation started'));
    current = s;
    mark(s);
    N.outbound(s.id);
    return transition;
  };

  // La del documento que llega: el cambio ya esta hecho y el arbol se pone tras `pagereveal`. Con
  // una del mismo documento ya en marcha no hay ninguna.
  const arrive = (types, doc) => {
    if (current !== null) return null;
    const s = setProto({ id: ++last, phase: 'activating', update: null, types: new SetC(), doc, typeSet: null, waits: 0, called: true, skipped: false, outcome: setProto({ failed: false, why: undefined }, null), outbound: false, updateCallbackDone: deferred(), ready: deferred(), finished: deferred() }, null);
    for (let i = 0; i < types.length; i++) apply(sAdd, s.types, [types[i]]);
    const transition = make(s);
    s.updateCallbackDone.resolve();
    current = s;
    mark(s);
    N.inbound(s.id);
    return transition;
  };

  // Lo que dice el motor.
  const event = (id, kind) => {
    const s = current;
    if (s === null || s.id !== id) return;
    if (kind === 0 && s.phase === 'capture') {
      s.phase = 'captured';
      N.later(() => { if (s.phase === 'captured') { s.phase = 'updating'; callUpdate(s); } });
    } else if (kind === 1 && s.phase === 'activating') {
      s.phase = 'animating';
      s.ready.resolve();
    } else if (kind === 2) {
      end(s);
      s.finished.resolve();
    } else if (kind === 3) {
      skip(s, invalid(''));
    } else if (kind === 4) {
      skip(s, timeout());
    } else if (kind === 5) {
      skip(s, invalid('. Snapshot capture failed'));
    } else if (kind === 6) {
      skip(s, invalid('. Animation start failed'));
    }
  };

  return setProto({ ViewTransition, ViewTransitionTypeSet, start, leave, arrive, event, isTransition: o => of(o) !== undefined }, null);
})
