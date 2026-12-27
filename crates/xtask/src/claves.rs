//! `cargo x clave`: las claves de firma de las actualizaciones. La privada se guarda cifrada con
//! una frase (PBKDF2-HMAC-SHA-512 y AES-256-GCM) y siempre fuera del repositorio. La frase solo se
//! teclea: nunca llega por argumento, variable de entorno ni archivo.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use sillar_crypto::{eddsa, fachada, wipe};
use sillar_update::{Authorization, Root};

/// Primera linea de un archivo de clave.
const CABECERA: &str = "sillar-clave 1";
/// Iteraciones de PBKDF2 de una clave nueva: del orden de un segundo.
const ITERACIONES: u64 = 1_000_000;
/// Un archivo que pida mas no se intenta: se colgaria.
const MAX_ITERACIONES: u64 = 10_000_000;
/// Caracteres de una frase nueva, como poco.
const MIN_FRASE: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tipo {
    RaizA,
    RaizB,
    Publicacion,
}

impl Tipo {
    const TODOS: [Tipo; 3] = [Tipo::RaizA, Tipo::RaizB, Tipo::Publicacion];

    pub fn nombre(self) -> &'static str {
        match self {
            Tipo::RaizA => "raiz-a",
            Tipo::RaizB => "raiz-b",
            Tipo::Publicacion => "publicacion",
        }
    }

    fn leer(t: &str) -> Result<Tipo, String> {
        Self::TODOS.into_iter().find(|x| x.nombre() == t).ok_or_else(|| format!("tipo de clave desconocido: {t} (raiz-a, raiz-b o publicacion)"))
    }

    pub fn raiz(self) -> Option<Root> {
        match self {
            Tipo::RaizA => Some(Root::A),
            Tipo::RaizB => Some(Root::B),
            Tipo::Publicacion => None,
        }
    }
}

/// Una frase tecleada. Se borra al soltarse.
pub struct Frase(pub Vec<u8>);

impl Drop for Frase {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Con quien se habla: la terminal, o un guion en las pruebas.
pub trait Consola {
    /// Una linea tecleada sin eco.
    fn frase(&mut self, pregunta: &str) -> Result<Frase, String>;
    fn respuesta(&mut self, pregunta: &str) -> Result<String, String>;
    fn decir(&mut self, texto: &str);
    /// Si lo que se dice acaba en una pantalla y no en un archivo o una tuberia.
    fn a_la_vista(&self) -> bool;
}

pub struct Terminal;

impl Consola for Terminal {
    fn frase(&mut self, pregunta: &str) -> Result<Frase, String> {
        eprint!("{pregunta}: ");
        let _ = std::io::stderr().flush();
        let r = sillar_sys::terminal::read_secret();
        // El Intro tampoco se ha visto.
        eprintln!();
        let tecleado = r.map_err(|e| format!("no se puede leer la frase sin eco ({e}); hay que lanzarlo desde PowerShell, cmd o Windows Terminal"))?;
        Ok(Frase(tecleado.as_bytes().to_vec()))
    }

    fn respuesta(&mut self, pregunta: &str) -> Result<String, String> {
        eprint!("{pregunta}: ");
        let _ = std::io::stderr().flush();
        let mut l = String::new();
        std::io::stdin().read_line(&mut l).map_err(|e| format!("entrada estandar: {e}"))?;
        Ok(l.trim().to_string())
    }

    fn decir(&mut self, texto: &str) {
        println!("{texto}");
    }

