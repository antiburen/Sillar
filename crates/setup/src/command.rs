//! La linea de ordenes del instalador.

use sillar_strings::Lang;
use std::path::Path;

/// Como empieza el nombre de la copia del programa que se publica como instalador.
const SETUP_NAME: &str = "sillar-setup";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Action {
    #[default]
    Install,
    Uninstall,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub action: Action,
    /// Sin preguntas ni avisos: lo dicen las demas opciones y el codigo de salida.
    pub silent: bool,
    pub desktop_shortcut: bool,
    pub delete_profile: bool,
    pub allow_downgrade: bool,
    /// Idioma por encima del de Windows.
    pub lang: Option<Lang>,
}

/// Si `args` piden instalar o desinstalar: el primero es `--install` o `--uninstall`, o el ejecutable
/// `exe` se llama como el instalador y no hay mas que sus opciones. `None`: es un arranque del navegador.
/// Solo se mira el primero para que nada que venga despues (una direccion que pase Windows) pueda pedirlo.
pub fn parse(args: &[String], exe: &Path) -> Option<Result<Options, String>> {
    let mut o = Options::default();
    let rest = match args.first().map(String::as_str) {
        Some("--install") => &args[1..],
        Some("--uninstall") => {
            o.action = Action::Uninstall;
            &args[1..]
        }
        first => {
            let name = exe.file_name()?.to_string_lossy().to_ascii_lowercase();
            if !name.starts_with(SETUP_NAME) || !first.is_none_or(|a| apply(&mut o, a)) {
                return None;
            }
            args
        }
    };
    match rest.iter().find(|a| !apply(&mut o, a)) {
        Some(a) => Some(Err(format!("sillar: unknown setup argument: {a}"))),
        None => Some(Ok(o)),
    }
}

/// Aplica una opcion; `false` si no es de esta accion.
fn apply(o: &mut Options, arg: &str) -> bool {
    let installing = o.action == Action::Install;
    match arg {
        "--silent" => o.silent = true,
        "--desktop-shortcut" if installing => o.desktop_shortcut = true,
        "--allow-downgrade" if installing => o.allow_downgrade = true,
        "--delete-profile" if !installing => o.delete_profile = true,
        _ => match arg.strip_prefix("--lang=").and_then(Lang::parse) {
            Some(l) => o.lang = Some(l),
            None => return false,
        },
    }
    true
}
