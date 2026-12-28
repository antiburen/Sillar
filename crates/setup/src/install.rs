//! Instalar y actualizar. Si algo falla, la version que hubiera sigue funcionando.

use crate::files::{self, Kind};
use crate::plan::{self, Data, List, Value};
use crate::{EXE_NAME, Exit, Options, Package, Paths, System, UPDATE_NAMES, Ui, uninstall};
use sillar_strings as s;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// El acceso directo, en el menu Inicio y en el escritorio.
pub(crate) const LINK_NAME: &str = "Sillar.lnk";
/// Los temporales que deja la desinstalacion con el programa en marcha.
pub(crate) const ASIDE: &str = "sillar-removed-";

/// Fin del ejecutable que se publica como instalador cuando lleva las licencias pegadas detras:
/// `LICENSE`, avisos, sus dos longitudes (u32) y esta marca. Lo compone el empaquetado.
pub(crate) const TEXTS_MARK: &[u8; 8] = b"SILLARL1";
const MAX_TEXT: u64 = 1 << 20;
/// Bytes como mucho del ejecutable.
const MAX_EXE: u64 = 1 << 30;

pub fn install(sys: &mut dyn System, ui: &mut dyn Ui, paths: &Paths, package: &Package, opts: &Options) -> Exit {
    run(sys, ui, paths, package, opts).unwrap_or_else(|e| fail(ui, opts, &e))
}

pub(crate) fn fail(ui: &mut dyn Ui, opts: &Options, e: &io::Error) -> Exit {
    if opts.silent {
        eprintln!("sillar: {e}");
    } else {
        ui.error(&s::setup_failed(&e.to_string()));
    }
    Exit::Failed
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    let full = |p: &Path| fs::canonicalize(p).map(|p| p.to_string_lossy().to_lowercase()).ok();
    full(a).is_some_and(|a| full(b) == Some(a))
}

pub(crate) fn read_list(paths: &Paths) -> Option<List> {
    let data = files::read_small(&paths.install.join(plan::LIST_NAME), plan::MAX_LIST)?;
    List::read(std::str::from_utf8(&data).ok()?)
}

fn numbers(version: &str) -> Vec<u32> {
    version.split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect()
}

fn run(sys: &mut dyn System, ui: &mut dyn Ui, paths: &Paths, package: &Package, opts: &Options) -> io::Result<Exit> {
    let exe = paths.exe();
    files::expect(&paths.install, Kind::Folder)?;
    let existed = files::expect(&exe, Kind::File)? == Kind::File;
    // Lanzado desde el ya instalado: no se copia nada, se vuelven a poner los accesos y el registro.
    let repair = same_file(&package.exe, &exe);
    let previous = read_list(paths);
    let installed = sys.string(plan::UNINSTALL_KEY, "DisplayVersion")?.filter(|_| existed);
    let newer = installed.as_deref().is_some_and(|v| numbers(v) > numbers(&package.version));
    if newer && !opts.allow_downgrade && opts.silent {
        return Ok(Exit::Newer);
    }
    if !opts.silent {
        let yes = match &installed {
            Some(v) if newer && !opts.allow_downgrade => ui.confirm(&s::setup_downgrade(v, &package.version), false),
            Some(v) if *v == package.version => ui.confirm(&s::setup_reinstall(v), true),
            Some(v) => ui.confirm(&s::setup_update(v, &package.version), true),
            None => ui.confirm(&s::setup_install(&package.version, &paths.install.display().to_string()), true),
        };
        if !yes {
            return Ok(Exit::Cancelled);
        }
    }
    let desktop_link = paths.desktop.join(LINK_NAME);
    let desktop = if opts.desktop_shortcut {
        true
    } else if existed {
        // Lo elegido la primera vez; si despues lo quito, no vuelve.
        previous.as_ref().is_some_and(|l| l.desktop) && files::kind(&desktop_link)? == Kind::File
    } else {
        !opts.silent && ui.confirm(s::SETUP_DESKTOP, false)
    };
    while sys.running(&exe) || (!repair && files::locked(&exe)) {
        if opts.silent || !ui.retry(s::SETUP_OPEN) {
            return Ok(Exit::Running);
        }
    }
    sweep(&paths.temp);
    let mut placed = previous.as_ref().map(|l| l.files.clone()).unwrap_or_default();
    if !repair {
        copy(paths, &package.exe, existed, &mut placed)?;
    }
    placed.retain(|f| plan::FILES.contains(&f.as_str()));
    // Lo instalado a mano deja sin sentido un cambio de version a medias.
    if !repair {
        clear_update(&paths.install);
    }
    for name in [EXE_NAME].into_iter().chain(UPDATE_NAMES) {
        if !placed.iter().any(|f| f == name) {
            placed.push(name.into());
        }
    }

    let size = placed.iter().filter_map(|f| fs::metadata(paths.install.join(f)).ok()).map(|m| m.len()).sum::<u64>();
    let values = plan::registration(&exe, &package.version, u32::try_from(size / 1024).unwrap_or(u32::MAX));
    let list = List { files: placed, start_menu: true, desktop, values: values.iter().map(|v| (v.key.clone(), v.name.clone())).collect() };
    let registered = register(sys, paths, &list, &values);
    if let Err(e) = registered {
        // Una actualizacion deja el programa nuevo puesto; una instalacion a medias se deshace.
        if !existed {
            uninstall::remove_all(sys, paths, &list, false);
        }
        return Err(e);
    }
    sys.associations_changed();
    if !opts.silent {
        ui.info(if existed { s::SETUP_UPDATED } else { s::SETUP_INSTALLED });
    }
    Ok(Exit::Done)
}

