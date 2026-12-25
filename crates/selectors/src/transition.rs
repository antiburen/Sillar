//! El argumento de los pseudoelementos `::view-transition-group()`, `-image-pair()`, `-old()` y
//! `-new()`: un nombre o `*`, clases, y detras `:only-child`.

use crate::parser::Parser;
use crate::token::Token;
use crate::util::write_ident;

#[derive(Clone, PartialEq, Debug)]
pub struct TransitionArg {
    /// `None` es `*` (o solo clases): cualquier nombre.
    pub name: Option<Box<str>>,
    /// Las de `view-transition-class` que tiene que tener.
    pub classes: Box<[Box<str>]>,
    pub only_child: bool,
}

impl TransitionArg {
    pub(crate) fn parse(p: &mut Parser) -> Option<Self> {
        p.skip_ws();
        let name = match p.peek_raw()? {
            Token::Delim('.') => None,
            _ => match p.next_raw()? {
                Token::Delim('*') => None,
                Token::Ident(n) => Some(Box::<str>::from(&**n)),
                _ => return None,
            },
        };
        let mut classes = Vec::new();
        while p.peek_raw() == Some(&Token::Delim('.')) {
            p.next_raw();
            let Some(Token::Ident(c)) = p.next_raw() else { return None };
            classes.push(Box::<str>::from(&**c));
        }
        p.finish()?;
        Some(Self { name, classes: classes.into(), only_child: false })
    }

    /// Si vale para el nombre `name` con las clases `classes`.
    pub fn matches(&self, name: &str, classes: &[impl AsRef<str>]) -> bool {
        self.name.as_deref().is_none_or(|n| n == name) && self.classes.iter().all(|c| classes.iter().any(|k| k.as_ref() == &**c))
    }

    /// Como `*`: el pseudoelemento no suma especificidad.
    pub(crate) fn any(&self) -> bool {
        self.name.is_none() && self.classes.is_empty()
    }

    pub(crate) fn write(&self, out: &mut String) {
        out.push('(');
        match &self.name {
            Some(n) => write_ident(n, out),
            None if self.classes.is_empty() => out.push('*'),
            None => {}
        }
        for c in self.classes.iter() {
            out.push('.');
            write_ident(c, out);
        }
        out.push(')');
        if self.only_child {
            out.push_str(":only-child");
        }
    }
}
