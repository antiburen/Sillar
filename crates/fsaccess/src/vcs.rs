//! Lo de los repositorios de codigo que hace ejecutar ordenes no se escribe: la regla de Chrome
//! para `.git`, `.hg` y `.jj`.

/// Los archivos directamente bajo `.git` que un cliente web de git reescribe: indices,
/// referencias y mensajes, que no configuran nada.
const GIT_FILES: [&str; 18] = [
    "index",
    "index.lock",
    "packed-refs",
    "packed-refs.lock",
    "packed-refs.new",
    "shallow",
    "shallow.lock",
    "head",
    "head.lock",
    "orig_head",
    "orig_head.lock",
    "fetch_head",
    "merge_head",
    "cherry_pick_head",
    "revert_head",
    "merge_msg",
    "merge_mode",
    "commit_editmsg",
];

/// Si no se escribe en la ruta de nombres `names` (en minusculas), que es de carpeta o de archivo
/// segun `directory`.
pub(crate) fn protected(names: &[String], directory: bool) -> bool {
    if names.iter().any(|n| n == ".hg" || n == ".jj") {
        return true;
    }
    let Some(at) = names.iter().position(|n| n == ".git") else { return false };
    let below = &names[at + 1..];
    let Some(first) = below.first() else { return true };
    if below.iter().any(|n| n == ".git") {
        return true;
    }
    match first.as_str() {
        "objects" | "refs" | "reftable" | "logs" => match below.get(1) {
            None => !directory,
            Some(second) => first == "objects" && second == "info",
        },
        name => below.len() > 1 || directory || !GIT_FILES.contains(&name),
    }
}
