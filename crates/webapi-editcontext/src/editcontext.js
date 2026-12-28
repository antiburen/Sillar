// `EditContext` (w3c.github.io/edit-context): el texto y la seleccion que la pagina pinta por su
// cuenta, sus sucesos y donde esta lo escrito. `N` son las primitivas de `lib.rs`; `W`, las
// funciones de fabrica (`originals.rs`): se carga cuando la pagina ya ha corrido.
(function (N, W) {
  'use strict';
  const apply = W['Reflect.apply'], gopd = W['Object.getOwnPropertyDescriptor'], gpo = W['Object.getPrototypeOf'];
  const setProto = W['Object.setPrototypeOf'], defineProp = W['Object.defineProperty'];
  const TE = W.TypeError, NumberC = W.Number, EventC = W.Event, TargetC = W.EventTarget;
  // Los descriptores no heredan: la pagina puede llenar `Object.prototype`.
  const dp = (o, k, d) => defineProp(o, k, setProto(d, null));
  const WM = W.WeakMap, wmGet = W['WeakMap.get'], wmSet = W['WeakMap.set'];
  const addEL = W['EventTarget.addEventListener'], preventDefault = W['Event.preventDefault'];
  const trunc = W['Math.trunc'], slice = W['String.slice'];
  const ARRAY = gpo([]);
  // Lo que se mira alrededor del cursor para borrar una letra o una palabra.
  const WINDOW = 4096;
  // Rectangulos y formatos que se guardan como mucho: vienen de la pagina.
  const MAX_ITEMS = 65536;

  const D = new WM();
  const data = o => (o !== null && typeof o === 'object' ? apply(wmGet, D, [o]) : undefined);
  const own = (o, kind) => { const x = data(o); if (x === undefined || x.kind !== kind) throw new TE('Illegal invocation'); return x; };
  const bind = (o, x) => { setProto(x, null); apply(wmSet, D, [o, x]); };
  const bare = () => setProto([], null);
  // Una lista de la pagina con lo de una interna, sin pasar por sus escritores.
  const published = list => {
    const out = [];
    for (let i = 0; i < list.length; i++) dp(out, i, { value: list[i], writable: true, enumerable: true, configurable: true });
    return out;
  };

  // ---- conversiones de Web IDL ----
  const need = (got, n, what, on) => { if (got < n) throw new TE(`Failed to execute '${what}' on '${on}': ${n} argument${n > 1 ? 's' : ''} required, but only ${got} present.`); };
  const needType = (got, on) => { if (got < 1) throw new TE(`Failed to construct '${on}': 1 argument required, but only 0 present.`); };
  const ulong = v => {
    const n = +v;
    if (n !== n || n === Infinity || n === -Infinity) return 0;
    const t = trunc(n) % 4294967296;
    return t < 0 ? t + 4294967296 : t + 0;
  };
  const string = v => `${v}`;
  // Leer un argumento que falta llegaria a `Object.prototype`.
  const at = (args, i) => (args.length > i ? args[i] : undefined);
  const dictionary = (v, on) => {
    if (v === undefined || v === null) return { __proto__: null };
    if (typeof v !== 'object' && typeof v !== 'function') throw new TE(`Failed to construct '${on}': The provided value is not of type '${on}Init'.`);
    return v;
  };
  const member = (dict, name, convert, fallback) => { const v = dict[name]; return v === undefined ? fallback : convert(v); };
  const sequence = (value, what, each) => {
    if (value === null || (typeof value !== 'object' && typeof value !== 'function')) throw new TE(`${what}The provided value cannot be converted to a sequence.`);
    const out = bare();
    for (const item of value) {
      const kept = each(item);
      if (out.length < MAX_ITEMS) out[out.length] = kept;
    }
    return out;
  };
  const STYLES = ['none', 'solid', 'dotted', 'dashed', 'wavy'], THICKNESS = ['none', 'thin', 'thick'];
  const enumeration = (list, type) => v => {
    const s = string(v);
    for (let i = 0; i < list.length; i++) if (list[i] === s) return list[i];
    throw new TE(`Failed to construct 'TextFormat': The provided value '${s}' is not a valid enum value of type ${type}.`);
  };
  // Un `DOMRect` de verdad (no vale un `DOMRectReadOnly`), como lo guardamos.
  const rect = (v, what) => {
    const r = N.readRect(v);
    if (r === null) throw new TE(`${what}parameter is not of type 'DOMRect'.`);
    return setProto(r, null);
  };
  const domRect = r => N.domRect(r[0], r[1], r[2], r[3]);

  // ---- sucesos ----
  const handlerStore = new WM();
  function handlers(C, names) {
    for (let i = 0; i < names.length; i++) {
      const name = names[i], on = 'on' + name;
      // La forma literal da a las funciones el nombre que pide Web IDL (`get ontextupdate`).
      dp(C.prototype, on, gopd({
        get [on]() { own(this, 'context'); const h = apply(wmGet, handlerStore, [this]); const f = h && h[name]; return f === undefined ? null : f; },
        set [on](f) {
          own(this, 'context');
          let h = apply(wmGet, handlerStore, [this]);
          if (!h) { h = { __proto__: null }; apply(wmSet, handlerStore, [this, h]); }
          const first = !(name in h);
          h[name] = typeof f === 'function' || (f !== null && typeof f === 'object') ? f : null;
          if (first) {
            apply(addEL, this, [name, function (e) {
              const fn = h[name];
              if (typeof fn !== 'function') return;
              if (apply(fn, this, [e]) === false) apply(preventDefault, e, []);
            }]);
          }
        },
      }, on));
    }
  }

  class TextFormat {
    constructor() {
      const init = dictionary(at(arguments, 0), 'TextFormat');
      const rangeEnd = member(init, 'rangeEnd', ulong, 0), rangeStart = member(init, 'rangeStart', ulong, 0);
      const underlineStyle = member(init, 'underlineStyle', enumeration(STYLES, 'UnderlineStyle'), 'none');
      const underlineThickness = member(init, 'underlineThickness', enumeration(THICKNESS, 'UnderlineThickness'), 'none');
      bind(this, { kind: 'format', rangeStart, rangeEnd, underlineStyle, underlineThickness });
    }
    get rangeStart() { return own(this, 'format').rangeStart; }
    get rangeEnd() { return own(this, 'format').rangeEnd; }
    get underlineStyle() { return own(this, 'format').underlineStyle; }
    get underlineThickness() { return own(this, 'format').underlineThickness; }
  }

  class TextUpdateEvent extends EventC {
    constructor(type) {
      needType(arguments.length, 'TextUpdateEvent');
      const init = dictionary(at(arguments, 1), 'TextUpdateEvent');
      super(type, init);
      const selectionEnd = member(init, 'selectionEnd', ulong, 0), selectionStart = member(init, 'selectionStart', ulong, 0);
      const text = member(init, 'text', string, '');
      const updateRangeEnd = member(init, 'updateRangeEnd', ulong, 0), updateRangeStart = member(init, 'updateRangeStart', ulong, 0);
      bind(this, { kind: 'textupdate', updateRangeStart, updateRangeEnd, text, selectionStart, selectionEnd });
    }
    get updateRangeStart() { return own(this, 'textupdate').updateRangeStart; }
    get updateRangeEnd() { return own(this, 'textupdate').updateRangeEnd; }
    get text() { return own(this, 'textupdate').text; }
    get selectionStart() { return own(this, 'textupdate').selectionStart; }
    get selectionEnd() { return own(this, 'textupdate').selectionEnd; }
  }

  class TextFormatUpdateEvent extends EventC {
    constructor(type) {
      needType(arguments.length, 'TextFormatUpdateEvent');
      const init = dictionary(at(arguments, 1), 'TextFormatUpdateEvent');
      super(type, init);
      const what = "Failed to construct 'TextFormatUpdateEvent': ";
      const formats = member(init, 'textFormats', v => sequence(v, what, f => {
        const x = data(f);
        if (x === undefined || x.kind !== 'format') throw new TE(what + "Failed to convert value to 'TextFormat'.");
        return f;
      }), bare());
      bind(this, { kind: 'formats', formats });
    }
    getTextFormats() { return published(own(this, 'formats').formats); }
  }

  class CharacterBoundsUpdateEvent extends EventC {
    constructor(type) {
      needType(arguments.length, 'CharacterBoundsUpdateEvent');
      const init = dictionary(at(arguments, 1), 'CharacterBoundsUpdateEvent');
      super(type, init);
      const rangeEnd = member(init, 'rangeEnd', ulong, 0), rangeStart = member(init, 'rangeStart', ulong, 0);
      bind(this, { kind: 'bounds', rangeStart, rangeEnd });
    }
    get rangeStart() { return own(this, 'bounds').rangeStart; }
    get rangeEnd() { return own(this, 'bounds').rangeEnd; }
  }

  // Lanza en `target` un suceso de confianza de la clase `C`.
  const fire = (target, type, C, x) => {
    const ev = N.trusted(type);
    setProto(ev, C.prototype);
    bind(ev, x);
    N.dispatch(target, ev);
  };

  const min = (a, b) => (a < b ? a : b), max = (a, b) => (a > b ? a : b);
  const cut = (s, from, to) => apply(slice, s, [from, to]);
  // Lo que el usuario teclea o borra cambia el texto; pegar, soltar, deshacer y el formato solo se
  // avisan en el elemento (`beforeinput`).
  const HANDLED = {
    __proto__: null, insertText: 1, insertTranspose: 1, deleteWordBackward: 2, deleteWordForward: 2,
    deleteContent: 2, deleteContentBackward: 2, deleteContentForward: 2,
  };

  class EditContext extends TargetC {
    constructor() {
      const init = dictionary(at(arguments, 0), 'EditContext');
      const selectionEnd = member(init, 'selectionEnd', ulong, 0), selectionStart = member(init, 'selectionStart', ulong, 0);
      const text = member(init, 'text', string, '');
      super();
      const s = {
        kind: 'context', text, start: min(selectionStart, text.length), end: min(selectionEnd, text.length),
        control: null, selection: null, boundsStart: 0, bounds: bare(),
        composing: false, compStart: 0, compEnd: 0, session: 0, rec: null,
      };
      bind(this, s);
      const target = this;
      // Donde se escribe, para el sistema: el caracter en el que empieza la composicion, si no la
      // seleccion y si no el editor entero.
      const place = () => {
        const el = s.rec.element;
        if (el === null) return;
        const at = s.compStart - s.boundsStart;
        let r = s.composing && at >= 0 && at < s.bounds.length ? s.bounds[at] : null;
        if (r === null) r = s.selection !== null ? s.selection : s.control;
        if (r === null) N.area(el, 0, 0, 0, 0);
        else N.area(el, r[0], r[1], r[2], r[3]);
      };
      const replace = (from, to, inserted, at) => {
        s.text = cut(s.text, 0, from) + inserted + cut(s.text, to);
        s.start = s.end = at;
      };
      const update = (from, to, inserted) => fire(target, 'textupdate', TextUpdateEvent,
        { kind: 'textupdate', updateRangeStart: from, updateRangeEnd: to, text: inserted, selectionStart: s.start, selectionEnd: s.end });
      const formats = on => {
        const list = bare();
        // El sistema no dice como subrayar cada parte: una sola para toda la composicion.
        if (on) list[0] = new TextFormat({ __proto__: null, rangeStart: s.compStart, rangeEnd: s.compEnd, underlineStyle: 'solid', underlineThickness: 'thin' });
        fire(target, 'textformatupdate', TextFormatUpdateEvent, { kind: 'formats', formats: list });
      };
      const finish = kept => {
        s.composing = false;
        N.composition(target, 'compositionend', kept);
      };
      const rec = {
        __proto__: null,
        element: null,
        place,
        // Lo que el usuario hace fuera de una composicion.
        input(type, typed) {
          const how = HANDLED[type];
          if (how === undefined) return;
          let from = min(s.start, s.end), to = max(s.start, s.end), inserted = '';
          if (how === 1) {
            if (typed === null) return;
            inserted = typed;
          } else if (from === to) {
            if (type === 'deleteContent') return;
            const n = N.span(cut(s.text, max(0, from - WINDOW), from), cut(s.text, from, from + WINDOW), type);
            if (type === 'deleteContentBackward' || type === 'deleteWordBackward') from -= n;
            else to += n;
          }
          if (from === to && inserted === '') return;
          replace(from, to, inserted, from + inserted.length);
          update(from, to, inserted);
          place();
        },
        // El texto provisional de una composicion o, con `done`, el definitivo. `before` avisa al
        // elemento. Dice si la composicion sigue.
        compose(typed, done, cursor, before) {
          if (!s.composing) {
            if (typed === '') return false;
            s.composing = true;
            s.compStart = min(s.start, s.end);
            s.compEnd = max(s.start, s.end);
            const session = ++s.session;
            N.composition(target, 'compositionstart', cut(s.text, s.compStart, s.compEnd));
            if (!s.composing || s.session !== session) return s.composing;
          }
          before();
          if (!s.composing) return false;
          // `updateText` pudo acortar el texto a media composicion.
          const from = min(s.compStart, s.text.length), to = min(s.compEnd, s.text.length);
          s.compStart = from;
          s.compEnd = from + typed.length;
          replace(from, to, typed, from + (done || cursor === null ? typed.length : min(cursor, typed.length)));
          update(from, to, typed);
          if (!s.composing) return false;
          formats(!done && typed !== '');
          if (!s.composing) return false;
          fire(target, 'characterboundsupdate', CharacterBoundsUpdateEvent, { kind: 'bounds', rangeStart: s.compStart, rangeEnd: s.compEnd });
          if (!s.composing) return false;
          if (done || typed === '') finish(typed);
          place();
          return s.composing;
        },
        // Se deja de escribir aqui: lo compuesto se queda.
        end() {
          if (!s.composing) return;
          s.composing = false;
          formats(false);
          N.composition(target, 'compositionend', cut(s.text, s.compStart, s.compEnd));
          place();
        },
      };
      s.rec = rec;
      N.register(this, rec);
    }

    updateText(rangeStart, rangeEnd, text) {
      const s = own(this, 'context');
      need(arguments.length, 3, 'updateText', 'EditContext');
      let from = ulong(rangeStart), to = ulong(rangeEnd);
      const inserted = string(text);
      if (from > to) { const t = from; from = to; to = t; }
      from = min(from, s.text.length);
      to = min(to, s.text.length);
      s.text = cut(s.text, 0, from) + inserted + cut(s.text, to);
    }
    updateSelection(start, end) {
      const s = own(this, 'context');
      need(arguments.length, 2, 'updateSelection', 'EditContext');
      s.start = min(ulong(start), s.text.length);
      s.end = min(ulong(end), s.text.length);
    }
    updateControlBounds(controlBounds) {
      const s = own(this, 'context');
      need(arguments.length, 1, 'updateControlBounds', 'EditContext');
      s.control = rect(controlBounds, "Failed to execute 'updateControlBounds' on 'EditContext': ");
      s.rec.place();
    }
    updateSelectionBounds(selectionBounds) {
      const s = own(this, 'context');
      need(arguments.length, 1, 'updateSelectionBounds', 'EditContext');
      s.selection = rect(selectionBounds, "Failed to execute 'updateSelectionBounds' on 'EditContext': ");
      s.rec.place();
    }
    updateCharacterBounds(rangeStart, characterBounds) {
      const s = own(this, 'context');
      need(arguments.length, 2, 'updateCharacterBounds', 'EditContext');
      const from = ulong(rangeStart);
      const what = "Failed to execute 'updateCharacterBounds' on 'EditContext': ";
      const bounds = sequence(characterBounds, what, r => rect(r, what));
      s.boundsStart = from;
      s.bounds = bounds;
      s.rec.place();
    }
    attachedElements() {
      const el = own(this, 'context').rec.element;
      return el === null ? [] : [el];
    }
    get text() { return own(this, 'context').text; }
    get selectionStart() { return own(this, 'context').start; }
    get selectionEnd() { return own(this, 'context').end; }
    get characterBoundsRangeStart() { return own(this, 'context').boundsStart; }
    characterBounds() {
      const bounds = own(this, 'context').bounds, out = bare();
      for (let i = 0; i < bounds.length; i++) out[i] = domRect(bounds[i]);
      return published(out);
    }
  }
  handlers(EditContext, ['textupdate', 'textformatupdate', 'characterboundsupdate', 'compositionstart', 'compositionend']);

  const api = { __proto__: null, EditContext, TextFormat, TextUpdateEvent, TextFormatUpdateEvent, CharacterBoundsUpdateEvent };
  const tag = W.Symbol.toStringTag, names = W['Reflect.ownKeys'](api);
  for (let i = 0; i < names.length; i++) dp(api[names[i]].prototype, tag, { value: names[i], configurable: true });
  return api;
})
