//! Los formatos de un `.deb`, sin herramientas de fuera: el `ar` comun, el `tar` de GNU y el PNG de
//! los iconos. Nada sale del disco (dueno, permisos, fechas ni orden): de las mismas entradas salen
//! los mismos bytes en cualquier sistema.

use std::collections::BTreeMap;

use sillar_codec::{crc32, deflate};

const BLOQUE: usize = 512;
/// El mayor numero que cabe en las once cifras octales de un campo del `tar`.
const MAXIMO_OCTAL: u64 = 0o77_777_777_777;
/// El nombre que GNU da a la entrada que lleva un nombre o un destino largo.
const NOMBRE_LARGO: &str = "././@LongLink";

#[derive(Debug, PartialEq, Eq)]
pub enum Nodo {
    Carpeta,
    Archivo { datos: Vec<u8>, ejecutable: bool },
    Enlace(String),
}

/// El contenido de un `tar`, por ruta relativa. El orden es el de las rutas, y cada carpeta va
/// delante de lo que tiene dentro.
#[derive(Default, Debug)]
pub struct Arbol(pub BTreeMap<String, Nodo>);

impl Arbol {
    /// Pone `nodo` en `ruta` y las carpetas que falten por encima.
    pub fn poner(&mut self, ruta: &str, nodo: Nodo) -> Result<(), String> {
        if ruta.split('/').any(|p| p.is_empty() || p == "." || p == "..") || ruta.contains('\0') {
            return Err(format!("ruta no valida en el paquete: {ruta:?}"));
        }
        for (i, _) in ruta.match_indices('/') {
            if *self.0.entry(ruta[..i].to_string()).or_insert(Nodo::Carpeta) != Nodo::Carpeta {
                return Err(format!("{} no es una carpeta", &ruta[..i]));
            }
        }
        match self.0.insert(ruta.to_string(), nodo) {
            None => Ok(()),
            Some(_) => Err(format!("{ruta} esta dos veces en el paquete")),
        }
    }

    pub fn archivo(&mut self, ruta: &str, datos: Vec<u8>) -> Result<(), String> {
        self.poner(ruta, Nodo::Archivo { datos, ejecutable: false })
    }

    pub fn ejecutable(&mut self, ruta: &str, datos: Vec<u8>) -> Result<(), String> {
        self.poner(ruta, Nodo::Archivo { datos, ejecutable: true })
    }

    /// `Installed-Size`: KiB de cada archivo, redondeados hacia arriba, y uno por cada otra entrada
    /// (como lo cuenta `dpkg-gencontrol`).
    pub fn tamano_instalado(&self) -> u64 {
        self.0.values().map(|n| if let Nodo::Archivo { datos, .. } = n { (datos.len() as u64).div_ceil(1024) } else { 1 }).sum()
    }

    /// El `tar` de GNU, todo de `root:root` y con la fecha `fecha`. Las rutas empiezan por `./`.
    pub fn tar(&self, fecha: u64) -> Result<Vec<u8>, String> {
        if fecha > MAXIMO_OCTAL {
            return Err(format!("la fecha {fecha} no cabe en un tar"));
        }
        let mut out = Vec::new();
        entrada(&mut out, "./", b'5', 0o755, &[], "", fecha)?;
        for (ruta, nodo) in &self.0 {
            match nodo {
                Nodo::Carpeta => entrada(&mut out, &format!("./{ruta}/"), b'5', 0o755, &[], "", fecha)?,
                Nodo::Archivo { datos, ejecutable } => {
                    entrada(&mut out, &format!("./{ruta}"), b'0', if *ejecutable { 0o755 } else { 0o644 }, datos, "", fecha)?;
                }
                Nodo::Enlace(destino) => entrada(&mut out, &format!("./{ruta}"), b'2', 0o777, &[], destino, fecha)?,
            }
        }
        out.resize(out.len() + 2 * BLOQUE, 0);
        Ok(out)
    }
}

