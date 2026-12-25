// `navigator.wakeLock` sobre las primitivas de `wake_lock.rs` (N). El documento solo dice si quiere
// la pantalla encendida: quien la sujeta es el navegador, y solo mientras ve la pagina. `W` son las
// funciones de fabrica (`originals.rs`).
(function (N, W) {
  'use strict';
  const apply = W['Reflect.apply'], setProto = W['Object.setPrototypeOf'];
  const TE = W.TypeError, DE = W.DOMException, StringC = W.String, EventTargetC = W.EventTarget, P = W.Promise;
  const WM = W.WeakMap, wmGet = W['WeakMap.get'], wmSet = W['WeakMap.set'];
  const tagSym = W.Symbol.toStringTag;
  const addListener = W['EventTarget.addEventListener'];
  const dp = (o, k, d) => W['Object.defineProperty'](o, k, setProto(d, null));
  /// Sin soltar a la vez, como mucho.
  const MAX_LOCKS = 256;

  const D = new WM();
  const own = (o, kind) => { const x = o !== null && typeof o === 'object' ? apply(wmGet, D, [o]) : undefined; if (x === undefined || x.kind !== kind) throw new TE('Illegal invocation'); return x; };
  const bind = (o, x) => { setProto(x, null); apply(wmSet, D, [o, x]); };
  let making = null;
  const build = (C, x) => { making = x; try { return new C(); } finally { making = null; } };
  const brand = o => { const x = making; if (x === null) throw new TE('Illegal constructor'); making = null; bind(o, x); };

  // Los que siguen sujetos, en una lista sin prototipo.
  const held = setProto({}, null);
  let count = 0, next = 0;

  const release = s => {
    const x = own(s, 'sentinel');
    if (x.released) return;
    x.released = true;
    delete held[x.id];
    if (--count === 0) N.held(false);
    N.fire(s, N.trusted('release'));
  };

  class WakeLockSentinel extends EventTargetC {
    constructor() { super(); brand(this); }
    get onrelease() { return own(this, 'sentinel').handler; }
    set onrelease(v) {
      const x = own(this, 'sentinel');
      x.handler = typeof v === 'function' || (v !== null && typeof v === 'object') ? v : null;
      if (!x.listening && x.handler !== null) { x.listening = true; apply(addListener, this, ['release', e => { if (typeof x.handler === 'function') apply(x.handler, this, [e]); }]); }
    }
    get released() { return own(this, 'sentinel').released; }
    get type() { own(this, 'sentinel'); return 'screen'; }
    release() {
      return new P(done => { release(this); done(); });
    }
  }

  const fail = "Failed to execute 'request' on 'WakeLock': ";
  const refuse = message => new DE(fail + message, 'NotAllowedError');

  class WakeLock {
    constructor() { brand(this); }
    request() {
      const type = arguments.length > 0 ? arguments[0] : undefined;
      return new P((done, failed) => {
        own(this, 'lock');
        if (type !== undefined) {
          const t = StringC(type);
          if (t !== 'screen') throw new TE(fail + "The provided value '" + t + "' is not a valid enum value of type WakeLockType.");
        }
        if (N.detached()) return failed(refuse('The document has no associated browsing context'));
        if (!N.allowed()) return failed(refuse('Access to Screen Wake Lock features is disallowed by permissions policy'));
        if (!N.visible()) return failed(refuse('The requesting page is not visible'));
        if (count >= MAX_LOCKS) return failed(refuse('Too many wake locks'));
        const id = next++;
        const s = build(WakeLockSentinel, { kind: 'sentinel', id, released: false, handler: null, listening: false });
        held[id] = s;
        if (count++ === 0) N.held(true);
        done(s);
      });
    }
  }

  dp(WakeLock.prototype, tagSym, { value: 'WakeLock', configurable: true });
  dp(WakeLockSentinel.prototype, tagSym, { value: 'WakeLockSentinel', configurable: true });

  return setProto({
    WakeLock, WakeLockSentinel,
    wakeLock: build(WakeLock, { kind: 'lock' }),
    releaseAll: () => { for (const id in held) release(held[id]); },
  }, null);
})
