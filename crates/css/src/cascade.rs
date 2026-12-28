//! Cascada: de las declaraciones aplicables a un elemento a su estilo computado.

use crate::color::{AbsColor, Color, ColorSpace};
use crate::context::{Ctx, ElementCx};
use crate::custom::{CustomMap, Substitution};
use crate::declaration::{CssWide, DeclId, DeclarationBlock, RawValue, Value};
use crate::device::Device;
use crate::function::{Calls, Evaluator, Scope, wide_keyword};
use crate::parser::Parser;
use crate::properties::{ComputedStyle, Font, LonghandId, PropertyValue, RuleTree, parse_value};
use crate::registered::{Registry, uses_font_units};
use crate::shorthand;
use crate::stylist::Origin;
use crate::token::{Token, tokenize};
use crate::tree_counts::TreeCounts;
use crate::util::FastMap;
use crate::values::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Bloque de declaraciones aplicable, con su posicion en la cascada.
#[derive(Clone)]
pub(crate) struct Applied {
    pub block: Rc<DeclarationBlock>,
    /// De este bloque se toman las declaraciones `!important` (o las normales).
    pub important: bool,
    pub origin: Origin,
    /// Posicion de la capa; 0 para los atributos de presentacion.
    pub layer: u32,
    pub specificity: u32,
    /// Lo cerca que queda la raiz de su `@scope` (mayor, mas cerca); 0 sin `@scope`.
    pub proximity: u32,
    pub order: u32,
    /// Procede del atributo `style`: gana a cualquier regla de su mismo origen e importancia.
    pub attached: bool,
    /// Limites de sombra entre el arbol de la regla y el documento. Entre declaraciones
    /// normales gana el contexto exterior; entre importantes, el interior.
    pub depth: u8,
    /// Ver [`RuleTree`].
    pub tree: RuleTree,
    /// Es de una regla `@position-try`: va sobre lo normal de autor y bajo lo importante.
    pub fallback: bool,
}

impl Applied {
    /// Clave de orden: mayor gana.
    fn key(&self) -> (u8, u8, bool, u32, u32, u32, u32) {
        let tier = match (self.important, self.origin) {
            (false, Origin::UserAgent) => 0,
            (false, Origin::User) => 1,
            (false, Origin::Author) if self.fallback => 3,
            (false, Origin::Author) => 2,
            (true, Origin::Author) => 4,
            (true, Origin::User) => 5,
            (true, Origin::UserAgent) => 6,
        };
        // Entre declaraciones importantes, el orden de las capas se invierte.
        let layer = if self.important { u32::MAX - self.layer } else { self.layer };
        let context = if self.important { self.depth } else { u8::MAX - self.depth };
        (tier, context, self.attached, layer, self.specificity, self.proximity, self.order)
    }

    /// Ordena de mayor a menor prioridad.
    pub fn sort(list: &mut [Applied]) {
        list.sort_by_key(|a| std::cmp::Reverse(a.key()));
    }
}

#[derive(Clone, Copy)]
enum Source<'a> {
    Decl(&'a Value),
    /// Valor impuesto por una animacion o transicion en curso.
    Direct(&'a PropertyValue),
}

#[derive(Clone, Copy)]
struct Winner<'a> {
    /// Propiedad declarada; si es logica, se aplica sobre su fisica.
    declared: LonghandId,
    source: Source<'a>,
    /// Orden en que se encontro: menor es mas prioritario.
    rank: u32,
    important: bool,
    /// De una regla de un arbol de fuera (`::part()`): no ve la posicion entre hermanos.
    outer: bool,
    /// El arbol de su regla: desde el se buscan las funciones que llame.
    tree: RuleTree,
}

/// Suelo que deja `revert` o `revert-layer`: solo valen declaraciones por debajo de el.
#[derive(Clone, Copy)]
struct Floor {
    origin: Origin,
    /// `Some` para `revert-layer`.
    layer: Option<u32>,
    /// El `revert-layer` estaba en un atributo `style`: vuelve a las reglas de su origen.
    attached: bool,
}

impl Floor {
    fn allows(&self, a: &Applied) -> bool {
        match self.layer {
            _ if a.origin < self.origin => true,
            Some(_) if a.origin == self.origin && self.attached => !a.attached,
            Some(l) => a.origin == self.origin && !a.attached && a.layer < l,
            None => false,
        }
    }
}

/// Datos del entorno que no cambian durante una pasada.
pub(crate) struct CascadeEnv<'a> {
    pub device: &'a Device,
    pub initial: &'a Rc<ComputedStyle>,
    /// Estilo del que hereda el elemento raiz.
    pub base: &'a Rc<ComputedStyle>,
    /// Presupuesto de bytes para expansiones grandes de `var()`.
    pub var_budget: &'a Cell<usize>,
    pub viewport_used: &'a Cell<bool>,
    /// Las propiedades registradas del documento.
    pub registry: &'a Registry,
    /// Posiciones entre hermanos, para `sibling-index()`.
    pub tree: &'a TreeCounts<'a>,
}

pub(crate) struct ElementInput<'a> {
    pub parent: Option<&'a Rc<ComputedStyle>>,
    /// Fuente del elemento raiz; `None` si el elemento es la raiz.
    pub root_font: Option<&'a Rc<Font>>,
    pub container: (Option<f32>, Option<f32>),
    pub animated: Option<&'a [PropertyValue]>,
    /// Valores que imponen animaciones y transiciones a propiedades personalizadas.
    pub animated_custom: Option<&'a [AnimatedCustom]>,
    /// Las de `animated` que pone una transicion: ganan tambien a lo importante.
    pub above: &'a [LonghandId],
    /// Es un pseudoelemento: no se le aplican los ajustes propios de elementos.
    pub pseudo: bool,
    /// Con `display: contents` no tiene caja: se computa `none` (campos, imagenes...).
    pub no_contents: bool,
    /// Es un `<svg>`: su zoom escala el lienzo, no lo de dentro.
    pub svg: bool,
}

