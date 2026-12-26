//! Textos de error que necesitan mirar el objeto o el codigo que fallo, con las palabras de V8
//! (contrastados con Chrome 159). Solo se llega aqui al lanzar.

use crate::heap::*;
use crate::object::Own;
use crate::runtime::*;
use crate::value::*;

/// Unidades de codigo fuente que se miran a cada lado de la posicion de un fallo.
const AROUND: usize = 120;

impl Runtime {
    /// Una clave como la escribe V8 dentro de una frase: sin comillas.
    pub(crate) fn key_text(&mut self, key: PropKey) -> String {
        let v = self.key_value(key);
        self.plain_text(v)
    }
    /// Un valor como lo escribe V8 dentro de una frase: las cadenas sin comillas y los objetos
    /// sin convertirlos.
    pub(crate) fn plain_text(&mut self, v: Value) -> String {
        if v.is_object() {
            let t = self.type_name(v);
            return format!("#<{t}>");
        }
        let t = self.show_key(v);
        t.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')).map(str::to_string).unwrap_or(t)
    }
    /// El nombre de constructor con que V8 describe un objeto, sin ejecutar codigo.
    pub(crate) fn type_name(&mut self, v: Value) -> String {
        if let Some(t) = self.receiver_type(v) {
            return t;
        }
        // El global no lleva tipo en las pilas; en los mensajes si.
        let mut cur = v.as_obj().and_then(|o| self.heap.obj(o).proto.as_obj());
        for _ in 0..8 {
            let Some(p) = cur else { break };
            if let Some(c) = self.own_data(p, atom::CONSTRUCTOR).and_then(Value::as_obj)
                && let Some(n) = self.data_name(c)
            {
                return n;
            }
            cur = self.heap.obj(p).proto.as_obj();
        }
        "Object".into()
    }
    /// El texto de una funcion, acotado.
    fn function_snippet(&mut self, o: ObjId) -> String {
        let text = crate::builtins::function_text(self, o).ok().and_then(|v| v.as_str());
        text.map(|s| self.show_name(s)).unwrap_or_default()
    }
    /// `object '#<Object>'`, `object '[object Array]'` o `function 'function f() {}'`.
    fn describe(&mut self, o: ObjId) -> String {
        if matches!(self.heap.obj(o).kind, Kind::Array(_)) {
            "object '[object Array]'".into()
        } else if self.heap.obj(o).flags & oflags::CALLABLE != 0 {
            format!("function '{}'", self.function_snippet(o))
        } else {
            format!("object '#<{}>'", self.type_name(Value::obj(o)))
        }
    }
    /// Por que no se pudo escribir `key` en `base`.
    pub(crate) fn write_err(&mut self, base: Value, key: PropKey) -> Value {
        let msg = self.write_message(base, key);
        self.type_err(&msg)
    }
    fn write_message(&mut self, base: Value, key: PropKey) -> String {
        let name = self.key_text(key);
        if let Some(s) = base.as_str()
            && (key == atom::LENGTH || matches!(key, PropKey::Index(i) if (i as usize) < self.heap.str_len(s)))
        {
            let text = self.plain_text(base);
            return format!("Cannot assign to read only property '{name}' of string '{text}'");
        }
        let proxy = base.as_obj().is_some_and(|o| matches!(self.heap.obj(o).kind, Kind::Proxy(..)));
        if proxy {
            return format!("'set' on proxy: trap returned falsish for property '{name}'");
        }
        let mut cur = base.as_obj().or_else(|| self.proto_of_prim(base));
        for _ in 0..100 {
            let Some(o) = cur else { break };
            if matches!(self.heap.obj(o).kind, Kind::Proxy(..)) {
                break;
            }
            match self.own(o, key) {
                Own::None => cur = self.heap.obj(o).proto.as_obj(),
                Own::Acc(_, set, _) if set.is_undefined() => {
                    let what = self.plain_text(base);
                    return format!("Cannot set property {name} of {what} which has only a getter");
                }
                Own::Data(_, a) | Own::Pending(a) if a & A_W == 0 => {
                    if let Some(b) = base.as_obj() {
                        let what = self.describe(b);
                        return format!("Cannot assign to read only property '{name}' of {what}");
                    }
                    break;
                }
                _ => break,
            }
        }
        let Some(o) = base.as_obj() else {
            let kind = match base.v() {
                V::Str(_) => "string",
                V::Num(_) => "number",
                V::Bool(_) => "boolean",
                V::Sym(_) => "symbol",
                _ => "bigint",
            };
            let text = self.plain_text(base);
            return format!("Cannot create property '{name}' on {kind} '{text}'");
        };
        if self.heap.obj(o).flags & oflags::EXTENSIBLE == 0 && matches!(self.own(o, key), Own::None) {
            return format!("Cannot add property {name}, object is not extensible");
        }
        let what = self.describe(o);
        format!("Cannot assign to read only property '{name}' of {what}")
    }
    /// `delete` de una propiedad que no se puede borrar, en modo estricto.
    pub(crate) fn delete_err(&mut self, o: ObjId, key: PropKey) -> Value {
        let name = self.key_text(key);
        let what = match self.heap.obj(o).kind {
            Kind::Array(_) => "[object Array]".into(),
            Kind::Prim(p) if p.is_string() => "[object String]".into(),
            _ if self.heap.obj(o).flags & oflags::CALLABLE != 0 => self.function_snippet(o),
            _ => self.plain_text(Value::obj(o)),
        };
        self.type_err(&format!("Cannot delete property '{name}' of {what}"))
    }
    /// Un receptor como lo escribe V8 en `called on incompatible receiver`
    /// (`Object::NoSideEffectsToString`), sin ejecutar codigo.
    fn receiver_text(&mut self, v: Value) -> String {
        let Some(o) = v.as_obj() else { return self.plain_text(v) };
        if matches!(self.heap.obj(o).kind, Kind::Proxy(..)) {
            return "[object Object]".into();
        }
        if self.heap.obj(o).flags & oflags::CALLABLE != 0 {
            return self.function_snippet(o);
        }
        if matches!(self.heap.obj(o).kind, Kind::Error) {
            let name = self.data_string(o, atom::NAME).unwrap_or_else(|| "Error".into());
            return match self.data_string(o, atom::MESSAGE) {
                Some(m) if !m.is_empty() => format!("{name}: {}", m.chars().take(64).collect::<String>()),
                _ => name,
            };
        }
        let to_string = self.plain_data(o, atom::TO_STRING).and_then(Value::as_obj);
        let default = to_string
            .is_some_and(|f| matches!(self.heap.obj(f).kind, Kind::Native(n, _) if std::ptr::fn_addr_eq(n, crate::builtins::object_to_string as NativeFn)));
        if default
            && let Some(c) = self.plain_data(o, atom::CONSTRUCTOR).and_then(Value::as_obj)
            && self.heap.obj(c).flags & oflags::CALLABLE != 0
            && let Some(n) = self.data_name(c)
        {
            return format!("#<{n}>");
        }
        let tag = match self.plain_data(o, sym::TO_STRING_TAG).and_then(Value::as_str) {
            Some(t) => self.s(t).to_string().chars().take(64).collect(),
            None => match self.typed_name(o) {
                Some(n) => n.to_string(),
                None => self.class_of(v).unwrap_or("Object").to_string(),
            },
        };
        format!("[object {tag}]")
    }
    /// La propiedad de datos `key` de `o` o de su cadena de prototipos; nada si es un accesor.
    fn plain_data(&mut self, o: ObjId, key: PropKey) -> Option<Value> {
        let mut cur = o;
        for _ in 0..32 {
            if matches!(self.heap.obj(cur).kind, Kind::Proxy(..)) {
                return None;
            }
            match self.own(cur, key) {
                Own::Data(v, _) => return Some(v),
                Own::Pending(_) => return self.materialize_data(cur, key).ok(),
                Own::Acc(..) => return None,
                Own::None => cur = self.heap.obj(cur).proto.as_obj()?,
            }
        }
        None
    }
    /// Un metodo llamado sobre un `this` que no es de su clase.
    pub(crate) fn incompatible(&mut self, method: &str, this: Value) -> Value {
        let what = self.receiver_text(this);
        self.type_err(&format!("Method {method} called on incompatible receiver {what}"))
    }
    /// Lo que se paso como funcion de vuelta y no lo es: V8 antepone el tipo de los primitivos.
    pub(crate) fn callback_not_fn(&mut self, v: Value) -> Value {
        let what = match v.v() {
            V::Num(_) => format!("number {}", self.show(v)),
            V::Str(_) => format!("string {}", self.show(v)),
            V::Bool(_) => format!("boolean {}", self.show(v)),
            V::Obj(_) => self.plain_text(v),
            _ => self.show(v),
        };
        self.type_err(&format!("{what} is not a function"))
    }
    /// El nombre de la funcion de la biblioteca que se llama, para nombrarla en su error.
    pub(crate) fn callee_name(&mut self, callee: ObjId) -> String {
        self.data_name(callee).unwrap_or_default()
    }
    /// ToIndex con el mensaje de quien lo pide.
    pub(crate) fn to_length_arg(&mut self, v: Value, refused: impl FnOnce(String) -> String) -> Res<usize> {
        let n = if v.is_undefined() { 0.0 } else { self.to_integer(v)? };
        if !(0.0..=9007199254740991.0).contains(&n) {
            let msg = refused(crate::numconv::num_to_string(n));
            return Err(self.range_err(&msg));
        }
        Ok(n as usize)
    }
    /// `in` sobre lo que no es un objeto.
    pub(crate) fn in_err(&mut self, key: Value, target: Value) -> Value {
        let k = self.plain_text(key);
        let t = self.plain_text(target);
        self.type_err(&format!("Cannot use 'in' operator to search for '{k}' in {t}"))
    }
    /// El codigo que rodea la instruccion en curso del script y donde cae su posicion en el.
    fn source_around(&self) -> Option<(Vec<char>, usize)> {
        let f = self.frames.last()?;
        let code = &self.heap.func(f.func)?.code;
        let pos = crate::bytecode::find_pos(&code.pos, f.pc.saturating_sub(1)) as usize;
        let text = &code.consts.source.text;
        if pos >= text.len() || code.consts.source.is_builtin() {
            return None;
        }
        let from = pos.saturating_sub(AROUND);
        // Un caracter por unidad, para que las posiciones sigan valiendo.
        let chars = text.units(from, (pos + AROUND).min(text.len())).iter().map(|&u| char::from_u32(u.into()).unwrap_or('\u{fffd}')).collect();
        Some((chars, pos - from))
    }
    /// "x is not iterable". Lo recorrido por el script se nombra con su texto; lo que recorre una
    /// funcion de la biblioteca, con su tipo y su valor.
    pub(crate) fn not_iterable(&mut self, v: Value) -> Value {
        // `yield*` cuenta como la biblioteca: V8 tambien lo nombra por su valor.
        let around = self.source_around();
        let delegated = around.as_ref().is_some_and(|(c, p)| previous(c, *p).is_some_and(|q| c[q] == '*'));
        let from_builtin = delegated || self.natives.last().is_some_and(|n| n.depth as usize == self.frames.len());
        if !from_builtin {
            if let Some((c, p)) = around
                && let Some((text, called)) = chain_at(&c, p)
            {
                return self.type_err(&if called {
                    format!("{text} is not a function or its return value is not iterable")
                } else {
                    format!("{text} is not iterable")
                });
            }
            if !v.is_object() && !v.is_nullish() {
                let s = self.show(v);
                return self.type_err(&format!("{s} is not iterable"));
            }
        }
        let what = match v.v() {
            V::Undef => "undefined".into(),
            V::Null => "object null".into(),
            V::Num(_) => format!("number {}", self.show(v)),
            V::Bool(_) => format!("boolean {}", self.show(v)),
            V::Sym(_) => format!("symbol {}", self.plain_text(v)),
            V::Big(_) => format!("bigint {}", self.show(v)),
            _ => "object".into(),
        };
        self.type_err(&format!("{what} is not iterable (cannot read property Symbol(Symbol.iterator))"))
    }
    /// Desestructurar `null` o `undefined`: nombra la primera propiedad que se iba a leer y lo
    /// que se desestructuraba.
    pub(crate) fn destructure_err(&mut self, v: Value) -> Value {
        let value = self.show(v);
        let (mut property, mut source) = (None, None);
        if let Some((c, p)) = self.source_around()
            && let Some(q) = previous(&c, p)
        {
            // `{a}` y `{a: x}`: la posicion es la de `a` o la de `x`.
            let key = match c[q] {
                '{' => Some((q, p)),
                ':' => key_before(&c, q),
                _ => None,
            };
            if let Some((brace, at)) = key {
                property = property_at(&c, at);
                // Un patron dentro de otro falla como una lectura corriente.
                if let Some(name) = &property
                    && previous(&c, brace).is_some_and(|r| c[r] == ':')
                {
                    return self.type_err(&format!("Cannot read properties of {value} (reading '{name}')"));
                }
                source = after_pattern(&c, at).and_then(|at| chain_at(&c, at)).map(|(text, _)| text);
            }
        }
        let source = source.unwrap_or_else(|| value.clone());
        let msg = match property {
            Some(name) => format!("Cannot destructure property '{name}' of '{source}' as it is {value}."),
            None => format!("Cannot destructure '{source}' as it is {value}."),
        };
        self.type_err(&msg)
    }
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#')
}

