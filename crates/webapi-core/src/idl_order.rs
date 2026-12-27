//! El orden de los miembros de las interfaces y los espacios de nombres segun sus IDL, para
//! [`sillar_js::Runtime::set_member_order`]. Los datos estan en `idl_order_table`, que no se edita a
//! mano. Un nombre de la tabla no crea nada: solo dice donde va lo que se defina con el.

use crate::idl_order_table::TABLE;
use std::sync::OnceLock;

/// Una linea de la tabla partida: el nombre, la que hereda y los miembros.
type Line = (&'static str, &'static str, &'static str);

/// Las lineas ya partidas, una vez por proceso y la primera vez que se pide una: sirven a todas
/// las ventanas.
fn lines() -> &'static [Line] {
    static LINES: OnceLock<Vec<Line>> = OnceLock::new();
    LINES.get_or_init(|| {
        let split = |line: &'static str| {
            let mut parts = line.splitn(3, ' ');
            (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
        };
        TABLE.lines().map(split).collect()
    })
}

/// La interfaz de la que hereda `name` (vacio si de ninguna) y sus miembros, separados por
/// espacios.
pub fn find(name: &str) -> Option<(&'static str, &'static str)> {
    let all = lines();
    let (_, parent, members) = all[all.binary_search_by(|line| line.0.cmp(name)).ok()?];
    Some((if parent == "-" { "" } else { parent }, members))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La busqueda da con todas las lineas, que van ordenadas, y con ninguna otra.
    #[test]
    fn la_busqueda_encuentra_cada_linea() {
        let mut last = "";
        for line in TABLE.lines() {
            let mut parts = line.splitn(3, ' ');
            let (name, parent, members) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap_or_default());
            assert!(last < name, "{last} antes que {name}");
            last = name;
            assert_eq!(find(name), Some((if parent == "-" { "" } else { parent }, members)));
        }
        for name in ["", "A", "Nod", "Nodes", "zzz"] {
            assert_eq!(find(name), None);
        }
    }
}
