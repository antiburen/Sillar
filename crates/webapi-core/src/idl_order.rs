//! El orden de los miembros de las interfaces y los espacios de nombres segun sus IDL, para
//! [`rsm_js::Runtime::set_member_order`]. Los datos estan en `idl_order_table`, que no se edita a
//! mano. Un nombre de la tabla no crea nada: solo dice donde va lo que se defina con el.

use crate::idl_order_table::TABLE;
use std::cmp::Ordering;

/// La interfaz de la que hereda `name` (vacio si de ninguna) y sus miembros, separados por
/// espacios. Busqueda binaria sobre las lineas de la tabla: nada se construye al arrancar.
pub fn find(name: &str) -> Option<(&'static str, &'static str)> {
    let (mut low, mut high) = (0, TABLE.len());
    while low < high {
        let start = TABLE[..low + (high - low) / 2].rfind('\n').map_or(0, |i| i + 1);
        let end = TABLE[start..].find('\n').map_or(TABLE.len(), |i| start + i);
        let mut parts = TABLE[start..end].splitn(3, ' ');
        match parts.next().unwrap_or_default().cmp(name) {
            Ordering::Less => low = end + 1,
            Ordering::Greater => high = start,
            Ordering::Equal => {
                let parent = parts.next().filter(|&p| p != "-").unwrap_or_default();
                return Some((parent, parts.next().unwrap_or_default()));
            }
        }
    }
    None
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