/// El ultimo caracter que no es espacio antes de `p`.
fn previous(c: &[char], p: usize) -> Option<usize> {
    c[..p].iter().rposition(|c| !c.is_whitespace())
}

/// La clave que precede a los dos puntos de `colon` en un patron: donde abre este y donde
/// empieza aquella.
fn key_before(c: &[char], colon: usize) -> Option<(usize, usize)> {
    let end = previous(c, colon)?;
    let start = match c[end] {
        quote @ ('\'' | '"') => c[..end].iter().rposition(|&x| x == quote)?,
        _ => c[..=end].iter().rposition(|&x| !ident(x))? + 1,
    };
    let brace = previous(c, start)?;
    (start <= end && c[brace] == '{').then_some((brace, start))
}

/// El nombre de la propiedad que empieza en `p`, si no es calculada.
fn property_at(c: &[char], p: usize) -> Option<String> {
    let first = *c.get(p)?;
    let end =
        if matches!(first, '\'' | '"') { p + 1 + c[p + 1..].iter().position(|&x| x == first)? } else { p + c[p..].iter().take_while(|&&x| ident(x)).count() };
    let from = if matches!(first, '\'' | '"') { p + 1 } else { p };
    (end > from).then(|| c[from..end].iter().collect())
}

/// Donde empieza lo asignado a un patron de objeto, dada una posicion dentro de el.
fn after_pattern(c: &[char], p: usize) -> Option<usize> {
    let (mut i, mut depth) = (p, 0usize);
    while let Some(&x) = c.get(i) {
        match x {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' if depth > 0 => depth -= 1,
            '}' => break,
            '\'' | '"' | '`' => i += 1 + c[i + 1..].iter().position(|&y| y == x)?,
            _ => {}
        }
        i += 1;
    }
    let mut rest = (i + 1..c.len()).filter(|&j| !c[j].is_whitespace());
    let eq = rest.next().filter(|&j| c[j] == '=')?;
    (eq + 1..c.len()).find(|&j| !c[j].is_whitespace())
}