    fn a_la_vista(&self) -> bool {
        std::io::stdout().is_terminal()
    }
}

/// Los argumentos de una orden: sueltos, opciones con valor y banderas. Lo desconocido es un error.
pub struct Argumentos {
    pub sueltos: Vec<String>,
    opciones: Vec<(String, String)>,
    banderas: Vec<String>,
}

impl Argumentos {
    pub fn leer(args: &[String], con_valor: &[&str], banderas: &[&str]) -> Result<Argumentos, String> {
        let mut r = Argumentos { sueltos: Vec::new(), opciones: Vec::new(), banderas: Vec::new() };
        let mut resto = args.iter();
        while let Some(a) = resto.next() {
            if con_valor.contains(&a.as_str()) {
                let v = resto.next().ok_or_else(|| format!("{a} necesita un valor"))?;
                if r.opcion(a).is_some() {
                    return Err(format!("{a} esta repetida"));
                }
                r.opciones.push((a.clone(), v.clone()));
            } else if banderas.contains(&a.as_str()) {
                r.banderas.push(a.clone());
            } else if a.starts_with("--") {
                return Err(format!("opcion desconocida: {a}"));
            } else {
                r.sueltos.push(a.clone());
            }
        }
        Ok(r)
    }

    pub fn opcion(&self, nombre: &str) -> Option<&str> {
        self.opciones.iter().find(|(n, _)| n == nombre).map(|(_, v)| v.as_str())
    }

    pub fn exige(&self, nombre: &str) -> Result<&str, String> {
        self.opcion(nombre).ok_or_else(|| format!("falta {nombre}"))
    }