/// Una cabecera y sus datos, rellenos hasta el bloque. Un nombre o un destino de mas de 100 bytes
/// va antes en su propia entrada (`L` y `K`, la extension de GNU que `dpkg` lee).
fn entrada(out: &mut Vec<u8>, nombre: &str, tipo: u8, modo: u32, datos: &[u8], destino: &str, fecha: u64) -> Result<(), String> {
    for (largo, marca) in [(destino, b'K'), (nombre, b'L')] {
        if largo.len() > 100 {
            let mut con_fin = largo.as_bytes().to_vec();
            con_fin.push(0);
            entrada(out, NOMBRE_LARGO, marca, 0o644, &con_fin, "", 0)?;
        }
    }
    let tamano = datos.len() as u64;
    if tamano > MAXIMO_OCTAL {
        return Err(format!("{nombre}: {tamano} bytes no caben en un tar"));
    }
    let mut c = [0u8; BLOQUE];
    let mut campo = |desde: usize, ancho: usize, v: &[u8]| {
        let n = v.len().min(ancho);
        c[desde..desde + n].copy_from_slice(&v[..n]);
    };
    campo(0, 100, nombre.as_bytes());
    campo(100, 8, format!("{modo:07o}").as_bytes());
    campo(108, 8, b"0000000");
    campo(116, 8, b"0000000");
    campo(124, 12, format!("{tamano:011o}").as_bytes());
    campo(136, 12, format!("{fecha:011o}").as_bytes());
    // La suma se calcula con su propio campo en blanco.
    campo(148, 8, b"        ");
    campo(156, 1, &[tipo]);
    campo(157, 100, destino.as_bytes());
    campo(257, 8, b"ustar  \0");
    campo(265, 32, b"root");
    campo(297, 32, b"root");
    let suma: u32 = c.iter().map(|&b| u32::from(b)).sum();
    c[148..156].copy_from_slice(format!("{suma:06o}\0 ").as_bytes());
    out.extend_from_slice(&c);
    out.extend_from_slice(datos);
    out.resize(out.len().next_multiple_of(BLOQUE), 0);
    Ok(())
}

