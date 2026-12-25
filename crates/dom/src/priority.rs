//! La urgencia que un documento pide para lo que carga.

/// Lo que la pagina dice de la urgencia de una peticion (`fetchpriority`, `priority` de `fetch`,
/// `async`, `defer`). Solo ordena las colas de red.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Priority {
    #[default]
    Auto,
    Low,
    High,
}

impl Priority {
    /// El valor de un atributo `fetchpriority`; `None` si no pide nada.
    pub fn hint(value: Option<&str>) -> Option<Priority> {
        match value? {
            v if v.eq_ignore_ascii_case("high") => Some(Priority::High),
            v if v.eq_ignore_ascii_case("low") => Some(Priority::Low),
            _ => None,
        }
    }
}