    pub fn bandera(&self, nombre: &str) -> bool {
        self.banderas.iter().any(|b| b == nombre)
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn de_hex<const N: usize>(t: &str) -> Option<[u8; N]> {
    let t = t.as_bytes();
    if t.len() != 2 * N {
        return None;
    }
    let mut r = [0; N];
    for (r, par) in r.iter_mut().zip(t.as_chunks::<2>().0) {
        let cifra = |c: u8| char::from(c).to_digit(16);
        *r = u8::try_from(cifra(par[0])? * 16 + cifra(par[1])?).ok()?;
    }
    Some(r)
}

/// Una clave abierta. La semilla se borra al soltarse.
pub struct Clave {
    pub tipo: Tipo,
    pub semilla: [u8; 32],
}

impl Drop for Clave {
    fn drop(&mut self) {
        wipe(&mut self.semilla);
    }
}

fn cifra(frase: &[u8], sal: &[u8], iteraciones: u64) -> Result<fachada::GcmKey, String> {
    let mut k = [0u8; 32];
    let r = fachada::pbkdf2_sha512(frase, sal, iteraciones, &mut k).and_then(|()| fachada::GcmKey::new(&k));
    wipe(&mut k);
    r.map_err(|e| format!("cifrado: {e:?}"))
}

/// El texto del archivo de una clave. Todo lo de delante de `cifrada` va autenticado.
pub fn sellar(tipo: Tipo, semilla: &[u8; 32], frase: &[u8], iteraciones: u64) -> Result<String, String> {
    let fallo = |e| format!("cifrado: {e:?}");
    let publica = eddsa::public_key(semilla).map_err(fallo)?;
    let (mut sal, mut nonce) = ([0u8; 16], [0u8; 12]);
    fachada::random(&mut sal).map_err(fallo)?;
    fachada::random(&mut nonce).map_err(fallo)?;
    let mut texto =
        format!("{CABECERA}\ntipo {}\npublica {}\nkdf pbkdf2-sha512 {iteraciones}\nsal {}\nnonce {}\n", tipo.nombre(), hex(&publica), hex(&sal), hex(&nonce));
    let (cifrado, etiqueta) = cifra(frase, &sal, iteraciones)?.encrypt(&nonce, texto.as_bytes(), semilla).map_err(fallo)?;
    texto.push_str(&format!("cifrada {}{}\n", hex(&cifrado), hex(&etiqueta)));
    Ok(texto)
}

/// Abre el texto de un archivo de clave.
pub fn abrir(texto: &str, frase: &[u8]) -> Result<Clave, String> {
    let mal = "el archivo de clave no tiene el formato esperado";
    let corte = texto.find("\ncifrada ").ok_or(mal)? + 1;
    let (delante, cifrada) = texto.split_at(corte);
    let lineas: Vec<&str> = delante.lines().collect();
    let campo = |i: usize, nombre: &str| lineas.get(i).and_then(|l| l.strip_prefix(nombre)).and_then(|l| l.strip_prefix(' ')).ok_or(mal);
    if lineas.len() != 6 || lineas[0] != CABECERA {
        return Err(mal.into());
    }
    let tipo = Tipo::leer(campo(1, "tipo")?)?;
    let publica: [u8; 32] = de_hex(campo(2, "publica")?).ok_or(mal)?;
    let iteraciones: u64 = campo(3, "kdf pbkdf2-sha512")?.parse().ok().filter(|n| (1..=MAX_ITERACIONES).contains(n)).ok_or(mal)?;
    let sal: [u8; 16] = de_hex(campo(4, "sal")?).ok_or(mal)?;
    let nonce: [u8; 12] = de_hex(campo(5, "nonce")?).ok_or(mal)?;
    let todo: [u8; 48] = cifrada.strip_prefix("cifrada ").and_then(|c| c.strip_suffix('\n')).and_then(de_hex).ok_or(mal)?;
    let etiqueta: [u8; 16] = std::array::from_fn(|i| todo[32 + i]);
    let mut claro = cifra(frase, &sal, iteraciones)?
        .decrypt(&nonce, delante.as_bytes(), &todo[..32], &etiqueta)
        .map_err(|_| "la frase no es, o el archivo de clave se ha alterado")?;
    let semilla = <[u8; 32]>::try_from(claro.as_slice());
    wipe(&mut claro);
    let clave = Clave { tipo, semilla: semilla.map_err(|_| mal)? };
    if eddsa::public_key(&clave.semilla).ok() != Some(publica) {
        return Err(mal.into());
    }
    Ok(clave)
}

/// Lee el archivo de una clave y pide su frase.
pub fn desbloquear(ruta: &str, c: &mut dyn Consola) -> Result<Clave, String> {
    let texto = std::fs::read_to_string(ruta).map_err(|e| format!("{ruta}: {e}"))?;
    let frase = c.frase(&format!("Frase de {ruta}"))?;
    abrir(&texto, &frase.0)
}

/// Escribe un archivo que no existia.
pub fn crear(ruta: &Path, texto: &[u8]) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(ruta).map_err(|e| format!("{}: {e}", ruta.display()))?;
    f.write_all(texto).and_then(|()| f.sync_all()).map_err(|e| format!("{}: {e}", ruta.display()))
}

/// La carpeta de las claves, que no puede estar dentro del repositorio.
fn carpeta_fuera(raiz: &Path, ruta: &str) -> Result<PathBuf, String> {
    let carpeta = Path::new(ruta).canonicalize().map_err(|e| format!("la carpeta {ruta} tiene que existir: {e}"))?;
    let raiz = raiz.canonicalize().map_err(|e| format!("raiz del repositorio: {e}"))?;
    if carpeta.starts_with(&raiz) {
        return Err("las claves no se guardan dentro del repositorio".into());
    }
    Ok(carpeta)
}

pub fn ejecutar(raiz: &Path, args: &[String], c: &mut dyn Consola) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("nueva") => nueva(raiz, &args[1..], c, ITERACIONES),
        Some("autorizar") => autorizar(&args[1..], c),
        _ => Err("cargo x clave nueva|autorizar (ver `cargo x ayuda`)".into()),
    }
}

