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
  let making = null;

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
    skipTransition() {
      const x = of(this);
      if (x === undefined) throw new TE('Illegal invocation');
      skip(x, abort('skipTransition() called'));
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

  // La que esta en marcha, y el numero de la ultima.
  let current = null, last = 0;

  const end = s => {
    s.phase = 'done';
    if (current === s) current = null;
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
    if (late) N.later(() => callUpdate(s));
    s.skipped = true;
    s.ready.reject(reason);
    settle(s);
  };

  const start = (update, hidden) => {
    const s = setProto({ id: ++last, phase: 'capture', update, called: false, skipped: false, outcome: null, updateCallbackDone: deferred(), ready: deferred(), finished: deferred() }, null);
    making = s;
    const transition = new ViewTransition();
    if (current !== null) skip(current, abort('New ViewTransition started'));
    current = s;
    if (hidden) skip(s, invalid(''));
    else N.start(s.id);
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

  return setProto({ ViewTransition, start, event }, null);
})
