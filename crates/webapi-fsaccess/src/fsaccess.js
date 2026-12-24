// Los selectores de archivos, los FileSystem*Handle y el escritor sobre las primitivas de
// `lib.rs` (N). Lo que se puede abrir, leer y cambiar lo decide el navegador. `W` son las funciones
// de fabrica (`originals.rs`): se carga cuando la pagina ya ha corrido.
(function (N, W) {
  'use strict';
  const dp = (o, k, d) => W['Object.defineProperty'](o, k, W['Object.setPrototypeOf'](d, null)), apply = W['Reflect.apply'];
  const setProto = W['Object.setPrototypeOf'], create = W['Object.create'], getProto = W['Object.getPrototypeOf'];
  const ownKeys = W['Reflect.ownKeys'], split = W['String.split'], indexOf = W['String.indexOf'];
  const TE = W.TypeError, P = W.Promise, DOMEx = W.DOMException;
  const resolved = W['Promise.resolve'], rejected = W['Promise.reject'], then = W['Promise.then'];
  const WM = W.WeakMap, wmGet = W['WeakMap.get'], wmSet = W['WeakMap.set'];
  const MapC = W.Map, mGet = W['Map.get'], mSet = W['Map.set'], mDel = W['Map.delete'];
  const tagSym = W.Symbol.toStringTag, asyncSym = W.Symbol.asyncIterator;
  const streams = N.streams();
  // Lo que se manda de una vez al navegador.
  const CHUNK = 1 << 20, MAX_SAFE = 9007199254740991;
  // Lo que el usuario dejo cambiar, por numero.
  const writable = new MapC();

  const isObject = v => v !== null && (typeof v === 'object' || typeof v === 'function');
  const promised = f => { try { return f(); } catch (e) { return apply(rejected, P, [e]); } };
  const value = v => apply(resolved, P, [v]);
  // Las promesas internas (nunca salen a la pagina) llevan `then` y `constructor` propios: ni al
  // escucharlas ni al cumplir otra con ellas se consulta nada que la pagina pueda cambiar.
  const NONE = { __proto__: null, value: undefined, configurable: true }, THEN = { __proto__: null, value: then, configurable: true };
  const sealed = p => { dp(p, 'constructor', NONE); dp(p, 'then', THEN); return p; };
  const after = (p, ok, no) => apply(then, sealed(p), [ok, no]);

  const MESSAGES = {
    __proto__: null,
    AbortError: 'The user aborted a request.',
    NotFoundError: 'A requested file or directory could not be found at the time an operation was processed.',
    TypeMismatchError: 'The path supplied exists, but was not an entry of requested type.',
    NotAllowedError: 'The request is not allowed by the user agent or the platform in the current context.',
    NotReadableError: 'The requested file could not be read, typically due to permission problems that have occurred after a reference to a file was acquired.',
    SecurityError: 'Cross origin sub frames are not allowed to use the file system.',
    QuotaExceededError: 'The operation would exceed the storage limit for files written by pages.',
    NoModificationAllowedError: 'An attempt was made to modify an object where modifications are not allowed.',
    InvalidModificationError: 'The object can not be modified in this way.',
    InvalidStateError: 'An operation that depends on state cached in an interface object was made but the state had changed since it was read from disk.',
  };
  const failure = name => {
    if (name === 'TypeError') return new TE('Name is not allowed.');
    if (name === 'Busy') return new DOMEx('File picker already active.', 'NotAllowedError');
    return new DOMEx(MESSAGES[name], name);
  };

  // Peticiones sin contestar, por numero.
  const pending = new MapC();
  // `on(tipo, valor, mas)` devuelve `[resultado]` cuando esta todo.
  const ask = (id, on) => new P((res, rej) => {
    if (id === 0) rej(failure('NotAllowedError'));
    else apply(mSet, pending, [id, { __proto__: null, res, rej, on }]);
  });

  const D = new WM();
  const data = o => {
    const d = isObject(o) ? apply(wmGet, D, [o]) : undefined;
    if (d === undefined) throw new TE('Illegal invocation');
    return d;
  };
  const directory = o => {
    const d = data(o);
    if (d.kind !== 'directory') throw new TE('Illegal invocation');
    return d;
  };
  // Las rutas son listas sin prototipo: nada de la pagina se cuela al escribirlas.
  const list = () => setProto([], null);
  const below = (path, name) => {
    const out = list();
    for (let i = 0; i < path.length; i++) out[i] = path[i];
    out[path.length] = name;
    out.length = path.length + 1;
    return out;
  };
  const make = (isDirectory, name, root, path) => {
    const h = N.blank();
    setProto(h, (isDirectory ? FileSystemDirectoryHandle : FileSystemFileHandle).prototype);
    apply(wmSet, D, [h, { __proto__: null, kind: isDirectory ? 'directory' : 'file', name, root, path }]);
    return h;
  };

  const required = (args, n, method) => {
    if (args.length < n) throw new TE("Failed to execute '" + method + "': " + n + ' argument required, but only ' + args.length + ' present.');
  };
  const handle = (v, method) => {
    const d = isObject(v) ? apply(wmGet, D, [v]) : undefined;
    if (d === undefined) throw new TE("Failed to execute '" + method + "': parameter 1 is not of type 'FileSystemHandle'.");
    return d;
  };
  const relation = (d, o) => ask(N.relate(d.root, d.path, o.root, o.path), (kind, names) => [names]);
  const mode = descriptor => {
    if (descriptor !== undefined && descriptor !== null && !isObject(descriptor)) throw new TE('The provided value is not of type FileSystemHandlePermissionDescriptor.');
    const m = descriptor === undefined || descriptor === null || descriptor.mode === undefined ? 'read' : `${descriptor.mode}`;
    if (m !== 'read' && m !== 'readwrite') throw new TE("The provided value '" + m + "' is not a valid enum value of type FileSystemPermissionMode.");
    return m;
  };

  class FileSystemHandle {
    constructor() { throw new TE('Illegal constructor'); }
    get kind() { return data(this).kind; }
    get name() { return data(this).name; }
    isSameEntry(other) {
      return promised(() => {
        const d = data(this);
        required(arguments, 1, 'isSameEntry');
        const o = handle(arguments.length ? arguments[0] : undefined, 'isSameEntry');
        if (d.kind !== o.kind) return value(false);
        return after(relation(d, o), names => names !== null && names.length === 0);
      });
    }
    queryPermission() {
      return promised(() => {
        const d = data(this);
        const read = mode(arguments.length ? arguments[0] : undefined) === 'read';
        return value(read || apply(mGet, writable, [d.root]) === true ? 'granted' : 'prompt');
      });
    }
    requestPermission() {
      return promised(() => {
        const d = data(this);
        if (mode(arguments.length ? arguments[0] : undefined) === 'read' || apply(mGet, writable, [d.root]) === true) return value('granted');
        if (!N.gesture()) throw new DOMEx("Failed to execute 'requestPermission' on 'FileSystemHandle': User activation is required to request permissions.", 'SecurityError');
        return new P((res, rej) => { after(grant(d.root), () => res('granted'), () => res('denied')); });
      });
    }
  }

  // Pregunta al usuario si deja cambiar lo abierto `root`.
  const grant = root => ask(N.grant(root), () => { apply(mSet, writable, [root, true]); return [true]; });
  // `then` cuando se puede cambiar `root`, preguntando antes si hace falta.
  const changing = (root, then) => {
    if (apply(mGet, writable, [root]) === true) return then();
    if (!N.gesture()) throw failure('NotAllowedError');
    // Lo que se llama no devuelve promesas: cumplir otra con una sin sellar pediria su `then`.
    return new P((res, rej) => { after(grant(root), () => { after(then(), res, rej); }, rej); });
  };

  // Un entero sin signo de la pagina (`[EnforceRange]`).
  const integer = (v, what) => {
    const n = +v;
    if (!(n >= 0 && n <= MAX_SAFE)) throw new TE("Failed to execute 'write' on 'FileSystemWritableFileStream': The value of " + what + ' is out of range.');
    return n - n % 1;
  };
  // Los bytes de `blob` en `at`, trozo a trozo desde el byte `from`.
  const put = (w, at, blob, size, from) => {
    if (from >= size) return value(undefined);
    const sent = new P((res, rej) => {
      N.write(w.id, at + from, blob, from, id => { after(ask(id, () => [undefined]), res, rej); });
    });
    return new P((res, rej) => { after(sent, () => { after(put(w, at, blob, size, from + CHUNK), res, rej); }, rej); });
  };
  // Lo que hace un `write` con `chunk`: datos o `{type, data, position, size}`.
  const command = (w, chunk) => {
    let data = N.data(chunk), type = 'write', position, size;
    if (data === null) {
      const params = isObject(chunk) ? chunk : { __proto__: null };
      const given = params.data;
      position = params.position;
      size = params.size;
      type = `${params.type}`;
      if (type === 'write') {
        data = given === undefined || given === null ? null : N.data(given);
        if (data === null) throw new TE("Failed to execute 'write' on 'FileSystemWritableFileStream': Invalid params passed. write requires a data argument");
      } else if (type === 'seek') {
        if (position === undefined || position === null) throw new TE("Failed to execute 'write' on 'FileSystemWritableFileStream': Invalid params passed. seek requires a position argument");
      } else if (type === 'truncate') {
        if (size === undefined || size === null) throw new TE("Failed to execute 'write' on 'FileSystemWritableFileStream': Invalid params passed. truncate requires a size argument");
      } else {
        throw new TE("Failed to execute 'write' on 'FileSystemWritableFileStream': The provided value '" + type + "' is not a valid enum value of type WriteCommandType.");
      }
    }
    if (type === 'seek') {
      w.at = integer(position, 'position');
      return value(undefined);
    }
    if (type === 'truncate') {
      const to = integer(size, 'size');
      return ask(N.truncate(w.id, to), () => { if (w.at > to) w.at = to; return [undefined]; });
    }
    const at = position === undefined || position === null ? w.at : integer(position, 'position');
    const length = data[1];
    return new P((res, rej) => { after(put(w, at, data[0], length, 0), () => { w.at = at + length; res(); }, rej); });
  };

  const WR = new WM();
  class FileSystemWritableFileStream {
    constructor() { throw new TE('Illegal constructor'); }
    write(data) {
      return promised(() => {
        required(arguments, 1, 'write');
        return streams.write(this, arguments.length ? arguments[0] : undefined);
      });
    }
    seek(position) {
      return promised(() => {
        required(arguments, 1, 'seek');
        return streams.write(this, { __proto__: null, type: 'seek', position: integer(arguments.length ? arguments[0] : undefined, 'position') });
      });
    }
    truncate(size) {
      return promised(() => {
        required(arguments, 1, 'truncate');
        return streams.write(this, { __proto__: null, type: 'truncate', size: integer(arguments.length ? arguments[0] : undefined, 'size') });
      });
    }
  }
  setProto(FileSystemWritableFileStream.prototype, streams.base.prototype);
  setProto(FileSystemWritableFileStream, streams.base);
  dp(FileSystemWritableFileStream.prototype, tagSym, { value: 'FileSystemWritableFileStream', configurable: true });

  // El flujo de un escritor ya abierto, que mide `id`. Un fallo al escribir lo descarta.
  const stream = id => {
    const w = { __proto__: null, id, at: 0 };
    const nothing = () => [undefined];
    const discard = () => ask(N.discard(id), nothing);
    const write = chunk => sealed(new P((res, rej) => {
      const failed = e => { after(discard(), () => rej(e), () => rej(e)); };
      try { after(command(w, chunk), res, failed); } catch (e) { failed(e); }
    }));
    return streams.make(FileSystemWritableFileStream.prototype, write, () => sealed(ask(N.commit(id), nothing)), () => sealed(discard()));
  };

  class FileSystemFileHandle extends FileSystemHandle {
    getFile() {
      return promised(() => {
        const d = data(this);
        if (d.kind !== 'file') throw new TE('Illegal invocation');
        return ask(N.file(d.root, d.path), (kind, file) => [file]);
      });
    }
    createWritable() {
      return promised(() => {
        const d = data(this);
        if (d.kind !== 'file') throw new TE('Illegal invocation');
        const options = arguments.length ? arguments[0] : undefined;
        if (options !== undefined && options !== null && !isObject(options)) throw new TE("Failed to execute 'createWritable': The provided value is not of type FileSystemCreateWritableOptions.");
        const keep = options !== undefined && options !== null && !!options.keepExistingData;
        return changing(d.root, () => ask(N.writer(d.root, d.path, keep), (kind, id) => [stream(id)]));
      });
    }
  }

  const childOf = (self, args, isDirectory, method) => promised(() => {
    const d = directory(self);
    required(args, 1, method);
    const name = `${args[0]}`;
    const options = args.length > 1 ? args[1] : undefined;
    if (options !== undefined && options !== null && !isObject(options)) throw new TE("Failed to execute '" + method + "': The provided value is not of type options.");
    const found = () => [make(isDirectory, name, d.root, below(d.path, name))];
    if (options !== undefined && options !== null && options.create) return changing(d.root, () => ask(N.create(d.root, d.path, name, isDirectory), found));
    return ask(N.child(d.root, d.path, name, isDirectory), found);
  });

  // La iteracion de una carpeta: la lista se pide con el primer `next()`.
  const I = new WM();
  const AsyncIteratorPrototype = getProto(getProto(async function* () {}).prototype);
  const ITERATOR = create(AsyncIteratorPrototype);
  const result = (v, done) => ({ value: v, done });
  const step = s => {
    if (s.done) return result(undefined, true);
    if (s.entries === null) {
      const d = s.dir, all = list();
      let n = 0;
      const asked = ask(N.list(d.root, d.path), (kind, batch, more) => {
        for (let i = 0; i < batch.length; i++) all[n++] = batch[i];
        return more ? undefined : [all];
      });
      // Con ella se cumple el turno de quien la pidio.
      return sealed(after(asked, () => { all.length = n; s.entries = all; return step(s); }, e => { s.done = true; throw e; }));
    }
    if (s.at >= s.entries.length) {
      s.done = true;
      return result(undefined, true);
    }
    const e = s.entries[s.at++];
    const name = e[1];
    const item = () => make(e[2], name, s.dir.root, below(s.dir.path, name));
    return result(s.what === 1 ? name : s.what === 2 ? item() : [name, item()], false);
  };
  const state = o => {
    const s = isObject(o) ? apply(wmGet, I, [o]) : undefined;
    if (s === undefined) throw new TE('Illegal invocation');
    return s;
  };
  // Los turnos de un iterador van en fila; a la pagina se le da una promesa aparte.
  const chain = (s, f) => {
    const turn = sealed(after(s.tail, f, f));
    s.tail = turn;
    return new P((res, rej) => { after(turn, res, rej); });
  };
  const iteratorMethods = {
    next() {
      return promised(() => { const s = state(this); return chain(s, () => step(s)); });
    },
    return() {
      return promised(() => {
        const s = state(this), v = arguments.length ? arguments[0] : undefined;
        return chain(s, () => { s.done = true; return result(v, true); });
      });
    },
  };
  // Sin `for of`: el guion se carga cuando la pagina ya ha podido cambiar el iterador.
  const method = fn => ({ value: fn, writable: true, enumerable: true, configurable: true });
  dp(ITERATOR, 'next', method(iteratorMethods.next));
  dp(ITERATOR, 'return', method(iteratorMethods.return));
  dp(ITERATOR, tagSym, { value: 'FileSystemDirectoryHandle AsyncIterator', configurable: true });
  // `what`: 0 pares, 1 nombres, 2 entradas.
  const iterate = (self, what) => {
    const d = directory(self);
    const it = create(ITERATOR);
    apply(wmSet, I, [it, { __proto__: null, dir: d, what, entries: null, at: 0, done: false, tail: value(undefined) }]);
    return it;
  };

  class FileSystemDirectoryHandle extends FileSystemHandle {
    getFileHandle(name) { return childOf(this, arguments, false, 'getFileHandle'); }
    getDirectoryHandle(name) { return childOf(this, arguments, true, 'getDirectoryHandle'); }
    removeEntry(name) {
      return promised(() => {
        const d = directory(this);
        required(arguments, 1, 'removeEntry');
        const entry = `${arguments.length ? arguments[0] : undefined}`;
        const options = arguments.length > 1 ? arguments[1] : undefined;
        if (options !== undefined && options !== null && !isObject(options)) throw new TE("Failed to execute 'removeEntry': The provided value is not of type FileSystemRemoveOptions.");
        const recursive = options !== undefined && options !== null && !!options.recursive;
        return changing(d.root, () => ask(N.remove(d.root, d.path, entry, recursive), () => [undefined]));
      });
    }
    resolve(possibleDescendant) {
      return promised(() => {
        const d = directory(this);
        required(arguments, 1, 'resolve');
        const o = handle(arguments.length ? arguments[0] : undefined, 'resolve');
        return after(relation(d, o), names => {
          if (names === null) return null;
          const out = [];
          for (let i = 0; i < names.length; i++) dp(out, i, { value: names[i], writable: true, enumerable: true, configurable: true });
          return out;
        });
      });
    }
    entries() { return iterate(this, 0); }
    keys() { return iterate(this, 1); }
    values() { return iterate(this, 2); }
  }
  dp(FileSystemDirectoryHandle.prototype, asyncSym, { value: FileSystemDirectoryHandle.prototype.entries, writable: true, configurable: true });
  dp(FileSystemHandle.prototype, tagSym, { value: 'FileSystemHandle', configurable: true });
  dp(FileSystemFileHandle.prototype, tagSym, { value: 'FileSystemFileHandle', configurable: true });
  dp(FileSystemDirectoryHandle.prototype, tagSym, { value: 'FileSystemDirectoryHandle', configurable: true });

  const dictionary = (v, method) => {
    if (v === undefined || v === null) return { __proto__: null };
    if (!isObject(v)) throw new TE("Failed to execute '" + method + "' on 'Window': The provided value is not of type options.");
    return v;
  };
  const invalid = text => new TE("Failed to execute file picker on 'Window': " + text);
  const extension = v => {
    const e = `${v}`;
    if (e.length < 2 || e[0] !== '.') throw invalid("Extension '" + e + "' must start with '.'.");
    if (e.length > 16) throw invalid("Extension '" + e + "' cannot exceed 16 characters.");
    if (e[e.length - 1] === '.') throw invalid("Extension '" + e + "' cannot end with '.'.");
    if (apply(indexOf, e, [',']) >= 0) throw invalid("Extension '" + e + "' contains invalid characters.");
    return e;
  };
  // `types` como la lista de un `accept`: tipos y extensiones separados por comas.
  const acceptOf = options => {
    const types = options.types;
    if (types === undefined) return '';
    let out = '';
    const add = v => { out += (out === '' ? '' : ',') + v; };
    for (const type of types) {
      const accept = dictionary(dictionary(type, 'showOpenFilePicker').accept, 'showOpenFilePicker');
      const keys = ownKeys(accept);
      for (let i = 0; i < keys.length; i++) {
        const key = keys[i];
        if (typeof key !== 'string') continue;
        const parts = apply(split, key, ['/']);
        if (parts.length !== 2 || parts[0] === '' || parts[1] === '' || apply(indexOf, key, [',']) >= 0 || apply(indexOf, key, [';']) >= 0) throw invalid('Invalid type: ' + key);
        add(key);
        const exts = accept[key];
        if (typeof exts === 'string') add(extension(exts));
        else for (const e of exts) add(extension(e));
      }
    }
    return out;
  };

  const picker = (method, open, on) => {
    if (!N.gesture()) throw new DOMEx("Failed to execute '" + method + "' on 'Window': Must be handling a user gesture to show a file picker.", 'SecurityError');
    return ask(open(), (kind, entries) => [on(entries)]);
  };
  const operations = {
    showSaveFilePicker() {
      return promised(() => {
        const o = dictionary(arguments.length ? arguments[0] : undefined, 'showSaveFilePicker');
        const suggested = o.suggestedName === undefined || o.suggestedName === null ? '' : `${o.suggestedName}`;
        const accept = acceptOf(o);
        if (o.excludeAcceptAllOption && accept === '') throw invalid('Needs at least one type to exclude the others.');
        return picker('showSaveFilePicker', () => N.save(suggested, accept), entries => {
          if (!entries.length) throw failure('NotFoundError');
          apply(mSet, writable, [entries[0][0], true]);
          return make(false, entries[0][1], entries[0][0], list());
        });
      });
    },
    showOpenFilePicker() {
      return promised(() => {
        const o = dictionary(arguments.length ? arguments[0] : undefined, 'showOpenFilePicker');
        const multiple = !!o.multiple;
        const accept = acceptOf(o);
        if (o.excludeAcceptAllOption && accept === '') throw invalid('Needs at least one type to exclude the others.');
        return picker('showOpenFilePicker', () => N.open(false, multiple, accept, false), entries => {
          const out = [];
          for (let i = 0; i < entries.length; i++) {
            const e = entries[i];
            dp(out, i, { value: make(false, e[1], e[0], list()), writable: true, enumerable: true, configurable: true });
          }
          return out;
        });
      });
    },
    showDirectoryPicker() {
      return promised(() => {
        const o = dictionary(arguments.length ? arguments[0] : undefined, 'showDirectoryPicker');
        const write = mode(o) === 'readwrite';
        return picker('showDirectoryPicker', () => N.open(true, false, '', write), entries => {
          if (!entries.length) throw failure('NotFoundError');
          if (write) apply(mSet, writable, [entries[0][0], true]);
          return make(true, entries[0][1], entries[0][0], list());
        });
      });
    },
  };

  return {
    FileSystemHandle,
    FileSystemFileHandle,
    FileSystemDirectoryHandle,
    FileSystemWritableFileStream,
    showSaveFilePicker: operations.showSaveFilePicker,
    showOpenFilePicker: operations.showOpenFilePicker,
    showDirectoryPicker: operations.showDirectoryPicker,
    answer(id, kind, v, more) {
      const r = apply(mGet, pending, [id]);
      if (r === undefined) return;
      if (kind === 'failed') {
        apply(mDel, pending, [id]);
        r.rej(failure(v));
        return;
      }
      const out = r.on(kind, v, more);
      if (out === undefined) return;
      apply(mDel, pending, [id]);
      r.res(out[0]);
    },
  };
});
