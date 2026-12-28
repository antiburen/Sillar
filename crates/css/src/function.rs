//! Evaluacion de `--funcion()` (css-mixins-1, "evaluating custom functions"). Cada llamada son dos
//! elementos hipoteticos hijos de quien llama: el de los argumentos y el del cuerpo. Las variables
//! se calculan cuando se piden, con una pila que detecta ciclos.

use crate::context::{Ctx, ElementCx};
use crate::custom::{Arguments, CustomMap, Substitution};
use crate::declaration::{DeclId, DeclarationBlock, Value};
use crate::media::ContainerCondition;
use crate::properties::RuleTree;
use crate::stylesheet::{CssType, FunctionParameter, FunctionRule, unwrapped};
use crate::stylist::Stylist;
use crate::util::FastMap;
use sillar_dom::{Document, NodeId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Llamadas como mucho al calcular un estilo: unas funciones pueden multiplicar a otras.
const MAX_CALLS: u32 = 1024;
/// Funciones y variables en curso a la vez: acota la recursion.
const MAX_ACTIVE: usize = 96;

/// Una `@function` lista para evaluarse: sus declaraciones con las condiciones de contenedor que
/// las envuelven. `@media` y `@supports` se deciden al construir la tabla.
pub(crate) struct Function {
    pub rule: Rc<FunctionRule>,
    pub body: Vec<(Vec<Rc<ContainerCondition>>, Rc<DeclarationBlock>)>,
}

/// Lo que hace falta saber del documento para llamar a una funcion desde un elemento.
pub(crate) struct Calls<'a> {
    pub doc: &'a Document,
    pub stylist: &'a Stylist,
    pub scoped: &'a FastMap<NodeId, Rc<Stylist>>,
    pub node: Option<NodeId>,
    /// Si una condicion de contenedor se cumple para el elemento.
    pub container: &'a dyn Fn(&ContainerCondition) -> bool,
    pub count: Cell<u32>,
    /// El estilo salio de alguna llamada: no vale para otro elemento.
    pub used: Cell<bool>,
}

impl Calls<'_> {
    /// La raiz del arbol de una declaracion del elemento.
    pub fn root(&self, tree: RuleTree) -> NodeId {
        let scope = crate::properties::NameScope { inherited: 0, tree };
        self.node.map_or_else(|| self.doc.root(), |n| crate::shadow::name_tree(self.doc, n, scope))
    }

    /// La funcion `name` vista desde el arbol `from`: en el o en los de sus anfitriones.
    fn lookup(&self, name: &str, from: NodeId) -> Option<(&Function, NodeId)> {
        let mut root = from;
        loop {
            let stylist = if root == self.doc.root() { Some(self.stylist) } else { self.scoped.get(&root).map(|s| &**s) };
            if let Some(f) = stylist.and_then(|s| s.functions.get(name)) {
                return Some((f, root));
            }
            if root == self.doc.root() {
                return None;
            }
            root = crate::shadow::outer_tree(self.doc, root);
        }
    }
}

/// De donde salen las variables de quien llama.
pub(crate) trait Scope {
    fn var(&self, name: &str) -> Option<Rc<str>>;
}

impl Scope for CustomMap {
    fn var(&self, name: &str) -> Option<Rc<str>> {
        self.get(name).cloned()
    }
}

/// Lo que esta en curso: una funcion, o una variable de un elemento (0) o de un hipotetico.
#[derive(PartialEq)]
enum Active {
    Function(*const FunctionRule),
    Var(u32, Rc<str>),
}

pub(crate) struct Evaluator<'a> {
    pub calls: &'a Calls<'a>,
    pub cx: &'a ElementCx<'a>,
    pub budget: &'a Cell<usize>,
    /// Lo que esta en curso y si forma parte de un ciclo.
    active: RefCell<Vec<(Active, bool)>>,
    frames: Cell<u32>,
    /// Algun valor con tipo salio de los datos del elemento (fuente, ventana...).
    pub dependent: Cell<bool>,
}

