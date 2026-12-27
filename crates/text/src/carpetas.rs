//! Las carpetas de fuentes de los sistemas sin `%WINDIR%\Fonts`: las de costumbre, con sus subcarpetas, leidas sin
//! fontconfig ni otros procesos. Los enlaces se siguen (las distribuciones los usan), pero ninguna carpeta ni archivo se
//! mira dos veces, asi que un bucle acaba; y hay topes de profundidad, de entradas y de archivos.

use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

/// Niveles de subcarpetas que se miran bajo cada raiz.
const MAX_DEPTH: usize = 8;
/// Entradas de carpeta que se miran como mucho entre todas.
const MAX_ENTRIES: usize = 1 << 17;

/// Donde estan las fuentes segun las variables de entorno que da `var`: las del sistema y las del usuario
/// (`$XDG_DATA_HOME/fonts`, o `~/.local/share/fonts` sin ella, y `~/.fonts`). Una ruta relativa no cuenta.
pub(crate) fn system_dirs(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let absolute = |name: &str| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let home = absolute("HOME");
    let mut dirs = vec![PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts")];
    let data = absolute("XDG_DATA_HOME").or_else(|| home.as_ref().map(|h| h.join(".local").join("share")));
    dirs.extend(data.map(|d| d.join("fonts")));
    dirs.extend(home.map(|h| h.join(".fonts")));
    dirs
}

/// Los archivos bajo `roots` que acepta `wanted`, ordenados y como mucho `max`. Por niveles: si se llega a un tope, lo
/// que queda fuera es lo mas hondo.
pub(crate) fn walk(roots: &[PathBuf], max: usize, wanted: impl Fn(&std::path::Path) -> bool) -> Vec<PathBuf> {
    let mut files = Vec::new();
    // Rutas reales de lo ya visto.
    let mut seen = HashSet::new();
    let mut entries = 0;
    let mut pending: VecDeque<(PathBuf, usize)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    while let Some((dir, depth)) = pending.pop_front() {
        if !fs::canonicalize(&dir).is_ok_and(|real| seen.insert(real)) {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        let mut here: Vec<PathBuf> = rd.flatten().take(MAX_ENTRIES - entries).map(|e| e.path()).collect();
        entries += here.len();
        here.sort();
        for path in here {
            // `metadata` sigue los enlaces. Solo carpetas y archivos normales: abrir una tuberia colgaria.
            let Ok(meta) = fs::metadata(&path) else { continue };
            if meta.is_dir() {
                if depth < MAX_DEPTH {
                    pending.push_back((path, depth + 1));
                }
            } else if meta.is_file() && wanted(&path) && files.len() < max && fs::canonicalize(&path).is_ok_and(|real| seen.insert(real)) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Una carpeta nueva y vacia dentro de la de temporales.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sillar-text-{name}-{}", std::process::id()));
        fs::create_dir(&dir).expect("la carpeta temporal no existia");
        dir
    }

    fn any(_: &Path) -> bool {
        true
    }

    #[test]
    fn walks_subfolders_once_and_stops_at_the_limits() {
        let root = scratch("carpetas");
        let mut deep = root.clone();
        for level in 1..=MAX_DEPTH + 2 {
            deep.push(format!("n{level}"));
            fs::create_dir(&deep).unwrap();
            fs::write(deep.join("f.ttf"), b"x").unwrap();
        }
        fs::write(root.join("b.ttf"), b"x").unwrap();
        fs::write(root.join("a.txt"), b"x").unwrap();
        let ttf = |p: &Path| p.extension().is_some_and(|e| e == "ttf");
        // La raiz repetida no repite archivos, y por debajo de `MAX_DEPTH` no se baja.
        let found = walk(&[root.clone(), root.clone(), root.join("n1"), root.join("no-esta")], 100, ttf);
        assert_eq!(found.len(), MAX_DEPTH + 2, "{found:?}");
        let found = walk(std::slice::from_ref(&root), 100, ttf);
        assert_eq!(found.len(), MAX_DEPTH + 1, "{found:?}");
        assert_eq!(walk(std::slice::from_ref(&root), 3, ttf).len(), 3);
        assert_eq!(walk(std::slice::from_ref(&root), 100, any).len(), MAX_DEPTH + 2);
        fs::remove_dir_all(&root).unwrap();
    }

    // Crear enlaces en Windows pide permisos que una prueba no tiene.
    #[cfg(unix)]
    #[test]
    fn a_loop_of_links_ends_and_a_linked_file_counts_once() {
        use std::os::unix::fs::symlink;
        let root = scratch("enlaces");
        let sub = root.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("f.ttf"), b"x").unwrap();
        symlink(&root, sub.join("vuelta")).unwrap();
        symlink(&sub, sub.join("yo")).unwrap();
        symlink(sub.join("f.ttf"), root.join("g.ttf")).unwrap();
        symlink(root.join("nada"), root.join("roto.ttf")).unwrap();
        assert_eq!(walk(std::slice::from_ref(&root), 100, any).len(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn user_folders_need_an_absolute_path() {
        let home = std::env::temp_dir();
        let env = |name: &str| match name {
            "HOME" => Some(home.clone().into_os_string()),
            "XDG_DATA_HOME" => Some("relativa".into()),
            _ => None,
        };
        let dirs = system_dirs(env);
        let want = [PathBuf::from("/usr/share/fonts"), "/usr/local/share/fonts".into(), home.join(".local").join("share").join("fonts"), home.join(".fonts")];
        assert_eq!(dirs, want);
        assert_eq!(system_dirs(|_| None).len(), 2);
    }
}
