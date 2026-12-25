// `DataTransfer`, `DataTransferItemList` y `DataTransferItem`: los que crean los scripts
// (`new DataTransfer()`) y los de los eventos del portapapeles y de arrastrar. Devuelve lo que
// el navegador necesita para estos (`make`, `drag`, `push`, `state`, `seal`, `read`).
(lazy, ran, fileList) => {
  'use strict';
  // Nada se busca al usarlo (la pagina podria cambiarlo y ver los datos): se toma al cargar.
  const g = globalThis, O = Object, create = O.create, freeze = O.freeze, dp = O.defineProperty, setProto = O.setPrototypeOf, apply = Reflect.apply, rget = Reflect.get, rhas = Reflect.has;
  const S = new WeakMap(), TE = TypeError, DOMEx = g.DOMException, Str = String, FileC = g.File, U8 = g.Uint8Array, ProxyC = Proxy, later = g.queueMicrotask, iterator = Symbol.iterator;
  const lower = Str.prototype.toLowerCase, slice = Str.prototype.slice, exec = RegExp.prototype.exec, DIGITS = /^\d+$/; S.get = S.get; S.set = S.set;
  // Un `File`, tambien de otro documento del agente (`instanceof` no vale entre realms): la marca la
  // mira el getter, y la etiqueta lo distingue de un `Blob` a secas.
  const blobSize = O.getOwnPropertyDescriptor(g.Blob.prototype, 'size').get, tagOf = O.prototype.toString;
  const isFile = v => {
    if (typeof v !== 'object' || v === null) return false;
    try { apply(blobSize, v, []); } catch (e) { return false; }
    return v instanceof FileC || apply(tagOf, v, []) === '[object File]';
  };
  const nil = () => setProto([], null), add = (a, v) => { a[a.length] = v; };  // Listas sin prototipo.
  const keep = (l, f) => { const out = nil(); for (let i = 0; i < l.length; i++) if (f(l[i], i)) add(out, l[i]); return out; };
  const first = (l, f) => { for (let i = 0; i < l.length; i++) if (f(l[i])) return l[i]; return null; };
  const shown = (l, f) => { const out = []; for (let i = 0; i < l.length; i++) dp(out, i, { __proto__: null, value: f(l[i]), enumerable: true }); return freeze(out); };
  const one = v => ({ __proto__: null, [iterator]() { let n = 0; return { __proto__: null, next: () => ({ __proto__: null, done: n++ > 0, value: v }) }; } });
  const st = o => { const s = S.get(o); if (!s) throw new TE('Illegal invocation'); return s; };
  // El formato pedido, en minusculas y sin espacios alrededor.
  const space = c => c === ' ' || c === '\t' || c === '\n' || c === '\r' || c === '\f';
  const format = t => {
    t = apply(lower, Str(t), []);
    let a = 0, z = t.length;
    while (a < z && space(t[a])) a++;
    while (z > a && space(t[z - 1])) z--;
    return apply(slice, t, [a, z]);
  };
  const full = t => t === 'text' ? 'text/plain' : t === 'url' ? 'text/uri-list' : t, norm = t => full(format(t));
  // `getData('url')`: la primera direccion de la lista, sin comentarios (sin expresiones
  // regulares, que la pagina puede interceptar).
  const firstUrl = v => {
    for (let i = 0, start = 0; i <= v.length; i++) {
      if (i < v.length && v[i] !== '\n' && v[i] !== '\r') continue;
      if (i > start && v[start] !== '#') return apply(slice, v, [start, i]);
      start = i + 1;
    }
    return '';
  };
  const toStringTag = Symbol.toStringTag;
  const tag = (C, n) => dp(C.prototype, toStringTag, { __proto__: null, value: n, configurable: true });

  // Las clases, al primer uso: una pagina sin portapapeles ni `new DataTransfer()` no las paga. Lo
  // que corre entonces no busca nada en lo que la pagina pueda haber cambiado.
  const NAMES = ['DataTransfer', 'DataTransferItemList', 'DataTransferItem'];
  const values = [][Symbol.iterator], iteratorKey = Symbol.iterator;
  let built;
  const loaded = () => built || (built = build());
  const build = () => {
    class DataTransferItem {
      constructor() { throw new TE('Illegal constructor'); }
      get kind() { const s = st(this); return off(s) ? '' : s.kind; }
      get type() { const s = st(this); return off(s) ? '' : s.type; }
      getAsString(cb) {
        const s = st(this);
        if (off(s) || s.kind !== 'string' || s.hidden || typeof cb !== 'function') return;
        const v = s.data;
        later(() => cb(v));
      }
      getAsFile() { const s = st(this); return !off(s) && s.kind === 'file' ? s.data : null; } }
    // Desactivado: ya no esta en la lista o sus datos ya no se ven.
    const off = s => s.gone || s.owner.mode === 'none';
    const item = (owner, kind, type, data, hidden) => { const i = create(DataTransferItem.prototype); S.set(i, { owner, kind, type, data, hidden, gone: false }); return i; };
    // Quita de la lista lo que cumple `f`; `seen` son los `types` ya dados, hasta que algo cambie.
    const drop = (s, f) => {
      const n = s.list.length;
      s.list = keep(s.list, (i, k) => !f(i, k) || !(S.get(i).gone = true));
      if (s.list.length !== n) s.seen = null;
    };
    const isString = i => S.get(i).kind === 'string', textOf = (l, t) => first(l, i => isString(i) && S.get(i).type === t), append = (s, i) => { add(s.list, i); s.seen = null; return i; };

    class DataTransferItemList {
      constructor() { throw new TE('Illegal constructor'); }
      get length() { const s = st(this); return s.mode === 'none' ? 0 : s.list.length; }
      add(data, type) {
        const s = st(this);
        if (s.mode !== 'rw') return null;
        if (isFile(data)) return append(s, item(s, 'file', data.type, data));
        if (type === undefined) throw new TE("Failed to execute 'add' on 'DataTransferItemList': 2 arguments required.");
        const t = norm(type);
        if (textOf(s.list, t)) throw new DOMEx(`An item already exists for type '${t}'.`, 'NotSupportedError');
        return append(s, item(s, 'string', t, Str(data)));
      }
      remove(i) {
        const s = st(this), at = i >>> 0;
        if (s.mode !== 'rw') throw new DOMEx("Failed to execute 'remove' on 'DataTransferItemList': The list is not writable.", 'InvalidStateError');
        drop(s, (_, k) => k === at);
      }
      clear() { const s = st(this); if (s.mode === 'rw') drop(s, () => true); } }
    // La lista se indexa como un array (`items[0]`).
    const listFor = s => {
      const l = create(DataTransferItemList.prototype), index = k => typeof k === 'string' && apply(exec, DIGITS, [k]) !== null;
      S.set(l, s);
      const p = new ProxyC(l, {
        __proto__: null,
        get(t, k) { if (index(k)) return s.mode === 'none' || +k >= s.list.length ? undefined : s.list[+k]; return rget(t, k, t); },
        has(t, k) { if (index(k)) return s.mode !== 'none' && +k < s.list.length; return rhas(t, k); },
      });
      S.set(p, s);
      return p;
    };

    const EFFECTS = ['none', 'copy', 'link', 'move'], ALLOWED = ['none', 'copy', 'copyLink', 'copyMove', 'link', 'linkMove', 'move', 'all', 'uninitialized'];
    class DataTransfer {
      constructor() {
        S.set(this, { list: nil(), drop: 'none', allowed: 'none', items: null, mode: 'rw', drag: false, seen: null });
      }
      get items() { const s = st(this); return s.items || (s.items = listFor(s)); }
      get types() {
        const s = st(this);
        if (s.mode === 'none') return freeze([]);
        if (s.seen) return s.seen;
        const t = keep(s.list, isString);
        for (let i = 0; i < t.length; i++) t[i] = S.get(t[i]).type;
        if (first(s.list, i => !isString(i))) add(t, 'Files'); return s.seen = shown(t, x => x);
      }
      get files() {
        const s = st(this), l = s.mode === 'none' ? nil() : keep(s.list, i => !isString(i));
        for (let i = 0; i < l.length; i++) l[i] = S.get(l[i]).data;
        return fileList(l);
      }
      get dropEffect() { return st(this).drop; }
      set dropEffect(v) { const s = st(this); if (first(EFFECTS, e => e === v)) s.drop = v; }
      get effectAllowed() { return st(this).allowed; }
      set effectAllowed(v) {
        const s = st(this);
        // Al arrastrar, solo al empezar (`dragstart`).
        if ((!s.drag || s.mode === 'rw') && first(ALLOWED, e => e === v)) s.allowed = v;
      }
      getData(type) {
        const s = st(this), raw = format(type), t = full(raw), i = s.mode !== 'none' && textOf(s.list, t), v = i ? S.get(i).data : '';
        return raw === 'url' ? firstUrl(v) : v;
      }
      setData(type, data) {
        const s = st(this), t = norm(type);
        if (s.mode !== 'rw') return;
        drop(s, i => isString(i) && S.get(i).type === t);
        append(s, item(s, 'string', t, Str(data)));
      }
      clearData(type) {
        const s = st(this);
        if (s.mode !== 'rw') return;
        const t = type === undefined ? null : norm(type);
        drop(s, i => isString(i) && (t === null || S.get(i).type === t));
      }
      setDragImage() { st(this); } }

    dp(DataTransferItemList.prototype, iteratorKey, { __proto__: null, value: values, writable: true, configurable: true });
    const classes = { __proto__: null, DataTransfer, DataTransferItemList, DataTransferItem };
    // El `clipboardData` de un evento (`readonly`: el de `paste`); `png`: la imagen, como `image.png`.
    const make = (text, html, png, readonly) => {
      const d = new DataTransfer(), s = S.get(d);
      if (typeof text === 'string') add(s.list, item(s, 'string', 'text/plain', text));
      if (typeof html === 'string') add(s.list, item(s, 'string', 'text/html', html));
      if (png !== undefined) add(s.list, item(s, 'file', 'image/png', new FileC(one(new U8(png)), 'image.png', { __proto__: null, type: 'image/png' })));
      s.mode = readonly ? 'ro' : 'rw';
      return d;
    };
    const seal = d => { S.get(d).mode = 'none'; }; // Terminado el evento, sus datos dejan de verse.
    // El `dataTransfer` de un suceso de arrastre. `mode`: 'rw' al empezar, 'ro' al soltar y 'pr'
    // en los demas, que solo ven los tipos (los datos ni llegan).
    const drag = (allowed, drop, mode) => {
      const d = new DataTransfer(), s = S.get(d);
      s.allowed = allowed; s.drop = drop; s.mode = mode; s.drag = true;
      return d;
    };
    const push = (d, type, data) => { const s = S.get(d); append(s, item(s, 'string', type, data, s.mode === 'pr')); };
    // Como quedo: [effectAllowed, dropEffect, tipo, datos, tipo, datos...].
    const state = d => {
      const s = S.get(d), out = nil();
      add(out, s.allowed); add(out, s.drop);
      for (let i = 0; i < s.list.length; i++) {
        const x = S.get(s.list[i]);
        if (x.kind === 'string') { add(out, x.type); add(out, x.data); }
      }
      return out;
    };
    // Lo que los oyentes de `copy` o `cut` pusieron: (texto, HTML), `undefined` lo que no.
    const read = d => {
      const out = [undefined, undefined];
      for (let i = 0, l = S.get(d).list; i < l.length; i++) {
        const x = S.get(l[i]);
        if (x.type === 'text/plain') out[0] = x.data; else if (x.type === 'text/html') out[1] = x.data;
      }
      return out;
    };
    const is = d => S.has(d);
      for (let i = 0; i < NAMES.length; i++) tag(classes[NAMES[i]], NAMES[i]);
      ran('datatransfer', classes);
      return { __proto__: null, classes, make, drag, push, state, seal, read, is };
  };
  for (let i = 0; i < NAMES.length; i++) {
    const name = NAMES[i];
    lazy(g, name, () => loaded().classes[name]);
  }
  // Para el navegador. Sin el guion cargado no hay ningun `DataTransfer` que reconocer.
  return {
    __proto__: null,
    make: (text, html, png, readonly) => loaded().make(text, html, png, readonly),
    drag: (allowed, drop, mode) => loaded().drag(allowed, drop, mode),
    push: (d, type, data) => loaded().push(d, type, data),
    state: d => loaded().state(d),
    seal: d => loaded().seal(d),
    read: d => loaded().read(d),
    is: d => built !== undefined && built.is(d),
  };
}