/// Una palabra clave global, tal como queda tras sustituir.
pub(crate) fn wide_keyword(text: &str) -> Option<&'static str> {
    ["initial", "inherit", "unset", "revert", "revert-layer", "revert-rule"].into_iter().find(|k| text.trim().eq_ignore_ascii_case(k))
}

impl<'a> Evaluator<'a> {
    pub fn new(calls: &'a Calls<'a>, cx: &'a ElementCx<'a>, budget: &'a Cell<usize>) -> Self {
        Self { calls, cx, budget, active: RefCell::default(), frames: Cell::new(0), dependent: Cell::new(false) }
    }

    /// `text` con sus `var()` de `scope` y sus llamadas, que se buscan desde el arbol `from`.
    pub fn substitute(&self, text: &str, scope: &dyn Scope, from: NodeId) -> Option<String> {
        let lookup = |name: &str| scope.var(name);
        let call = |name: &str, args: Arguments| self.call(name, args, scope, from);
        Substitution { lookup: &lookup, calls: Some(&call), budget: self.budget }.run(text)
    }

    /// Empieza una variable del elemento; `false` si ya estaba en curso (ciclo) o no caben mas.
    pub fn enter_element_var(&self, name: &Rc<str>) -> bool {
        self.enter(Active::Var(0, name.clone()))
    }

    /// Termina lo ultimo que empezo; `true` si resulto estar en un ciclo.
    pub fn leave(&self) -> bool {
        self.active.borrow_mut().pop().is_some_and(|a| a.1)
    }

    fn enter(&self, what: Active) -> bool {
        let mut active = self.active.borrow_mut();
        if let Some(from) = active.iter().position(|a| a.0 == what) {
            // Todo lo que lleva de vuelta hasta aqui forma el ciclo.
            active[from..].iter_mut().for_each(|a| a.1 = true);
            return false;
        }
        if active.len() >= MAX_ACTIVE {
            return false;
        }
        active.push((what, false));
        true
    }

    fn call(&self, name: &str, args: Arguments, caller: &dyn Scope, from: NodeId) -> Option<String> {
        self.calls.used.set(true);
        let count = self.calls.count.get();
        if count >= MAX_CALLS {
            return None;
        }
        self.calls.count.set(count + 1);
        let (function, root) = self.calls.lookup(name, from)?;
        if !self.enter(Active::Function(Rc::as_ptr(&function.rule))) {
            return None;
        }
        let result = self.evaluate(function, root, args, caller);
        if self.leave() { None } else { result }
    }

    fn evaluate(&self, function: &Function, root: NodeId, args: Arguments, caller: &dyn Scope) -> Option<String> {
        let params = &function.rule.parameters;
        if args.len() > params.len() {
            return None;
        }
        // Primero los argumentos, con sus valores por defecto.
        let defs = params.iter().enumerate().map(|(i, p)| (p.name.clone(), Def::Parameter(args.get(i).and_then(|a| a.as_deref()), p))).collect();
        let first = self.frame(root, caller, defs, params, &[]);
        let given: Vec<Option<Rc<str>>> = params.iter().map(|p| first.var(&p.name)).collect();
        // Despues el cuerpo, donde las locales tapan a los parametros.
        let mut defs: FastMap<Rc<str>, Def> = params.iter().zip(&given).map(|(p, v)| (p.name.clone(), Def::Given(v.clone()))).collect();
        let mut result = None;
        for (conditions, block) in &function.body {
            if !conditions.iter().all(|c| (self.calls.container)(c)) {
                continue;
            }
            for d in block.declarations() {
                let DeclId::Custom(name) = &d.id else { continue };
                if &**name == "result" {
                    result = Some(&d.value);
                } else {
                    defs.insert(name.clone(), Def::Local(&d.value));
                }
            }
        }
        let locals: Vec<Rc<str>> = defs.keys().cloned().collect();
        let body = self.frame(root, caller, defs, params, &given);
        // Todas se calculan: un ciclo cuenta aunque el resultado no las use.
        for name in &locals {
            body.var(name);
        }
        let value = match result? {
            Value::Raw(r) if r.has_vars => self.substitute(&r.text, &body, root)?,
            Value::Raw(r) => r.text.to_string(),
            Value::Wide(k) => return Some(k.as_str().into()),
            Value::Parsed(_) => return None,
        };
        match wide_keyword(&value) {
            Some(k) => Some(k.into()),
            None => self.typed(&function.rule.returns, value.trim()).map(|v| v.to_string()),
        }
    }

