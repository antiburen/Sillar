// CSS Custom Highlight API: `Highlight`, `HighlightRegistry` y `CSS.highlights`. Aqui van los dos
// objetos; lo que hay que pintar se le deja al motor con `changed()` cada vez que algo cambia en
// un resaltado registrado. Corre la primera vez que la pagina usa algo de aqui.
(changed, hit, O, ran) => {
  'use strict';
  const apply = O['Reflect.apply'], dp = O['Object.defineProperty'], setProto = O['Object.setPrototypeOf'];
  const getProto = O['Object.getPrototypeOf'], create = O['Object.create'];
  const TE = O.TypeError, WM = O.WeakMap, wmGet = O['WeakMap.get'], wmSet = O['WeakMap.set'];
  const SetC = O.Set, MapC = O.Map;
  const sAdd = O['Set.add'], sHas = O['Set.has'], sDelete = O['Set.delete'], sClear = O['Set.clear'], sValues = O['Set.values'], sSize = O['Set.size'];
  const mGet = O['Map.get'], mHas = O['Map.has'], mSet = O['Map.set'], mDelete = O['Map.delete'], mClear = O['Map.clear'], mEntries = O['Map.entries'], mSize = O['Map.size'];
  const setNext = O['SetIterator.next'], mapNext = O['MapIterator.next'];
  const iterKey = O.Symbol.iterator, tagKey = O.Symbol.toStringTag;
  const startContainer = O['AbstractRange.startContainer'], startOffset = O['AbstractRange.startOffset'];
  const endContainer = O['AbstractRange.endContainer'], endOffset = O['AbstractRange.endOffset'];
  const nil = () => setProto([], null);
  const push = (list, v) => { list[list.length] = v; };
  const own = (list, v) => dp(list, list.length, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true });
  const hidden = (o, k, v) => dp(o, k, { __proto__: null, value: v, writable: true, configurable: true });

  const S = new WM();
  const HIGHLIGHT = 1, REGISTRY = 2, ITER = 3;
  const make = (o, s) => { setProto(s, null); apply(wmSet, S, [o, s]); return o; };
  const need = (o, is) => { const s = apply(wmGet, S, [o]); if (!s || s.is !== is) throw new TE('Illegal invocation'); return s; };
  const failed = (what, on, why) => new TE("Failed to execute '" + what + "' on '" + on + "': " + why);
  const required = (got, needed, what, on) => {
    if (got < needed) throw failed(what, on, needed + (needed === 1 ? ' argument' : ' arguments') + ' required, but only ' + got + ' present.');
  };
  const isRange = v => {
    if (v === null || typeof v !== 'object') return false;
    try { apply(startContainer, v, []); return true; } catch (e) { return false; }
  };
  const NOT_RANGE = "parameter 1 is not of type 'AbstractRange'.";

  // Los iteradores de las dos clases recorren en vivo el `Set` o el `Map` de dentro.
  const iteratorPrototype = getProto(getProto((function* () {}).prototype));
  const iteratorClass = (name, next) => {
    const proto = create(iteratorPrototype);
    const method = {
      next() {
        const it = need(this, ITER);
        if (it.name !== name) throw new TE('Illegal invocation');
        const r = apply(next, it.inner, []);
        if (r.done || it.kind === null) return { value: r.value, done: r.done };
        const value = it.kind === 'keys' ? r.value[0] : it.kind === 'values' ? r.value[1] : it.kind === 'entries' ? [r.value[0], r.value[1]] : [r.value, r.value];
        return { value, done: false };
      }
    }.next;
    dp(proto, 'next', { __proto__: null, value: method, writable: true, enumerable: true, configurable: true });
    dp(proto, tagKey, { __proto__: null, value: name + ' Iterator', configurable: true });
    return (inner, kind) => make(create(proto), { is: ITER, name, inner, kind });
  };
  const highlightIterator = iteratorClass('Highlight', setNext);
  const registryIterator = iteratorClass('HighlightRegistry', mapNext);

  // ---- el registro, y lo que se pinta de el ----

  const registered = new MapC();
  // De abajo arriba: por prioridad y, a igual prioridad, por orden de registro. Con `max`, solo
  // los `max` de arriba.
  const ordered = max => {
    const out = nil(), it = apply(mEntries, registered, []);
    for (let r = apply(mapNext, it, []); !r.done; r = apply(mapNext, it, [])) {
      const name = r.value[0], highlight = r.value[1], priority = need(highlight, HIGHLIGHT).priority;
      if (max > 0 && out.length === max) {
        if (priority < out[0].priority) continue;
        for (let k = 1; k < max; k++) out[k - 1] = out[k];
        out.length = max - 1;
      }
      let at = out.length;
      while (at > 0 && out[at - 1].priority > priority) { out[at] = out[at - 1]; at--; }
      out[at] = { __proto__: null, name, highlight, priority };
    }
    return out;
  };
  const ranges = highlight => {
    const out = [], it = apply(sValues, need(highlight, HIGHLIGHT).set, []);
    for (let r = apply(setNext, it, []); !r.done; r = apply(setNext, it, [])) own(out, r.value);
    return out;
  };
  // La lista que se pinta se hace cuando el motor la pide, no en cada cambio: anadir muchos rangos
  // uno a uno no la copia cada vez. `work` cuenta los rangos copiados en ella.
  let work = 0;
  const build = (maxNames, maxRanges) => {
    const list = ordered(maxNames), out = [];
    let left = maxRanges;
    for (let i = 0; i < list.length; i++) {
      const some = [], entry = [], it = apply(sValues, need(list[i].highlight, HIGHLIGHT).set, []);
      for (let r; left > 0 && !(r = apply(setNext, it, [])).done; left--, work++) own(some, r.value);
      own(entry, list[i].name);
      own(entry, some);
      own(out, entry);
    }
    return out;
  };
  const publish = () => { changed(); };
  const touched = s => { if (s.users > 0) publish(); };

  // ---- Highlight ----

  const TYPES = { __proto__: null, highlight: true, 'spelling-error': true, 'grammar-error': true };
  class Highlight {
    constructor(...initial) {
      const set = new SetC();
      for (let i = 0; i < initial.length; i++) {
        if (!isRange(initial[i])) throw new TE("Failed to construct 'Highlight': parameter " + (i + 1) + " is not of type 'AbstractRange'.");
        apply(sAdd, set, [initial[i]]);
      }
      make(this, { is: HIGHLIGHT, set, priority: 0, type: 'highlight', users: 0 });
    }
    get priority() { return need(this, HIGHLIGHT).priority; }
    set priority(v) {
      const s = need(this, HIGHLIGHT);
      s.priority = v | 0;
      touched(s);
    }
    get type() { return need(this, HIGHLIGHT).type; }
    set type(v) {
      const s = need(this, HIGHLIGHT), type = '' + v;
      if (TYPES[type]) s.type = type;
    }
    get size() { return apply(sSize, need(this, HIGHLIGHT).set, []); }
    add(range) {
      const s = need(this, HIGHLIGHT);
      required(arguments.length, 1, 'add', 'Highlight');
      if (!isRange(range)) throw failed('add', 'Highlight', NOT_RANGE);
      apply(sAdd, s.set, [range]);
      touched(s);
      return this;
    }
    clear() {
      const s = need(this, HIGHLIGHT);
      apply(sClear, s.set, []);
      touched(s);
    }
    delete(range) {
      const s = need(this, HIGHLIGHT);
      required(arguments.length, 1, 'delete', 'Highlight');
      if (!isRange(range)) throw failed('delete', 'Highlight', NOT_RANGE);
      const had = apply(sDelete, s.set, [range]);
      if (had) touched(s);
      return had;
    }
    entries() { return highlightIterator(apply(sValues, need(this, HIGHLIGHT).set, []), 'pairs'); }
    forEach(callback, thisArg = undefined) {
      const s = need(this, HIGHLIGHT);
      required(arguments.length, 1, 'forEach', 'Highlight');
      if (typeof callback !== 'function') throw failed('forEach', 'Highlight', "parameter 1 is not of type 'Function'.");
      const it = apply(sValues, s.set, []);
      for (let r = apply(setNext, it, []); !r.done; r = apply(setNext, it, [])) apply(callback, thisArg, [r.value, r.value, this]);
    }
    has(range) {
      const s = need(this, HIGHLIGHT);
      required(arguments.length, 1, 'has', 'Highlight');
      if (!isRange(range)) throw failed('has', 'Highlight', NOT_RANGE);
      return apply(sHas, s.set, [range]);
    }
    values() { return highlightIterator(apply(sValues, need(this, HIGHLIGHT).set, []), null); }
  }

  // ---- HighlightRegistry ----

  const released = highlight => { need(highlight, HIGHLIGHT).users--; };
  class HighlightRegistry {
    constructor() { throw new TE("Failed to construct 'HighlightRegistry': Illegal constructor"); }
    get size() { need(this, REGISTRY); return apply(mSize, registered, []); }
    clear() {
      need(this, REGISTRY);
      if (apply(mSize, registered, []) === 0) return;
      const it = apply(mEntries, registered, []);
      for (let r = apply(mapNext, it, []); !r.done; r = apply(mapNext, it, [])) released(r.value[1]);
      apply(mClear, registered, []);
      publish();
    }
    delete(name) {
      need(this, REGISTRY);
      required(arguments.length, 1, 'delete', 'HighlightRegistry');
      const key = '' + name, old = apply(mGet, registered, [key]);
      if (old === undefined) return false;
      released(old);
      apply(mDelete, registered, [key]);
      publish();
      return true;
    }
    entries() { need(this, REGISTRY); return registryIterator(apply(mEntries, registered, []), 'entries'); }
    forEach(callback, thisArg = undefined) {
      need(this, REGISTRY);
      required(arguments.length, 1, 'forEach', 'HighlightRegistry');
      if (typeof callback !== 'function') throw failed('forEach', 'HighlightRegistry', "parameter 1 is not of type 'Function'.");
      const it = apply(mEntries, registered, []);
      for (let r = apply(mapNext, it, []); !r.done; r = apply(mapNext, it, [])) apply(callback, thisArg, [r.value[1], r.value[0], this]);
    }
    get(name) {
      need(this, REGISTRY);
      required(arguments.length, 1, 'get', 'HighlightRegistry');
      return apply(mGet, registered, ['' + name]);
    }
    has(name) {
      need(this, REGISTRY);
      required(arguments.length, 1, 'has', 'HighlightRegistry');
      return apply(mHas, registered, ['' + name]);
    }
    keys() { need(this, REGISTRY); return registryIterator(apply(mEntries, registered, []), 'keys'); }
    set(name, highlight) {
      need(this, REGISTRY);
      required(arguments.length, 2, 'set', 'HighlightRegistry');
      const key = '' + name;
      const s = apply(wmGet, S, [highlight]);
      if (!s || s.is !== HIGHLIGHT) throw failed('set', 'HighlightRegistry', "parameter 2 is not of type 'Highlight'.");
      const old = apply(mGet, registered, [key]);
      if (old !== undefined) released(old);
      s.users++;
      apply(mSet, registered, [key, highlight]);
      publish();
      return this;
    }
    values() { need(this, REGISTRY); return registryIterator(apply(mEntries, registered, []), 'values'); }
    highlightsFromPoint(x, y) {
      need(this, REGISTRY);
      required(arguments.length, 2, 'highlightsFromPoint', 'HighlightRegistry');
      const px = +x, py = +y, out = [], list = ordered(0);
      // El de arriba primero.
      for (let i = list.length - 1; i >= 0; i--) {
        const all = ranges(list[i].highlight), found = [];
        for (let k = 0; k < all.length; k++) if (hit(all[k], px, py)) own(found, all[k]);
        if (found.length > 0) own(out, { highlight: list[i].highlight, ranges: found });
      }
      return out;
    }
  }

  const ORDER = {
    __proto__: null,
    Highlight: 'priority type size add clear delete entries forEach has keys values',
    HighlightRegistry: 'size clear delete entries forEach get has keys set values highlightsFromPoint'
  };
  hidden(Highlight.prototype, 'keys', Highlight.prototype.values);
  const classes = [Highlight, HighlightRegistry], exposed = create(null);
  for (let i = 0; i < 2; i++) {
    const C = classes[i], names = apply(O['String.split'], ORDER[C.name], [' ']);
    for (let k = 0; k <= names.length; k++) {
      // Al final, `constructor`.
      const name = k < names.length ? names[k] : 'constructor';
      // Sin prototipo: al volver a definirla no se lee nada de `Object.prototype`.
      const d = setProto(O['Reflect.getOwnPropertyDescriptor'](C.prototype, name), null);
      delete C.prototype[name];
      if (name !== 'constructor') d.enumerable = true;
      O['Reflect.defineProperty'](C.prototype, name, d);
    }
    hidden(C.prototype, iterKey, i === 0 ? C.prototype.values : C.prototype.entries);
    dp(C.prototype, tagKey, { __proto__: null, value: C.name, configurable: true });
    exposed[C.name] = C;
  }
  const registry = make(create(HighlightRegistry.prototype), { is: REGISTRY });
  exposed.registry = () => registry;
  exposed.build = build;
  exposed.work = () => work;
  ran('rsm:highlights', null);
  return exposed;
}
