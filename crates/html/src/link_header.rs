//! La cabecera `Link` (RFC 8288): la lee el motor (precargas) y el navegador (conexiones
//! adelantadas).

/// Uno de sus valores: el destino, tal como viene, y sus parametros.
pub struct Link<'a> {
    pub target: &'a str,
    params: &'a str,
}

impl<'a> Link<'a> {
    /// El parametro `name` (de uno repetido, el primero); vacio si va sin valor.
    pub fn param(&self, name: &str) -> Option<&'a str> {
        self.params.split(';').find_map(|param| {
            let (n, v) = param.split_once('=').map_or((param, ""), |(n, v)| (n, v.trim().trim_matches('"')));
            n.trim().eq_ignore_ascii_case(name).then_some(v)
        })
    }
}

/// Los valores de una cabecera `Link`. Lo que no se entiende se salta.
pub fn links(mut value: &str) -> impl Iterator<Item = Link<'_>> {
    std::iter::from_fn(move || {
        let (target, rest) = value.split_once('<')?.1.split_once('>')?;
        // Los parametros llegan hasta la coma que no va entre comillas.
        let mut quoted = false;
        let end = rest.find(|c| {
            quoted ^= c == '"';
            c == ',' && !quoted
        });
        let (params, next) = rest.split_at(end.unwrap_or(rest.len()));
        value = next;
        Some(Link { target: target.trim(), params })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_header_values() {
        let value = r#"<https://a.test>; rel=preconnect, </x,y.css>; title="a, b"; rel="preload dns-prefetch",<b>,<c>; REL=next; crossorigin,<d>; crossorigin="use-credentials"; rel=preconnect; rel=next"#;
        let got: Vec<_> = links(value).map(|l| (l.target, l.param("rel"), l.param("crossorigin"))).collect();
        assert_eq!(
            got,
            [
                ("https://a.test", Some("preconnect"), None),
                ("/x,y.css", Some("preload dns-prefetch"), None),
                ("b", None, None),
                ("c", Some("next"), Some("")),
                ("d", Some("preconnect"), Some("use-credentials"))
            ]
        );
        assert_eq!(links("basura; rel=preconnect").count(), 0);
        assert_eq!(links("<sin cierre; rel=preconnect").count(), 0);
    }
}