/// Nombre y valor computado de una propiedad personalizada animada.
pub type AnimatedCustom = (Rc<str>, Option<Rc<str>>);

/// Para cada propiedad de `NameScopes`, en su orden, la declaracion que gano (su puesto en la
/// lista aplicada) y si decia `inherit`.
pub(crate) type NameFrom = [Option<(u32, bool)>; 9];

/// Memoria de trabajo que se reutiliza entre elementos.
pub(crate) struct Scratch {
    floors: Vec<Option<Floor>>,
    /// Por propiedad, posicion mas uno de su ganadora en la lista de la pasada; 0 si no hay.
    slots: Vec<u32>,
    touched: Vec<LonghandId>,
    /// La ultima cascada tomo del padre alguna propiedad que no se hereda (`inherit`
    /// explicito): ese elemento depende de algo mas que de lo heredable del padre.
    pub(crate) parent_dep: bool,
    /// Variables heredadas de las que depende la ultima cascada, resumidas con
    pub(crate) var_refs: crate::custom::VarRefs,
    /// Las variables propias de la ultima cascada, si declaro alguna.
    pub(crate) own_vars: Option<OwnVars>,
    /// Propiedades heredadas independientes ([`INDEPENDENT`]) que la ultima cascada declaro.
    pub(crate) declared_indep: u8,
    /// Que entrada de las aplicadas dio `animation-name` en la ultima cascada, y si fue con
    /// `inherit`.
    pub(crate) name_from: NameFrom,
}

/// Propiedades heredadas que nada mas usa al calcular (como las "independent inherited
/// properties" de Blink): si en el padre solo cambian ellas, un hijo que no las declara las
/// copia sin pasar por la cascada.
pub(crate) const INDEPENDENT: [LonghandId; 2] = [LonghandId::visibility, LonghandId::pointer_events];

pub(crate) fn independent_bit(id: LonghandId) -> u8 {
    INDEPENDENT.iter().position(|x| *x == id).map_or(0, |i| 1 << i)
}

impl Default for Scratch {
    fn default() -> Self {
        Self {
            floors: vec![None; LonghandId::COUNT],
            slots: vec![0; LonghandId::COUNT],
            touched: Vec::new(),
            parent_dep: false,
            var_refs: crate::custom::VarRefs::None,
            own_vars: None,
            declared_indep: 0,
            name_from: NameFrom::default(),
        }
    }
}

/// Ganadoras de la cascada por propiedad. Solo guarda las que hay; el indice por propiedad
/// vive en [`Scratch`] para no reservar ni limpiar una tabla entera por elemento.
struct Winners<'a, 's> {
    list: Vec<Winner<'a>>,
    slots: &'s mut [u32],
}

impl<'a> Winners<'a, '_> {
    fn get(&self, id: LonghandId) -> Option<Winner<'a>> {
        let slot = self.slots[id.index()];
        (slot != 0).then(|| self.list[slot as usize - 1])
    }

    fn set(&mut self, id: LonghandId, w: Winner<'a>) {
        let slot = &mut self.slots[id.index()];
        if *slot == 0 {
            self.list.push(w);
            *slot = self.list.len() as u32;
        } else {
            self.list[*slot as usize - 1] = w;
        }
    }
}

/// Propiedades que deben calcularse antes que el resto, en este orden, porque otras
/// dependen de ellas: esquema de color, modo de escritura y fuente.
const EARLY: [LonghandId; 14] = [
    LonghandId::color_scheme,
    LonghandId::writing_mode,
    LonghandId::direction,
    LonghandId::font_family,
    LonghandId::font_weight,
    LonghandId::font_style,
    LonghandId::font_synthesis_style,
    LonghandId::font_stretch,
    LonghandId::font_size,
    LonghandId::font_variant_caps,
    LonghandId::font_kerning,
    LonghandId::font_optical_sizing,
    LonghandId::font_size_adjust,
    // Ultima: sus porcentajes y `em` se refieren al tamano de fuente ya calculado.
    LonghandId::line_height,
];

fn is_monospace(font: &Font) -> bool {
    matches!(&*font.font_family, [FontFamily::Generic(GenericFamily::Monospace)])
}

/// Forma en que se dio `font-size`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SizeKind {
    /// `medium`, `small`...: ya se calcula con el tamano predeterminado de su familia.
    Keyword,
    /// Porcentaje, `em`, `larger`...: explicito solo si lo era el del padre.
    Relative,
    Absolute,
}

/// Clasifica el texto de `font-size` (o del shorthand `font`, hasta la `/` de la altura de
/// linea).
fn font_size_kind(text: &str) -> SizeKind {
    for t in tokenize(text) {
        match &t.token {
            Token::Delim('/') => break,
            Token::Ident(k) => match &*crate::util::lower(k) {
                "xx-small" | "x-small" | "small" | "medium" | "large" | "x-large" | "xx-large" | "xxx-large" | "-webkit-xxx-large" => return SizeKind::Keyword,
                "larger" | "smaller" => return SizeKind::Relative,
                _ => {}
            },
            Token::Percentage(_) => return SizeKind::Relative,
            Token::Dimension { unit, .. } => {
                let u = crate::util::lower(unit);
                let u = u.strip_prefix('r').unwrap_or(&u);
                if matches!(u, "em" | "ex" | "ch" | "cap" | "ic" | "lh") {
                    return SizeKind::Relative;
                }
                return SizeKind::Absolute;
            }
            _ => {}
        }
    }
    SizeKind::Absolute
}

/// Variables propias de un elemento ya calculadas, antes de unirlas a las heredadas.
pub(crate) type OwnVars = Rc<HashMap<Rc<str>, Option<Rc<str>>>>;