fn nueva(raiz: &Path, args: &[String], c: &mut dyn Consola, iteraciones: u64) -> Result<(), String> {
    let a = Argumentos::leer(args, &[], &[])?;
    let [tipo, carpeta] = a.sueltos.as_slice() else { return Err("cargo x clave nueva raiz-a|raiz-b|publicacion <carpeta>".into()) };
    let tipo = Tipo::leer(tipo)?;
    let carpeta = carpeta_fuera(raiz, carpeta)?;
    let privada = carpeta.join(format!("{}.clave", tipo.nombre()));
    let publica = carpeta.join(format!("{}.publica", tipo.nombre()));
    if let Some(ya) = [&privada, &publica].into_iter().find(|p| p.exists()) {
        return Err(format!("{} ya existe: no se pisa una clave", ya.display()));
    }
    // La copia en papel de una raiz se ensena una vez, y no puede quedar en un registro.
    if tipo.raiz().is_some() && !c.a_la_vista() {
        return Err("una raiz se crea con la salida en la pantalla: ensena su semilla para copiarla en papel".into());
    }
    let frase = c.frase("Frase nueva")?;
    if String::from_utf8_lossy(&frase.0).chars().count() < MIN_FRASE {
        return Err(format!("la frase necesita al menos {MIN_FRASE} caracteres"));
    }
    if c.frase("Repite la frase")?.0 != frase.0 {
        return Err("las frases no coinciden".into());
    }
    let mut semilla = [0u8; 32];
    fachada::random(&mut semilla).map_err(|e| format!("azar: {e:?}"))?;
    let r = guardar(tipo, &semilla, &frase.0, iteraciones, &privada, &publica, c);
    wipe(&mut semilla);
    r
}

fn guardar(tipo: Tipo, semilla: &[u8; 32], frase: &[u8], iteraciones: u64, privada: &Path, publica: &Path, c: &mut dyn Consola) -> Result<(), String> {
    let clave = eddsa::public_key(semilla).map_err(|e| format!("cifrado: {e:?}"))?;
    crear(privada, sellar(tipo, semilla, frase, iteraciones)?.as_bytes())?;
    crear(publica, format!("{}\n", hex(&clave)).as_bytes())?;
    c.decir(&format!("Privada cifrada: {}\nPublica: {}", privada.display(), publica.display()));
    c.decir(&format!("Clave publica: {}", hex(&clave)));
    if tipo.raiz().is_some() {
        let grupos: Vec<String> = hex(semilla).as_bytes().chunks(4).map(|g| String::from_utf8_lossy(g).into_owned()).collect();
        c.decir(&format!("Copia en papel (es la clave privada, sin cifrar; no la guardes en el equipo):\n  {}", grupos.join(" ")));
    }
    Ok(())
}

/// La publica escrita tal cual o el archivo `.publica` que la tiene.
pub fn publica_de(t: &str) -> Result<[u8; 32], String> {
    if let Some(k) = de_hex(t) {
        return Ok(k);
    }
    let texto = std::fs::read_to_string(t).map_err(|e| format!("{t}: {e}"))?;
    de_hex(texto.trim()).ok_or_else(|| format!("{t} no es una clave publica (64 cifras hexadecimales)"))
}

fn autorizar(args: &[String], c: &mut dyn Consola) -> Result<(), String> {
    let a = Argumentos::leer(args, &["--raiz", "--publica", "--epoca", "--salida"], &[])?;
    if !a.sueltos.is_empty() {
        return Err(format!("sobra: {}", a.sueltos.join(" ")));
    }
    let publica = publica_de(a.exige("--publica")?)?;
    let epoca: u32 = a.exige("--epoca")?.parse().ok().filter(|&n| n > 0).ok_or("--epoca es un numero desde 1")?;
    let salida = Path::new(a.exige("--salida")?);
    let ruta = a.exige("--raiz")?;
    c.decir(&format!("Se autoriza a publicar la clave {} con la epoca {epoca}.", hex(&publica)));
    let raiz = desbloquear(ruta, c)?;
    let cual = raiz.tipo.raiz().ok_or_else(|| format!("{ruta} no es una raiz"))?;
    let linea = Authorization::sign(cual, &raiz.semilla, epoca, publica).map_err(|e| e.to_string())?.line();
    crear(salida, format!("{linea}\n").as_bytes())?;
    c.decir(&format!("Autorizacion de la raiz {}: {}", cual.name(), salida.display()));
    Ok(())
}

#[cfg(test)]
pub mod pruebas {
    use super::*;
    use std::collections::VecDeque;

