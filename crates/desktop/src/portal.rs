//! Los portales que piden algo: elegir archivos y no dejar que el equipo descanse. Cada peticion lleva su
//! conexion al bus y su hilo, y soltarla la cancela: quien pide desde el hilo de la interfaz no lo para. Lo que
//! contesta el portal es dato ajeno.

use crate::bus;
pub use sillar_dbus::FileKind;
use sillar_dbus::{FileChooser, FileRequest, Inhibitor};
use std::ffi::OsString;
use std::io;
use std::net::Shutdown;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Lo que puede tardar el portal en aceptar un dialogo, contando su arranque; despues se espera al usuario.
const ANSWER: Duration = Duration::from_secs(25);
/// Lo que puede tardar el bus en decir si hay portal: se le pregunta desde el hilo de la interfaz.
const REACH: Duration = Duration::from_secs(2);

/// Un dialogo de archivos.
#[derive(Debug, Clone)]
pub struct Ask {
    pub kind: FileKind,
    /// El identificador de la ventana duena en Wayland; vacio, ninguna.
    pub parent: String,
    pub title: String,
    /// Nombre y patrones separados por `;` de cada filtro.
    pub filters: Vec<(String, String)>,
    /// El nombre que se propone al guardar.
    pub name: String,
    /// La carpeta en la que empezar; si no lo es, el portal usa la que quiera.
    pub folder: Option<PathBuf>,
}

/// El patron sin distinguir mayusculas, como en los demas sistemas: el escritorio si las distingue.
fn glob(pattern: &str) -> String {
    if pattern == "*.*" {
        return "*".into();
    }
    let plain = !pattern.contains(['[', ']']);
    pattern.chars().fold(String::new(), |mut out, c| {
        match c.is_ascii_alphabetic() && plain {
            true => out.extend(['[', c.to_ascii_lowercase(), c.to_ascii_uppercase(), ']']),
            false => out.push(c),
        }
        out
    })
}

fn filters(wanted: &[(String, String)]) -> Vec<(String, Vec<String>)> {
    let patterns = |list: &str| list.split(';').map(str::trim).filter(|p| !p.is_empty()).map(glob).collect::<Vec<_>>();
    wanted.iter().map(|(name, list)| (name.clone(), patterns(list))).filter(|f| !f.1.is_empty()).collect()
}

/// Nombre de archivo sin separadores ni caracteres que otros sistemas no admiten.
fn clean_name(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()).collect()
}

/// La ruta de una direccion que da el portal: solo `file:` de este equipo, con ruta absoluta y sin trucos.
fn local(uri: &str) -> Option<PathBuf> {
    if uri.contains(['\r', '\n']) {
        return None;
    }
    let path = sillar_wayland::formats::paths(uri.as_bytes()).pop()?;
    Some(OsString::from_vec(path).into())
}

/// Todas o ninguna: una eleccion a medias no es lo que el usuario eligio.
fn paths(uris: Vec<String>) -> io::Result<Vec<PathBuf>> {
    let paths: Option<Vec<PathBuf>> = uris.iter().map(|u| local(u)).collect();
    paths.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "el portal da algo que no es un archivo de este equipo"))
}

fn converse(socket: UnixStream, uid: u32, ask: &Ask) -> io::Result<Vec<PathBuf>> {
    let folder = ask.folder.as_deref().filter(|f| f.is_absolute() && f.is_dir()).map(|f| f.as_os_str().as_bytes());
    let request = FileRequest {
        kind: ask.kind,
        parent: &if ask.parent.is_empty() { String::new() } else { format!("wayland:{}", ask.parent) },
        title: &ask.title,
        filters: &filters(&ask.filters),
        name: &clean_name(&ask.name),
        folder,
    };
    let chooser = FileChooser::ask(socket, uid, &request)?;
    // El usuario tarda lo que quiera.
    chooser.stream().set_read_timeout(None)?;
    paths(chooser.wait()?)
}

/// Un dialogo abierto. Al soltarlo se corta su conexion, con lo que el portal lo cierra.
#[derive(Debug)]
pub struct Chooser {
    socket: UnixStream,
    done: mpsc::Receiver<io::Result<Vec<PathBuf>>>,
    thread: Option<JoinHandle<()>>,
}

impl Chooser {
    /// Pide el dialogo sin esperar. `uid` es con quien identificarse y `wake` avisa de que hay respuesta.
    pub fn open(uid: u32, ask: Ask, wake: impl FnOnce() + Send + 'static) -> io::Result<Chooser> {
        let socket = bus::connect(ANSWER)?;
        let theirs = socket.try_clone()?;
        let (send, done) = mpsc::channel();
        let thread = std::thread::Builder::new().name("dialogo de archivos".into()).spawn(move || {
            let chosen = converse(theirs, uid, &ask);
            // Sin nadie esperando ya no importa.
            let _ = send.send(chosen);
            wake();
        })?;
        Ok(Chooser { socket, done, thread: Some(thread) })
    }