/// Mapa de un elemento con sus variables propias sobre las que hereda de su padre.
pub(crate) fn custom_over(parent: &Rc<CustomMap>, own: &OwnVars, registry: &Registry) -> Rc<CustomMap> {
    let inherited = CustomMap::heritable(parent);
    // Sin cambios respecto al padre, se comparte su mapa.
    if own.iter().all(|(k, v)| inherited.get(k) == v.as_ref()) {
        return inherited;
    }
    if registry.is_empty() {
        return Rc::new(CustomMap::child(&inherited, (**own).clone()));
    }
    // Las registradas con `inherits: false` van aparte, donde los hijos no las ven.
    let (alone, shared): (HashMap<_, _>, HashMap<_, _>) = own
        .iter()
        .filter(|(k, v)| inherited.get(k) != v.as_ref())
        .map(|(k, v)| (k.clone(), v.clone()))
        .partition(|(k, _)| registry.get(k).is_some_and(|r| !r.inherits));
    let base = if shared.is_empty() { inherited } else { Rc::new(CustomMap::child(&inherited, shared)) };
    if alone.is_empty() { base } else { Rc::new(CustomMap::layer(&base, alone)) }
}

/// Resultado de calcular las propiedades personalizadas de un elemento.
struct CustomValues {
    map: Rc<CustomMap>,
    own: OwnVars,
    /// El valor de alguna registrada salio de los datos del elemento.
    dependent: bool,
    /// Alguna pidio con `inherit` un valor que no se hereda.
    parent_dep: bool,
    /// `font-size` y una registrada forman un ciclo: `font-size` queda como sin declarar.
    font_cycle: bool,
}

/// Con que se calculan las propiedades personalizadas.
#[derive(Clone, Copy)]
struct CustomInput<'a> {
    parent: &'a Rc<CustomMap>,
    registry: &'a Registry,
    /// Datos del elemento; solo hacen falta con registradas o con llamadas a funciones.
    element: Option<&'a ElementCx<'a>>,
    /// Lo que usa `font-size`: si ademas usa la fuente, forman un ciclo y toman su inicial.
    font_size_uses: &'a [Box<str>],
    /// Valores animados que ganan a la declaracion.
    animated: &'a [AnimatedCustom],
    budget: &'a Cell<usize>,
    calls: &'a Calls<'a>,
}

/// Una variable propia que aun tiene referencias.
struct Pending<'a> {
    name: &'a Rc<str>,
    raw: &'a RawValue,
    tree: RuleTree,
}

/// Las variables propias de un elemento mientras se calculan.
struct Variables<'a> {
    input: CustomInput<'a>,
    inherited: Rc<CustomMap>,
    own: RefCell<HashMap<Rc<str>, Option<Rc<str>>>>,
    pending: Vec<Pending<'a>>,
    index: HashMap<&'a str, usize>,
    /// 0 sin visitar, 1 en curso, 2 resuelta.
    state: Vec<Cell<u8>>,
    /// Solo si alguna puede llamar a una funcion.
    evaluator: Option<Evaluator<'a>>,
    dependent: Cell<bool>,
    font_cycle: Cell<bool>,
}

impl Variables<'_> {
    /// Guarda el valor de una declaracion ya sustituida.
    fn store(&self, name: &Rc<str>, value: Option<Rc<str>>, base: Option<&Rc<str>>) {
        let input = &self.input;
        let Some(registration) = input.registry.get(name) else {
            self.own.borrow_mut().insert(name.clone(), value);
            return;
        };
        let computed = value.and_then(|v| {
            if input.font_size_uses.iter().any(|u| **u == **name) && uses_font_units(&v) {
                self.font_cycle.set(true);
                return registration.computed_initial.clone();
            }
            let Some(element) = input.element else { return Some(v) };
            let (v, used) = input.registry.compute(registration, &v, base, element);
            self.dependent.set(self.dependent.get() || used);
            v
        });
        // Invalido al computarlo: como `unset`, no se declara.
        if let Some(v) = computed {
            self.own.borrow_mut().insert(name.clone(), Some(v));
        }
    }

    /// Sustituye y guarda la pendiente `i`; `false` si ya estaba calculandose: es un ciclo.
    fn resolve(&self, i: usize) -> bool {
        let Pending { name, raw, tree } = self.pending[i];
        let value = match &self.evaluator {
            // Con funciones, sus cuerpos pueden volver aqui: ciclo.
            Some(e) => {
                if !e.enter_element_var(name) {
                    return false;
                }
                let value = e.substitute(&raw.text, self, self.input.calls.root(tree));
                if e.leave() { None } else { value }
            }
            None => {
                let lookup = |n: &str| self.var(n);
                Substitution { lookup: &lookup, calls: None, budget: self.input.budget }.run(&raw.text)
            }
        };
        self.state[i].set(2);
        // Lo que devuelve una funcion puede ser una palabra global.
        if raw.calls
            && let Some(keyword) = value.as_deref().and_then(wide_keyword)
        {
            let registration = self.input.registry.get(name);
            let inherits = registration.is_none_or(|r| r.inherits);
            let value = match keyword {
                "inherit" => self.input.parent.get(name).cloned(),
                "initial" => registration.and_then(|r| r.computed_initial.clone()),
                _ if inherits => return true,
                _ => registration.and_then(|r| r.computed_initial.clone()),
            };
            self.own.borrow_mut().insert(name.clone(), value);
            return true;
        }
        self.store(name, value.map(|s| Rc::from(s.trim())), raw.base.as_ref());
        true
    }
}

