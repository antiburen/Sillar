//! La marca de las interfaces del anfitrion: cada miembro de una clase (getter, setter o metodo)
//! solo actua sobre un `this` de su interfaz o de una que la hereda, como en WebIDL, y la
//! comprobacion esta aqui, en la llamada, y no en cada cuerpo.
//!
//! La interfaz se reconoce por su nombre, que dan la clase del objeto y sus antepasadas (no el
//! prototipo, que el script puede cambiar): asi vale lo mismo en todas las ventanas del runtime.

use crate::CallInfo;
use crate::api::{CLASS_INDEX_BITS, ClassId, Rooted};
use crate::heap::{CellData, Kind, oflags};
use crate::runtime::*;
use crate::value::*;

/// El metodo o atributo devuelve una promesa: con un `this` ajeno la rechaza en vez de lanzar.
pub const RETURNS_PROMISE: u8 = 1;
/// `[LegacyLenientThis]`: con un `this` ajeno no hace nada y da `undefined`.
pub const LENIENT_THIS: u8 = 2;

const PRESENT: u32 = 1 << 31;
/// El miembro es de `Window`, de `EventTarget` o de `Location`: los que una ventana de otro origen
/// (o su `location`) puede dejar usar, y lo que pase con ellos lo decide ella.
const FORWARDED: u32 = 1 << 26;
const FLAG_SHIFT: u32 = 24;
/// Una funcion propia del global (`setTimeout`): vale el global de cualquier realm, sea ventana o
/// worker, sin mirar de que interfaz es.
const ANY_GLOBAL: u32 = 1 << 27;

/// Lo que se le pide al `this` de una funcion del anfitrion.
#[derive(Clone, Copy)]
pub(crate) struct Brand {
    /// 0: nada. Si no, la interfaz (16 bits), su profundidad en la herencia y las marcas.
    pub need: u32,
    /// La ultima clase que paso: lo corriente es repetirla.
    pub seen: u32,
    /// La interfaz que declara la funcion, mas uno, aunque no le pida nada a `this` (constructores
    /// y miembros estaticos). 0: ninguna que no diga ya `need`.
    pub of: u16,
}

impl Brand {
    pub(crate) const NONE: Brand = Brand { need: 0, seen: u32::MAX, of: 0 };
}

/// Los nombres de interfaz vistos.
#[derive(Default)]
pub(crate) struct Brands {
    ids: std::collections::HashMap<Box<str>, u16>,
    /// La interfaz del global de cada realm (`Window`, `DedicatedWorkerGlobalScope`...), por hueco.
    globals: Vec<u32>,
    /// El sitio donde una envoltura guarda la funcion que llama.
    forward: Option<Rooted>,
}

impl Brands {
    /// La marca de la interfaz `name`. Los nombres son los del anfitrion, unos cientos.
    pub(crate) fn id(&mut self, name: &str) -> u16 {
        if let Some(&id) = self.ids.get(name) {
            return id;
        }
        let id = self.ids.len().min(u16::MAX as usize) as u16;
        self.ids.insert(name.into(), id);
        id
    }
    fn name(&self, id: u16) -> Option<&str> {
        self.ids.iter().find(|e| *e.1 == id).map(|e| &**e.0)
    }
    fn is(&self, name: &str, id: u16) -> bool {
        self.ids.get(name) == Some(&id)
    }
}

/// Que clase de miembro es una funcion de una interfaz del anfitrion.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemberKind {
    Constructor,
    Method,
    Getter,
    Setter,
}

impl Runtime {
    /// El miembro de una interfaz del anfitrion que se esta ejecutando, sin script por medio:
    /// clase, interfaz que lo declara y nombre. Para que los errores que cree lo nombren.
    pub fn running_member(&mut self) -> Option<(MemberKind, String, String)> {
        let (f, depth) = self.host_at;
        if f == u32::MAX || depth as usize != self.frames.len() || !self.heap.objs.is_live(f) {
            return None;
        }
        let o = ObjId(f);
        let (Kind::HostFn(i), ctor) = (&self.heap.obj(o).kind, self.heap.obj(o).flags & oflags::CTOR != 0) else { return None };
        let brand = self.host_fns.get(*i as usize)?.1;
        let id = match (brand.of, brand.need) {
            (0, 0) => return None,
            (0, need) => need as u16,
            (of, _) => of - 1,
        };
        let interface = self.brands.name(id)?.to_string();
        let name = self.data_name(o)?;
        let (kind, name) = match (ctor, name.strip_prefix("get "), name.strip_prefix("set ")) {
            (true, ..) => (MemberKind::Constructor, name.as_str()),
            (_, Some(n), _) => (MemberKind::Getter, n),
            (_, _, Some(n)) => (MemberKind::Setter, n),
            _ => (MemberKind::Method, name.as_str()),
        };
        Some((kind, interface, name.to_string()))
    }