    fn frame<'f>(
        &'f self,
        root: NodeId,
        caller: &'f dyn Scope,
        defs: FastMap<Rc<str>, Def<'f>>,
        params: &'f [FunctionParameter],
        given: &'f [Option<Rc<str>>],
    ) -> Frame<'f, 'a> {
        let id = self.frames.get() + 1;
        self.frames.set(id);
        Frame { evaluator: self, id, root, caller, defs, params, given, done: RefCell::default() }
    }

    /// `value` computado segun el tipo; `None` si no lo sigue.
    fn typed(&self, ty: &CssType, value: &str) -> Option<Rc<str>> {
        if ty.syntax.is_universal() {
            return Some(value.into());
        }
        let cx = Ctx::computed(self.cx, false, None);
        let computed = ty.syntax.compute(value, &cx);
        self.dependent.set(self.dependent.get() || cx.take_dependent());
        computed
    }
}

enum Def<'f> {
    /// Un argumento o, si no vale, su valor por defecto.
    Parameter(Option<&'f str>, &'f FunctionParameter),
    /// El valor que dejo el elemento de los argumentos.
    Given(Option<Rc<str>>),
    Local(&'f Value),
}

/// Un elemento hipotetico.
struct Frame<'f, 'a> {
    evaluator: &'f Evaluator<'a>,
    id: u32,
    /// Arbol de la funcion: desde el se buscan las que llame.
    root: NodeId,
    caller: &'f dyn Scope,
    defs: FastMap<Rc<str>, Def<'f>>,
    params: &'f [FunctionParameter],
    /// Lo que valen los argumentos, para `initial`.
    given: &'f [Option<Rc<str>>],
    done: RefCell<FastMap<Rc<str>, Option<Rc<str>>>>,
}

impl Frame<'_, '_> {
    /// Un valor ya sustituido de la variable `name`: las palabras globales y el tipo del parametro.
    fn settle(&self, name: &str, value: &str) -> Option<Rc<str>> {
        let param = self.params.iter().position(|p| &*p.name == name);
        let typed = |v: &str| match param {
            Some(i) => self.evaluator.typed(&self.params[i].syntax, v),
            None => Some(Rc::from(v)),
        };
        match wide_keyword(value) {
            Some("initial") => self.given.get(param?).cloned().flatten(),
            Some("inherit") => typed(&self.caller.var(name)?),
            Some(_) => None,
            None => typed(value.trim()),
        }
    }

    fn compute(&self, name: &str, def: &Def) -> Option<Rc<str>> {
        match def {
            Def::Given(v) => v.clone(),
            Def::Parameter(argument, p) => {
                // El argumento ya viene sustituido por quien llama.
                argument.and_then(|a| self.settle(name, a)).or_else(|| {
                    let default = unwrapped(p.default.as_deref()?);
                    let value = self.evaluator.substitute(default, self, self.root)?;
                    self.settle(name, &value)
                })
            }
            Def::Local(Value::Raw(r)) if r.has_vars => self.settle(name, &self.evaluator.substitute(&r.text, self, self.root)?),
            Def::Local(Value::Raw(r)) => self.settle(name, &r.text),
            Def::Local(Value::Wide(k)) => self.settle(name, k.as_str()),
            Def::Local(Value::Parsed(_)) => None,
        }
    }
}

impl Scope for Frame<'_, '_> {
    fn var(&self, name: &str) -> Option<Rc<str>> {
        let Some((key, def)) = self.defs.get_key_value(name) else { return self.caller.var(name) };
        if let Some(v) = self.done.borrow().get(name) {
            return v.clone();
        }
        if !self.evaluator.enter(Active::Var(self.id, key.clone())) {
            return None;
        }
        let value = self.compute(name, def);
        let value = if self.evaluator.leave() { None } else { value };
        self.done.borrow_mut().insert(key.clone(), value.clone());
        value
    }
}
