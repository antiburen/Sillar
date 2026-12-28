//! La marca y el sello de una **compilacion de ensayo** de las actualizaciones.
//!
//! Una compilacion normal no lleva nada de esto: solo lo enlazan `sillar-setup`, `sillar-updater` y
//! `sillar-upgrade` con la funcion `ensayo`. La de ensayo no hace nada sin sello. El sello va pegado al
//! ejecutable y dice que version es, en que raices de usar y tirar confia, el puerto de 127.0.0.1 y la
//! carpeta en la que vive: de ahi no sale ni para instalar ni para descargar.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Lo que llevan dentro todas las compilaciones de ensayo, y ningun programa que se publique:
/// `release.yml`, `package-release.ps1` y `cargo x comprobar` la buscan en el ejecutable.
pub const MARK: &str = "SILLAR-COMPILACION-DE-ENSAYO";
/// El archivo que ha de haber en la carpeta de un ensayo.
pub const ROOT_FILE: &str = "sillar-ensayo.raiz";
/// Como acaban las licencias que el instalador lleva pegadas (`sillar-setup`).
const TEXTS_MARK: &[u8] = b"SILLARL1";
const MAX_STAMP: usize = 4096;

/// En que falla a proposito una version del ensayo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fail {
    #[default]
    None,
    /// El ensayo previo a instalarla sale mal.
    Trial,
    /// El ensayo previo no acaba.
    Hang,
    /// Pasa el ensayo, pero muere al arrancar de verdad.
    Start,
}

impl Fail {
    const NAMES: [(Fail, &str); 4] = [(Fail::None, "nada"), (Fail::Trial, "ensayo"), (Fail::Hang, "colgada"), (Fail::Start, "arranque")];

    fn name(self) -> &'static str {
        Fail::NAMES.iter().find(|n| n.0 == self).map_or("nada", |n| n.1)
    }

    fn parse(text: &str) -> Option<Fail> {
        Fail::NAMES.iter().find(|n| n.1 == text).map(|n| n.0)
    }
}

/// Lo que dice el sello.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub version: String,
    /// Las publicas de las raices A y B.
    pub roots: [[u8; 32]; 2],
    /// El puerto de 127.0.0.1 donde esta el manifiesto.
    pub port: u16,
    /// La carpeta del ensayo: todo lo que se instala, se descarga y se apunta esta dentro.
    pub root: PathBuf,
    pub fail: Fail,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

impl Stamp {
    /// Lo que se pega detras del programa (delante de las licencias, si es el instalador).
    pub fn encode(&self) -> Vec<u8> {
        let text = format!(
            "version={}\nraiz-a={}\nraiz-b={}\npuerto={}\nfalla={}\ncarpeta={}\n",
            self.version,
            hex(&self.roots[0]),
            hex(&self.roots[1]),
            self.port,
            self.fail.name(),
            self.root.display()
        );
        let mut out = text.into_bytes();
        out.extend_from_slice(&(out.len() as u32).to_le_bytes());
        out.extend_from_slice(mark());
        out
    }

    /// El sello de un ejecutable entero; `None` si no lleva uno que se entienda.
    pub fn decode(program: &[u8]) -> Option<Stamp> {
        let rest = without_texts(program)?.strip_suffix(mark())?;
        let (rest, length) = rest.split_at_checked(rest.len().checked_sub(4)?)?;
        let length = u32::from_le_bytes(length.try_into().ok()?) as usize;
        if length > MAX_STAMP {
            return None;
        }
        let text = std::str::from_utf8(&rest[rest.len().checked_sub(length)?..]).ok()?;
        let mut lines = text.lines();
        let mut next = |key: &str| lines.next()?.strip_prefix(key)?.strip_prefix('=');
        let stamp = Stamp {
            version: next("version")?.to_string(),
            roots: [unhex(next("raiz-a")?)?, unhex(next("raiz-b")?)?],
            port: next("puerto")?.parse().ok()?,
            fail: Fail::parse(next("falla")?)?,
            root: PathBuf::from(next("carpeta")?),
        };
        Some(stamp)
    }

    pub fn install(&self) -> PathBuf {
        self.root.join("programas").join("Sillar")
    }

    pub fn start_menu(&self) -> PathBuf {
        self.root.join("inicio")
    }

    pub fn desktop(&self) -> PathBuf {
        self.root.join("escritorio")
    }

    pub fn temp(&self) -> PathBuf {
        self.root.join("temp")
    }

    pub fn profile(&self) -> PathBuf {
        self.root.join("perfil")
    }

    /// La carpeta `Actualizaciones`.
    pub fn updates(&self) -> PathBuf {
        self.root.join("local").join("Sillar").join("Actualizaciones")
    }

    /// El registro de mentira.
    pub fn registry(&self) -> PathBuf {
        self.root.join("registro.txt")
    }