impl Scope for Variables<'_> {
    fn var(&self, name: &str) -> Option<Rc<str>> {
        if let Some(v) = self.own.borrow().get(name) {
            return v.clone();
        }
        // Una funcion puede pedir una que aun no toca.
        if self.evaluator.is_some()
            && let Some(&i) = self.index.get(name)
            && self.state[i].get() != 2
        {
            if !self.resolve(i) {
                return None;
            }
            if let Some(v) = self.own.borrow().get(name) {
                return v.clone();
            }
        }
        self.inherited.get(name).cloned()
    }
}

/// Calcula las propiedades personalizadas del elemento, con deteccion de ciclos.
fn compute_custom(winners: &[(&Rc<str>, &Value, RuleTree)], input: &CustomInput) -> CustomValues {
    let CustomInput { parent, registry, animated, budget, calls, element, .. } = *input;
    let mut vars = Variables {
        input: *input,
        inherited: CustomMap::heritable(parent),
        own: RefCell::default(),
        pending: Vec::new(),
        index: HashMap::new(),
        state: Vec::new(),
        evaluator: None,
        dependent: Cell::new(false),
        font_cycle: Cell::new(false),
    };
    let mut parent_dep = false;
    vars.own.get_mut().extend(animated.iter().cloned());
    for &(name, value, tree) in winners {
        if animated.iter().any(|a| a.0 == *name) {
            continue;
        }
        let registration = registry.get(name);
        let initial = || registration.and_then(|r| r.computed_initial.clone());
        match value {
            Value::Wide(CssWide::Initial) => {
                vars.own.get_mut().insert(name.clone(), initial());
            }
            Value::Wide(CssWide::Inherit) if registration.is_some_and(|r| !r.inherits) => {
                vars.own.get_mut().insert(name.clone(), parent.get(name).cloned());
                parent_dep = true;
            }
            Value::Raw(r) if r.has_vars => {
                parent_dep |= r.calls;
                vars.index.insert(name, vars.pending.len());
                vars.pending.push(Pending { name, raw: r, tree });
            }
            Value::Raw(r) => vars.store(name, Some(r.text.clone()), r.base.as_ref()),
            _ => {}
        }
    }
    vars.state = (0..vars.pending.len()).map(|_| Cell::new(0)).collect();
    vars.evaluator = element.filter(|_| vars.pending.iter().any(|p| p.raw.calls)).map(|cx| Evaluator::new(calls, cx, budget));
    for start in 0..vars.pending.len() {
        // Recorrido en profundidad con pila explicita: (propiedad, siguiente dependencia).
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        while let Some(&(cur, dep_i)) = stack.last() {
            if vars.state[cur].get() == 2 {
                stack.pop();
                continue;
            }
            vars.state[cur].set(1);
            let raw = vars.pending[cur].raw;
            let next = raw.deps[dep_i..]
                .iter()
                .enumerate()
                .filter_map(|(k, d)| vars.index.get(&**d).map(|i| (dep_i + k, *i)))
                .find(|(_, i)| vars.state[*i].get() != 2);
            match next {
                Some((k, dep)) if vars.state[dep].get() == 0 => {
                    if let Some(top) = stack.last_mut() {
                        top.1 = k + 1;
                    }
                    stack.push((dep, 0));
                }
                Some((_, dep)) => {
                    // Ciclo: todas las propiedades que lo forman quedan invalidas (las
                    // registradas, como `unset`).
                    let from = stack.iter().position(|s| s.0 == dep).unwrap_or(0);
                    for (i, _) in &stack[from..] {
                        vars.state[*i].set(2);
                        let name = vars.pending[*i].name;
                        if registry.get(name).is_none() {
                            vars.own.get_mut().insert(name.clone(), None);
                        }
                    }
                }
                None => {
                    vars.resolve(cur);
                    stack.pop();
                }
            }
        }
    }
    let dependent = vars.dependent.get() || vars.evaluator.as_ref().is_some_and(|e| e.dependent.get());
    let font_cycle = vars.font_cycle.get();
    let own = Rc::new(vars.own.into_inner());
    CustomValues { map: custom_over(parent, &own, registry), own, dependent, parent_dep, font_cycle }
}

/// `font` se expande aparte para el tamano, que mira ya la familia propia (el predeterminado de
/// las de ancho fijo es otro), y para el interlineado, cuyos `%` y `em` se refieren al tamano
/// propio ya calculado y no al del padre (css-inline-3 4.2).
fn font_phase(id: LonghandId) -> u8 {
    match id {
        LonghandId::font_size => 1,
        LonghandId::line_height => 2,
        _ => 0,
    }
}

struct Computer<'a> {
    env: &'a CascadeEnv<'a>,
    parent: &'a ComputedStyle,
    style: ComputedStyle,
    /// Se copio del padre una propiedad que no se hereda.
    parent_dep: bool,
    calls: &'a Calls<'a>,
    /// Shorthands con `var()` ya expandidos para este elemento. El segundo numero separa lo que se
    /// expande con otra fuente ([`font_phase`]).
    expanded: FastMap<(*const RawValue, u8), Option<Rc<shorthand::Expanded>>>,
}