/// Quita lo que haya dejado un cambio de version, con los temporales del estado. De un enlace se va el enlace.
pub(crate) fn clear_update(folder: &Path) {
    for name in UPDATE_NAMES {
        let path = folder.join(name);
        let _ = fs::remove_file(files::staged(&path));
        let _ = fs::remove_file(path);
    }
    let Ok(entries) = fs::read_dir(folder) else { return };
    let prefix = format!(".{}.", crate::STATE_NAME);
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".tmp")) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// La version apuntada en «Aplicaciones instaladas».
pub fn registered_version(sys: &dyn System) -> io::Result<Option<String>> {
    sys.string(plan::UNINSTALL_KEY, "DisplayVersion")
}

/// Tras poner otra version en su sitio: sus licencias, la lista y lo que dice el registro de ella.
/// Se puede repetir. Sin instalacion registrada, el registro no se toca.
pub fn refresh(sys: &mut dyn System, paths: &Paths, version: &str) -> io::Result<()> {
    files::expect(&paths.install, Kind::Folder)?;
    let exe = paths.exe();
    let program = files::read_small(&exe, MAX_EXE).ok_or_else(|| io::Error::other("the program could not be read"))?;
    let mut added = Vec::new();
    if let Some((license, notices)) = appended(&program) {
        for (name, data) in [(plan::FILES[1], license), (plan::FILES[2], notices)] {
            files::write_whole(&paths.install.join(name), data)?;
            added.push(name);
        }
    }
    if let Some(mut list) = read_list(paths) {
        for name in added.into_iter().chain([EXE_NAME]).chain(UPDATE_NAMES) {
            if !list.files.iter().any(|f| f == name) {
                list.files.push(name.into());
            }
        }
        files::write_whole(&paths.install.join(plan::LIST_NAME), list.write().as_bytes())?;
    }
    if registered_version(sys)?.is_some() {
        sys.set_string(plan::UNINSTALL_KEY, "DisplayVersion", version)?;
        sys.set_dword(plan::UNINSTALL_KEY, "EstimatedSize", u32::try_from(program.len() / 1024).unwrap_or(u32::MAX))?;
    }
    Ok(())
}

