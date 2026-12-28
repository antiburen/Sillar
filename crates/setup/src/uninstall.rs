//! Desinstalar: solo lo que dice la lista propia y ademas pondria este instalador.

use crate::files::{self, Kind};
use crate::install::{ASIDE, LINK_NAME, clear_update, fail, read_list, same_file};
use crate::plan::{self, List, Value};
use crate::{EXE_NAME, Exit, Options, Package, Paths, System, UPDATE_NAMES, Ui};
use sillar_strings as s;
use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Lo que hace que una carpeta parezca un perfil de Sillar.
pub const PROFILE_MARKERS: [&str; 8] =
    ["ajustes.bin", "ajustes-copia.bin", "historial.bin", "marcadores.bin", "sesion.bin", "almacenamiento.bin", "IndexedDB", "red"];
/// Lo descargado por un navegador con este perfil: nunca se borra si tiene algo.
const DOWNLOADS: &str = "Descargas";

pub fn uninstall(sys: &mut dyn System, ui: &mut dyn Ui, paths: &Paths, package: &Package, opts: &Options) -> Exit {
    run(sys, ui, paths, package, opts).unwrap_or_else(|e| fail(ui, opts, &e))
}

/// La lista guardada, sin nada que este instalador no ponga; sin lista, lo que pone siempre.
fn trusted(paths: &Paths) -> List {
    let ours: Vec<(String, String)> = plan::registration(&paths.exe(), "", 0).into_iter().map(|v| (v.key, v.name)).collect();
    match read_list(paths) {
        Some(mut list) => {
            list.files.retain(|f| plan::FILES.contains(&f.as_str()));
            list.values.retain(|v| ours.contains(v));
            // Una lista de antes de los cambios de version no los nombra, y son nuestros.
            for name in UPDATE_NAMES {
                if !list.files.iter().any(|f| f == name) {
                    list.files.push(name.into());
                }
            }
            list
        }
        // El del escritorio no se sabe si es nuestro: se queda.
        None => List { files: plan::FILES.map(String::from).to_vec(), start_menu: true, desktop: false, values: ours },
    }
}

fn run(sys: &mut dyn System, ui: &mut dyn Ui, paths: &Paths, package: &Package, opts: &Options) -> io::Result<Exit> {
    files::expect(&paths.install, Kind::Folder)?;
    if !opts.silent && !ui.confirm(s::UNINSTALL_ASK, false) {
        return Ok(Exit::Cancelled);
    }
    let profile = paths.profile.as_deref().filter(|p| !matches!(files::kind(p), Ok(Kind::Missing)));
    let delete = profile.filter(|_| opts.delete_profile || (!opts.silent && ui.confirm(s::UNINSTALL_DATA, false)));
    let exe = paths.exe();
    let myself = same_file(&package.exe, &exe);
    while sys.running(&exe) || (!myself && files::locked(&exe)) || delete.is_some_and(|p| sys.profile_in_use(p)) {
        if opts.silent || !ui.retry(s::SETUP_OPEN) {
            return Ok(Exit::Running);
        }
    }
    // El programa primero: si no se puede quitar, no se toca nada mas y se puede reintentar.
    if files::expect(&exe, Kind::File)? == Kind::File {
        if myself { move_aside(&exe, paths)? } else { fs::remove_file(&exe)? }
    }
    let mut left = remove_all(sys, paths, &trusted(paths), myself);
    sys.associations_changed();
    // Antes que el perfil, para que la carpeta de encima pueda quedar vacia.
    if let Some(dir) = &paths.updates
        && let Err(e) = remove_updates(dir)
    {
        left.push(format!("{}: {e}", dir.display()));
    }
    if let Some(dir) = delete
        && let Err(e) = remove_profile(dir)
    {
        left.push(format!("{}: {e}", dir.display()));
    }
    if !opts.silent {
        if left.is_empty() {
            ui.info(s::UNINSTALL_DONE);
        } else {
            ui.info(&s::uninstall_left(&left.join("\n")));
        }
    } else if !left.is_empty() {
        eprintln!("sillar: not deleted:\n{}", left.join("\n"));
    }
    Ok(Exit::Done)
}

/// El programa en marcha no se puede borrar, pero si renombrar: sale de su carpeta, a los temporales o, si
/// estan en otro disco, al lado. Los limpia Windows o la siguiente instalacion.
fn move_aside(exe: &Path, paths: &Paths) -> io::Result<()> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let name = format!("{ASIDE}{}-{stamp}.tmp", std::process::id());
    let beside = paths.install.parent().unwrap_or(&paths.temp).join(&name);
    fs::rename(exe, paths.temp.join(&name)).or_else(|_| fs::rename(exe, beside))
}