    /// Donde cada arranque deja dicho quien es.
    pub fn journal(&self) -> PathBuf {
        self.root.join("arranques.log")
    }

    pub fn log(&self, line: &str) {
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(self.journal()) {
            let _ = file.write_all(format!("{line}\n").as_bytes());
        }
    }

    /// Si toca cortar en el paso `step`: lo dice el archivo `cortar`, que vale una vez.
    pub fn take_cut(&self, step: &str) -> bool {
        let file = self.root.join("cortar");
        fs::read_to_string(&file).is_ok_and(|t| t.trim() == step) && fs::remove_file(file).is_ok()
    }

    /// Si `exe` esta dentro de la carpeta y esta es de un ensayo.
    fn holds(&self, exe: &Path) -> bool {
        let real = |p: &Path| fs::canonicalize(p).ok();
        let inside = real(exe).zip(real(&self.root)).is_some_and(|(exe, root)| exe.starts_with(root));
        inside && self.root.join(ROOT_FILE).is_file()
    }
}

/// La marca como datos en el ejecutable, sin que el compilador la deshaga en comparaciones sueltas.
fn mark() -> &'static [u8] {
    std::hint::black_box(MARK).as_bytes()
}

/// El programa sin las licencias pegadas, si las lleva.
fn without_texts(program: &[u8]) -> Option<&[u8]> {
    let Some(rest) = program.strip_suffix(TEXTS_MARK) else { return Some(program) };
    let (rest, lengths) = rest.split_at_checked(rest.len().checked_sub(8)?)?;
    let length = |at: usize| Some(u32::from_le_bytes(lengths[at..at + 4].try_into().ok()?) as usize);
    Some(&rest[..rest.len().checked_sub(length(0)?.checked_add(length(4)?)?)?])
}

fn read() -> Option<Stamp> {
    let exe = std::env::current_exe().ok()?;
    let stamp = Stamp::decode(&fs::read(&exe).ok()?)?;
    stamp.holds(&exe).then_some(stamp)
}

/// El sello de este ejecutable. Sin sello, o fuera de su carpeta, una compilacion de ensayo no sigue.
pub fn stamp() -> &'static Stamp {
    static STAMP: OnceLock<Stamp> = OnceLock::new();
    STAMP.get_or_init(|| {
        read().unwrap_or_else(|| {
            eprintln!("sillar: {MARK}: sin sello o fuera de su carpeta");
            std::process::exit(2)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Stamp {
        Stamp { version: "0.2.0".into(), roots: [[7; 32], [9; 32]], port: 4567, root: PathBuf::from(r"C:\tmp\con espacios"), fail: Fail::Start }
    }

    #[test]
    fn el_sello_va_y_vuelve_con_y_sin_licencias() {
        let mut program = b"MZ programa".to_vec();
        assert_eq!(Stamp::decode(&program), None);
        program.extend(sample().encode());
        assert_eq!(Stamp::decode(&program), Some(sample()));
        program.extend_from_slice(b"licenciaavisos");
        program.extend_from_slice(&8u32.to_le_bytes());
        program.extend_from_slice(&6u32.to_le_bytes());
        program.extend_from_slice(TEXTS_MARK);
        assert_eq!(Stamp::decode(&program), Some(sample()));
    }

    #[test]
    fn lo_cortado_o_falso_no_es_un_sello() {
        let whole = sample().encode();
        for cut in [1, MARK.len(), MARK.len() + 2, whole.len() - 1] {
            assert_eq!(Stamp::decode(&whole[..whole.len() - cut]), None);
        }
        assert_eq!(Stamp::decode(&whole[5..]), None);
        let mut huge = u32::MAX.to_le_bytes().to_vec();
        huge.extend_from_slice(MARK.as_bytes());
        assert_eq!(Stamp::decode(&huge), None);
        let mut texts = vec![0xff; 8];
        texts.extend_from_slice(TEXTS_MARK);
        assert_eq!(Stamp::decode(&texts), None);
    }

    #[test]
    fn solo_vale_dentro_de_una_carpeta_de_ensayo() {
        let root = std::env::temp_dir().join(format!("sillar-sello-{}", std::process::id()));
        let exe = root.join("dentro.exe");
        fs::create_dir_all(&root).unwrap();
        fs::write(&exe, "x").unwrap();
        let stamp = Stamp { root: root.clone(), ..sample() };
        assert!(!stamp.holds(&exe), "sin el archivo de la carpeta");
        fs::write(root.join(ROOT_FILE), "").unwrap();
        assert!(stamp.holds(&exe));
        assert!(!stamp.holds(&std::env::current_exe().unwrap()), "fuera de ella");
        fs::write(root.join("cortar"), "tried\n").unwrap();
        assert!(!stamp.take_cut("copied") && stamp.take_cut("tried") && !stamp.take_cut("tried"));
        fs::remove_dir_all(&root).unwrap();
    }
}