/// Copia el programa y sus licencias: todo preparado al lado y despues renombrado, el programa al final.
fn copy(paths: &Paths, source: &Path, existed: bool, placed: &mut Vec<String>) -> io::Result<()> {
    let program = files::read_small(source, MAX_EXE).ok_or_else(|| io::Error::other("the program could not be read"))?;
    let mut contents = licences(&program, source);
    contents.push((EXE_NAME, program));
    fs::create_dir_all(&paths.install)?;
    files::expect(&paths.install, Kind::Folder)?;
    let mut staged: Vec<(PathBuf, PathBuf, &str)> = Vec::new();
    let result = contents
        .iter()
        .try_for_each(|(name, data)| {
            let target = paths.install.join(name);
            staged.push((files::stage(&target, data)?, target, name));
            io::Result::Ok(())
        })
        .and_then(|()| {
            staged.iter().try_for_each(|(new, target, name)| {
                fs::rename(new, target)?;
                if !placed.iter().any(|p| p == name) {
                    placed.push((*name).to_string());
                }
                Ok(())
            })
        });
    if result.is_err() {
        for (new, target, _) in &staged {
            let _ = fs::remove_file(new);
            if !existed {
                let _ = fs::remove_file(target);
            }
        }
        if !existed {
            // Solo si queda vacia.
            let _ = fs::remove_dir(&paths.install);
        }
    }
    result
}

/// `LICENSE` y los avisos: los pegados al final del programa o, si no, los que haya junto a el, solo si estan
/// los dos (un `LICENSE` suelto entre las descargas puede ser de cualquiera). Son datos que se copian; nada
/// de la carpeta de origen se carga ni se ejecuta.
fn licences(program: &[u8], source: &Path) -> Vec<(&'static str, Vec<u8>)> {
    let names = [plan::FILES[1], plan::FILES[2]];
    if let Some((license, notices)) = appended(program) {
        return vec![(names[0], license.to_vec()), (names[1], notices.to_vec())];
    }
    let folder = source.parent().unwrap_or(Path::new("."));
    let found: Vec<_> = names.into_iter().filter_map(|n| Some((n, files::read_small(&folder.join(n), MAX_TEXT)?))).collect();
    if found.len() == names.len() { found } else { Vec::new() }
}

pub(crate) fn appended(program: &[u8]) -> Option<(&[u8], &[u8])> {
    let rest = program.strip_suffix(TEXTS_MARK)?;
    let (rest, lengths) = rest.split_at_checked(rest.len().checked_sub(8)?)?;
    let length = |at: usize| Some(u32::from_le_bytes(lengths[at..at + 4].try_into().ok()?) as usize).filter(|&n| n as u64 <= MAX_TEXT);
    let (first, second) = (length(0)?, length(4)?);
    let texts = &rest[rest.len().checked_sub(first + second)?..];
    Some(texts.split_at(first))
}

/// La lista, los accesos y el registro. La lista primero: con ella se puede deshacer lo demas.
fn register(sys: &mut dyn System, paths: &Paths, list: &List, values: &[Value]) -> io::Result<()> {
    files::write_whole(&paths.install.join(plan::LIST_NAME), list.write().as_bytes())?;
    let exe = paths.exe();
    let desktop = list.desktop.then_some(&paths.desktop);
    for folder in [Some(&paths.start_menu), desktop].into_iter().flatten() {
        fs::create_dir_all(folder)?;
        let link = folder.join(LINK_NAME);
        files::expect(&link, Kind::File)?;
        sys.create_shortcut(&link, &exe, s::SETUP_APP_NOTE)?;
    }
    for v in values {
        match &v.data {
            Data::Text(text) => sys.set_string(&v.key, &v.name, text)?,
            Data::Number(n) => sys.set_dword(&v.key, &v.name, *n)?,
        }
    }
    Ok(())
}

/// Quita los restos de desinstalaciones anteriores; el que siga en marcha se queda.
fn sweep(temp: &Path) {
    let Ok(entries) = fs::read_dir(temp) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let ours = name.to_str().is_some_and(|n| n.starts_with(ASIDE) && n.ends_with(".tmp"));
        if ours && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}