/// Un archivo `ar` comun, como el que exige `deb(5)`. Sus nombres no pasan de 16 bytes: las
/// extensiones para nombres largos no son las mismas en todos los `ar` y un `.deb` no las usa.
pub fn ar(miembros: &[(&str, &[u8])], fecha: u64) -> Result<Vec<u8>, String> {
    let mut out = b"!<arch>\n".to_vec();
    for (nombre, datos) in miembros {
        if nombre.is_empty() || nombre.len() > 16 || !nombre.bytes().all(|b| b.is_ascii_graphic() && b != b'/') {
            return Err(format!("nombre no valido en un ar: {nombre:?}"));
        }
        let cabecera = format!("{nombre:<16}{fecha:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 100_644, datos.len());
        if cabecera.len() != 60 {
            return Err(format!("{nombre}: la fecha o el tamano no caben en un ar"));
        }
        out.extend_from_slice(cabecera.as_bytes());
        out.extend_from_slice(datos);
        if datos.len() % 2 == 1 {
            out.push(b'\n');
        }
    }
    Ok(out)
}

/// gzip sin nombre ni fecha.
pub fn gzip(datos: &[u8]) -> Vec<u8> {
    deflate::gzip_compress(datos)
}

/// PNG RGBA de 8 bits, sin filtrar. `pixeles` va de arriba abajo.
pub fn png(lado: u32, pixeles: &[u8]) -> Vec<u8> {
    let mut filas = Vec::with_capacity(pixeles.len() + lado as usize);
    for fila in pixeles.chunks(lado as usize * 4) {
        filas.push(0);
        filas.extend_from_slice(fila);
    }
    let mut cabecera = [lado.to_be_bytes(), lado.to_be_bytes()].concat();
    cabecera.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (tipo, datos) in [(b"IHDR", cabecera), (b"IDAT", deflate::zlib_compress(&filas)), (b"IEND", Vec::new())] {
        out.extend_from_slice(&(datos.len() as u32).to_be_bytes());
        let desde = out.len();
        out.extend_from_slice(tipo);
        out.extend_from_slice(&datos);
        let suma = crc32(&out[desde..]);
        out.extend_from_slice(&suma.to_be_bytes());
    }
    out
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;

    /// Una entrada leida de un `tar`.
    #[derive(Debug)]
    pub struct Leida {
        pub nombre: String,
        pub tipo: u8,
        pub modo: u32,
        pub fecha: u64,
        pub destino: String,
        pub datos: Vec<u8>,
    }

    fn texto(campo: &[u8]) -> String {
        String::from_utf8(campo.iter().copied().take_while(|&b| b != 0).collect()).expect("texto")
    }

    fn octal(campo: &[u8]) -> u64 {
        u64::from_str_radix(texto(campo).trim(), 8).expect("octal")
    }

    /// Lector estricto de lo que escribe `Arbol::tar`: comprueba la suma, el dueno y el relleno.
    pub fn leer_tar(t: &[u8]) -> Vec<Leida> {
        assert_eq!(t.len() % BLOQUE, 0);
        let (mut out, mut i) = (Vec::new(), 0);
        let (mut nombre_largo, mut destino_largo) = (None, None);
        while t[i..i + BLOQUE].iter().any(|&b| b != 0) {
            let c = &t[i..i + BLOQUE];
            let suma: u64 = c.iter().enumerate().map(|(n, &b)| if (148..156).contains(&n) { 32 } else { u64::from(b) }).sum();
            assert_eq!(octal(&c[148..156]), suma, "suma de la cabecera");
            assert_eq!(&c[257..265], b"ustar  \0");
            assert_eq!((octal(&c[108..116]), octal(&c[116..124])), (0, 0));
            assert_eq!((texto(&c[265..297]), texto(&c[297..329])), ("root".into(), "root".into()));
            let n = octal(&c[124..136]) as usize;
            let datos = t[i + BLOQUE..i + BLOQUE + n].to_vec();
            i += BLOQUE + n.next_multiple_of(BLOQUE);
            match c[156] {
                b'L' => nombre_largo = Some(texto(&datos)),
                b'K' => destino_largo = Some(texto(&datos)),
                tipo => out.push(Leida {
                    nombre: nombre_largo.take().unwrap_or_else(|| texto(&c[..100])),
                    tipo,
                    modo: octal(&c[100..108]) as u32,
                    fecha: octal(&c[136..148]),
                    destino: destino_largo.take().unwrap_or_else(|| texto(&c[157..257])),
                    datos,
                }),
            }
        }
        assert_eq!(t.len() - i, 2 * BLOQUE, "acaba en dos bloques vacios");
        out
    }

    /// Los miembros de un `ar` y la fecha de sus cabeceras.
    pub fn leer_ar(a: &[u8]) -> Vec<(String, u64, Vec<u8>)> {
        assert_eq!(&a[..8], b"!<arch>\n");
        let (mut out, mut i) = (Vec::new(), 8);
        while i < a.len() {
            let c = std::str::from_utf8(&a[i..i + 60]).expect("cabecera");
            assert_eq!((&c[28..34], &c[34..40], &c[40..48], &c[58..60]), ("0     ", "0     ", "100644  ", "`\n"));
            let n: usize = c[48..58].trim().parse().expect("tamano");
            out.push((c[..16].trim_end().to_string(), c[16..28].trim().parse().expect("fecha"), a[i + 60..i + 60 + n].to_vec()));
            i += 60 + n + n % 2;
        }
        assert_eq!(i, a.len());
        out
    }

    #[test]
    fn el_tar_lleva_dueno_permisos_orden_y_fecha_fijos() {
        let mut a = Arbol::default();
        a.archivo("usr/share/b", vec![7; 513]).unwrap();
        a.ejecutable("opt/x/programa", b"ELF".to_vec()).unwrap();
        a.poner("usr/bin/programa", Nodo::Enlace("/opt/x/programa".into())).unwrap();
        let leidas = leer_tar(&a.tar(1234).unwrap());
        let vistas: Vec<(&str, u8, u32)> = leidas.iter().map(|e| (e.nombre.as_str(), e.tipo, e.modo)).collect();
        assert_eq!(
            vistas,
            [
                ("./", b'5', 0o755),
                ("./opt/", b'5', 0o755),
                ("./opt/x/", b'5', 0o755),
                ("./opt/x/programa", b'0', 0o755),
                ("./usr/", b'5', 0o755),
                ("./usr/bin/", b'5', 0o755),
                ("./usr/bin/programa", b'2', 0o777),
                ("./usr/share/", b'5', 0o755),
                ("./usr/share/b", b'0', 0o644),
            ]
        );
        assert!(leidas.iter().all(|e| e.fecha == 1234));
        assert_eq!(leidas[6].destino, "/opt/x/programa");
        assert_eq!(leidas[8].datos, vec![7; 513]);
        // Cinco carpetas y un enlace a 1 KiB, mas 1 KiB por el ejecutable y otro por los 513 bytes.
        assert_eq!(a.tamano_instalado(), 8);
    }

    #[test]
    fn los_nombres_y_destinos_largos_van_en_su_entrada() {
        let ruta = format!("usr/share/{}/{}", "d".repeat(90), "n".repeat(120));
        let destino = format!("/opt/{}", "e".repeat(150));
        let mut a = Arbol::default();
        a.archivo(&ruta, b"x".to_vec()).unwrap();
        a.poner("z", Nodo::Enlace(destino.clone())).unwrap();
        // Justo 100 bytes contando `./`: cabe sin entrada aparte.
        a.archivo(&"j".repeat(98), Vec::new()).unwrap();
        let t = a.tar(0).unwrap();
        let leidas = leer_tar(&t);
        assert!(leidas.iter().any(|e| e.nombre == format!("./{ruta}") && e.datos == b"x"));
        assert!(leidas.iter().any(|e| e.destino == destino));
        assert!(leidas.iter().any(|e| e.nombre.len() == 100));
        // La carpeta larga, el archivo de dentro y el destino del enlace: tres.
        assert_eq!(t.chunks(BLOQUE).filter(|c| c.starts_with(NOMBRE_LARGO.as_bytes())).count(), 3);
    }

    #[test]
    fn una_ruta_rara_o_repetida_no_entra() {
        let mut a = Arbol::default();
        for mala in ["", "/etc/x", "a//b", "a/../b", "./a", "a/"] {
            assert!(a.archivo(mala, Vec::new()).is_err(), "{mala}");
        }
        a.archivo("a/b", Vec::new()).unwrap();
        assert!(a.archivo("a/b", Vec::new()).is_err());
        assert!(a.archivo("a/b/c", Vec::new()).is_err());
        assert!(a.tar(MAXIMO_OCTAL + 1).is_err());
    }

    #[test]
    fn el_ar_rellena_los_impares_y_no_admite_nombres_largos() {
        let a = ar(&[("uno", b"abc"), ("dieciseis_bytes_", b"de")], 99).unwrap();
        assert_eq!(a.len(), 8 + 60 + 4 + 60 + 2);
        assert_eq!(leer_ar(&a), [("uno".to_string(), 99, b"abc".to_vec()), ("dieciseis_bytes_".to_string(), 99, b"de".to_vec())]);
        for malo in ["diecisiete_bytes_", "", "a b", "a/"] {
            assert!(ar(&[(malo, b"")], 0).is_err(), "{malo}");
        }
        assert!(ar(&[("a", b"")], 1_000_000_000_000).is_err());
    }

    #[test]
    fn el_png_se_lee_con_sus_sumas() {
        let pixeles: Vec<u8> = (0..16).collect();
        let p = png(2, &pixeles);
        assert_eq!(&p[..8], b"\x89PNG\r\n\x1a\n");
        let mut i = 8;
        let mut idat = Vec::new();
        while i < p.len() {
            let n = u32::from_be_bytes(p[i..i + 4].try_into().unwrap()) as usize;
            let suma = u32::from_be_bytes(p[i + 8 + n..i + 12 + n].try_into().unwrap());
            assert_eq!(suma, crc32(&p[i + 4..i + 8 + n]));
            if &p[i + 4..i + 8] == b"IDAT" {
                idat.extend_from_slice(&p[i + 8..i + 8 + n]);
            }
            i += 12 + n;
        }
        let filas = sillar_codec::zlib_decompress(&idat, 100).unwrap();
        assert_eq!(filas, [&[0][..], &pixeles[..8], &[0], &pixeles[8..]].concat());
    }
}