impl Computer<'_> {
    /// Interpreta un valor pendiente con los datos del elemento.
    fn compute_raw(&mut self, id: LonghandId, raw: &Rc<RawValue>, tree: RuleTree, cx: &ElementCx) -> Option<PropertyValue> {
        if let Some(sh) = raw.shorthand {
            let key = (Rc::as_ptr(raw), font_phase(id));
            if !self.expanded.contains_key(&key) {
                let v = self.with_text(raw, tree, cx, |p, ctx| shorthand::parse(sh, p, ctx)).map(Rc::new);
                self.expanded.insert(key, v);
            }
            let list = self.expanded.get(&key)?.as_ref()?;
            return list.iter().find(|e| e.0 == id).map(|e| e.1.clone());
        }
        self.with_text(raw, tree, cx, |p, ctx| parse_value(id, p, ctx).filter(|_| p.at_end()))
    }

    /// `raw` con sus `var()` y llamadas, con las variables de este elemento.
    fn substitute(&self, raw: &RawValue, tree: RuleTree, cx: &ElementCx) -> Option<String> {
        let custom = &*self.style.custom;
        if raw.calls {
            let evaluator = Evaluator::new(self.calls, cx, self.env.var_budget);
            return evaluator.substitute(&raw.text, custom, self.calls.root(tree));
        }
        let lookup = |name: &str| custom.get(name).cloned();
        Substitution { lookup: &lookup, calls: None, budget: self.env.var_budget }.run(&raw.text)
    }

    fn with_text<T>(&self, raw: &RawValue, tree: RuleTree, cx: &ElementCx, f: impl FnOnce(&mut Parser, &Ctx) -> Option<T>) -> Option<T> {
        let substituted;
        let text: &str = if raw.has_vars {
            substituted = self.substitute(raw, tree, cx)?;
            &substituted
        } else {
            &raw.text
        };
        let toks = tokenize(text);
        let ctx = Ctx::computed(cx, raw.quirks, raw.base.as_ref());
        f(&mut Parser::new(text, &toks), &ctx)
    }

    fn apply(&mut self, id: LonghandId, w: &Winner, cx: &ElementCx) {
        if w.outer && cx.tree.is_some() {
            let hidden = cx.without_tree();
            self.apply(id, w, &hidden);
            cx.viewport_used.set(cx.viewport_used.get() || hidden.viewport_used.get());
            return;
        }
        let value = match w.source {
            Source::Direct(v) => Some(v.clone()),
            Source::Decl(Value::Parsed(v)) => Some(v.clone()),
            // Lo que devuelve una funcion puede ser una palabra global.
            Source::Decl(Value::Raw(r))
                if r.calls
                    && let Some(k) = self.substitute(r, w.tree, cx).as_deref().and_then(wide_keyword) =>
            {
                return self.apply_wide(id, k == "inherit", k == "initial");
            }
            Source::Decl(Value::Raw(r)) => self.compute_raw(w.declared, r, w.tree, cx),
            Source::Decl(Value::Wide(k)) => return self.apply_wide(id, *k == CssWide::Inherit, *k == CssWide::Initial),
        };
        match value {
            // `currentcolor` en `color` equivale a heredar.
            Some(PropertyValue::color(Color::Current)) => self.style.copy_from(id, self.parent),
            Some(v) => self.style.set(v.retarget(id)),
            // Invalido al computarse: como `unset`.
            None if id.is_inherited() => self.style.copy_from(id, self.parent),
            None => self.style.copy_from(id, self.env.initial),
        }
    }

    /// `inherit`, `initial` o (ninguna de las dos) lo que toque por defecto.
    fn apply_wide(&mut self, id: LonghandId, inherit: bool, initial: bool) {
        if inherit || !initial && id.is_inherited() {
            self.parent_dep |= !id.is_inherited();
            self.style.copy_from(id, self.parent);
        } else {
            self.style.copy_from(id, self.env.initial);
        }
    }

    /// Al entrar o salir de una familia monoespaciada, un tamano que no sea explicito se
    /// escala segun el predeterminado de cada tipo de fuente, como en Chrome. Va antes de
    /// calcular nada que dependa del tamano (`line-height`, `em` del resto).
    fn scale_monospace(&mut self, declared: Option<&Winner>, cx: &ElementCx) {
        let parent_explicit = self.parent.explicit_font_size;
        let kind = match declared.map(|w| w.source) {
            None => None,
            Some(Source::Direct(_) | Source::Decl(Value::Parsed(_))) => Some(SizeKind::Absolute),
            Some(Source::Decl(Value::Wide(CssWide::Initial))) => Some(SizeKind::Keyword),
            Some(Source::Decl(Value::Wide(_))) => Some(SizeKind::Relative),
            Some(Source::Decl(Value::Raw(r))) => Some(self.raw_size_kind(r, declared.map_or(RuleTree::Own, |w| w.tree), cx)),
        };
        let explicit = match kind {
            None | Some(SizeKind::Relative) => parent_explicit,
            Some(SizeKind::Keyword) => false,
            Some(SizeKind::Absolute) => true,
        };
        let s = &mut self.style;
        s.explicit_font_size = explicit;
        let (mono, parent_mono) = (is_monospace(&s.font), is_monospace(&self.parent.font));
        // Una palabra clave del propio elemento ya usa el tamano de su familia.
        if explicit || kind == Some(SizeKind::Keyword) || mono == parent_mono {
            return;
        }
        let d = self.env.device;
        let ratio = d.default_monospace_size / d.default_font_size.max(1.0);
        let size = s.font.font_size.0 * if mono { ratio } else { 1.0 / ratio.max(0.01) };
        s.set(PropertyValue::font_size(Length(size)));
    }

    /// `font-size-adjust: from-font` pasa a ser el numero de la primera fuente disponible; sin
    /// ella, `none`.
    fn resolve_font_adjust(&mut self) {
        let FontSizeAdjust::FromFont(metric) = self.style.font.font_size_adjust else { return };
        let Some(fonts) = &self.env.device.font_metrics else { return };
        let value = fonts.aspect(&self.style.font, metric).map_or(FontSizeAdjust::None, |v| FontSizeAdjust::Number(metric, v));
        self.style.set(PropertyValue::font_size_adjust(value));
    }

    fn raw_size_kind(&self, raw: &RawValue, tree: RuleTree, cx: &ElementCx) -> SizeKind {
        if !raw.has_vars {
            return font_size_kind(&raw.text);
        }
        self.substitute(raw, tree, cx).map_or(SizeKind::Absolute, |t| font_size_kind(&t))
    }

    /// Ajustes que el estandar aplica tras la cascada.
    fn adjust(&mut self, input: &ElementInput) {
        let s = &mut self.style;
        // `match-parent` toma el valor del padre, con `start` y `end` segun su direccion.
        if s.text.text_align == TextAlign::MatchParent {
            let p = &self.parent.text;
            let rtl = p.direction == Direction::Rtl;
            let a = match p.text_align {
                TextAlign::Start | TextAlign::MatchParent if rtl => TextAlign::Right,
                TextAlign::Start | TextAlign::MatchParent => TextAlign::Left,
                TextAlign::End if rtl => TextAlign::Left,
                TextAlign::End => TextAlign::Right,
                a => a,
            };
            s.set(PropertyValue::text_align(a));
        }
        {
            let l = &s.layout;
            s.original_display = l.display;
            let out_of_flow = matches!(l.position, Position::Absolute | Position::Fixed);
            if out_of_flow && l.float != Float::None {
                s.set(PropertyValue::float(Float::None));
            }
            let l = &s.layout;
            let is_root = input.parent.is_none();
            let parent_display = self.parent.layout.display;
            // `-webkit-box` vertical con `line-clamp` es un bloque con lineas recortadas (Chrome lo
            // da como `flow-root`): sus hijos en linea siguen en linea. YouTube lo usa para cortar
            // titulos de varias partes (`10.641.963` y ` comentarios` en una linea).
            let clamped_parent = matches!(parent_display, Display::WebkitBox | Display::WebkitInlineBox)
                && self.parent.misc.box_orient == crate::values::BoxOrient::Vertical
                && self.parent.misc.line_clamp != crate::values::AutoInteger::Auto;
            let blockify = out_of_flow || l.float != Float::None || is_root || (input.parent.is_some() && parent_display.is_flex_or_grid() && !clamped_parent);
            let mut display = if blockify { l.display.blockified() } else { l.display };
            if display == Display::Contents {
                if input.no_contents {
                    display = Display::None;
                } else if is_root {
                    display = Display::Block;
                }
            }
            s.set(PropertyValue::display(display));
        }
        // Un borde sin estilo no ocupa.
        let sr = &s.surround;
        let hidden = |b: BorderStyle| matches!(b, BorderStyle::None | BorderStyle::Hidden);
        let widths = [
            (hidden(sr.border_top_style), sr.border_top_width, LonghandId::border_top_width),
            (hidden(sr.border_right_style), sr.border_right_width, LonghandId::border_right_width),
            (hidden(sr.border_bottom_style), sr.border_bottom_width, LonghandId::border_bottom_width),
            (hidden(sr.border_left_style), sr.border_left_width, LonghandId::border_left_width),
        ];
        for (off, width, id) in widths {
            if off && width.0 != 0.0 {
                s.set(PropertyValue::border_top_width(Length(0.0)).retarget(id));
            }
        }
        // Las anchuras de las rayas que salen de una animacion se ajustan como las escritas.
        let dppx = self.env.device.dppx.max(0.01);
        let snapped = |w: &Length| {
            let d = w.0 * dppx;
            Length(if d > 0.0 && d < 1.0 { 1.0 } else { (d + 0.001).floor() } / dppx)
        };
        if s.rare_box.column_rule_width != GapList::INITIAL {
            s.set(PropertyValue::column_rule_width(s.rare_box.column_rule_width.map(snapped)));
        }
        if s.rare_box.row_rule_width != GapList::INITIAL {
            s.set(PropertyValue::row_rule_width(s.rare_box.row_rule_width.map(snapped)));
        }
        // `visible` y `clip` solo se conservan si lo son los dos ejes.
        let (x, y) = (s.layout.overflow_x, s.layout.overflow_y);
        let fix = |v: Overflow| match v {
            Overflow::Visible => Overflow::Auto,
            Overflow::Clip => Overflow::Hidden,
            v => v,
        };
        if x.is_scroll_container() != y.is_scroll_container() {
            s.set(PropertyValue::overflow_x(fix(x)));
            s.set(PropertyValue::overflow_y(fix(y)));
        }
        if self.env.device.economy && s.inherited.print_color_adjust == PrintColorAdjust::Economy {
            economy(s, self.parent);
        }
    }
}