    /// Contesta lo que diga el guion y apunta todo lo que se le dice y se le pregunta.
    pub struct Guion {
        pub frases: VecDeque<String>,
        pub respuestas: VecDeque<String>,
        pub dicho: String,
        pub a_la_vista: bool,
    }

    impl Guion {
        pub fn new(frases: &[&str], respuestas: &[&str]) -> Guion {
            let de = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
            Guion { frases: de(frases), respuestas: de(respuestas), dicho: String::new(), a_la_vista: false }
        }
    }

    impl Consola for Guion {
        fn frase(&mut self, pregunta: &str) -> Result<Frase, String> {
            self.decir(pregunta);
            Ok(Frase(self.frases.pop_front().ok_or("no quedan frases")?.into_bytes()))
        }
        fn respuesta(&mut self, pregunta: &str) -> Result<String, String> {
            self.decir(pregunta);
            self.respuestas.pop_front().ok_or_else(|| "no quedan respuestas".into())
        }
        fn decir(&mut self, texto: &str) {
            self.dicho.push_str(texto);
            self.dicho.push('\n');
        }
        fn a_la_vista(&self) -> bool {
            self.a_la_vista
        }
    }

    /// Una carpeta temporal fuera del repositorio que se borra al soltarse.
    pub struct Carpeta(pub PathBuf);