    /// Apunta que la funcion del anfitrion `f` es de la interfaz que declara `class`.
    pub(crate) fn brand_of(&mut self, f: ObjId, class: u32) {
        let Some(own) = self.class_ref(class).filter(|c| c.branded).and_then(|c| c.chain.last().copied()) else { return };
        if let Kind::HostFn(i) = self.heap.obj(f).kind
            && let Some((_, brand)) = self.host_fns.get_mut(i as usize)
        {
            brand.of = own.saturating_add(1);
        }
    }

    /// El objeto global del realm de `class` es de esa interfaz (y de las que hereda), aunque no
    /// sea un objeto del anfitrion.
    pub fn set_global_interface(&mut self, class: ClassId) {
        let Some(r) = self.class_ref(class.0).map(|c| usize::from(c.realm)) else { return };
        if r >= self.brands.globals.len() {
            if r >= crate::runtime::MAX_REALMS {
                return;
            }
            self.brands.globals.resize(r + 1, u32::MAX);
        }
        self.brands.globals[r] = class.0;
    }

    /// Lo que piden los miembros de `class` con las marcas `flags`.
    pub(crate) fn member_need(&self, class: u32, flags: u8) -> u32 {
        let Some(chain) = self.class_ref(class).map(|c| &c.chain) else { return 0 };
        let Some(&own) = chain.last() else { return 0 };
        let forwarded = ["Window", "EventTarget", "Location"].iter().any(|n| self.brands.is(n, own));
        let forwarded = if forwarded { FORWARDED } else { 0 };
        PRESENT | forwarded | u32::from(flags) << FLAG_SHIFT | ((chain.len() - 1).min(255) as u32) << 16 | u32::from(own)
    }

    /// Las funciones que `class` tiene puestas a mano en su prototipo (despues de construirlo)
    /// piden su interfaz, como las declaradas con la clase: las del anfitrion se marcan y las
    /// escritas en JavaScript se envuelven en una que comprueba `this` y las llama.
    pub(crate) fn brand_prototype(&mut self, class: u32, proto: ObjId) {
        let mut wrapped = Vec::new();
        for (key, attrs) in self.heap.own_shape_keys(proto) {
            if key == atom::CONSTRUCTOR {
                continue;
            }
            let need = self.member_need(class, 0);
            self.brand_property(proto, key, attrs, need, &mut wrapped);
        }
    }

    /// Lo puesto a mano en los prototipos de las clases ya construidas de este realm (que tambien
    /// se ordenan), y las
    /// propiedades propias del global que son miembros suyos (las que empiezan por minuscula: las
    /// demas son constructores). La ventana y el worker lo llaman al acabar de instalarse, antes
    /// de la pagina. `flags` da las marcas de un miembro de la ventana.
    pub fn brand_built_classes(&mut self, flags: fn(&str) -> u8) {
        let realm = self.heap.realm;
        self.order_deferred = false;
        for i in 0..self.classes.len() {
            let c = &mut self.classes[i];
            let unordered = std::mem::take(&mut c.unordered);
            if let Some((proto, ctor)) = c.built
                && (c.realm == realm || unordered)
            {
                let class = c.generation << CLASS_INDEX_BITS | i as u32;
                if c.branded && c.realm == realm {
                    self.brand_prototype(class, proto);
                }
                // Con lo puesto a mano despues de construirla, cada cosa a su sitio.
                self.order_interface(proto, ctor, (&[], &[]));
            }
        }
        let global = self.global;
        let Some(&class) = self.brands.globals.get(usize::from(realm)) else { return };
        let mut wrapped = Vec::new();
        for (key, attrs) in self.heap.own_shape_keys(global) {
            let PropKey::Str(s) = key else { continue };
            let name = self.heap.str(s).to_string();
            if !name.starts_with(|c: char| c.is_ascii_lowercase()) {
                continue;
            }
            let need = self.member_need(class, flags(&name)) | ANY_GLOBAL;
            self.brand_property(global, key, attrs, need, &mut wrapped);
        }
    }