/// Lo que Chrome quita al imprimir sin graficos de fondo: fondos, sombras de caja y el
/// `color-scheme` oscuro. El texto y los bordes casi blancos se oscurecen.
fn economy(s: &mut ComputedStyle, parent: &ComputedStyle) {
    // Un fondo recortado a las letras es el texto.
    if !s.background.background_clip.contains(&BgBox::Text) {
        s.set(PropertyValue::background_color(Color::TRANSPARENT));
        s.set(PropertyValue::background_image(List::from(vec![Image::None])));
    }
    s.set(PropertyValue::box_shadow(List::empty()));
    s.set(PropertyValue::color_scheme(ColorScheme::default()));
    // Lo heredado ya lo oscurecio el padre.
    if s.text.color != parent.text.color
        && let Some(c) = darkened(s.resolve_color(&s.text.color))
    {
        s.set(PropertyValue::color(c));
    }
    let sr = &s.surround;
    let borders = [
        (&sr.border_top_color, LonghandId::border_top_color),
        (&sr.border_right_color, LonghandId::border_right_color),
        (&sr.border_bottom_color, LonghandId::border_bottom_color),
        (&sr.border_left_color, LonghandId::border_left_color),
    ];
    // `currentColor` sigue al texto, ya oscurecido.
    let borders = borders.map(|(c, id)| (*c != Color::Current).then(|| darkened(s.resolve_color(c))).flatten().map(|c| (c, id)));
    for (c, id) in borders.into_iter().flatten() {
        s.set(PropertyValue::border_top_color(c).retarget(id));
    }
}