    impl Carpeta {
        pub fn new(nombre: &str) -> Carpeta {
            let d = std::env::temp_dir().join(format!("sillar-claves-{nombre}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Carpeta(d)
        }

        pub fn ruta(&self, nombre: &str) -> String {
            self.0.join(nombre).to_string_lossy().into_owned()
        }
    }

    impl Drop for Carpeta {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Pocas, para que las pruebas no tarden.
    pub const POCAS: u64 = 1000;
    pub const FRASE: &str = "una frase de prueba larga";

    /// Crea una clave con [`FRASE`].
    pub fn nueva_de_prueba(d: &Carpeta, tipo: &str) -> Guion {
        let mut g = Guion::new(&[FRASE, FRASE], &[]);
        g.a_la_vista = tipo != "publicacion";
        nueva(&crate::proceso::raiz(), &[tipo.to_string(), d.0.to_string_lossy().into_owned()], &mut g, POCAS).unwrap();
        g
    }

    fn semilla_de(d: &Carpeta, tipo: &str) -> [u8; 32] {
        abrir(&std::fs::read_to_string(d.ruta(&format!("{tipo}.clave"))).unwrap(), FRASE.as_bytes()).unwrap().semilla
    }

    #[test]
    fn la_privada_queda_cifrada_y_no_sale_por_la_pantalla() {
        let d = Carpeta::new("publicacion");
        let g = nueva_de_prueba(&d, "publicacion");
        let semilla = hex(&semilla_de(&d, "publicacion"));
        let archivo = std::fs::read_to_string(d.ruta("publicacion.clave")).unwrap();
        let publica = std::fs::read_to_string(d.ruta("publicacion.publica")).unwrap();
        for texto in [&g.dicho, &archivo, &publica] {
            assert!(!texto.replace(' ', "").contains(&semilla), "{texto}");
            assert!(!texto.contains(FRASE), "{texto}");
        }
        assert_eq!(publica.trim(), hex(&eddsa::public_key(&semilla_de(&d, "publicacion")).unwrap()));
    }

    #[test]
    fn una_raiz_ensena_su_copia_en_papel_solo_en_pantalla() {
        let d = Carpeta::new("raiz");
        let args = ["raiz-a".to_string(), d.0.to_string_lossy().into_owned()];
        let mut tuberia = Guion::new(&[FRASE, FRASE], &[]);
        assert!(nueva(&crate::proceso::raiz(), &args, &mut tuberia, POCAS).is_err());
        assert!(!Path::new(&d.ruta("raiz-a.clave")).exists());
        let g = nueva_de_prueba(&d, "raiz-a");
        let papel = g.dicho.lines().last().unwrap().replace(' ', "");
        assert_eq!(papel, hex(&semilla_de(&d, "raiz-a")));
        // No se pisa.
        let mut otra = Guion::new(&[FRASE, FRASE], &[]);
        otra.a_la_vista = true;
        assert!(nueva(&crate::proceso::raiz(), &args, &mut otra, POCAS).unwrap_err().contains("ya existe"));
    }

    #[test]
    fn la_frase_mala_y_el_archivo_alterado_no_abren() {
        let texto = sellar(Tipo::Publicacion, &[5; 32], FRASE.as_bytes(), POCAS).unwrap();
        assert_eq!(abrir(&texto, FRASE.as_bytes()).unwrap().semilla, [5; 32]);
        assert!(abrir(&texto, b"una frase de prueba largo").err().unwrap().contains("frase"));
        assert!(abrir(&texto, b"").is_err());
        // Un caracter cambiado en cualquier sitio, el tipo incluido.
        for i in 0..texto.len() {
            let mut b = texto.clone().into_bytes();
            b[i] = if b[i] == b'1' { b'2' } else { b'1' };
            assert!(abrir(&String::from_utf8(b).unwrap(), FRASE.as_bytes()).is_err(), "byte {i}");
        }
        assert!(abrir(&texto.replace("publicacion", "raiz-a"), FRASE.as_bytes()).is_err());
        assert!(abrir(&texto.replace(" 1000\n", " 10000001\n"), FRASE.as_bytes()).is_err());
        assert!(abrir(&format!("{texto}x"), FRASE.as_bytes()).is_err());
        assert!(abrir("", FRASE.as_bytes()).is_err());
    }

    #[test]
    fn ni_dentro_del_repositorio_ni_con_una_frase_corta_o_distinta() {
        let raiz = crate::proceso::raiz();
        let dentro = raiz.join("crates").to_string_lossy().into_owned();
        let mut g = Guion::new(&[FRASE, FRASE], &[]);
        assert!(nueva(&raiz, &["publicacion".into(), dentro], &mut g, POCAS).unwrap_err().contains("repositorio"));
        let d = Carpeta::new("frases");
        let args = ["publicacion".to_string(), d.0.to_string_lossy().into_owned()];
        for frases in [["corta", "corta"], [FRASE, "otra frase distinta"]] {
            assert!(nueva(&raiz, &args, &mut Guion::new(&frases, &[]), POCAS).is_err());
        }
        assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 0);
    }

    #[test]
    fn autorizar_firma_con_la_raiz_y_solo_con_ella() {
        let d = Carpeta::new("autorizar");
        nueva_de_prueba(&d, "raiz-b");
        nueva_de_prueba(&d, "publicacion");
        let args = |raiz: &str, salida: &str| -> Vec<String> {
            ["--raiz", &d.ruta(raiz), "--publica", &d.ruta("publicacion.publica"), "--epoca", "2", "--salida", &d.ruta(salida)].map(String::from).to_vec()
        };
        let mut g = Guion::new(&[FRASE], &[]);
        autorizar(&args("raiz-b.clave", "epoca-2.txt"), &mut g).unwrap();
        let linea = std::fs::read_to_string(d.ruta("epoca-2.txt")).unwrap();
        let auth = Authorization::parse_line(linea.trim_end()).unwrap();
        assert_eq!((auth.root, auth.epoch), (Root::B, 2));
        assert_eq!(auth.key, publica_de(&d.ruta("publicacion.publica")).unwrap());
        assert!(auth.signed_by(&publica_de(&d.ruta("raiz-b.publica")).unwrap()));
        assert!(!g.dicho.replace(' ', "").contains(&hex(&semilla_de(&d, "raiz-b"))));
        assert!(autorizar(&args("publicacion.clave", "otra.txt"), &mut Guion::new(&[FRASE], &[])).unwrap_err().contains("no es una raiz"));
        assert!(autorizar(&args("raiz-b.clave", "mala.txt"), &mut Guion::new(&["otra frase"], &[])).is_err());
        assert!(!Path::new(&d.ruta("mala.txt")).exists());
    }
}