    /// El metodo o el accesor `key` de `o` pide `need`. `wrapped` recuerda las envolturas, para
    /// que dos nombres de una misma funcion (`entries` y `@@iterator`) sigan siendo una.
    fn brand_property(&mut self, o: ObjId, key: PropKey, attrs: u8, need: u32, wrapped: &mut Vec<(Value, Value)>) {
        let Some((slot, _)) = self.heap.lookup(self.heap.obj(o).shape, key) else { return };
        let held = self.heap.obj(o).slots[slot as usize];
        if let Some(cell) = held.as_cell() {
            let CellData(get, set) = self.heap.cells.items[cell.0 as usize];
            // Lo que aun no se ha creado nace ya como deba.
            if get.is_empty() || set.is_empty() {
                return;
            }
            let get2 = self.brand_function(get, need, wrapped);
            let set2 = self.brand_function(set, need, wrapped);
            if get2 != get || set2 != set {
                self.heap.cells.items[cell.0 as usize] = CellData(get2, set2);
                self.heap.remember(get2);
                self.heap.remember(set2);
            }
        } else {
            let new = self.brand_function(held, need, wrapped);
            if new != held {
                self.replace_named(o, key, new, attrs);
            }
        }
    }

    /// Lo que debe quedar en el sitio de la funcion `f` para que pida `need`.
    pub(crate) fn brand_function(&mut self, f: Value, need: u32, wrapped: &mut Vec<(Value, Value)>) -> Value {
        let Some(o) = f.as_obj() else { return f };
        match self.heap.obj(o).kind {
            Kind::HostFn(i) => {
                if let Some((_, brand)) = self.host_fns.get_mut(i as usize)
                    && brand.need == 0
                {
                    brand.need = need;
                }
                f
            }
            // Las clases (`class X {}`) no son miembros.
            Kind::Func(_) if self.heap.obj(o).flags & oflags::CTOR == 0 => match wrapped.iter().find(|w| w.0 == f) {
                Some(w) => w.1,
                None => {
                    let new = self.forwarder(o, need);
                    wrapped.push((f, new));
                    new
                }
            },
            _ => f,
        }
    }

    /// Una funcion del anfitrion que comprueba `this` y llama a `target`, con su nombre y `length`.
    fn forwarder(&mut self, target: ObjId, need: u32) -> Value {
        let key = match &self.brands.forward {
            Some(k) => k.get(self),
            None => {
                let k = self.new_host_slot_key();
                self.brands.forward = Some(self.root(k));
                k
            }
        };
        let name = self.own_data_property(Value::obj(target), "name").and_then(|n| n.as_str()).map_or_else(String::new, |s| self.heap.str(s).to_string());
        let length = self.own_data_property(Value::obj(target), "length").and_then(Value::as_number).unwrap_or(0.0);
        let call: crate::runtime::HostFn = std::rc::Rc::new(move |rt: &mut Runtime, info: &CallInfo| {
            let Some(key) = rt.brands.forward.as_ref().map(|k| k.get(rt)) else { return Ok(Value::UNDEFINED) };
            let f = rt.host_slot(info.callee, key);
            let this = if info.this.is_nullish() { Value::obj(rt.global) } else { info.this };
            rt.call(f, this, &info.args)
        });
        let o = self.host_fn_object(&name, length as u32, call, false);
        if let Kind::HostFn(i) = self.heap.obj(o).kind
            && let Some((_, brand)) = self.host_fns.get_mut(i as usize)
        {
            brand.need = need;
        }
        self.set_host_slot(Value::obj(o), key, Value::obj(target));
        Value::obj(o)
    }

    /// `this` es de la interfaz `need`. `this` nulo o `undefined` es el global, como en WebIDL.
    fn implements(&self, this: Value, need: u32) -> bool {
        let this = if this.is_nullish() { Value::obj(self.global) } else { this };
        let Some(o) = this.as_obj() else { return false };
        let object = self.heap.obj(o);
        let class = match object.kind {
            Kind::Host(..) if need & ANY_GLOBAL != 0 => return false,
            Kind::Host(class, ..) => class,
            Kind::Proxy(..) => return false,
            _ => {
                let r = usize::from(object.realm);
                // El global de su realm: la ventana, o el ambito que se quedo con lo del
                // documento cuando su ventana paso a otro. Sus nombres sueltos llegan con este.
                if self.realm_global(self.realm_id(object.realm)) != Some(this) && self.realm_scope(object.realm) != Some(o) {
                    return false;
                }
                if need & ANY_GLOBAL != 0 {
                    return true;
                }
                self.brands.globals.get(r).copied().unwrap_or(u32::MAX)
            }
        };
        let depth = (need >> 16 & 255) as usize;
        self.class_ref(class).is_some_and(|c| c.chain.get(depth) == Some(&(need as u16)))
    }

