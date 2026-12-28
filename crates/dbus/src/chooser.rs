//! El portal `org.freedesktop.portal.FileChooser`: abrir, guardar y elegir carpeta. Lo que contesta es dato
//! ajeno: aqui solo se entregan las direcciones como llegan, contadas; quien las usa las valida.

use crate::conn::{BUS, Conn};
use crate::message::Message;
use crate::portal::{self, PATH, PORTAL, Pending};
use crate::wire::Value;
use std::io::{self, Read, Write};

const CHOOSER: &str = "org.freedesktop.portal.FileChooser";
/// Direcciones que se admiten de una vez.
pub const MAX_CHOSEN: usize = 4096;
/// La primera version que sabe elegir carpetas.
const FOLDERS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Open { multiple: bool },
    Folder,
    Save,
}

/// Lo que se pide. Las cadenas vacias y las listas vacias no se mandan.
#[derive(Debug, Clone, Copy)]
pub struct FileRequest<'a> {
    pub kind: FileKind,
    /// `wayland:<identificador>` de la ventana duena.
    pub parent: &'a str,
    pub title: &'a str,
    /// Nombre y patrones (`*.txt`) de cada filtro; el primero es el elegido.
    pub filters: &'a [(String, Vec<String>)],
    /// El nombre que se propone al guardar.
    pub name: &'a str,
    /// La carpeta en la que empezar, en bytes y sin NUL.
    pub folder: Option<&'a [u8]>,
}

/// Un dialogo pedido y sin contestar.
#[derive(Debug)]
pub struct FileChooser<S> {
    conn: Conn<S>,
    pending: Pending,
    multiple: bool,
}

fn unavailable(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("sin selector de archivos del escritorio: {why}"))
}

fn text(value: &str) -> Value {
    Value::Str(value.replace('\0', " "))
}

/// `a(us)` con el 0 de «patron», dentro de su nombre.
fn filter((name, patterns): &(String, Vec<String>)) -> Value {
    let pattern = |p: &String| Value::Struct(vec![Value::Uint32(0), text(p)]);
    Value::Struct(vec![text(name), Value::Array("(us)".into(), patterns.iter().map(pattern).collect())])
}

impl<S: Read + Write> FileChooser<S> {
    /// Pide el dialogo y vuelve en cuanto el portal lo acepta. Sin portal, `Unsupported`.
    pub fn ask(stream: S, uid: u32, ask: &FileRequest<'_>) -> io::Result<FileChooser<S>> {
        let mut conn = Conn::connect(stream, uid)?;
        portal::add_match(&mut conn, format!("type='signal',sender='{BUS}',interface='{BUS}',member='NameOwnerChanged',arg0='{PORTAL}'"))?;
        let owner = portal::owner(&mut conn).map_err(|e| unavailable(&e.to_string()))?;
        let property = [Value::Str(CHOOSER.into()), Value::Str("version".into())];
        let get = Message::call(PORTAL, PATH, "org.freedesktop.DBus.Properties", "Get", &property)?;
        let version = conn.call(&get, &owner).map_err(|e| unavailable(&e.to_string()))?.args()?;
        let Some(&Value::Uint32(version)) = version.first().map(Value::unwrapped) else { return Err(unavailable("no dice su version")) };
        if ask.kind == FileKind::Folder && version < FOLDERS {
            return Err(unavailable("es antiguo y no elige carpetas"));
        }
        let mut options = vec![("modal", Value::Bool(true))];
        let multiple = matches!(ask.kind, FileKind::Open { multiple: true });
        if multiple {
            options.push(("multiple", Value::Bool(true)));
        }
        if ask.kind == FileKind::Folder {
            options.push(("directory", Value::Bool(true)));
        }
        if let Some(first) = ask.filters.first() {
            options.push(("filters", Value::Array("(sa(us))".into(), ask.filters.iter().map(filter).collect())));
            options.push(("current_filter", filter(first)));
        }
        if !ask.name.is_empty() {
            options.push(("current_name", text(ask.name)));
        }
        if let Some(folder) = ask.folder.filter(|f| !f.contains(&0)) {
            // Una ruta va en bytes, con su NUL.
            let bytes = folder.iter().chain(&[0]).map(|&b| Value::Byte(b)).collect();
            options.push(("current_folder", Value::Array("y".into(), bytes)));
        }
        let member = if ask.kind == FileKind::Save { "SaveFile" } else { "OpenFile" };
        let args = vec![text(ask.parent), text(ask.title)];
        let pending = portal::request(&mut conn, &owner, (CHOOSER, member), args, options)?;
        Ok(FileChooser { conn, pending, multiple })
    }

    /// La conexion, para quitarle el plazo de lectura antes de [`Self::wait`].
    pub fn stream(&self) -> &S {
        self.conn.stream()
    }

    /// Espera a que el usuario elija: las direcciones elegidas, o ninguna si cancela o cierra el dialogo.
    pub fn wait(mut self) -> io::Result<Vec<String>> {
        let invalid = |why: &str| io::Error::new(io::ErrorKind::InvalidData, format!("el portal contesta {why}"));
        let (code, results) = portal::response(&mut self.conn, &self.pending)?;
        match code {
            0 => {}
            // 1 es cancelar; 2, cualquier otro final, como cerrar la ventana del dialogo.
            1 | 2 => return Ok(Vec::new()),
            _ => return Err(invalid("un codigo desconocido")),
        }
        let Some(Value::Array(_, entries)) = results else { return Err(invalid("sin resultados")) };
        let uris = entries.iter().find_map(|e| match e {
            Value::Entry(key, value) if key.as_str() == Some("uris") => Some(value.unwrapped()),
            _ => None,
        });
        let Some(Value::Array(_, uris)) = uris else { return Err(invalid("sin lo elegido")) };
        if uris.len() > MAX_CHOSEN {
            return Err(invalid("demasiados archivos"));
        }
        let chosen: Option<Vec<String>> = uris.iter().map(|u| u.as_str().map(str::to_owned)).collect();
        let mut chosen = chosen.filter(|c| !c.is_empty()).ok_or_else(|| invalid("una lista que no es de direcciones"))?;
        if !self.multiple {
            chosen.truncate(1);
        }
        Ok(chosen)
    }
}