    /// Lo elegido (vacio si se cancela), si ya se sabe.
    pub fn answer(&self) -> Option<io::Result<Vec<PathBuf>>> {
        match self.done.try_recv() {
            Ok(chosen) => Some(chosen),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(io::Error::other("el dialogo se ha quedado sin respuesta"))),
        }
    }

    /// Espera a que el usuario conteste: para quien tiene su propio hilo.
    pub fn wait(self) -> io::Result<Vec<PathBuf>> {
        self.done.recv().unwrap_or_else(|_| Err(io::Error::other("el dialogo se ha quedado sin respuesta")))
    }
}

impl Drop for Chooser {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Una inhibicion pedida: dura lo que ella.
#[derive(Debug)]
pub struct Inhibition {
    socket: UnixStream,
    thread: Option<JoinHandle<Option<Inhibitor<UnixStream>>>>,
}

impl Inhibition {
    /// Pide que no se haga `flags` sin esperar al portal. Sin bus o sin portal, `Unsupported`; lo que el
    /// escritorio conteste despues (incluido negarse) solo sale por la salida de errores.
    pub fn new(uid: u32, flags: u32, reason: &str) -> io::Result<Inhibition> {
        let socket = bus::connect(REACH)?;
        let theirs = socket.try_clone()?;
        let conn = Inhibitor::reach(theirs, uid)?;
        // Desde aqui, sin plazo: soltar la peticion corta la espera.
        conn.stream().set_read_timeout(None)?;
        let reason = reason.to_string();
        let thread = std::thread::Builder::new().name("inhibir el reposo".into()).spawn(move || {
            let held = Inhibitor::on(conn, flags, &reason);
            // Soltada antes de que conteste, se acaba la conexion: eso no es un fallo.
            if let Err(e) = &held
                && e.kind() != io::ErrorKind::UnexpectedEof
            {
                eprintln!("el escritorio no inhibe el reposo: {e}");
            }
            held.ok()
        })?;
        Ok(Inhibition { socket, thread: Some(thread) })
    }
}

impl Drop for Inhibition {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn patterns_ignore_case_and_names_lose_what_cannot_be_in_one() {
        assert_eq!(glob("*.png"), "*.[pP][nN][gG]");
        assert_eq!(glob("*.MP4"), "*.[mM][pP]4");
        assert_eq!(glob("*.*"), "*");
        assert_eq!(glob("*.[ab]"), "*.[ab]");
        let wanted = [("Uno".to_string(), "*.a; *.b;;".to_string()), ("Nada".to_string(), " ; ".to_string())];
        assert_eq!(filters(&wanted), [("Uno".to_string(), vec!["*.[aA]".to_string(), "*.[bB]".to_string()])]);
        assert_eq!(clean_name("../a\\b:c*d?e\"f<g>h|i\n\u{f1}.txt"), "..abcdefghi\u{f1}.txt");
    }

    #[test]
    fn only_local_files_come_out_of_an_answer() {
        let path = |p: &[u8]| Some(PathBuf::from(std::ffi::OsStr::from_bytes(p)));
        assert_eq!(local("file:///tmp/a%20b"), path(b"/tmp/a b"));
        assert_eq!(local("file://localhost/x"), path(b"/x"));
        assert_eq!(local("file:///%FF"), path(b"/\xff"));
        for bad in [
            "file://otro/x",
            "http://a/x",
            "/x",
            "file:x",
            "file:",
            "",
            "file:///a%00",
            "file:///a%2Fb",
            "file:///a?b",
            "file:///a#b",
            "file:///a%2",
            "file:///a\nfile:///b",
            "#file:///a",
        ] {
            assert_eq!(local(bad), None, "{bad:?}");
        }
        assert_eq!(local(&format!("file:///{}", "a".repeat(5000))), None);
        let kind = |u: &[&str]| paths(u.iter().map(|s| s.to_string()).collect()).err().map(|e| e.kind());
        assert_eq!(kind(&["file:///a", "file://otro/b"]), Some(io::ErrorKind::InvalidData));
        assert_eq!(kind(&["file:///a", "file:///b"]), None);
    }

    #[test]
    fn only_a_folder_that_is_there_is_offered_to_start_in() {
        let offered = |folder: &str| {
            let (ours, mut theirs) = UnixStream::pair().unwrap();
            let portal = std::thread::spawn(move || {
                let mut bus = sillar_dbus::fake::Bus::default();
                bus.chosen = vec!["file:///tmp/x".into()];
                sillar_dbus::fake::serve(&mut theirs, &mut bus, "OpenFile").unwrap();
                format!("{:?}", bus.calls.last().unwrap().args().unwrap())
            });
            let ask = Ask {
                kind: FileKind::Folder,
                parent: String::new(),
                title: String::new(),
                filters: Vec::new(),
                name: String::new(),
                folder: Some(folder.into()),
            };
            assert_eq!(converse(ours, 0, &ask).unwrap(), [PathBuf::from("/tmp/x")]);
            portal.join().unwrap().contains("current_folder")
        };
        assert!(offered("/tmp"));
        // Ni una relativa (la del proceso existe), ni un archivo, ni lo que no esta.
        for folder in ["src", "/dev/null", "/no/existe"] {
            assert!(!offered(folder), "{folder}");
        }
    }
}