/// Un color a menos de 255 del blanco, como lo deja Chrome sobre papel; `None` si se lee bien.
fn darkened(color: AbsColor) -> Option<Color> {
    let [r, g, b, alpha] = color.to_srgb();
    if [r, g, b].iter().map(|v| (1.0 - v) * (1.0 - v)).sum::<f32>() > 1.0 {
        return None;
    }
    let value = r.max(g).max(b);
    let keep = if value == 0.0 { 0.0 } else { ((value - 0.33) / value).max(0.0) };
    let mut out = AbsColor::new(ColorSpace::Legacy, [r, g, b].map(|v| v * keep), alpha);
    // Sin decimales, como los colores heredados.
    out.c = out.c.map(|v| (v * 255.0).round() / 255.0);
    Some(Color::Abs(out))
}

/// Datos del elemento para resolver valores relativos. De `style` solo se leen los valores
/// ya calculados en la primera fase.
fn element_cx<'b>(env: &'b CascadeEnv, parent: &'b ComputedStyle, style: &ComputedStyle, font: &'b Font, input: &'b ElementInput) -> ElementCx<'b> {
    ElementCx {
        device: env.device,
        font,
        root_font: input.root_font.map_or(font, |f| &**f),
        parent_font: &parent.font,
        vertical: style.text.writing_mode.is_vertical(),
        dark: style.inherited.color_scheme.use_dark(env.device.prefers_dark),
        monospace: is_monospace(&style.font),
        viewport_used: Cell::new(false),
        container: input.container,
        tree: Some(env.tree),
    }
}

