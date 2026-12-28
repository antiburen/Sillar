//! Donde esta el bus de sesion: `DBUS_SESSION_BUS_ADDRESS` o, sin ella, `$XDG_RUNTIME_DIR/bus`. Solo sockets
//! locales.

/// Un socket de Unix en el que probar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Address {
    Path(Vec<u8>),
    /// En el espacio abstracto de Linux, sin el NUL inicial.
    Abstract(Vec<u8>),
}

/// `%xx` es un byte.
fn unescape(value: &[u8]) -> Option<Vec<u8>> {
    let digit = |b: u8| char::from(b).to_digit(16);
    let mut out = Vec::with_capacity(value.len());
    let mut bytes = value.iter();
    while let Some(&b) = bytes.next() {
        if b == b'%' {
            let (high, low) = (digit(*bytes.next()?)?, digit(*bytes.next()?)?);
            out.push((high * 16 + low) as u8);
        } else {
            out.push(b);
        }
    }
    Some(out)
}

/// Los sitios en los que probar, por orden. `variable` es `DBUS_SESSION_BUS_ADDRESS`.
pub fn session_addresses(variable: Option<&[u8]>, runtime_dir: Option<&[u8]>) -> Vec<Address> {
    let Some(list) = variable.filter(|v| !v.is_empty()) else {
        let dir = runtime_dir.filter(|d| d.starts_with(b"/"));
        return dir.map(|d| Address::Path([d, b"/bus"].concat())).into_iter().collect();
    };
    let one = |address: &[u8]| {
        let options = address.strip_prefix(b"unix:")?;
        options.split(|&b| b == b',').find_map(|option| {
            let at = option.iter().position(|&b| b == b'=')?;
            let value = unescape(&option[at + 1..]).filter(|v| !v.is_empty())?;
            match &option[..at] {
                b"path" if value.starts_with(b"/") => Some(Address::Path(value)),
                b"abstract" => Some(Address::Abstract(value)),
                _ => None,
            }
        })
    };
    list.split(|&b| b == b';').filter_map(one).take(8).collect()
}
