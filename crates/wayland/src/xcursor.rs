//! Temas de cursores en el formato de `Xcursor(3)`, para los compositores sin `cursor-shape-v1`. Los archivos
//! son dato ajeno: con topes de tamano, de lado y de temas heredados. No abre nada: quien lo usa le da el
//! entorno y la lectura de archivos.

/// Bytes de un archivo.
pub const MAX_CURSOR_FILE: usize = 16 << 20;
/// Lado de una imagen.
pub const MAX_CURSOR_SIDE: u32 = 256;
/// Entradas del indice de un archivo.
const MAX_ENTRIES: u32 = 4096;
/// Temas que se miran (el pedido y los que hereda) y carpetas en las que se buscan.
pub const MAX_THEMES: usize = 16;
const MAX_FOLDERS: usize = 32;
/// El tamano si no lo dice `XCURSOR_SIZE`.
const DEFAULT_SIZE: u32 = 24;
const DEFAULT_PATH: &str = "~/.local/share/icons:~/.icons:/usr/share/icons:/usr/share/pixmaps";
/// El tipo de las entradas que son imagenes.
const IMAGE: u32 = 0xFFFD_0002;

/// La imagen de un cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorImage {
    pub width: u32,
    pub height: u32,
    /// El punto que senala.
    pub hot_x: u32,
    pub hot_y: u32,
    /// El tamano nominal de la imagen y el que ha pedido el usuario: la imagen se ensena a `base / nominal`.
    pub nominal: u32,
    pub base: u32,
    /// BGRA premultiplicado, filas seguidas.
    pub pixels: Vec<u8>,
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at.checked_add(4)?)?.try_into().ok().map(u32::from_le_bytes)
}

/// La imagen del tamano nominal mas cercano a `wanted` (la primera, si es una animacion).
pub fn parse(bytes: &[u8], wanted: u32) -> Option<CursorImage> {
    if bytes.len() > MAX_CURSOR_FILE || bytes.get(..4) != Some(b"Xcur") {
        return None;
    }
    let header = word(bytes, 4)? as usize;
    let entries = word(bytes, 12)?.min(MAX_ENTRIES) as usize;
    let mut best: Option<(u32, usize)> = None;
    for i in 0..entries {
        let at = header.checked_add(i.checked_mul(12)?)?;
        let (kind, nominal, position) = (word(bytes, at)?, word(bytes, at.checked_add(4)?)?, word(bytes, at.checked_add(8)?)?);
        if kind == IMAGE && nominal > 0 && best.is_none_or(|b| nominal.abs_diff(wanted) < b.0.abs_diff(wanted)) {
            best = Some((nominal, position as usize));
        }
    }
    let (nominal, position) = best?;
    let chunk = bytes.get(position..)?;
    let field = |i: usize| word(chunk, i * 4);
    // Cabecera: longitud, tipo, subtipo y version; luego ancho, alto, punto y retardo.
    let (length, kind) = (field(0)? as usize, field(1)?);
    let (width, height, hot_x, hot_y) = (field(4)?, field(5)?, field(6)?, field(7)?);
    let side = |v: u32| (1..=MAX_CURSOR_SIDE).contains(&v);
    if kind != IMAGE || field(2)? != nominal || length < 36 || !side(width) || !side(height) || hot_x > width || hot_y > height {
        return None;
    }
    let pixels = chunk.get(length..length.checked_add(width as usize * height as usize * 4)?)?.to_vec();
    Some(CursorImage { width, height, hot_x, hot_y, nominal, base: nominal, pixels })
}

/// Los temas que hereda, segun su `index.theme`.
fn inherited(index: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(index);
    let line = text.lines().find_map(|l| l.trim().strip_prefix("Inherits")?.trim_start().strip_prefix('='));
    let names = line.into_iter().flat_map(|l| l.split([',', ';', ':'])).map(str::trim);
    names.filter(|n| !n.is_empty()).take(MAX_THEMES).map(str::to_string).collect()
}

/// Un nombre de tema o de cursor que no se salga de su carpeta.
fn plain(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && !name.starts_with('.') && !name.contains(['/', '\0'])
}

/// El primero de `names` que tengan el tema del usuario (`XCURSOR_THEME`) o los que hereda, al tamano de
/// `XCURSOR_SIZE` ampliado por `scale` (en 120avos).
pub fn load(names: &[&str], scale: u32, env: &dyn Fn(&str) -> Option<String>, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Option<CursorImage> {
    let set = |name: &str| env(name).filter(|v| !v.is_empty());
    let base = set("XCURSOR_SIZE").and_then(|v| v.parse().ok()).filter(|v| (1..=MAX_CURSOR_SIDE).contains(v)).unwrap_or(DEFAULT_SIZE);
    let wanted = (base.saturating_mul(scale) / 120).min(MAX_CURSOR_SIDE);
    let home = set("HOME");
    let path = set("XCURSOR_PATH").unwrap_or_else(|| DEFAULT_PATH.into());
    let folders: Vec<String> = path
        .split(':')
        .filter_map(|f| match f.strip_prefix('~') {
            Some(rest) => Some(format!("{}{rest}", home.as_deref()?)),
            None => Some(f.to_string()),
        })
        .filter(|f| f.starts_with('/'))
        .take(MAX_FOLDERS)
        .collect();
    let mut themes = vec![set("XCURSOR_THEME").unwrap_or_else(|| "default".into())];
    let mut at = 0;
    while at < themes.len() && at < MAX_THEMES {
        let theme = themes[at].clone();
        at += 1;
        if !plain(&theme) {
            continue;
        }
        for folder in &folders {
            for name in names.iter().filter(|n| plain(n)) {
                if let Some(found) = read(&format!("{folder}/{theme}/cursors/{name}")).and_then(|b| parse(&b, wanted)) {
                    return Some(CursorImage { base, ..found });
                }
            }
        }
        let parents = folders.iter().find_map(|f| read(&format!("{f}/{theme}/index.theme"))).map(|i| inherited(&i)).unwrap_or_default();
        for parent in parents {
            if !themes.contains(&parent) && themes.len() < MAX_THEMES {
                themes.push(parent);
            }
        }
    }
    None
}
