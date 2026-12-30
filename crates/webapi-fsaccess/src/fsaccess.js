// Los selectores de archivos, el sistema de archivos del origen, los FileSystem*Handle, el
// escritor, `FileSystemObserver` y el manejador sincrono sobre las primitivas de `lib.rs` y `access.rs` (N). Lo que se
// puede abrir, leer y cambiar lo decide el navegador. `W` son las funciones de fabrica
// (`originals.rs`): se carga cuando la pagina ya ha corrido. `SYNC`: es un worker dedicado.
(function (N, W, SYNC) {
  'use strict';
  const dp = (o, k, d) => W['Object.defineProperty'](o, k, W['Object.setPrototypeOf'](d, null)), apply = W['Reflect.apply'];
  const setProto = W['Object.setPrototypeOf'], create = W['Object.create'], getProto = W['Object.getPrototypeOf'];
  const ownKeys = W['Reflect.ownKeys'], split = W['String.split'], indexOf = W['String.indexOf'];
  const wellFormed = W['String.toWellFormed'];
  const TE = W.TypeError, P = W.Promise, DOMEx = W.DOMException;
  const resolved = W['Promise.resolve'], rejected = W['Promise.reject'], then = W['Promise.then'];
  const WM = W.WeakMap, wmGet = W['WeakMap.get'], wmSet = W['WeakMap.set'];
  const MapC = W.Map, mGet = W['Map.get'], mSet = W['Map.set'], mDel = W['Map.delete'];
  const tagSym = W.Symbol.toStringTag, asyncSym = W.Symbol.asyncIterator;
  const streams = N.streams();
  // Lo que se manda de una vez al navegador.
  const CHUNK = 1 << 20, MAX_SAFE = 9007199254740991;
  // Unidades de un nombre en el origen (`limits::MAX_FILE_NAME`, que va en bytes).
  const MAX_NAME = 1024;
  // Lo que el usuario dejo cambiar, por numero. El 0 es el sistema de archivos del origen.
  const writable = new MapC();
  apply(mSet, writable, [0, true]);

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
  const ORIGIN_QUOTA = 'The operation failed because it would cause the application to exceed its storage quota.';
  // Como empiezan los mensajes de un metodo.
  const at = (method, iface) => "Failed to execute '" + method + "' on '" + iface + "': ";
  // El error `name`; `where` (ver `at`) lo llevan los que Chrome dice asi, y `root` es de que.
  const failure = (name, where, root) => {
    if (name === 'TypeError') return new TE((where || '') + 'Name is not allowed.');
    if (name === 'Busy') return new DOMEx('File picker already active.', 'NotAllowedError');
    if (name === 'QuotaExceededError' && root === 0) return new DOMEx(ORIGIN_QUOTA, name);
    if (name === 'NoModificationAllowedError' && where !== undefined) return new DOMEx(where + MESSAGES[name], name);
    return new DOMEx(MESSAGES[name], name);
  };

  // Peticiones sin contestar, por numero.
  const pending = new MapC();
  // Cuantas son, mas los trozos que aun se leen para mandarlos: mientras haya, la pagina espera algo.
  let owed = 0;
  const owe = n => { owed += n; N.busy(owed > 0); };
  // `on(tipo, valor, mas)` devuelve `[resultado]` cuando esta todo; `fail(nombre)` hace el error.
  const ask = (id, on, fail) => new P((res, rej) => {
    const error = fail || failure;
    if (id === 0) rej(error('NotAllowedError'));
    else {
      apply(mSet, pending, [id, { __proto__: null, res, rej, on, error }]);
      owe(1);
    }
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
    const h = N.blank(true);
    setProto(h, (isDirectory ? FileSystemDirectoryHandle : FileSystemFileHandle).prototype);
    apply(wmSet, D, [h, { __proto__: null, kind: isDirectory ? 'directory' : 'file', name, root, path }]);
    return h;
  };

  const required = (args, n, where) => {
    if (args.length < n) throw new TE(where + n + ' argument required, but only ' + args.length + ' present.');
  };
  const handle = (v, where) => {
    const d = isObject(v) ? apply(wmGet, D, [v]) : undefined;
    if (d === undefined) throw new TE(where + "parameter 1 is not of type 'FileSystemHandle'.");
    return d;
  };
  const dictionaryOf = (v, where, type) => {
    if (v === undefined || v === null) return { __proto__: null };
    if (!isObject(v)) throw new TE(where + "The provided value is not of type '" + type + "'.");
    return v;
  };
  // En el origen se comprueban aqui los unicos nombres que no valen.
  const validName = (name, where) => {
    if (name === '' || name === '.' || name === '..' || name.length > MAX_NAME || apply(indexOf, name, ['/']) >= 0 || apply(indexOf, name, ['\\']) >= 0) {
      throw failure('TypeError', where);
    }
  };
  // Los nombres desde `d` hasta `o`, o `null`. En el origen se saben sin preguntar.
  const relation = (d, o) => {
    if (d.root !== 0 && o.root !== 0) return ask(N.relate(d.root, d.path, o.root, o.path), (kind, names) => [names]);
    if (d.root !== o.root || o.path.length < d.path.length) return value(null);
    for (let i = 0; i < d.path.length; i++) if (d.path[i] !== o.path[i]) return value(null);
    const names = list();
    let n = 0;
    for (let i = d.path.length; i < o.path.length; i++) names[n++] = o.path[i];
    names.length = n;
    return value(names);
  };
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
        const d = data(this), where = at('isSameEntry', 'FileSystemHandle');
        required(arguments, 1, where);
        const o = handle(arguments.length ? arguments[0] : undefined, where);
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
    remove() {
      return promised(() => {
        const d = data(this), where = at('remove', 'FileSystemHandle');
        const options = dictionaryOf(arguments.length ? arguments[0] : undefined, where, 'FileSystemRemoveOptions');
        const recursive = !!options.recursive;
        const parent = list();
        const depth = d.path.length;
        // Lo elegido por el usuario no se quita a si mismo: no hay de donde.
        if (depth === 0 && d.root !== 0) throw failure('NoModificationAllowedError', where);
        for (let i = 0; i + 1 < depth; i++) parent[i] = d.path[i];
        parent.length = depth ? depth - 1 : 0;
        const name = depth ? d.path[depth - 1] : '';
        const fail = e => failure(e, where, d.root);
        return changing(d.root, () => ask(N.remove(d.root, parent, name, recursive), () => [undefined], fail));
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
  const failing = w => name => failure(name, undefined, w.root);
  // Los bytes de `blob` en `at`, trozo a trozo desde el byte `from`.
  const put = (w, at, blob, size, from) => {
    if (from >= size) return value(undefined);
    const sent = new P((res, rej) => {
      // Un numero negativo: el `Blob` ya no se puede leer.
      owe(1);
      N.write(w.id, at + from, blob, from, id => {
        after(id < 0 ? new P((_, no) => no(failure('NotFoundError'))) : ask(id, () => [undefined], failing(w)), res, rej);
        owe(-1);
      });
    });
    return new P((res, rej) => { after(sent, () => { after(put(w, at, blob, size, from + CHUNK), res, rej); }, rej); });
  };
  const INVALID_PARAMS = "Failed to execute 'write' on 'FileSystemWritableFileStream': Invalid params passed. ";
  const missing = text => new DOMEx(INVALID_PARAMS + text, 'SyntaxError');
  const badType = type => new TE("Failed to execute 'write' on 'FileSystemWritableFileStream': Failed to read the 'type' property from 'WriteParams': "
    + (type === undefined ? 'Required member is undefined.' : "The provided value '" + type + "' is not a valid enum value of type WriteCommandType."));
  // Lo que `write` recibe, convertido al llamar: los datos tal cual, o una copia del diccionario
  // con el que no es de su tipo se rechaza sin romper el flujo.
  const argument = chunk => {
    if (!isObject(chunk) || N.data(chunk) !== null) return chunk;
    const data = chunk.data, position = chunk.position, size = chunk.size, given = chunk.type;
    const type = given === undefined ? undefined : `${given}`;
    if (type !== 'write' && type !== 'seek' && type !== 'truncate') throw badType(type);
    return { __proto__: null, type, data, position, size };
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
        if (given === null) throw new TE(INVALID_PARAMS + 'write requires a non-null data');
        data = given === undefined ? null : N.data(given);
        if (data === null) throw missing('write requires a data argument');
      } else if (type === 'seek') {
        if (position === undefined || position === null) throw missing('seek requires a position argument');
      } else if (type === 'truncate') {
        if (size === undefined || size === null) throw missing('truncate requires a size argument');
      } else {
        throw badType(params.type);
      }
    }
    if (type === 'seek') {
      w.at = integer(position, 'position');
      return value(undefined);
    }
    if (type === 'truncate') {
      const to = integer(size, 'size');
      return ask(N.truncate(w.id, to), () => { if (w.at > to) w.at = to; return [undefined]; }, failing(w));
    }
    const at = position === undefined || position === null ? w.at : integer(position, 'position');
    const length = data[1];
    return new P((res, rej) => { after(put(w, at, data[0], length, 0), () => { w.at = at + length; res(); }, rej); });
  };

  // El modo de cada escritor.
  const WR = new WM();
  class FileSystemWritableFileStream {
    constructor() { throw new TE('Illegal constructor'); }
    seek(position) {
      return promised(() => {
        required(arguments, 1, at('seek', 'FileSystemWritableFileStream'));
        return streams.write(this, { __proto__: null, type: 'seek', position: integer(arguments.length ? arguments[0] : undefined, 'position') });
      });
    }
    truncate(size) {
      return promised(() => {
        required(arguments, 1, at('truncate', 'FileSystemWritableFileStream'));
        return streams.write(this, { __proto__: null, type: 'truncate', size: integer(arguments.length ? arguments[0] : undefined, 'size') });
      });
    }
    write(data) {
      return promised(() => {
        required(arguments, 1, at('write', 'FileSystemWritableFileStream'));
        return streams.write(this, argument(arguments.length ? arguments[0] : undefined));
      });
    }
    get mode() {
      const m = isObject(this) ? apply(wmGet, WR, [this]) : undefined;
      if (m === undefined) throw new TE('Illegal invocation');
      return m;
    }
  }
  setProto(FileSystemWritableFileStream.prototype, streams.base.prototype);
  setProto(FileSystemWritableFileStream, streams.base);
  dp(FileSystemWritableFileStream.prototype, tagSym, { value: 'FileSystemWritableFileStream', configurable: true });

  // El flujo de un escritor ya abierto, que mide `id`. Un fallo al escribir lo descarta.
  const stream = (id, root, how) => {
    const w = { __proto__: null, id, at: 0, root };
    const nothing = () => [undefined];
    const discard = () => ask(N.discard(id), nothing);
    const write = chunk => sealed(new P((res, rej) => {
      const failed = e => { after(discard(), () => rej(e), () => rej(e)); };
      try { after(command(w, chunk), res, failed); } catch (e) { failed(e); }
    }));
    const commit = () => sealed(ask(N.commit(id), nothing, failing(w)));
    const out = streams.make(FileSystemWritableFileStream.prototype, write, commit, () => sealed(discard()));
    apply(wmSet, WR, [out, how]);
    return out;
  };

  const invalidEnum = (where, member, dictionary, v, type) =>
    new TE(where + "Failed to read the '" + member + "' property from '" + dictionary + "': The provided value '" + v + "' is not a valid enum value of type " + type + '.');

  class FileSystemFileHandle extends FileSystemHandle {
    createWritable() {
      return promised(() => {
        const d = data(this), where = at('createWritable', 'FileSystemFileHandle');
        if (d.kind !== 'file') throw new TE('Illegal invocation');
        const options = dictionaryOf(arguments.length ? arguments[0] : undefined, where, 'FileSystemCreateWritableOptions');
        const keep = !!options.keepExistingData;
        const given = options.mode;
        const how = given === undefined ? 'siloed' : `${given}`;
        if (how !== 'siloed' && how !== 'exclusive') throw invalidEnum(where, 'mode', 'FileSystemCreateWritableOptions', how, 'FileSystemWritableFileStreamMode');
        const fail = e => failure(e, where, d.root);
        return changing(d.root, () => ask(N.writer(d.root, d.path, keep, how === 'exclusive'), (kind, id) => [stream(id, d.root, how)], fail));
      });
    }
    getFile() {
      return promised(() => {
        const d = data(this);
        if (d.kind !== 'file') throw new TE('Illegal invocation');
        return ask(N.file(d.root, d.path), (kind, file) => [file], name => failure(name, undefined, d.root));
      });
    }
    move(first) {
      return promised(() => {
        const d = data(this), where = at('move', 'FileSystemFileHandle');
        if (d.kind !== 'file') throw new TE('Illegal invocation');
        required(arguments, 1, where);
        const target = arguments.length ? arguments[0] : undefined;
        const folder = isObject(target) ? apply(wmGet, D, [target]) : undefined;
        const depth = d.path.length;
        let to = list(), name;
        if (folder !== undefined) {
          if (folder.kind !== 'directory') throw new TE(where + "parameter 1 is not of type 'FileSystemDirectoryHandle'.");
          to = folder.path;
          name = arguments.length > 1 ? `${arguments[1]}` : d.name;
        } else {
          name = `${target}`;
          for (let i = 0; i + 1 < depth; i++) to[i] = d.path[i];
          to.length = depth ? depth - 1 : 0;
        }
        // Solo dentro del sistema de archivos del origen.
        if (d.root !== 0 || (folder !== undefined && folder.root !== 0)) throw failure('NoModificationAllowedError', where);
        name = apply(wellFormed, name, []);
        try { validName(name, where); } catch (e) { throw new TE("Failed to execute 'move' on 'FileSystemFileHandle'"); }
        const fail = e => e === 'NoModificationAllowedError'
          ? new DOMEx(where + 'Failed to move ' + d.name + '. A FileSystemHandle cannot be moved while it is locked.', e)
          : failure(e, where, 0);
        return ask(N.moveFile(0, d.path, to, name), () => {
          d.path = below(to, name);
          d.name = name;
          return [undefined];
        }, fail);
      });
    }
  }

  const childOf = (self, args, isDirectory, method) => promised(() => {
    const d = directory(self), where = at(method, 'FileSystemDirectoryHandle');
    required(args, 1, where);
    const given = `${args[0]}`;
    // El origen guarda texto bien formado: un sustituto suelto pasa a U+FFFD.
    const name = d.root === 0 ? apply(wellFormed, given, []) : given;
    const options = dictionaryOf(args.length > 1 ? args[1] : undefined, where, isDirectory ? 'FileSystemGetDirectoryOptions' : 'FileSystemGetFileOptions');
    const create = !!options.create;
    if (d.root === 0) validName(name, where);
    const found = () => [make(isDirectory, name, d.root, below(d.path, name))];
    const fail = e => failure(e, where, d.root);
    if (create) return changing(d.root, () => ask(N.create(d.root, d.path, name, isDirectory), found, fail));
    return ask(N.child(d.root, d.path, name, isDirectory), found, fail);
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
  };
  // Sin `for of`: el guion se carga cuando la pagina ya ha podido cambiar el iterador.
  const method = fn => ({ value: fn, writable: true, enumerable: true, configurable: true });
  dp(ITERATOR, 'next', method(iteratorMethods.next));
  dp(ITERATOR, tagSym, { value: 'FileSystemDirectoryHandle AsyncIterator', configurable: true });
  // `what`: 0 pares, 1 nombres, 2 entradas.
  const iterate = (self, what) => {
    const d = directory(self);
    const it = create(ITERATOR);
    apply(wmSet, I, [it, { __proto__: null, dir: d, what, entries: null, at: 0, done: false, tail: value(undefined) }]);
    return it;
  };

  class FileSystemDirectoryHandle extends FileSystemHandle {
    getDirectoryHandle(name) { return childOf(this, arguments, true, 'getDirectoryHandle'); }
    getFileHandle(name) { return childOf(this, arguments, false, 'getFileHandle'); }
    removeEntry(name) {
      return promised(() => {
        const d = directory(this), where = at('removeEntry', 'FileSystemDirectoryHandle');
        required(arguments, 1, where);
        const given = `${arguments.length ? arguments[0] : undefined}`;
        const entry = d.root === 0 ? apply(wellFormed, given, []) : given;
        const options = dictionaryOf(arguments.length > 1 ? arguments[1] : undefined, where, 'FileSystemRemoveOptions');
        const recursive = !!options.recursive;
        if (d.root === 0) validName(entry, where);
        const fail = e => failure(e, where, d.root);
        return changing(d.root, () => ask(N.remove(d.root, d.path, entry, recursive), () => [undefined], fail));
      });
    }
    resolve(possibleDescendant) {
      return promised(() => {
        const d = directory(this), where = at('resolve', 'FileSystemDirectoryHandle');
        required(arguments, 1, where);
        const o = handle(arguments.length ? arguments[0] : undefined, where);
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
  // En Chrome `constructor` va detras de los miembros.
  const constructorLast = C => {
    const p = C.prototype;
    delete p.constructor;
    dp(p, 'constructor', { value: C, writable: true, configurable: true });
  };
  constructorLast(FileSystemHandle);
  constructorLast(FileSystemFileHandle);
  constructorLast(FileSystemDirectoryHandle);
  constructorLast(FileSystemWritableFileStream);
  dp(FileSystemDirectoryHandle.prototype, asyncSym, { value: FileSystemDirectoryHandle.prototype.entries, writable: true, configurable: true });
  dp(FileSystemHandle.prototype, tagSym, { value: 'FileSystemHandle', configurable: true });
  dp(FileSystemFileHandle.prototype, tagSym, { value: 'FileSystemFileHandle', configurable: true });
  dp(FileSystemDirectoryHandle.prototype, tagSym, { value: 'FileSystemDirectoryHandle', configurable: true });

  const dictionary = (v, method) => {
    if (v === undefined || v === null) return { __proto__: null };
    if (!isObject(v)) throw new TE("Failed to execute '" + method + "' on 'Window': The provided value is not of type options.");
    return v;
  };

  // --- Manejadores sincronos (workers dedicados) ---
  let FileSystemSyncAccessHandle;
  if (SYNC) {
    const S = new WM();
    const state = o => {
      const s = isObject(o) ? apply(wmGet, S, [o]) : undefined;
      if (s === undefined) throw new TE('Illegal invocation');
      return s;
    };
    const sync = (method) => at(method, 'FileSystemSyncAccessHandle');
    const openState = (s, where, what) => {
      if (s.closed) throw new DOMEx(where + what + ' was already closed', 'InvalidStateError');
    };
    const writes = (s, where) => {
      if (s.mode === 'read-only') throw new DOMEx(where + "Cannot write to access handle in 'read-only' mode", 'NoModificationAllowedError');
    };
    // `unsigned long long` con `[EnforceRange]`.
    const unsigned = (v, where) => {
      const n = +v, whole = n - n % 1;
      if (!(whole >= 0 && whole <= MAX_SAFE)) throw new TE(where + "Value is outside the 'unsigned long long' value range.");
      return whole;
    };
    // Lo que contesta el navegador: un numero, o el nombre de un error.
    const done = (r, where) => {
      if (typeof r === 'number') return r;
      if (r === 'QuotaExceededError') throw new DOMEx(where + 'No space available for this operation', r);
      if (r === 'InvalidStateError') throw new DOMEx(where + 'The access handle was already closed', r);
      if (r === 'WriteFailed') throw new DOMEx(where + 'Failed to write to the access handle', 'InvalidStateError');
      throw failure(r, where, 0);
    };
    // Los argumentos de `read` y `write`: el bufer y donde.
    const io = (self, args, method) => {
      const s = state(self), where = sync(method);
      required(args, 1, where);
      const buffer = args[0];
      if (!N.isBuffer(buffer)) throw new TE(where + "parameter 1 is not of type 'ArrayBuffer'.");
      const options = dictionaryOf(args.length > 1 ? args[1] : undefined, where, 'FileSystemReadWriteOptions');
      const given = options.at;
      const from = given === undefined ? undefined : unsigned(given, where + "Failed to read the 'at' property from 'FileSystemReadWriteOptions': ");
      openState(s, where, 'The access handle');
      return { __proto__: null, s, where, buffer, from: from === undefined ? s.at : from };
    };
    FileSystemSyncAccessHandle = class FileSystemSyncAccessHandle {
      constructor() { throw new TE('Illegal constructor'); }
      close() {
        const s = state(this);
        if (s.closed) return;
        s.closed = true;
        N.syncClose(s.id);
      }
      flush() {
        const s = state(this), where = sync('flush');
        openState(s, where, 'The file');
        writes(s, where);
        done(N.syncFlush(s.id), where);
      }
      getSize() {
        const s = state(this), where = sync('getSize');
        openState(s, where, 'The file');
        return done(N.syncSize(s.id), where);
      }
      read(buffer) {
        const a = io(this, arguments, 'read');
        const n = done(N.syncRead(a.s.id, a.buffer, a.from), a.where);
        a.s.at = a.from + n;
        return n;
      }
      truncate(newSize) {
        const s = state(this), where = sync('truncate');
        required(arguments, 1, where);
        const size = unsigned(arguments.length ? arguments[0] : undefined, where);
        openState(s, where, 'The file');
        writes(s, where);
        done(N.syncTruncate(s.id, size), where);
        if (s.at > size) s.at = size;
      }
      write(buffer) {
        const a = io(this, arguments, 'write');
        writes(a.s, a.where);
        const n = done(N.syncWrite(a.s.id, a.buffer, a.from), a.where);
        a.s.at = a.from + n;
        return n;
      }
      get mode() { return state(this).mode; }
    };
    constructorLast(FileSystemSyncAccessHandle);
    dp(FileSystemSyncAccessHandle.prototype, tagSym, { value: 'FileSystemSyncAccessHandle', configurable: true });

    const MODES = ['readwrite', 'read-only', 'readwrite-unsafe'];
    const operations = {
      createSyncAccessHandle() {
        return promised(() => {
          const d = data(this), where = at('createSyncAccessHandle', 'FileSystemFileHandle');
          if (d.kind !== 'file') throw new TE('Illegal invocation');
          const options = dictionaryOf(arguments.length ? arguments[0] : undefined, where, 'FileSystemCreateSyncAccessHandleOptions');
          const given = options.mode;
          const how = given === undefined ? 'readwrite' : `${given}`;
          let code = -1;
          for (let i = 0; i < MODES.length; i++) if (MODES[i] === how) code = i;
          if (code < 0) throw invalidEnum(where, 'mode', 'FileSystemCreateSyncAccessHandleOptions', how, 'FileSystemSyncAccessHandleMode');
          if (d.root !== 0) throw failure('InvalidStateError');
          const fail = e => e === 'NoModificationAllowedError'
            ? new DOMEx(where + 'Access Handles cannot be created if there is another open Access Handle or Writable stream associated with the same file.', e)
            : failure(e, where, 0);
          return ask(N.accessOpen(d.path, code), (kind, id) => {
            const out = N.blank();
            setProto(out, FileSystemSyncAccessHandle.prototype);
            apply(wmSet, S, [out, { __proto__: null, id, mode: how, at: 0, closed: false }]);
            return [out];
          }, fail);
        });
      },
    };
    dp(FileSystemFileHandle.prototype, 'createSyncAccessHandle', method(operations.createSyncAccessHandle));
  }

  // `navigator.storage.getDirectory()`: la raiz del origen. `opaque`: el documento no tiene origen.
  const getDirectory = opaque => promised(() => {
    const where = 'Storage directory access is denied because the context is ';
    if (opaque) throw new DOMEx(where + "sandboxed and lacks the 'allow-same-origin' flag.", 'SecurityError');
    const denied = () => new DOMEx('Security error when calling GetDirectory', 'SecurityError');
    return ask(N.grant(0), () => [make(true, '', 0, list())], denied);
  });

  // Lo que un mensaje o IndexedDB llevan de un manejador (solo los del origen) y su vuelta.
  const describe = h => {
    const d = isObject(h) ? apply(wmGet, D, [h]) : undefined;
    if (d === undefined || d.root !== 0) return undefined;
    const out = list();
    out[0] = d.kind === 'directory' ? 'true' : 'false';
    for (let i = 0; i < d.path.length; i++) out[i + 1] = d.path[i];
    out.length = d.path.length + 1;
    return out;
  };
  const restore = (isDirectory, names) => {
    const path = list();
    for (let i = 0; i < names.length; i++) path[i] = names[i];
    path.length = names.length;
    return make(isDirectory, path.length ? path[path.length - 1] : '', 0, path);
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

  // --- `FileSystemObserver` (WICG). Sin avisos del sistema: mira cada poco lo observado, con las
  // mismas peticiones que un manejador (nada fuera de lo concedido), y compara. Un movimiento es un
  // archivo que se va y otro que llega con el mismo tamano y la misma fecha. Los errores de estas
  // peticiones son su nombre, sin hacer el `DOMException`.
  const MAX_WATCHED = 64, MAX_ENTRIES = 5000, MAX_RECORDS = 1000, PERIOD = 1000, HIDDEN_FACTOR = 30, PER_ENTRY = 2;
  const blobSize = W['Blob.size'], fileModified = W['File.lastModified'], freeze = W['Object.freeze'];
  // Lo observado, en el orden en que se pidio; si ya hay una mirada pedida, y lo que se miro.
  let watched = list(), looking = false, looked = 0;
  const OB = new WM();
  const observerState = o => {
    const s = isObject(o) ? apply(wmGet, OB, [o]) : undefined;
    if (s === undefined) throw new TE('Illegal invocation');
    return s;
  };
  const append = (to, v) => { to[to.length] = v; };
  const same = (a, b) => {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
    return true;
  };
  const joined = (a, b) => {
    const out = list();
    for (let i = 0; i < a.length; i++) append(out, a[i]);
    for (let i = 0; i < b.length; i++) append(out, b[i]);
    return out;
  };
  // El error, con su nombre.
  const raw = e => e;
  const stamp = (root, path) => sealed(ask(N.file(root, path),
    (kind, file) => [{ __proto__: null, size: apply(blobSize, file, []), modified: apply(fileModified, file, []) }], raw));
  const entriesOf = (root, path) => {
    const all = list();
    return sealed(ask(N.survey(root, path), (kind, batch, more) => {
      for (let i = 0; i < batch.length; i++) append(all, batch[i]);
      return more ? undefined : [all];
    }, raw));
  };
  // Lo que hay ahora en `w`: cada entrada por su ruta relativa (`/` no cabe en un nombre).
  const look = async w => {
    const found = { __proto__: null, map: new MapC(), keys: list() };
    const add = (key, entry) => {
      if (found.keys.length >= MAX_ENTRIES) throw 'QuotaExceededError';
      apply(mSet, found.map, [key, entry]);
      append(found.keys, key);
    };
    if (w.kind === 'file') {
      const s = await stamp(w.root, w.path);
      add('', { __proto__: null, directory: false, path: list(), parent: null, size: s.size, modified: s.modified });
      return found;
    }
    const folders = list();
    append(folders, { __proto__: null, path: list(), key: '' });
    for (let f = 0; f < folders.length; f++) {
      const folder = folders[f];
      let entries;
      try {
        entries = await entriesOf(w.root, joined(w.path, folder.path));
      } catch (e) {
        // Una carpeta de dentro que se fue mientras se miraba: la vera la siguiente.
        if (f === 0 || e !== 'NotFoundError') throw e;
        continue;
      }
      for (let i = 0; i < entries.length; i++) {
        const e = entries[i];
        const path = below(folder.path, e[1]), key = folder.key + '/' + e[1];
        add(key, { __proto__: null, directory: e[2], path, parent: folder.key, size: e[3], modified: e[4] });
        if (e[2] && w.recursive) append(folders, { __proto__: null, path, key });
      }
    }
    return found;
  };
  // El registro, sus miembros en orden alfabetico como un diccionario.
  const record = (w, type, entry, from) => {
    const copy = path => {
      const out = [];
      for (let i = 0; i < path.length; i++) dp(out, i, { value: path[i], writable: true, enumerable: true, configurable: true });
      return freeze(out);
    };
    let changedHandle = null;
    if (type === 'modified' || type === 'appeared' || type === 'moved') {
      const depth = entry.path.length;
      changedHandle = make(entry.directory, depth ? entry.path[depth - 1] : w.name, w.root, joined(w.path, entry.path));
    }
    return {
      changedHandle,
      relativePathComponents: copy(entry === null ? list() : entry.path),
      relativePathMovedFrom: from === null ? null : copy(from.path),
      root: w.handle,
      type,
    };
  };
  const push = (out, w, type, entry, from) => dp(out, out.length, { value: record(w, type, entry, from), writable: true, enumerable: true, configurable: true });
  const compare = (w, was, is) => {
    const gone = list(), came = list(), out = [];
    for (let i = 0; i < was.keys.length; i++) {
      const key = was.keys[i], a = apply(mGet, was.map, [key]), b = apply(mGet, is.map, [key]);
      if (b === undefined || b.directory !== a.directory) append(gone, a);
    }
    for (let i = 0; i < is.keys.length; i++) {
      const key = is.keys[i], a = apply(mGet, was.map, [key]), b = apply(mGet, is.map, [key]);
      if (a === undefined || a.directory !== b.directory) append(came, b);
      else if (!b.directory && (a.size !== b.size || a.modified !== b.modified)) push(out, w, 'modified', b, null);
    }
    // Lo que se fue, por tamano y fecha, para casar los movimientos sin recorrerlo cada vez.
    const moved = new MapC();
    for (let i = gone.length - 1; i >= 0; i--) {
      const a = gone[i];
      if (a.directory) continue;
      const key = a.size + ' ' + a.modified;
      apply(mSet, moved, [key, { __proto__: null, at: i, rest: apply(mGet, moved, [key]) }]);
    }
    for (let i = 0; i < came.length; i++) {
      const b = came[i];
      const key = b.size + ' ' + b.modified;
      const from = b.directory ? undefined : apply(mGet, moved, [key]);
      if (from === undefined) {
        push(out, w, 'appeared', b, null);
      } else {
        apply(mSet, moved, [key, from.rest]);
        push(out, w, 'moved', b, gone[from.at]);
        gone[from.at] = null;
      }
    }
    // De lo que se fue con su carpeta, solo la carpeta.
    const left = new MapC();
    for (let i = 0; i < gone.length; i++) if (gone[i] !== null && gone[i].directory) apply(mSet, left, [gone[i].parent + '/' + gone[i].path[gone[i].path.length - 1], true]);
    for (let i = 0; i < gone.length; i++) if (gone[i] !== null && apply(mGet, left, [gone[i].parent]) !== true) push(out, w, 'disappeared', gone[i], null);
    return out;
  };
  const deliver = (w, records) => {
    N.later(0, () => { if (!w.dead) apply(w.owner.callback, w.observer, [records, w.observer]); });
  };
  const forget = test => {
    const kept = list();
    for (let i = 0; i < watched.length; i++) {
      if (test(watched[i])) watched[i].dead = true;
      else append(kept, watched[i]);
    }
    watched = kept;
  };
  const round = async () => {
    const now = watched;
    looked = 0;
    for (let i = 0; i < now.length; i++) {
      const w = now[i];
      if (w.dead) continue;
      let seen;
      try {
        seen = await sealed(look(w));
      } catch (e) {
        // Lo observado ya no esta (o no se puede mirar, o ya no cabe): se dice y se deja.
        if (!w.dead) {
          const out = [];
          push(out, w, e === 'NotFoundError' ? 'disappeared' : 'errored', null, null);
          deliver(w, out);
          // Tras entregar lo ultimo suyo.
          N.later(0, () => forget(o => o === w));
        }
        continue;
      }
      if (w.dead) continue;
      looked += seen.keys.length;
      let records = compare(w, w.seen, seen);
      w.seen = seen;
      if (records.length > MAX_RECORDS) {
        records = [];
        push(records, w, 'unknown', null, null);
      }
      if (records.length) deliver(w, records);
    }
    looking = false;
    schedule();
  };
  // Cuanto mas hay que mirar, mas espaciado: un aviso por observacion y periodo como mucho. Con la
  // pagina oculta se mira mucho menos, pero se sigue despertando para ponerse al dia al volver.
  const schedule = () => {
    if (looking || !watched.length) return;
    looking = true;
    const period = looked * PER_ENTRY > PERIOD ? looked * PER_ENTRY : PERIOD;
    let waited = period;
    const tick = () => {
      if (N.hidden() && waited < period * HIDDEN_FACTOR) {
        waited += PERIOD;
        N.later(PERIOD, tick);
      } else {
        sealed(round());
      }
    };
    N.later(period, tick);
  };
  const OBSERVE_ERRORS = { __proto__: null, QuotaExceededError: 'Too many files or observations.' };
  class FileSystemObserver {
    constructor(callback) {
      if (arguments.length < 1) throw new TE("Failed to construct 'FileSystemObserver': 1 argument required, but only 0 present.");
      if (typeof callback !== 'function') throw new TE("Failed to construct 'FileSystemObserver': parameter 1 is not of type 'Function'.");
      apply(wmSet, OB, [this, { __proto__: null, callback, generation: 0 }]);
    }
    observe(target) {
      return promised(() => {
        const owner = observerState(this), observer = this;
        const where = at('observe', 'FileSystemObserver');
        required(arguments, 1, where);
        const given = arguments.length ? arguments[0] : undefined;
        const d = handle(given, where);
        const options = dictionaryOf(arguments.length > 1 ? arguments[1] : undefined, where, 'FileSystemObserverObserveOptions');
        const recursive = !!options.recursive;
        // Las rondas en curso no ven una observacion que `disconnect` quito mientras nacia.
        const generation = owner.generation;
        const w = { __proto__: null, owner, observer, handle: given, kind: d.kind, name: d.name, root: d.root, path: d.path, recursive, seen: null, dead: false };
        return new P((res, rej) => {
          const fail = e => rej(OBSERVE_ERRORS[e] === undefined ? failure(e, where, d.root) : new DOMEx(where + OBSERVE_ERRORS[e], e));
          after(look(w), seen => {
            if (owner.generation !== generation) {
              res();
              return;
            }
            forget(o => o.owner === owner && o.root === w.root && same(o.path, w.path));
            if (watched.length >= MAX_WATCHED) {
              fail('QuotaExceededError');
              return;
            }
            w.seen = seen;
            append(watched, w);
            schedule();
            res();
          }, fail);
        });
      });
    }
    unobserve(target) {
      const owner = observerState(this), where = at('unobserve', 'FileSystemObserver');
      required(arguments, 1, where);
      const d = handle(arguments.length ? arguments[0] : undefined, where);
      forget(o => o.owner === owner && o.root === d.root && same(o.path, d.path));
    }
    disconnect() {
      const owner = observerState(this);
      owner.generation++;
      forget(o => o.owner === owner);
    }
  }
  constructorLast(FileSystemObserver);
  dp(FileSystemObserver.prototype, tagSym, { value: 'FileSystemObserver', configurable: true });

  return {
    FileSystemHandle,
    FileSystemFileHandle,
    FileSystemDirectoryHandle,
    FileSystemWritableFileStream,
    FileSystemObserver,
    FileSystemSyncAccessHandle,
    getDirectory,
    describe,
    restore,
    showSaveFilePicker: operations.showSaveFilePicker,
    showOpenFilePicker: operations.showOpenFilePicker,
    showDirectoryPicker: operations.showDirectoryPicker,
    answer(id, kind, v, more) {
      const r = apply(mGet, pending, [id]);
      if (r === undefined) return;
      if (kind === 'failed') {
        apply(mDel, pending, [id]);
        owe(-1);
        r.rej(r.error(v));
        return;
      }
      const out = r.on(kind, v, more);
      if (out === undefined) return;
      apply(mDel, pending, [id]);
      owe(-1);
      r.res(out[0]);
    },
  };
});