/// Quita archivos, accesos y registro de `list`. Sigue ante un fallo y devuelve lo que quedo.
pub(crate) fn remove_all(sys: &mut dyn System, paths: &Paths, list: &List, exe_moved: bool) -> Vec<String> {
    let mut left = Vec::new();
    let mut remove = |path: &Path| {
        let result = files::expect(path, Kind::File).and_then(|k| if k == Kind::File { fs::remove_file(path) } else { Ok(()) });
        if let Err(e) = result {
            left.push(format!("{}: {e}", path.display()));
        }
    };
    for name in list.files.iter().filter(|f| !(exe_moved && *f == EXE_NAME)) {
        let path = paths.install.join(name);
        remove(&files::staged(&path));
        remove(&path);
    }
    for (there, folder) in [(list.start_menu, &paths.start_menu), (list.desktop, &paths.desktop)] {
        if there {
            remove(&folder.join(LINK_NAME));
        }
    }
    remove(&paths.install.join(plan::LIST_NAME));
    clear_update(&paths.install);
    let ours = plan::registration(&paths.exe(), "", 0);
    let values: Vec<Value> = ours.into_iter().filter(|v| list.values.iter().any(|(k, n)| *k == v.key && *n == v.name)).collect();
    for v in &values {
        if let Err(e) = sys.delete_value(&v.key, &v.name) {
            left.push(format!("{}: {e}", v.key));
        }
    }
    for key in plan::keys_to_delete(&values) {
        // Con subclaves de otros se queda.
        let _ = sys.delete_key(&key);
    }
    // Solo si queda vacia: lo que haya puesto otro se conserva.
    if fs::remove_dir(&paths.install).is_err() && paths.install.exists() {
        left.push(paths.install.display().to_string());
    }
    left
}

/// Lo que dejan en `Actualizaciones` quien busca y descarga versiones: el estado, el manifiesto, el
/// apunte, sus temporales, el paquete y sus pedazos.
fn downloaded(name: &str) -> bool {
    let package = || {
        let kind = |k: &str| matches!(k, "parcial" | "paquete" | "anterior");
        name.strip_prefix("sillar-")
            .and_then(|n| n.rsplit_once('.'))
            .is_some_and(|(version, k)| kind(k) && version.split('.').count() == 3 && version.split('.').all(|n| n.parse::<u32>().is_ok()))
    };
    // Los temporales de los que se escriben de una vez.
    let temporary = || name.ends_with(".tmp") && [".estado.", ".manifiesto.", ".descarga."].iter().any(|p| name.starts_with(p));
    matches!(name, "estado" | "manifiesto" | "descarga" | "cerrojo") || temporary() || package()
}

/// Borra de `dir`, por nombre, solo lo nuestro, y la carpeta si no queda nada. No sigue enlaces: si
/// ella o la de encima lo son no se toca, y de un enlace dentro se va el enlace.
fn remove_updates(dir: &Path) -> io::Result<()> {
    if matches!(files::kind(dir), Ok(Kind::Missing)) {
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        files::expect(parent, Kind::Folder)?;
    }
    files::expect(dir, Kind::Folder)?;
    for entry in fs::read_dir(dir)?.flatten() {
        if entry.file_name().to_str().is_some_and(downloaded) && !entry.file_type()?.is_dir() {
            fs::remove_file(entry.path())?;
        }
    }
    // Con algo ajeno dentro, se queda.
    let _ = fs::remove_dir(dir);
    Ok(())
}

fn remove_profile(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        files::expect(parent, Kind::Folder)?;
    }
    files::expect(dir, Kind::Folder)?;
    if !PROFILE_MARKERS.iter().any(|m| dir.join(m).symlink_metadata().is_ok()) {
        return Err(io::Error::other("it does not look like a Sillar profile"));
    }
    let downloads = dir.join(DOWNLOADS);
    let used = fs::read_dir(&downloads).is_ok_and(|mut d| d.next().is_some());
    files::remove_tree(dir, &|p| used && p == downloads)?;
    if let Some(parent) = dir.parent() {
        // La carpeta de Sillar, solo si no queda nada.
        let _ = fs::remove_dir(parent);
    }
    if used { Err(io::Error::other("the downloads inside it have been kept")) } else { Ok(()) }
}
