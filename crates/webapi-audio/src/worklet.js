// El global de un `AudioWorklet` (`AudioWorkletGlobalScope`): `registerProcessor`,
// `AudioWorkletProcessor` y los procesadores de cada nodo. Corre antes que cualquier modulo de la
// pagina y guarda lo que usa: lo que un modulo cambie despues no llega aqui. Las primitivas (N)
// estan en `worklet.rs`.
(function (N) {
  'use strict';
  const g = globalThis, O = Object, R = Reflect;
  const dp = O.defineProperty, sp = O.setPrototypeOf, freeze = O.freeze, gopd = O.getOwnPropertyDescriptor;
  const apply = R.apply, construct = R.construct;
  const TE = TypeError, StringC = String, NumberC = Number, isFiniteF = Number.isFinite;
  const MapC = Map, mGet = MapC.prototype.get, mSet = MapC.prototype.set, mDel = MapC.prototype.delete;
  const WM = WeakMap, wmGet = WM.prototype.get, wmSet = WM.prototype.set;
  const F32 = Float32Array, I32 = Int32Array, StringCtor = String;
  const taLen = gopd(O.getPrototypeOf(F32.prototype), 'length').get;
  const iterSym = Symbol.iterator, tagSym = Symbol.toStringTag;
  const FLT_MAX = 3.4028234663852886e38, MAX_PARAMS = 1024;

  // Sin heredar: leer o escribir no pasa por accesores que un modulo ponga en los prototipos.
  const put = (a, i, v) => dp(a, i, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true });
  const def = (o, k, d) => dp(o, k, sp(d, null));
  const global = (name, value) => def(g, name, { value, writable: true, configurable: true, enumerable: false });

  class WorkletGlobalScope { constructor() { throw new TE('Illegal constructor'); } }
  class AudioWorkletGlobalScope extends WorkletGlobalScope { constructor() { super(); } }
  def(WorkletGlobalScope.prototype, tagSym, { value: 'WorkletGlobalScope', configurable: true });
  def(AudioWorkletGlobalScope.prototype, tagSym, { value: 'AudioWorkletGlobalScope', configurable: true });
  sp(g, AudioWorkletGlobalScope.prototype);
  global('WorkletGlobalScope', WorkletGlobalScope);
  global('AudioWorkletGlobalScope', AudioWorkletGlobalScope);
  const rate = N.rate();
  def(g, 'sampleRate', { get: () => rate, enumerable: true, configurable: true });
  def(g, 'currentFrame', { get: () => N.frame(), enumerable: true, configurable: true });
  def(g, 'currentTime', { get: () => N.frame() / rate, enumerable: true, configurable: true });
  def(g, 'renderQuantumSize', { get: () => 128, enumerable: true, configurable: true });

  // ---- procesadores ----
  // El puerto del procesador que se esta construyendo: lo toma su `super()`.
  let pending = null;
  const ports = new WM();
  class AudioWorkletProcessor {
    constructor() {
      const port = pending;
      if (port === null) throw new TE("Failed to construct 'AudioWorkletProcessor': Illegal invocation of AudioWorkletProcessor constructor.");
      pending = null;
      apply(wmSet, ports, [this, port]);
    }
    get port() {
      const port = apply(wmGet, ports, [this]);
      if (port === undefined) throw new TE('Illegal invocation');
      return port;
    }
  }
  def(AudioWorkletProcessor.prototype, 'port', { get: gopd(AudioWorkletProcessor.prototype, 'port').get, enumerable: true, configurable: true });
  def(AudioWorkletProcessor.prototype, tagSym, { value: 'AudioWorkletProcessor', configurable: true });
  global('AudioWorkletProcessor', AudioWorkletProcessor);

  const registry = new MapC();
  const isConstructor = f => { try { construct(StringCtor, [], f); return true; } catch (e) { return false; } };
  const isObject = v => v !== null && (typeof v === 'object' || typeof v === 'function');
  // Los `parameterDescriptors` de la clase, en una lista plana [nombre, defecto, minimo, maximo,
  // a-rate] por parametro.
  function descriptors(list, w) {
    const flat = sp([], null), seen = new MapC();
    let n = 0;
    if (list === undefined) return { flat, n };
    if (!isObject(list) || typeof list[iterSym] !== 'function') throw new TE(`${w}The 'parameterDescriptors' property is not a sequence.`);
    for (const d of list) {
      if (!isObject(d)) throw new TE(`${w}A parameter descriptor is not an object.`);
      // En el orden del diccionario IDL.
      const rateV = d.automationRate, defV = d.defaultValue, maxV = d.maxValue, minV = d.minValue, nameV = d.name;
      if (nameV === undefined) throw new TE(`${w}Failed to read the 'name' property from 'AudioParamDescriptor': Required member is undefined.`);
      const name = `${nameV}`;
      const num = (v, fallback, key) => {
        if (v === undefined) return fallback;
        const x = NumberC(v);
        if (!isFiniteF(x) || x > FLT_MAX || x < -FLT_MAX) throw new TE(`${w}Failed to read the '${key}' property from 'AudioParamDescriptor': The provided float value is non-finite.`);
        return x;
      };
      const def0 = num(defV, 0, 'defaultValue'), max = num(maxV, FLT_MAX, 'maxValue'), min = num(minV, -FLT_MAX, 'minValue');
      const r = rateV === undefined ? 'a-rate' : `${rateV}`;
      if (r !== 'a-rate' && r !== 'k-rate') throw new TE(`${w}The provided value '${r}' is not a valid enum value of type AutomationRate.`);
      if (apply(mGet, seen, [name])) throw N.dom('NotSupportedError', `${w}Found a duplicate name "${name}" in parameterDescriptors.`);
      apply(mSet, seen, [name, true]);
      if (def0 < min || def0 > max) throw N.dom('InvalidStateError', `${w}The default value (${def0}) of the parameter "${name}" is outside its range [${min}, ${max}].`);
      if (n >= MAX_PARAMS) throw N.dom('NotSupportedError', `${w}Too many parameters.`);
      put(flat, n * 5, name); put(flat, n * 5 + 1, def0); put(flat, n * 5 + 2, min); put(flat, n * 5 + 3, max); put(flat, n * 5 + 4, r === 'a-rate');
      n++;
    }
    return { flat, n };
  }
  const registerProcessor = function registerProcessor(name, processorCtor) {
    const w = "Failed to execute 'registerProcessor' on 'AudioWorkletGlobalScope': ";
    if (arguments.length < 2) throw new TE(`${w}2 arguments required, but only ${arguments.length} present.`);
    const n = `${name}`;
    if (typeof processorCtor !== 'function') throw new TE(`${w}parameter 2 is not of type 'Function'.`);
    if (n === '') throw N.dom('NotSupportedError', `${w}The processor name cannot be empty.`);
    if (apply(mGet, registry, [n]) !== undefined) throw N.dom('NotSupportedError', `${w}An AudioWorkletProcessor with name:"${n}" is already registered.`);
    if (!isConstructor(processorCtor)) throw new TE(`${w}The provided class definition of "${n}" AudioWorkletProcessor is not a constructor.`);
    if (!isObject(processorCtor.prototype)) throw new TE(`${w}The "prototype" of the class definition of "${n}" is not an object.`);
    const d = descriptors(processorCtor.parameterDescriptors, w);
    const names = sp([], null);
    for (let i = 0; i < d.n; i++) put(names, i, d.flat[i * 5]);
    apply(mSet, registry, [n, { __proto__: null, ctor: processorCtor, names }]);
    N.register(n, d.flat, d.n * 5);
  };
  global('registerProcessor', registerProcessor);

  // ---- los nodos ----
  const nodes = new MapC();
  // Lo que entra y sale en el cuanto: [entradas, canales..., salidas, canales..., parametros,
  // tramas...]. Lo escribe `N.layout`.
  const shape = new I32(3 + 32 + 32 + MAX_PARAMS);

  function create(id, name, options, port) {
    const d = apply(mGet, registry, [name]);
    if (d === undefined) return;
    let proc;
    pending = port;
    try { proc = construct(d.ctor, [options]); } finally { pending = null; }
    if (apply(wmGet, ports, [proc]) === undefined) throw new TE('The processor does not extend AudioWorkletProcessor.');
    apply(mSet, nodes, [id, { __proto__: null, proc, names: d.names, key: null, inputs: null, outputs: null, parameters: null, flat: null, flatOut: null, both: null }]);
  }

  // Los arrays de `process`: se rehacen si cambia la forma o la pagina desacoplo un bufer.
  function arrays(s, len) {
    const k = s.key;
    if (k !== null && apply(taLen, k, []) === len) {
      let same = true;
      for (let i = 0; i < len && same; i++) same = k[i] === shape[i];
      for (let i = 0; i < s.flat.length && same; i++) same = apply(taLen, s.flat[i], []) !== 0;
      for (let i = 0; i < s.flatOut.length && same; i++) same = apply(taLen, s.flatOut[i], []) !== 0;
      if (same) return;
    }
    const key = new I32(len);
    for (let i = 0; i < len; i++) key[i] = shape[i];
    const flat = [], flatOut = [];
    let at = 0, nf = 0, no = 0;
    const ports_ = (into, count) => {
      const list = [];
      for (let i = 0; i < count; i++) {
        const channels = [], n = shape[at++];
        for (let c = 0; c < n; c++) {
          const a = new F32(128);
          put(channels, c, a);
          put(into, into.length, a);
        }
        put(list, i, freeze(channels));
      }
      return freeze(list);
    };
    s.inputs = ports_(flat, shape[at++]);
    s.outputs = ports_(flatOut, shape[at++]);
    const params = {}, count = shape[at++];
    for (let i = 0; i < count; i++) {
      const a = new F32(shape[at++]);
      def(params, s.names[i], { value: a, writable: true, enumerable: true, configurable: true });
      put(flat, flat.length, a);
    }
    s.parameters = freeze(params);
    s.flat = flat;
    s.flatOut = flatOut;
    s.key = key;
  }

  // Un cuanto del nodo `id`: 0 si aun no tiene procesador, 1 si `process` devolvio cierto, 2 si no.
  function run(id) {
    const s = apply(mGet, nodes, [id]);
    if (s === undefined) return 0;
    arrays(s, N.layout(shape));
    N.load(s.flat, s.flatOut);
    const proc = s.proc, f = proc.process;
    if (typeof f !== 'function') throw new TE("The 'process' property of an AudioWorkletProcessor is not a function.");
    const r = apply(f, proc, [s.inputs, s.outputs, s.parameters]);
    N.store(s.flatOut);
    return r ? 1 : 2;
  }

  return { __proto__: null, create, run, drop: id => { apply(mDel, nodes, [id]); } };
})
