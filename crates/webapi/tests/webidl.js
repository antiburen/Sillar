// Compara lo que hay en el global con los IDL de las normas (`idlSource`, todos seguidos) en todo
// lo que Web IDL fija y se ve desde un script. `scope` es `Window`, `DedicatedWorker`,
// `SharedWorker` o `ServiceWorker`. Devuelve JSON: desviaciones, lo que sobra, los nombres que hay
// y la tabla del orden de los miembros.
(idlSource, languageNames, scope) => {
    'use strict';
    const window = globalThis, globalName = scope === 'Window' ? 'Window' : scope + 'GlobalScope';
    // ---- lector de IDL ----
    const tokens = (idlSource.match(/\s+|\/\/[^\n]*|\/\*[\s\S]*?\*\/|"[^"]*"|\.\.\.|-?(?:0[xX][0-9a-fA-F]+|\d+(?:\.\d*)?(?:[eE][+-]?\d+)?|\.\d+|Infinity)|-?_?[A-Za-z][A-Za-z0-9_-]*|[^\s]/g) || [])
        .filter(t => !(t.trim() === '' || t.startsWith('//') || t.startsWith('/*')));
    let at = 0;
    const OPEN = new Set(['(', '[', '{', '<']), CLOSE = new Set([')', ']', '}', '>']);
    // Hasta el primer `stop` fuera de parentesis, que se consume.
    const until = stop => {
        const out = [];
        for (let depth = 0; at < tokens.length; at++) {
            const t = tokens[at];
            if (depth === 0 && t === stop) { at++; break; }
            if (OPEN.has(t)) depth++; else if (CLOSE.has(t)) depth--;
            out.push(t);
        }
        return out;
    };
    const split = (list, sep) => {
        const out = [[]];
        let depth = 0;
        for (const t of list) {
            if (OPEN.has(t)) depth++; else if (CLOSE.has(t)) depth--;
            if (depth === 0 && t === sep) out.push([]); else out[out.length - 1].push(t);
        }
        return out.filter(p => p.length);
    };
    // Los atributos extendidos que abren una lista de piezas: nombre -> lo que sigue.
    const extended = list => {
        const ea = new Map();
        let i = 0;
        if (list[0] === '[') {
            let depth = 0;
            for (; i < list.length; i++) {
                if (OPEN.has(list[i])) depth++; else if (CLOSE.has(list[i])) depth--;
                if (depth === 0) break;
            }
            for (const a of split(list.slice(1, i), ',')) ea.set(a[0], a.slice(1));
            i++;
        }
        return [ea, list.slice(i)];
    };
    const required = args => {
        let n = 0;
        for (const a of split(args, ',')) {
            const [, rest] = extended(a);
            if (rest[0] === 'optional' || rest.includes('...')) break;
            n++;
        }
        return n;
    };
    const bare = n => n.replace(/^_/, '');
    const TYPE_WORDS = new Set(['long', 'short', 'byte', 'octet', 'boolean', 'DOMString', 'USVString', 'ByteString', 'any', 'object', 'undefined', 'double', 'float']);
    const member = list => {
        let [ea, r] = extended(list);
        const m = { ea };
        if (r[0] === 'const') {
            const eq = r.indexOf('=');
            return Object.assign(m, { kind: 'const', name: bare(r[eq - 1]), value: r[eq + 1] });
        }
        if (r[0] === 'constructor') return Object.assign(m, { kind: 'constructor', length: required(r.slice(2, -1)) });
        if (r[0] === 'static') { m.static = true; r = r.slice(1); }
        if (r[0] === 'stringifier') {
            m.stringifier = true;
            r = r.slice(1);
            if (!r.length) return Object.assign(m, { kind: 'operation', name: 'toString', length: 0 });
        }
        if (r[0] === 'inherit') r = r.slice(1);
        const readonly = r[0] === 'readonly';
        if (readonly) r = r.slice(1);
        if (r[0] === 'attribute') return Object.assign(m, { kind: 'attribute', name: bare(r[r.length - 1]), readonly });
        const async = r[0] === 'async_iterable' || (r[0] === 'async' && r[1] === 'iterable');
        if (async || r[0] === 'iterable' || r[0] === 'maplike' || r[0] === 'setlike') {
            const from = r.indexOf('<');
            let depth = 0, to = from;
            for (; to < r.length; to++) { if (r[to] === '<') depth++; else if (r[to] === '>' && --depth === 0) break; }
            const pair = split(r.slice(from + 1, to), ',').length === 2;
            return Object.assign(m, { kind: async ? 'async' : r[0], pair, readonly });
        }
        let special = false;
        while (r[0] === 'getter' || r[0] === 'setter' || r[0] === 'deleter') { special = true; r = r.slice(1); }
        if (r[r.length - 1] !== ')') return null;
        let open = r.length - 1;
        for (let depth = 0; open >= 0; open--) {
            if (r[open] === ')') depth++; else if (r[open] === '(' && --depth === 0) break;
        }
        const name = r[open - 1];
        if (open < 2 || !/^_?[A-Za-z]/.test(name) || (special && TYPE_WORDS.has(name))) {
            return m.stringifier ? Object.assign(m, { kind: 'operation', name: 'toString', length: 0 }) : null;
        }
        return Object.assign(m, { kind: 'operation', name: bare(name), length: required(r.slice(open + 1, -1)) });
    };
    const defs = new Map(), partials = new Map(), includes = [];
    while (at < tokens.length) {
        let ea = new Map();
        if (tokens[at] === '[') {
            const start = at;
            let depth = 0;
            for (; at < tokens.length; at++) { if (OPEN.has(tokens[at])) depth++; else if (CLOSE.has(tokens[at])) depth--; if (depth === 0) break; }
            at++;
            ea = extended(tokens.slice(start, at))[0];
        }
        let partial = false;
        if (tokens[at] === 'partial') { partial = true; at++; }
        let kind = tokens[at];
        if (kind === 'callback' && tokens[at + 1] === 'interface') { at++; kind = 'callback interface'; }
        if (kind === 'interface' && tokens[at + 1] === 'mixin') { at++; kind = 'mixin'; }
        if (kind === 'interface' || kind === 'mixin' || kind === 'namespace' || kind === 'callback interface') {
            const name = tokens[++at];
            at++;
            let parent = null;
            if (tokens[at] === ':') { parent = tokens[at + 1]; at += 2; }
            at++;
            const members = [];
            while (at < tokens.length && tokens[at] !== '}') {
                const m = member(until(';'));
                if (m) members.push(m);
            }
            at += 2;
            const def = { kind, name, parent, ea, members };
            for (const m of members) m.from = ea;
            if (partial) { if (!partials.has(name)) partials.set(name, []); partials.get(name).push(def); }
            else if (!defs.has(name)) defs.set(name, def);
        } else if (tokens[at + 1] === 'includes') {
            includes.push([tokens[at], tokens[at + 2]]);
            at += 4;
        } else {
            until(';');
        }
    }
    const inWindow = ea => {
        const e = ea.get('Exposed');
        return !e || e.includes(scope) || e.includes('*') || (scope !== 'Window' && e.includes('Worker'));
    };
    const piecesOf = name => [defs.get(name), ...(partials.get(name) || [])].filter(Boolean);
    // La norma no fija donde van los miembros de las parciales: aqui, detras de los de la
    // definicion principal y sus mezclas, y entre ellos como queramos.
    for (const list of partials.values()) for (const d of list) for (const m of d.members) m.partial = true;
    const membersOf = name => {
        const all = piecesOf(name).flatMap(d => d.members);
        for (const [to, mixin] of includes) if (to === name) all.push(...piecesOf(mixin).flatMap(d => d.members));
        all.sort((a, b) => !!a.partial - !!b.partial);
        return all.filter(m => inWindow(m.ea) && inWindow(m.from) && !m.ea.has('CrossOriginIsolated') && !m.from.has('CrossOriginIsolated'));
    };

    // ---- comparacion ----
    const own = Object.getOwnPropertyDescriptor, protoOf = Object.getPrototypeOf, namesOf = Object.getOwnPropertyNames;
    const deviations = [], extras = [];
    const bad = (where, what) => deviations.push(where + ': ' + what);
    const flags = p => ('value' in p ? (p.writable ? 'w' : '-') : '') + (p.enumerable ? 'e' : '-') + (p.configurable ? 'c' : '-');
    const data = (where, p, want) => {
        if (!('value' in p)) bad(where, 'es un accesor y va un dato');
        else if (flags(p) !== want) bad(where, 'descriptor ' + flags(p) + ' y va ' + want);
    };
    const func = (where, f, name, length) => {
        if (typeof f !== 'function') return bad(where, 'no es una funcion');
        if (f.name !== name) bad(where, 'name "' + f.name + '" y va "' + name + '"');
        if (f.length !== length) bad(where, 'length ' + f.length + ' y va ' + length);
    };
    const tag = (where, o, value) => {
        const p = own(o, Symbol.toStringTag);
        if (!p) return bad(where, 'sin @@toStringTag');
        data(where + '[@@toStringTag]', p, '--c');
        if (p.value !== value) bad(where, '@@toStringTag "' + String(p.value) + '" y va "' + value + '"');
    };
    const attribute = (where, p, m, unforgeable) => {
        if ('value' in p) return bad(where, 'es un dato y va un accesor');
        const want = unforgeable ? 'e-' : 'ec';
        if (flags(p) !== want) bad(where, 'descriptor ' + flags(p) + ' y va ' + want);
        func(where + ' (get)', p.get, 'get ' + m.name, 0);
        const writable = !m.readonly || ['Replaceable', 'PutForwards', 'LegacyLenientSetter'].some(a => m.ea.has(a));
        if (writable && !p.set) bad(where, 'sin set');
        else if (writable) func(where + ' (set)', p.set, 'set ' + m.name, 1);
        else if (p.set) bad(where, 'de solo lectura con set');
    };
    const operation = (where, p, m, length, unforgeable) => {
        data(where, p, unforgeable ? '-e-' : 'wec');
        if ('value' in p) func(where, p.value, m.name, length);
    };
    const constant = (where, p, m) => {
        data(where, p, '-e-');
        const want = m.value === 'true' ? true : m.value === 'false' ? false : Number(m.value);
        if ('value' in p && p.value !== want) bad(where, 'valor ' + String(p.value) + ' y va ' + m.value);
    };
    // El primer par fuera de sitio: cada clave con su grupo y, si el IDL fija su puesto, su indice.
    const order = (where, o, place) => {
        let last = null;
        for (const k of namesOf(o)) {
            const p = place.get(k);
            if (!p || p[0] === null) continue;
            if (last && (p[0] < last.p[0] || (p[0] === last.p[0] && p[1] !== null && last.p[1] !== null && p[1] < last.p[1]))) {
                return bad(where, 'orden: ' + k + ' detras de ' + last.k);
            }
            last = { k, p };
        }
    };
    const unique = (list, key) => {
        const seen = new Map();
        for (const x of list) if (!seen.has(key(x))) seen.set(key(x), x);
        return [...seen.values()];
    };
    const samples = { __proto__: null, Location: scope === 'Window' ? window.location : null, Document: scope === 'Window' ? window.document : null, Event: new Event('x') };
    const known = new Set();
    let checked = 0;

    for (const [name, def] of defs) {
        if (def.kind === 'mixin') continue;
        if (def.ea.has('LegacyNoInterfaceObject')) continue;
        const space = def.ea.get('LegacyNamespace');
        const holder = space ? window[space[1]] : window;
        if (!holder) continue;
        const where = space ? space[1] + '.' + name : name;
        const property = own(holder, name);
        if (!property) continue;
        known.add(name);
        checked++;
        if (!inWindow(def.ea)) { bad(where, 'en la ventana sin Exposed=Window'); continue; }
        data(where, property, 'w-c');
        const c = 'value' in property ? property.value : holder[name];
        const all = membersOf(name);
        const constants = unique(all.filter(m => m.kind === 'const'), m => m.name);

        if (def.kind === 'namespace') {
            if (typeof c !== 'object' || c === null) { bad(where, 'un espacio de nombres es un objeto'); continue; }
            tag(where, c, name);
            if (name !== 'console' && protoOf(c) !== Object.prototype) bad(where, 'su prototipo no es Object.prototype');
            const attrs = unique(all.filter(m => m.kind === 'attribute'), m => m.name);
            const ops = all.filter(m => m.kind === 'operation');
            const place = new Map();
            attrs.forEach((m, i) => { place.set(m.name, [1, i]); const p = own(c, m.name); if (p) attribute(where + '.' + m.name, p, m, false); });
            unique(ops, m => m.name).forEach((m, i) => {
                place.set(m.name, [2, i]);
                const p = own(c, m.name);
                if (p) operation(where + '.' + m.name, p, m, Math.min(...ops.filter(o => o.name === m.name).map(o => o.length)), false);
            });
            constants.forEach((m, i) => { place.set(m.name, [4, i]); const p = own(c, m.name); if (p) constant(where + '.' + m.name, p, m); });
            const inner = [...defs.values()].filter(d => d.ea.get('LegacyNamespace')?.[1] === name).map(d => d.name);
            inner.forEach(n => place.set(n, [5, null]));
            order(where, c, place);
            for (const k of namesOf(c)) if (!place.has(k)) extras.push(where + '.' + k);
            continue;
        }

        if (typeof c !== 'function') { bad(where, 'no es una funcion'); continue; }
        const parent = def.parent ? window[def.parent] : null;
        const constructors = all.filter(m => m.kind === 'constructor');
        func(where, c, name, constructors.length ? Math.min(...constructors.map(m => m.length)) : 0);
        const statics = new Map([['length', [0, null]], ['name', [0, null]], ['prototype', [0, null]]]);
        constants.forEach((m, i) => {
            statics.set(m.name, [1, i]);
            const p = own(c, m.name);
            if (p) constant(where + '.' + m.name, p, m); else bad(where + '.' + m.name, 'falta la constante en el objeto interfaz');
        });
        if (def.kind === 'callback interface') {
            if (own(c, 'prototype')) bad(where, 'una interfaz de retorno no tiene prototype');
            order(where, c, statics);
            for (const k of namesOf(c)) if (!statics.has(k)) extras.push(where + '.' + k);
            continue;
        }
        if (protoOf(c) !== (parent || Function.prototype)) bad(where, 'el prototipo del objeto interfaz no es el de ' + (def.parent || 'Function'));
        const link = own(c, 'prototype');
        if (!link || typeof link.value !== 'object') { bad(where, 'sin prototype'); continue; }
        data(where + '.prototype', link, '---');
        const proto = link.value;
        const back = own(proto, 'constructor');
        if (!back) bad(where + '.prototype', 'sin constructor');
        else {
            data(where + '.prototype.constructor', back, 'w-c');
            if (back.value !== c) bad(where + '.prototype', 'constructor es otro');
        }
        const above = parent ? parent.prototype : name === 'DOMException' ? Error.prototype : Object.prototype;
        // `[Global]` con propiedades con nombre (`Window`): entre medias, el objeto que las da (WebIDL,
        // "named properties object").
        let below = protoOf(proto);
        if (name === 'Window') {
            if (Object.prototype.toString.call(below) !== '[object WindowProperties]') bad(where + '.prototype', 'su prototipo no es WindowProperties');
            else below = protoOf(below);
        }
        if (below !== above) bad(where + '.prototype', 'su prototipo no es el de ' + (def.parent || 'Object'));
        tag(where + '.prototype', proto, space ? space[1] + '.' + name : name);

        // La interfaz `[Global]` de este ambito; las de otros no se miran en el global.
        const global = name === globalName;
        const elsewhere = def.ea.has('Global') && !global;
        const place = new Map([['constructor', [5, null]]]);
        const globalPlace = new Map();
        const unforgeablePlace = new Map();
        const all2 = all.filter(m => m.kind !== 'const' && m.kind !== 'constructor');
        const attributes = unique(all2.filter(m => m.kind === 'attribute'), m => (m.static ? 'static ' : '') + m.name);
        const operations = all2.filter(m => m.kind === 'operation');
        const unforgeable = m => m.ea.has('LegacyUnforgeable') || def.ea.has('LegacyUnforgeable');
        const lengthOf = m => Math.min(...operations.filter(o => o.name === m.name && !o.static === !m.static).map(o => o.length));
        let i = 0;
        for (const m of [...attributes, ...unique(operations, m => (m.static ? 'static ' : '') + m.name)]) {
            const isAttribute = m.kind === 'attribute';
            const at = where + (m.static ? '.' : '.prototype.') + m.name;
            i++;
            if (m.static) {
                statics.set(m.name, [isAttribute ? 2 : 3, m.partial ? 1e6 : i]);
                const p = own(c, m.name);
                if (p) isAttribute ? attribute(at, p, m, false) : operation(at, p, m, lengthOf(m), false);
                continue;
            }
            const fixed = unforgeable(m);
            let target = proto;
            if (elsewhere) {
                place.set(m.name, [null, null]);
                continue;
            }
            if (global) {
                target = window;
                globalPlace.set(m.name, [fixed ? 0 : isAttribute ? 2 : 1, m.partial ? 1e6 : i]);
                if (own(proto, m.name)) bad(at, 'va en el objeto global, no en el prototipo');
            } else if (fixed) {
                target = samples[name];
                unforgeablePlace.set(m.name, [isAttribute ? 2 : 1, m.partial ? 1e6 : i]);
                if (own(proto, m.name)) bad(at, '[LegacyUnforgeable] va en cada objeto, no en el prototipo');
                if (!target) continue;
            } else {
                place.set(m.name, [isAttribute ? 1 : 2, m.stringifier && !isAttribute ? null : m.partial ? 1e6 : i]);
            }
            const p = own(target, m.name);
            if (!p) continue;
            const spot = global ? name + ' (global).' + m.name : at;
            isAttribute ? attribute(spot, p, m, fixed) : operation(spot, p, m, lengthOf(m), fixed);
        }
        constants.forEach((m, j) => {
            place.set(m.name, [4, j]);
            const p = own(proto, m.name);
            if (p) constant(where + '.prototype.' + m.name, p, m); else bad(where + '.prototype.' + m.name, 'falta la constante en el prototipo');
        });
        // El `toString` de un atributo `stringifier` no tiene sitio fijado.
        if (attributes.some(m => m.stringifier) && !place.has('toString')) place.set('toString', [null, null]);
        // Iteracion, maplike y setlike: su puesto entre las operaciones no esta fijado.
        const loop = all.find(m => ['iterable', 'maplike', 'setlike', 'async'].includes(m.kind));
        if (loop) {
            const at = where + '.prototype';
            let names = loop.kind === 'async' ? (loop.pair ? ['entries', 'keys', 'values'] : ['values']) : ['entries', 'keys', 'values', 'forEach'];
            if (loop.kind === 'maplike') names = ['entries', 'keys', 'values', 'forEach', 'get', 'has', ...(loop.readonly ? [] : ['set', 'delete', 'clear'])];
            if (loop.kind === 'setlike') names = ['entries', 'keys', 'values', 'forEach', 'has', ...(loop.readonly ? [] : ['add', 'delete', 'clear'])];
            const lengths = { entries: 0, keys: 0, values: 0, forEach: 1, get: 1, has: 1, set: 2, delete: 1, clear: 0, add: 1 };
            // Los que la interfaz declara ella misma ya estan mirados.
            for (const n of names) {
                if (operations.some(o => o.name === n)) continue;
                place.set(n, [loop.kind === 'iterable' || loop.kind === 'async' ? 3 : null, null]);
                const p = own(proto, n);
                if (!p) bad(at + '.' + n, 'falta en una interfaz ' + loop.kind);
                // En un `setlike`, `keys` es la misma funcion que `values` (WebIDL, `js-set-keys`).
                else if (loop.kind === 'setlike' && n === 'keys') {
                    data(at + '.' + n, p, 'wec');
                    if (p.value !== own(proto, 'values')?.value) bad(at + '.' + n, 'no es la funcion de values');
                } else operation(at + '.' + n, p, { name: n }, lengths[n], false);
            }
            if (loop.kind === 'maplike' || loop.kind === 'setlike') {
                place.set('size', [null, null]);
                const p = own(proto, 'size');
                if (p) attribute(at + '.size', p, { name: 'size', readonly: true, ea: new Map() }, false);
                else bad(at + '.size', 'falta en una interfaz ' + loop.kind);
            }
            const symbol = loop.kind === 'async' ? Symbol.asyncIterator : Symbol.iterator;
            const same = loop.kind === 'maplike' || (loop.kind === 'iterable' && loop.pair) || (loop.kind === 'async' && loop.pair) ? 'entries' : 'values';
            const p = own(proto, symbol);
            if (!p) bad(at, 'sin ' + String(symbol));
            else {
                data(at + '[' + symbol.description + ']', p, 'w-c');
                if (p.value !== proto[same]) bad(at, symbol.description + ' no es ' + same);
            }
            if (loop.kind === 'iterable' && !loop.pair) {
                for (const n of names) if (own(proto, n)?.value !== Array.prototype[n]) bad(at + '.' + n, 'no es el de Array.prototype');
            }
        }
        const unscopables = all.filter(m => m.ea.has('Unscopable')).map(m => m.name);
        const list = own(proto, Symbol.unscopables);
        if (unscopables.length) {
            if (!list) bad(where + '.prototype', 'sin @@unscopables');
            else {
                data(where + '.prototype[@@unscopables]', list, '--c');
                if (protoOf(list.value) !== null) bad(where + '.prototype', '@@unscopables con prototipo');
                for (const n of unscopables) if (own(proto, n) && list.value[n] !== true) bad(where + '.prototype', '@@unscopables sin ' + n);
            }
        }
        order(where, c, statics);
        order(where + '.prototype', proto, place);
        if (global) order(name + ' (global)', window, globalPlace);
        if (samples[name]) order(name + ' (objeto)', samples[name], unforgeablePlace);
        for (const k of namesOf(c)) if (!statics.has(k)) extras.push(where + '.' + k);
        for (const k of namesOf(proto)) if (!place.has(k)) extras.push(where + '.prototype.' + k);
        // Los nombres heredados de otra interfaz no se repiten: un alias o una fabrica.
        const factory = def.ea.get('LegacyFactoryFunction');
        if (factory && own(window, factory[1])) {
            const f = factory[1], p = own(window, f);
            known.add(f);
            data(f, p, 'w-c');
            func(f, window[f], f, required(factory.slice(3, -1)));
            const q = own(window[f], 'prototype');
            if (!q || q.value !== proto) bad(f, 'su prototype no es el de ' + name);
            else data(f + '.prototype', q, '---');
        }
        const alias = def.ea.get('LegacyWindowAlias');
        if (alias) {
            for (const a of alias.slice(1).filter(t => /^[A-Za-z]/.test(t))) {
                const p = own(window, a);
                if (!p) continue;
                known.add(a);
                data(a, p, 'w-c');
                if (p.value !== c) bad(a, 'no es ' + name);
            }
        }
    }
    // En el objeto global, las interfaces que se heredan van antes que las que las heredan.
    const where = new Map(namesOf(window).map((k, i) => [k, i]));
    for (const [name, def] of defs) {
        if (def.kind === 'interface' && def.parent && where.has(name) && where.has(def.parent) && where.get(name) < where.get(def.parent)) {
            bad(globalName + ' (global)', 'orden: ' + name + ' antes que ' + def.parent + ', de la que hereda');
        }
    }
    const language = new Set(languageNames);
    for (const k of namesOf(window)) {
        const v = own(window, k).value;
        if (!language.has(k) && !known.has(k) && typeof v === 'function' && /^[A-Z]/.test(k)) extras.push(k);
    }
    // La tabla del orden: de cada interfaz y espacio de nombres, la que hereda y sus miembros.
    const table = [];
    for (const [name, def] of defs) {
        if (def.kind === 'mixin') continue;
        const members = piecesOf(name).flatMap(d => d.members);
        for (const [to, mixin] of includes) if (to === name) members.push(...piecesOf(mixin).flatMap(d => d.members));
        members.sort((a, b) => !!a.partial - !!b.partial);
        const list = new Set();
        for (const m of members) {
            if (m.kind === 'iterable') ['entries', 'keys', 'values', 'forEach'].forEach(n => list.add(n));
            else if (m.kind === 'async') ['entries', 'keys', 'values'].forEach(n => list.add(n));
            else if (m.kind === 'maplike') ['size', 'entries', 'keys', 'values', 'forEach', 'get', 'has', 'set', 'delete', 'clear'].forEach(n => list.add(n));
            else if (m.kind === 'setlike') ['size', 'entries', 'keys', 'values', 'forEach', 'has', 'add', 'delete', 'clear'].forEach(n => list.add(n));
            // Un nombre que es estatico y tambien de instancia va en el puesto del de instancia.
            else if (m.name && !(m.static && members.some(o => o.name === m.name && !o.static))) {
                list.add(m.name);
                if (m.stringifier && m.kind === 'attribute') list.add('toString');
            }
        }
        for (const d of defs.values()) if (d.ea.get('LegacyNamespace')?.[1] === name) list.add(d.name);
        table.push([name, def.parent || '-', [...list].join(' ')]);
    }
    // Las interfaces y espacios de nombres que hay, los de dentro de un espacio de nombres tambien.
    const present = [...known];
    return JSON.stringify({ checked, deviations, extras, present, table });
}