/// La cadena de miembros (`a`, `a.b[0]`, `{}`) que pasa por `p`, y si despues se la llama.
fn chain_at(c: &[char], p: usize) -> Option<(String, bool)> {
    let mut p = p;
    while c.get(p).is_some_and(|&x| x.is_whitespace() || x == '.') {
        p += 1;
    }
    if c.get(p..p + 2) == Some(&['{', '}']) {
        return Some(("{}".into(), false));
    }
    let member = |i: usize| c.get(i).is_some_and(|&x| ident(x));
    let mut start = p;
    while start > 0 && (member(start - 1) || matches!(c[start - 1], '.' | '?')) {
        start -= 1;
    }
    let mut end = p;
    loop {
        match c.get(end) {
            Some(&x) if ident(x) => end += 1,
            Some('.') if member(end + 1) => end += 1,
            Some('?') if c.get(end + 1) == Some(&'.') => end += 2,
            Some('[') if end > start => {
                let mut depth = 0usize;
                let close = c[end..].iter().position(|&x| {
                    depth += usize::from(x == '[');
                    depth -= usize::from(x == ']');
                    depth == 0
                })?;
                end += close + 1;
            }
            _ => break,
        }
    }
    let text: String = c[start..end].iter().collect();
    let text = text.trim_start_matches(['.', '?']);
    let first = text.chars().next()?;
    let keyword = matches!(text, "of" | "in" | "const" | "let" | "var" | "for" | "new" | "yield" | "await" | "return" | "typeof" | "function" | "async");
    if keyword || !(first.is_alphabetic() || matches!(first, '_' | '$' | '#')) {
        return None;
    }
    let called = c[end..].iter().find(|x| !x.is_whitespace()) == Some(&'(');
    Some((text.to_string(), called))
}