    /// Antes de llamar a la funcion del anfitrion `i`: `None` si `this` le vale. Si no, lo que la
    /// llamada da en su lugar.
    #[inline(never)]
    pub(crate) fn refuse_this(&mut self, i: usize, callee: ObjId, this: Value, args: usize, argc: usize) -> Option<Result<Value, Value>> {
        let need = self.host_fns.get(i)?.1.need;
        if self.implements(this, need) {
            if let Some(o) = this.as_obj()
                && let Kind::Host(class, ..) = self.heap.obj(o).kind
                && let Some((_, brand)) = self.host_fns.get_mut(i)
            {
                brand.seen = class;
            }
            return None;
        }
        // Sin receptor vale la ventana del realm de la funcion: una guardada de una que ya muestra
        // otro origen se niega como cualquier acceso.
        if this.is_nullish()
            && need & FORWARDED != 0
            && let Some(w) = self.realm_window(self.heap.obj(callee).realm).map(Value::obj).filter(|w| self.is_foreign_window(*w))
        {
            return Some(self.get_property(w, "").map_err(|e| e.value));
        }
        let flags = (need >> FLAG_SHIFT & 3) as u8;
        // Lo de otro origen se mira antes que el tipo, como en los navegadores.
        if self.is_window_view(this) {
            let done = if need & FORWARDED != 0 {
                let args = self.stack[args..args + argc].to_vec();
                self.through_foreign_window(callee, this, &args)
            } else {
                // Ningun nombre vacio es de los que deja: lanza su `SecurityError`.
                self.get_property(this, "").map_err(|e| e.value)
            };
            return Some(match done {
                Err(e) if flags & RETURNS_PROMISE != 0 => self.rejected(e),
                done => done,
            });
        }
        if flags & LENIENT_THIS != 0 {
            return Some(Ok(Value::UNDEFINED));
        }
        if flags & RETURNS_PROMISE == 0 {
            return Some(Err(self.type_err("Illegal invocation")));
        }
        let message = self.refused_promise(callee, need as u16);
        let reason = self.new_error(crate::ErrorType::TypeError, &message);
        Some(self.rejected(reason))
    }

    fn rejected(&mut self, reason: Value) -> Result<Value, Value> {
        let promise = self.create_promise();
        match self.reject_promise_with(promise, reason) {
            Ok(()) => Ok(promise),
            Err(e) => Err(e.value),
        }
    }

    /// Lo que el codigo de `realm` tiene por `window`.
    fn realm_window(&self, realm: u16) -> Option<ObjId> {
        match self.realms.get(usize::from(realm))? {
            RealmSlot::Active => Some(self.window),
            RealmSlot::Parked(state) => Some(state.window),
            RealmSlot::Gone => None,
        }
    }

    /// El ambito global de `realm`: sigue siendo el suyo aunque su ventana muestre ya otra cosa.
    fn realm_scope(&self, realm: u16) -> Option<ObjId> {
        match self.realms.get(usize::from(realm))? {
            RealmSlot::Active => Some(self.global),
            RealmSlot::Parked(state) => Some(state.global),
            RealmSlot::Gone => None,
        }
    }

    /// `this` es la ventana de otro origen (o su `location`): pasa lo mismo que si se le pidiera el miembro a ella,
    /// que solo deja lo que la norma (`location`, `postMessage`...) y para lo demas lanza
    /// `SecurityError`. El cuerpo de la funcion, que leeria el documento propio, no corre.
    fn through_foreign_window(&mut self, callee: ObjId, window: Value, args: &[Value]) -> Result<Value, Value> {
        let name = self.function_name(callee);
        let done = match name.split_once(' ') {
            Some(("get", property)) => self.get_property(window, property),
            Some(("set", property)) => {
                let value = args.first().copied().unwrap_or(Value::UNDEFINED);
                self.set_property(window, property, value).map(|()| Value::UNDEFINED)
            }
            _ => match self.get_property(window, &name) {
                Ok(theirs) if theirs != Value::obj(callee) => self.call_function(theirs, window, args),
                Ok(_) => return Err(self.type_err("Illegal invocation")),
                Err(e) => Err(e),
            },
        };
        done.map_err(|e| e.value)
    }

    fn function_name(&mut self, f: ObjId) -> String {
        match self.own_data_property(Value::obj(f), "name") {
            Some(n) => n.as_str().map_or_else(String::new, |s| self.heap.str(s).to_string()),
            None => String::new(),
        }
    }

    /// El mensaje de Chrome para una operacion o un atributo con promesa.
    fn refused_promise(&mut self, callee: ObjId, interface: u16) -> String {
        let name = self.function_name(callee);
        let interface = self.brands.ids.iter().find(|&(_, &id)| id == interface).map_or("", |(n, _)| n);
        match name.strip_prefix("get ") {
            Some(property) => format!("Failed to read the '{property}' property from '{interface}': Illegal invocation"),
            None => format!("Failed to execute '{name}' on '{interface}': Illegal invocation"),
        }
    }
}
