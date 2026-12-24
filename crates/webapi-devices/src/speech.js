// `speechSynthesis` sobre las primitivas de `speech.rs` (N). El navegador decide si se puede hablar,
// lleva la cola y es quien habla; aqui estan las interfaces y lo que la pagina pidio, a la espera de
// lo que llegue en `voices` y `spoke`. `W` son las funciones de fabrica (`originals.rs`).
(function (N, W) {
  'use strict';
  const dp = (o, k, d) => W['Object.defineProperty'](o, k, W['Object.setPrototypeOf'](d, null)), apply = W['Reflect.apply'];
  const setProto = W['Object.setPrototypeOf'];
  const TE = W.TypeError, NumberC = W.Number, StringC = W.String, EventC = W.Event, EventTargetC = W.EventTarget;
  const WM = W.WeakMap, wmGet = W['WeakMap.get'], wmSet = W['WeakMap.set'];
  const tagSym = W.Symbol.toStringTag;
  const addListener = W['EventTarget.addEventListener'];

  const D = new WM();
  const data = o => o !== null && typeof o === 'object' ? apply(wmGet, D, [o]) : undefined;
  const own = (o, kind) => { const x = data(o); if (x === undefined || x.kind !== kind) throw new TE('Illegal invocation'); return x; };
  const bind = (o, x) => { setProto(x, null); apply(wmSet, D, [o, x]); };
  let making = null;
  const build = (C, x) => { making = x; try { return new C(); } finally { making = null; } };
  const brand = o => { const x = making; if (x === null) throw new TE('Illegal constructor'); making = null; bind(o, x); };
  // Listas sin prototipo: asignar en una normal llamaria a lo que la pagina ponga en `Object.prototype`.
  const bare = () => setProto([], null);

  // Un manejador `on...`: un oyente puesto la primera vez, en su sitio.
  const handler = (o, handlers, name, v) => {
    const old = handlers[name];
    const now = typeof v === 'function' || (v !== null && typeof v === 'object') ? v : null;
    handlers[name] = now;
    if (old === undefined && now !== null) apply(addListener, o, [name, e => { const f = handlers[name]; if (typeof f === 'function') apply(f, o, [e]); }]);
  };
  const slot = (handlers, name) => handlers[name] === undefined ? null : handlers[name];

  class SpeechSynthesisVoice {
    constructor() { brand(this); }
    get voiceURI() { return own(this, 'voice').name; }
    get name() { return own(this, 'voice').name; }
    get lang() { return own(this, 'voice').lang; }
    get localService() { own(this, 'voice'); return true; }
    get default() { return own(this, 'voice').byDefault; }
  }

  const float = (v, what) => {
    const n = NumberC(v);
    if (n - n !== 0) throw new TE("Failed to set the '" + what + "' property on 'SpeechSynthesisUtterance': The provided float value is non-finite.");
    return n;
  };
  const clamp = (n, low, high) => n < low ? low : n > high ? high : n;

  class SpeechSynthesisUtterance extends EventTargetC {
    constructor() {
      super();
      const text = arguments.length > 0 && arguments[0] !== undefined ? `${arguments[0]}` : '';
      bind(this, { kind: 'utterance', text, lang: '', voice: null, volume: 1, rate: 1, pitch: 1, handlers: { __proto__: null } });
    }
    get text() { return own(this, 'utterance').text; }
    set text(v) { own(this, 'utterance').text = `${v}`; }
    get lang() { return own(this, 'utterance').lang; }
    set lang(v) { own(this, 'utterance').lang = `${v}`; }
    get voice() { return own(this, 'utterance').voice; }
    set voice(v) {
      const x = own(this, 'utterance');
      if (v !== null && v !== undefined && (data(v) === undefined || data(v).kind !== 'voice')) throw new TE("Failed to set the 'voice' property on 'SpeechSynthesisUtterance': Failed to convert value to 'SpeechSynthesisVoice'.");
      x.voice = v === undefined ? null : v;
    }
    get volume() { return own(this, 'utterance').volume; }
    set volume(v) { own(this, 'utterance').volume = clamp(float(v, 'volume'), 0, 1); }
    get rate() { return own(this, 'utterance').rate; }
    set rate(v) { own(this, 'utterance').rate = clamp(float(v, 'rate'), 0.1, 10); }
    get pitch() { return own(this, 'utterance').pitch; }
    set pitch(v) { own(this, 'utterance').pitch = clamp(float(v, 'pitch'), 0, 2); }
    get onstart() { return slot(own(this, 'utterance').handlers, 'start'); }
    set onstart(v) { handler(this, own(this, 'utterance').handlers, 'start', v); }
    get onend() { return slot(own(this, 'utterance').handlers, 'end'); }
    set onend(v) { handler(this, own(this, 'utterance').handlers, 'end', v); }
    get onerror() { return slot(own(this, 'utterance').handlers, 'error'); }
    set onerror(v) { handler(this, own(this, 'utterance').handlers, 'error', v); }
    get onpause() { return slot(own(this, 'utterance').handlers, 'pause'); }
    set onpause(v) { handler(this, own(this, 'utterance').handlers, 'pause', v); }
    get onresume() { return slot(own(this, 'utterance').handlers, 'resume'); }
    set onresume(v) { handler(this, own(this, 'utterance').handlers, 'resume', v); }
    get onmark() { return slot(own(this, 'utterance').handlers, 'mark'); }
    set onmark(v) { handler(this, own(this, 'utterance').handlers, 'mark', v); }
    get onboundary() { return slot(own(this, 'utterance').handlers, 'boundary'); }
    set onboundary(v) { handler(this, own(this, 'utterance').handlers, 'boundary', v); }
  }

  const unsigned = v => NumberC(v) >>> 0;
  const eventData = (args, failure) => {
    if (args.length < 2) throw new TE(failure + '2 arguments required, but only ' + args.length + ' present.');
    const o = args[1];
    if (o === null || (typeof o !== 'object' && typeof o !== 'function')) throw new TE(failure + "The provided value is not of type 'SpeechSynthesisEventInit'.");
    const utterance = o.utterance;
    if (data(utterance) === undefined || data(utterance).kind !== 'utterance') throw new TE(failure + "Failed to read the 'utterance' property from 'SpeechSynthesisEventInit': Required member is undefined.");
    const given = (k, d) => o[k] === undefined ? d : o[k];
    return { o, kind: 'event', utterance, charIndex: unsigned(given('charIndex', 0)), charLength: unsigned(given('charLength', 0)), elapsedTime: NumberC(given('elapsedTime', 0)), name: StringC(given('name', '')), error: null };
  };

  class SpeechSynthesisEvent extends EventC {
    constructor(type, eventInitDict) {
      // Los sucesos que crea el navegador no pasan por aqui.
      const x = eventData(arguments, "Failed to construct '" + (new.target === SpeechSynthesisEvent ? 'SpeechSynthesisEvent' : 'SpeechSynthesisErrorEvent') + "': ");
      super(type, x.o);
      delete x.o;
      bind(this, x);
    }
    get utterance() { return own(this, 'event').utterance; }
    get charIndex() { return own(this, 'event').charIndex; }
    get charLength() { return own(this, 'event').charLength; }
    get elapsedTime() { return own(this, 'event').elapsedTime; }
    get name() { return own(this, 'event').name; }
  }

  const ERRORS = ['canceled', 'interrupted', 'audio-busy', 'audio-hardware', 'network', 'synthesis-unavailable', 'synthesis-failed', 'language-unavailable', 'voice-unavailable', 'text-too-long', 'invalid-argument', 'not-allowed'];
  class SpeechSynthesisErrorEvent extends SpeechSynthesisEvent {
    constructor(type, eventInitDict) {
      const failure = "Failed to construct 'SpeechSynthesisErrorEvent': ";
      if (arguments.length < 2) throw new TE(failure + '2 arguments required, but only ' + arguments.length + ' present.');
      super(type, eventInitDict);
      const error = eventInitDict.error === undefined ? undefined : StringC(eventInitDict.error);
      let known = false;
      for (let i = 0; i < ERRORS.length; i++) if (ERRORS[i] === error) known = true;
      if (!known) throw new TE(failure + (error === undefined ? "Failed to read the 'error' property from 'SpeechSynthesisErrorEventInit': Required member is undefined." : "Failed to read the 'error' property from 'SpeechSynthesisErrorEventInit': The provided value '" + error + "' is not a valid enum value of type SpeechSynthesisErrorCode."));
      own(this, 'event').error = error;
    }
    get error() { const e = own(this, 'event').error; if (e === null) throw new TE('Illegal invocation'); return e; }
  }

  // ---- el sintetizador ----
  // Los topes del navegador, que los vuelve a mirar: aqui se falla sin mandar nada, para que un
  // bucle no inunde el canal ni se copie un texto enorme.
  const MAX_PENDING = 256, MAX_TEXT = 32767, MAX_NAME = 256, MAX_REFUSED = 1024;
  // Lo pedido que no ha acabado, por orden, y lo cancelado que aun espera su aviso.
  let queue = bare(), cancelled = bare(), voices = bare(), next = 1, paused = false;
  // Hasta que acaba la tarea: la pausa sin mandar, si ya se mando un `cancel` sin hablar despues y
  // lo rechazado aqui, sin avisar.
  let wantPause = null, cancelSent = false, refused = bare(), deferred = false;
  const flushPause = () => {
    if (wantPause === null) return;
    const p = wantPause;
    wantPause = null;
    N.pause(p);
  };
  const flush = () => {
    deferred = false;
    cancelSent = false;
    flushPause();
    const now = refused;
    refused = bare();
    for (let i = 0; i < now.length; i++) tell(now[i], 'error', 0, 0, '', now[i].error);
  };
  const defer = () => {
    if (deferred) return;
    deferred = true;
    if (!N.defer()) flush();
  };
  const busy = () => N.busy(queue.length > 0);
  const find = (list, id) => { for (let i = 0; i < list.length; i++) if (list[i].id === id) return i; return -1; };
  const remove = (list, at) => { for (let i = at; i + 1 < list.length; i++) list[i] = list[i + 1]; list.length--; };

  class SpeechSynthesis extends EventTargetC {
    constructor() { super(); brand(this); }
    get pending() { own(this, 'synthesis'); return queue.length > 1; }
    get speaking() { own(this, 'synthesis'); return queue.length > 0; }
    get paused() { own(this, 'synthesis'); return paused; }
    get onvoiceschanged() { return slot(own(this, 'synthesis').handlers, 'voiceschanged'); }
    set onvoiceschanged(v) { handler(this, own(this, 'synthesis').handlers, 'voiceschanged', v); }
    getVoices() {
      own(this, 'synthesis');
      // Sin lista (aun no llego, o no se pudo leer) se vuelve a pedir.
      if (voices.length === 0) N.list();
      const out = [];
      for (let i = 0; i < voices.length; i++) dp(out, i, { value: voices[i], writable: true, enumerable: true, configurable: true });
      return out;
    }
    speak(utterance) {
      own(this, 'synthesis');
      const failure = "Failed to execute 'speak' on 'SpeechSynthesis': ";
      if (arguments.length < 1) throw new TE(failure + '1 argument required, but only 0 present.');
      const u = data(utterance);
      if (u === undefined || u.kind !== 'utterance') throw new TE(failure + "parameter 1 is not of type 'SpeechSynthesisUtterance'.");
      // Lo cancelado cuenta hasta que el navegador contesta.
      const error = queue.length + cancelled.length >= MAX_PENDING ? 'synthesis-failed'
        : u.text.length > MAX_TEXT ? 'text-too-long'
          : u.lang.length > MAX_NAME ? 'language-unavailable' : null;
      if (error !== null) {
        if (refused.length < MAX_REFUSED) {
          refused[refused.length] = { __proto__: null, utterance, start: 0, error };
          defer();
        }
        return;
      }
      const id = next++;
      queue[queue.length] = { __proto__: null, id, utterance, start: 0 };
      busy();
      const voice = u.voice === null ? '' : data(u.voice).name;
      cancelSent = false;
      flushPause();
      N.speak(id, u.text, voice, u.lang, u.rate, u.pitch, u.volume);
    }
    cancel() {
      own(this, 'synthesis');
      for (let i = 0; i < queue.length; i++) cancelled[cancelled.length] = queue[i];
      queue = bare();
      paused = false;
      wantPause = null;
      busy();
      // Aunque aqui no haya nada: puede quitar la pausa de otro documento. Las seguidas, una sola.
      if (!cancelSent) {
        cancelSent = true;
        N.cancel();
        defer();
      }
    }
    // Se manda al acabar la tarea (o antes de hablar): de muchas seguidas, la ultima.
    pause() { own(this, 'synthesis'); wantPause = true; defer(); }
    resume() { own(this, 'synthesis'); wantPause = false; defer(); }
  }

  const CLASSES = [SpeechSynthesis, SpeechSynthesisUtterance, SpeechSynthesisVoice, SpeechSynthesisEvent, SpeechSynthesisErrorEvent];
  const NAMES = ['SpeechSynthesis', 'SpeechSynthesisUtterance', 'SpeechSynthesisVoice', 'SpeechSynthesisEvent', 'SpeechSynthesisErrorEvent'];
  for (let i = 0; i < 5; i++) dp(CLASSES[i].prototype, tagSym, { value: NAMES[i], configurable: true });

  const synthesis = build(SpeechSynthesis, { kind: 'synthesis', handlers: { __proto__: null } });
  // El unico sitio que lanza sucesos de confianza: en `target`, uno de la interfaz `C` con los datos `x`.
  const emit = (target, type, C, x) => { const ev = N.trusted(type); setProto(ev, C.prototype); bind(ev, x); N.fire(target, ev); };
  const tell = (item, type, charIndex, charLength, name, error) => {
    // `elapsedTime` en milisegundos, como Chrome.
    const x = { kind: 'event', utterance: item.utterance, charIndex, charLength, elapsedTime: type === 'start' || item.start === 0 ? 0 : N.now() - item.start, name, error };
    emit(item.utterance, type, error === null ? SpeechSynthesisEvent : SpeechSynthesisErrorEvent, x);
  };

  return {
    SpeechSynthesis,
    SpeechSynthesisUtterance,
    SpeechSynthesisVoice,
    SpeechSynthesisEvent,
    SpeechSynthesisErrorEvent,
    synthesis,
    flush,
    // Las voces del equipo: nombres, idiomas y cual es la de siempre.
    voices(names, langs, byDefault) {
      // Sin ninguna antes ni ahora no hay cambio que contar (y contarlo haria pedirlas sin fin).
      if (names.length === 0 && voices.length === 0) return;
      voices = bare();
      for (let i = 0; i < names.length; i++) voices[i] = build(SpeechSynthesisVoice, { kind: 'voice', name: names[i], lang: langs[i], byDefault: byDefault === i });
      emit(synthesis, 'voiceschanged', EventC, { kind: 'plain' });
    },
    // Algo de la frase `id`: `mark` es start, word, sentence, end, pause, resume o un error.
    spoke(id, mark, index, length) {
      if (mark === 'pause') paused = true;
      // Tambien si otro documento quito la pausa cancelando.
      if (mark === 'resume' || mark === 'interrupted') paused = false;
      let at = find(queue, id);
      if (at < 0) {
        // Lo cancelado solo espera saber como acabo (quiza ya habia acabado).
        at = find(cancelled, id);
        if (at < 0) return;
        const item = cancelled[at];
        if (mark === 'end') {
          remove(cancelled, at);
          tell(item, 'end', index, 0, '', null);
          return;
        }
        for (let i = 0; i < ERRORS.length; i++) {
          if (ERRORS[i] === mark) { remove(cancelled, at); tell(item, 'error', 0, 0, '', mark); return; }
        }
        return;
      }
      const item = queue[at];
      if (mark === 'start') {
        item.start = N.now();
        tell(item, 'start', 0, 0, '', null);
      } else if (mark === 'word' || mark === 'sentence') {
        tell(item, 'boundary', index, length, mark, null);
      } else if (mark === 'pause' || mark === 'resume') {
        tell(item, mark, index, length, '', null);
      } else {
        remove(queue, at);
        busy();
        if (mark === 'end') tell(item, 'end', index, 0, '', null);
        else tell(item, 'error', 0, 0, '', mark);
      }
    },
  };
});