/// Aplica la cascada sobre `applied`, ya ordenado de mayor a menor prioridad.
pub(crate) fn cascade(applied: &[Applied], input: &ElementInput, env: &CascadeEnv, scratch: &mut Scratch, calls: &Calls) -> ComputedStyle {
    // Se hereda lo computado, sin el `zoom` del padre.
    let parent: &ComputedStyle = input.parent.map_or(&**env.base, |p| p.unzoomed());
    let mut winners = Winners { list: Vec::with_capacity(32), slots: &mut scratch.slots };
    let mut custom: HashMap<&Rc<str>, (&Value, RuleTree)> = HashMap::new();
    let mut custom_floors: HashMap<&Rc<str>, Floor> = HashMap::new();
    let mut important_custom: Vec<&Rc<str>> = Vec::new();
    let mut rank = 0;
    let (mut var_list, mut var_all) = (Vec::new(), false);
    let mut has_calls = false;
    scratch.touched.clear();
    scratch.name_from = NameFrom::default();
    for (at, a) in applied.iter().enumerate() {
        for d in a.block.declarations().iter().rev().filter(|d| d.important == a.important) {
            // En `@position-try`, `revert-layer` deja lo que den las reglas de autor.
            if a.fallback && matches!(d.value, Value::Wide(CssWide::RevertLayer)) {
                continue;
            }
            let floor_of = |k: &CssWide| match k {
                CssWide::Revert => Some(Floor { origin: a.origin, layer: None, attached: false }),
                CssWide::RevertLayer => Some(Floor { origin: a.origin, layer: Some(a.layer), attached: a.attached }),
                _ => None,
            };
            match &d.id {
                DeclId::Longhand(l) => {
                    let i = l.index();
                    if winners.slots[i] != 0 || scratch.floors[i].is_some_and(|f| !f.allows(a)) {
                        continue;
                    }
                    if scratch.floors[i].is_none() {
                        scratch.touched.push(*l);
                    }
                    if let Value::Wide(k) = &d.value
                        && let Some(f) = floor_of(k)
                    {
                        scratch.floors[i] = Some(f);
                        continue;
                    }
                    rank += 1;
                    let outer = a.origin == Origin::Author && a.depth < env.tree.depth.get();
                    let w = Winner { declared: *l, source: Source::Decl(&d.value), rank, important: a.important, outer, tree: a.tree };
                    if let Value::Raw(r) = &d.value
                        && r.has_vars
                    {
                        // Lo que use el cuerpo de una funcion no se sabe desde aqui.
                        has_calls |= r.calls;
                        var_all |= r.deps.is_empty() || r.calls;
                        var_list.extend(r.deps.iter().map(|n| crate::custom::var_hash(n)));
                    }
                    winners.set(*l, w);
                    // El orden es el de `NameScopes`.
                    let named = match *l {
                        LonghandId::animation_name => 0,
                        LonghandId::animation_timeline => 1,
                        LonghandId::view_transition_name => 2,
                        LonghandId::scroll_timeline_name => 3,
                        LonghandId::view_timeline_name => 4,
                        LonghandId::anchor_name => 5,
                        LonghandId::anchor_scope => 6,
                        LonghandId::position_anchor => 7,
                        LonghandId::position_try_fallbacks => 8,
                        _ => usize::MAX,
                    };
                    if let Some(from) = scratch.name_from.get_mut(named) {
                        *from = Some((at as u32, matches!(d.value, Value::Wide(CssWide::Inherit))));
                    }
                }
                DeclId::Custom(name) => {
                    if custom.contains_key(name) || custom_floors.get(name).is_some_and(|f| !f.allows(a)) {
                        continue;
                    }
                    if let Value::Wide(k) = &d.value
                        && let Some(f) = floor_of(k)
                    {
                        custom_floors.insert(name, f);
                        continue;
                    }
                    custom.insert(name, (&d.value, a.tree));
                    if a.important && input.animated_custom.is_some() {
                        important_custom.push(name);
                    }
                }
            }
        }
    }
    for id in &scratch.touched {
        scratch.floors[id.index()] = None;
    }
    // Animaciones: por encima de todo lo normal, por debajo de lo importante, que solo ceden
    // las transiciones (CSS Cascade 5, 6.4).
    for v in input.animated.unwrap_or(&[]) {
        let id = v.id();
        let current = winners.get(id);
        if current.is_none_or(|w| !w.important || input.above.contains(&id)) {
            if current.is_none() {
                scratch.touched.push(id);
            }
            let w = Winner { declared: id, source: Source::Direct(v), rank: 0, important: false, outer: false, tree: RuleTree::Own };
            winners.set(id, w);
        }
    }

    // Las variables propias dependen de las heredadas que usan; con `revert` o palabras clave
    // (`inherit`...), de todas.
    var_all |= !custom_floors.is_empty();
    for (v, _) in custom.values() {
        match v {
            Value::Raw(r) => {
                has_calls |= r.calls;
                var_all |= r.has_vars && r.deps.is_empty() || r.calls;
                var_list.extend(r.deps.iter().map(|n| crate::custom::var_hash(n)));
            }
            _ => var_all = true,
        }
    }
    let var_refs = if var_all { crate::custom::VarRefs::All } else { crate::custom::VarRefs::from_hashes(var_list) };
    scratch.declared_indep = scratch.touched.iter().fold(0, |m, id| m | independent_bit(*id));
    let mut style = ComputedStyle::inheriting(parent, env.initial);
    scratch.own_vars = None;
    let declared: Vec<(&Rc<str>, &Value, RuleTree)> = custom.into_iter().map(|(k, v)| (k, v.0, v.1)).collect();
    let animated: Vec<AnimatedCustom> = input.animated_custom.unwrap_or(&[]).iter().filter(|a| !important_custom.contains(&&a.0)).cloned().collect();
    let registered = !env.registry.is_empty() && (!declared.is_empty() || !animated.is_empty());
    // Las registradas se computan primero con la fuente del padre, como `font-size`, y si
    // alguna la uso, otra vez con la propia.
    let font_size_uses: Vec<Box<str>> = match winners.get(LonghandId::font_size).map(|w| w.source) {
        Some(Source::Decl(Value::Raw(r))) if registered => r.deps.to_vec(),
        _ => Vec::new(),
    };
    let custom_input = CustomInput {
        parent: &parent.custom,
        registry: env.registry,
        element: None,
        font_size_uses: &font_size_uses,
        animated: &animated,
        budget: env.var_budget,
        calls,
    };
    let mut dependent = false;
    let mut parent_dep = false;
    let mut font_cycle = false;
    if !declared.is_empty() || !animated.is_empty() {
        let cx = (registered || has_calls).then(|| element_cx(env, parent, &style, &parent.font, input));
        let values = compute_custom(&declared, &CustomInput { element: cx.as_ref(), ..custom_input });
        env.viewport_used.set(env.viewport_used.get() || cx.as_ref().is_some_and(|cx| cx.viewport_used.get()));
        style.custom = values.map;
        scratch.own_vars = Some(values.own);
        dependent = values.dependent;
        parent_dep = values.parent_dep;
        font_cycle = values.font_cycle;
    }
    let mut c = Computer { env, parent, style, parent_dep, calls, expanded: FastMap::default() };

    // Fase 1: propiedades de las que dependen las demas. Los `em` se refieren al padre.
    let parent_font = parent.font.clone();
    for (n, id) in EARLY.iter().enumerate() {
        if *id == LonghandId::line_height {
            let cx = element_cx(env, parent, &c.style, &parent_font, input);
            c.scale_monospace(winners.get(LonghandId::font_size).filter(|_| !font_cycle).as_ref(), &cx);
            c.resolve_font_adjust();
            if dependent {
                // Ya se conoce la fuente propia.
                let own_font = c.style.font.clone();
                let cx = element_cx(env, parent, &c.style, &own_font, input);
                let values = compute_custom(&declared, &CustomInput { element: Some(&cx), ..custom_input });
                env.viewport_used.set(env.viewport_used.get() || cx.viewport_used.get());
                c.style.custom = values.map;
                scratch.own_vars = Some(values.own);
                // Pueden venir de la fuente del padre: cambian con ella.
                c.parent_dep = true;
            }
        }
        let Some(w) = winners.get(*id) else { continue };
        if font_cycle && *id == LonghandId::font_size {
            continue;
        }
        let own_font;
        let font: &Font = if n + 1 == EARLY.len() {
            own_font = c.style.font.clone();
            &own_font
        } else {
            &parent_font
        };
        let cx = element_cx(env, parent, &c.style, font, input);
        c.apply(*id, &w, &cx);
        env.viewport_used.set(env.viewport_used.get() | cx.viewport_used.get());
    }

    // Las logicas compiten con sus fisicas segun el orden de la cascada.
    let (mode, dir) = (c.style.text.writing_mode, c.style.text.direction);
    let mut i = 0;
    while i < scratch.touched.len() {
        let id = scratch.touched[i];
        i += 1;
        if id.logical().is_none() {
            continue;
        }
        let Some(w) = winners.get(id) else { continue };
        let phys = id.physical(mode, dir);
        let current = winners.get(phys);
        if current.is_none_or(|p| w.rank < p.rank) {
            if current.is_none() {
                scratch.touched.push(phys);
            }
            winners.set(phys, w);
        }
    }

    // Fase 2: el resto, con la fuente propia ya conocida.
    let font = c.style.font.clone();
    let cx = element_cx(env, parent, &c.style, &font, input);
    for id in &scratch.touched {
        if id.logical().is_some() || EARLY.contains(id) {
            continue;
        }
        if let Some(w) = winners.get(*id) {
            c.apply(*id, &w, &cx);
        }
    }
    env.viewport_used.set(env.viewport_used.get() | cx.viewport_used.get());
    for id in &scratch.touched {
        if winners.get(*id).is_some() {
            c.style.svg_declared |= ComputedStyle::svg_bit(*id);
        }
        winners.slots[id.index()] = 0;
    }
    c.adjust(input);
    scratch.parent_dep = c.parent_dep;
    scratch.var_refs = var_refs;
    c.style.apply_zoom(input.parent.map(|p| &**p), input.svg);
    c.style
}
