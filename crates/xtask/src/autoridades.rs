//! `cargo x autoridades <certdata.txt> --fecha AAAA-MM-DD [--comprobar]`: convierte la lista de
//! autoridades de Mozilla (el `certdata.txt` de NSS) al formato de `sillar-crypto`
//! (`x509::roots`) y escribe al lado su procedencia y licencia. No descarga nada. La salida solo
//! depende del archivo y de la fecha.
//!
//! Se toman las autoridades de confianza para servidores, con su
//! `CKA_NSS_SERVER_DISTRUST_AFTER`, y lo marcado como no fiable para servidores. Cualquier cosa que
//! no se entienda es un error: una lista a medias no sale.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use sillar_crypto::prim::{Sha1, Sha256};
use sillar_crypto::x509::Certificate;
use sillar_crypto::x509::roots::{Authority, Distrusted, List};

const DATOS: &str = "crates/crypto/data/autoridades.bin";
const AVISO: &str = "crates/crypto/data/AVISO.txt";
/// El archivo de origen no pasa de esto.
const MAXIMO: u64 = 16 * 1024 * 1024;

/// Un objeto de `certdata.txt`: atributo y valor (bytes si es `MULTILINE_OCTAL`).
type Objeto = HashMap<String, Vec<u8>>;

fn octal(linea: &str, out: &mut Vec<u8>) -> Option<()> {
    let mut partes = linea.split('\\');
    if !partes.next()?.is_empty() {
        return None;
    }
    for p in partes {
        out.push(u8::from_str_radix(p, 8).ok().filter(|_| p.len() == 3)?);
    }
    Some(())
}

/// Los objetos que siguen a `BEGINDATA`.
fn objetos(texto: &str) -> Result<Vec<Objeto>, String> {
    let mut lineas = texto.lines().enumerate();
    if !lineas.by_ref().any(|(_, l)| l == "BEGINDATA") {
        return Err("sin BEGINDATA".into());
    }
    let mut out: Vec<Objeto> = Vec::new();
    while let Some((n, l)) = lineas.next() {
        let error = |que: &str| format!("linea {}: {que}", n + 1);
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mut partes = l.splitn(3, ' ');
        let (Some(atributo), Some(tipo)) = (partes.next(), partes.next()) else { return Err(error("sin tipo")) };
        let valor = if tipo == "MULTILINE_OCTAL" {
            let mut bytes = Vec::new();
            loop {
                let Some((_, l)) = lineas.next() else { return Err(error("falta END")) };
                if l == "END" {
                    break;
                }
                octal(l, &mut bytes).ok_or_else(|| error("octal mal formado"))?;
            }
            bytes
        } else {
            let valor = partes.next().ok_or_else(|| error("sin valor"))?;
            valor.as_bytes().to_vec()
        };
        if atributo == "CKA_CLASS" {
            out.push(Objeto::new());
        }
        let objeto = out.last_mut().ok_or_else(|| error("atributo antes del primer objeto"))?;
        if objeto.insert(atributo.to_string(), valor).is_some() {
            return Err(error("atributo repetido"));
        }
    }
    Ok(out)
}

fn dato<'a>(o: &'a Objeto, atributo: &str) -> Result<&'a [u8], String> {
    let nombre = || String::from_utf8_lossy(o.get("CKA_LABEL").map_or(&b"(sin nombre)"[..], Vec::as_slice)).into_owned();
    o.get(atributo).map(Vec::as_slice).ok_or_else(|| format!("{}: falta {atributo}", nombre()))
}

/// `AAMMDDHHMMSSZ` en segundos Unix.
fn fecha_utc(s: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(s).ok()?.strip_suffix('Z').filter(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit()))?;
    let n = |i: usize| s[i..i + 2].parse::<i64>().ok();
    let (yy, m, d, hh, mm, ss) = (n(0)?, n(2)?, n(4)?, n(6)?, n(8)?, n(10)?);
    let y = if yy < 50 { 2000 + yy } else { 1900 + yy };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let dias = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(dias * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// El contenido de un `INTEGER` DER.
fn entero(der: &[u8]) -> Option<&[u8]> {
    sillar_crypto::der::single(der, sillar_crypto::der::INTEGER)
}

/// La lista convertida, ya en el formato, y cuantas autoridades, fechas y no fiables lleva.
struct Conversion {
    datos: Vec<u8>,
    autoridades: usize,
    con_fecha: usize,
    no_fiables: usize,
}

fn convertir(texto: &str) -> Result<Conversion, String> {
    let objetos = objetos(texto)?;
    let clase = |o: &Objeto| o.get("CKA_CLASS").map(Vec::as_slice).unwrap_or_default().to_vec();
    let mut certificados: HashMap<(&[u8], &[u8]), &Objeto> = HashMap::new();
    let mut confianzas = Vec::new();
    for o in &objetos {
        match &clase(o)[..] {
            b"CKO_CERTIFICATE" => {
                let id = (dato(o, "CKA_ISSUER")?, dato(o, "CKA_SERIAL_NUMBER")?);
                if certificados.insert(id, o).is_some() {
                    return Err("dos certificados con el mismo emisor y numero de serie".into());
                }
            }
            b"CKO_NSS_TRUST" | b"CKO_TRUST" => confianzas.push(o),
            b"CKO_NSS_BUILTIN_ROOT_LIST" | b"CKO_BUILTIN_ROOT_LIST" => {}
            otra => return Err(format!("clase no conocida: {}", String::from_utf8_lossy(otra))),
        }
    }

    // Ordenadas por huella: la salida no depende del orden del archivo.
    let mut autoridades: BTreeMap<[u8; 32], (&[u8], Option<i64>)> = BTreeMap::new();
    let mut claves: BTreeMap<Vec<u8>, ()> = BTreeMap::new();
    let mut series: BTreeMap<(Vec<u8>, Vec<u8>), ()> = BTreeMap::new();
    let mut con_confianza = 0usize;
    for t in confianzas {
        let (emisor, serie) = (dato(t, "CKA_ISSUER")?, dato(t, "CKA_SERIAL_NUMBER")?);
        let certificado = certificados.get(&(emisor, serie)).copied();
        con_confianza += usize::from(certificado.is_some());
        let der = certificado.map(|c| dato(c, "CKA_VALUE")).transpose()?;
        let leido = der.map(Certificate::parse).transpose().map_err(|e| format!("certificado ilegible: {}", e.0))?;
        if let (Some(der), Some(c)) = (der, &leido) {
            if c.issuer != emisor || entero(serie) != Some(c.serial) {
                return Err("el emisor o el numero de serie no son los del certificado".into());
            }
            if t.get("CKA_CERT_SHA1_HASH").is_some_and(|h| h[..] != Sha1::digest(der)) {
                return Err("la huella del registro de confianza no es la del certificado".into());
            }
        }
        match dato(t, "CKA_TRUST_SERVER_AUTH")? {
            b"CKT_NSS_TRUSTED_DELEGATOR" => {
                let (Some(certificado), Some(der), Some(c)) = (certificado, der, &leido) else {
                    return Err("autoridad de confianza sin certificado".into());
                };
                if !matches!(c.extensions.basic_constraints, Some((true, _))) || c.subject != dato(certificado, "CKA_SUBJECT")? {
                    return Err("autoridad de confianza que no es una CA o con otro sujeto".into());
                }
                let despues = match dato(certificado, "CKA_NSS_SERVER_DISTRUST_AFTER")? {
                    b"CK_FALSE" => None,
                    fecha => Some(fecha_utc(fecha).ok_or("CKA_NSS_SERVER_DISTRUST_AFTER mal formada")?),
                };
                autoridades.insert(Sha256::digest(der), (der, despues));
            }
            b"CKT_NSS_NOT_TRUSTED" => match &leido {
                Some(c) => {
                    claves.insert(c.spki.to_vec(), ());
                }
                None => {
                    let serie = entero(serie).ok_or("numero de serie mal formado")?;
                    series.insert((emisor.to_vec(), serie.to_vec()), ());
                }
            },
            // Ni de confianza ni marcada como no fiable para servidores: no entra.
            b"CKT_NSS_MUST_VERIFY_TRUST" | b"CKT_NSS_TRUST_UNKNOWN" | b"CKT_NSS_VALID_DELEGATOR" | b"CKT_NSS_TRUSTED" => {}
            otra => return Err(format!("confianza no conocida: {}", String::from_utf8_lossy(otra))),
        }
    }
    if con_confianza != certificados.len() {
        return Err("hay certificados sin registro de confianza, o repetidos".into());
    }
    if autoridades.is_empty() {
        return Err("ninguna autoridad de confianza para servidores".into());
    }

    let lista = List {
        trusted: autoridades.values().map(|&(der, distrust_after)| Authority { der, distrust_after }).collect(),
        distrusted: claves.keys().map(|k| Distrusted::Key(k)).chain(series.keys().map(|(e, s)| Distrusted::Serial(e, s))).collect(),
    };
    Ok(Conversion {
        datos: lista.encode().ok_or("la lista no cabe en el formato")?,
        autoridades: lista.trusted.len(),
        con_fecha: lista.trusted.iter().filter(|a| a.distrust_after.is_some()).count(),
        no_fiables: lista.distrusted.len(),
    })
}

/// `AAAA-MM-DD`.
fn es_fecha(s: &str) -> bool {
    s.len() == 10 && s.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
}

fn aviso(c: &Conversion, origen: &[u8], fecha: &str) -> String {
    let hex = |d: &[u8]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    format!(
        "Datos de terceros de sillar-crypto (RULES, regla 1: datos, nunca codigo)
=========================================================================

autoridades.bin es la lista de autoridades de certificacion para servidores de Mozilla, convertida por
`cargo x autoridades <certdata.txt> --fecha {fecha}` (crates/xtask/src/autoridades.rs) a partir de
certdata.txt de NSS (security/nss/lib/ckfw/builtins/certdata.txt), rama principal de Firefox.

  Fecha del archivo:     {fecha}
  SHA-256 del archivo:   {}
  SHA-256 de la salida:  {}
  Autoridades:           {} ({} con fecha de desconfianza)
  Marcadas no fiables:   {}

Modificaciones: solo se conservan los certificados de las autoridades de confianza para servidores, su
CKA_NSS_SERVER_DISTRUST_AFTER y lo marcado como no fiable, en el formato binario que describe
src/x509/roots.rs. Los certificados no cambian. `cargo x autoridades <certdata.txt> --fecha {fecha}
--comprobar` verifica que la salida es la de ese archivo.

This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
",
        hex(&Sha256::digest(origen)),
        hex(&Sha256::digest(&c.datos)),
        c.autoridades,
        c.con_fecha,
        c.no_fiables,
    )
}

pub fn ejecutar(raiz: &Path, args: &[String]) -> Result<(), String> {
    let archivo = args.first().filter(|a| !a.starts_with("--")).ok_or("falta el archivo certdata.txt")?;
    let fecha = args.iter().position(|a| a == "--fecha").and_then(|i| args.get(i + 1)).filter(|f| es_fecha(f)).ok_or("falta --fecha AAAA-MM-DD")?;
    let tamano = std::fs::metadata(archivo).map_err(|e| format!("{archivo}: {e}"))?.len();
    if tamano > MAXIMO {
        return Err(format!("{archivo}: demasiado grande"));
    }
    let origen = std::fs::read(archivo).map_err(|e| format!("{archivo}: {e}"))?;
    let c = convertir(std::str::from_utf8(&origen).map_err(|_| "el archivo no es UTF-8")?)?;
    let salidas = [(DATOS, c.datos.clone()), (AVISO, aviso(&c, &origen, fecha).into_bytes())];
    for (ruta, contenido) in salidas {
        let destino = raiz.join(ruta);
        if args.iter().any(|a| a == "--comprobar") {
            if std::fs::read(&destino).map_err(|e| format!("{ruta}: {e}"))? != contenido {
                return Err(format!("{ruta} no coincide con el archivo de origen"));
            }
        } else {
            std::fs::create_dir_all(destino.parent().ok_or("ruta sin carpeta")?).map_err(|e| format!("{ruta}: {e}"))?;
            std::fs::write(&destino, contenido).map_err(|e| format!("{ruta}: {e}"))?;
        }
    }
    println!("autoridades: {} ({} con fecha de desconfianza), {} no fiables, {} bytes", c.autoridades, c.con_fecha, c.no_fiables, c.datos.len());
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use sillar_crypto::der::{self, wrap};
    use sillar_crypto::x509::roots;

    const CERTIFICADO: &str = "CKO_CERTIFICATE";

    fn octales(nombre: &str, datos: &[u8]) -> String {
        let cuerpo: String = datos.chunks(16).map(|c| c.iter().map(|b| format!("\\{b:03o}")).collect::<String>() + "\n").collect();
        format!("{nombre} MULTILINE_OCTAL\n{cuerpo}END\n")
    }

    /// El certificado `i` de la lista del ejecutable como lo escribe NSS: su objeto (con la fecha de
    /// desconfianza dada) y su registro de confianza.
    fn objeto(i: usize, despues: Option<&str>, confianza: &str) -> [String; 2] {
        let der = List::decode(roots::BUILTIN).unwrap().trusted[i].der;
        let c = Certificate::parse(der).unwrap();
        let id = octales("CKA_ISSUER", c.issuer) + &octales("CKA_SERIAL_NUMBER", &wrap(der::INTEGER, c.serial));
        let despues = match despues {
            Some(f) => octales("CKA_NSS_SERVER_DISTRUST_AFTER", f.as_bytes()),
            None => "CKA_NSS_SERVER_DISTRUST_AFTER CK_BBOOL CK_FALSE\n".into(),
        };
        let certificado = format!(
            "CKA_CLASS CK_OBJECT_CLASS {CERTIFICADO}\nCKA_LABEL UTF8 \"raiz {i}\"\n{id}{}{}{despues}",
            octales("CKA_SUBJECT", c.subject),
            octales("CKA_VALUE", der)
        );
        let registro = format!("CKA_CLASS CK_OBJECT_CLASS CKO_NSS_TRUST\n{id}CKA_TRUST_SERVER_AUTH CK_TRUST {confianza}\n");
        [certificado, registro]
    }

    fn archivo(objetos: &[String]) -> String {
        format!("# comentario\nBEGINDATA\nCKA_CLASS CK_OBJECT_CLASS CKO_NSS_BUILTIN_ROOT_LIST\n\n{}", objetos.join("\n# otro\n"))
    }

    fn tres() -> Vec<String> {
        [
            objeto(0, None, "CKT_NSS_TRUSTED_DELEGATOR"),
            objeto(1, Some("261116235959Z"), "CKT_NSS_TRUSTED_DELEGATOR"),
            objeto(2, None, "CKT_NSS_MUST_VERIFY_TRUST"),
        ]
        .concat()
    }

    #[test]
    fn solo_las_de_servidor_con_su_fecha_y_lo_no_fiable() {
        let mut objetos = tres();
        objetos.extend(objeto(3, None, "CKT_NSS_NOT_TRUSTED"));
        // Sin certificado: solo emisor y numero de serie.
        let [_, registro] = objeto(4, None, "CKT_NSS_NOT_TRUSTED");
        objetos.push(registro);
        let c = convertir(&archivo(&objetos)).unwrap();
        assert_eq!((c.autoridades, c.con_fecha, c.no_fiables), (2, 1, 2));
        let lista = List::decode(&c.datos).unwrap();
        let origen = List::decode(roots::BUILTIN).unwrap();
        for (i, fecha) in [(0, None), (1, Some(1_794_873_599))] {
            assert!(lista.trusted.iter().any(|a| a.der == origen.trusted[i].der && a.distrust_after == fecha), "{i}");
        }
        let marcado = Certificate::parse(origen.trusted[3].der).unwrap();
        let sin_certificado = Certificate::parse(origen.trusted[4].der).unwrap();
        assert_eq!(lista.distrusted, [Distrusted::Key(marcado.spki), Distrusted::Serial(sin_certificado.issuer, sin_certificado.serial)]);
    }

    #[test]
    fn la_salida_no_depende_del_orden_del_archivo() {
        let mut objetos = tres();
        let derecho = convertir(&archivo(&objetos)).unwrap().datos;
        objetos.reverse();
        assert_eq!(convertir(&archivo(&objetos)).unwrap().datos, derecho);
    }

    #[test]
    fn lo_que_no_se_entiende_no_da_una_lista_a_medias() {
        let bueno = archivo(&tres());
        assert!(convertir(&bueno).is_ok());
        for (que, por) in [
            ("BEGINDATA\n", ""),
            ("CKO_NSS_BUILTIN_ROOT_LIST", "CKO_OTRA_COSA"),
            ("CKT_NSS_MUST_VERIFY_TRUST", "CKT_NSS_DE_OTRA_MANERA"),
            ("CKA_TRUST_SERVER_AUTH", "CKA_TRUST_OTRO"),
            ("\\060", "\\60"),
            ("END\n", ""),
            ("CKA_LABEL UTF8 \"raiz 0\"\n", "CKA_LABEL UTF8 \"raiz 0\"\nCKA_LABEL UTF8 \"dos\"\n"),
        ] {
            let malo = bueno.replacen(que, por, 1);
            assert_ne!(malo, bueno, "{que}");
            assert!(convertir(&malo).is_err(), "{que} -> {por}");
        }
        for fecha in ["261316235959Z", "261116235959", "26111623595aZ"] {
            assert!(convertir(&archivo(&objeto(0, Some(fecha), "CKT_NSS_TRUSTED_DELEGATOR"))).is_err(), "{fecha}");
        }
        // Un certificado sin registro de confianza, o un registro que no es del certificado.
        let [certificado, _] = objeto(3, None, "CKT_NSS_TRUSTED_DELEGATOR");
        let mut objetos = tres();
        objetos.push(certificado);
        assert!(convertir(&archivo(&objetos)).is_err());
        let [_, registro] = objeto(3, None, "CKT_NSS_TRUSTED_DELEGATOR");
        assert!(convertir(&archivo(&[registro])).is_err());
    }

    #[test]
    fn escribe_y_comprueba() {
        let raiz = std::env::temp_dir().join(format!("sillar-autoridades-{}", std::process::id()));
        std::fs::create_dir_all(&raiz).unwrap();
        let origen = raiz.join("certdata.txt").to_string_lossy().into_owned();
        std::fs::write(&origen, archivo(&tres())).unwrap();
        let args = |extra: &[&str]| [&[origen.as_str(), "--fecha", "2026-12-28"][..], extra].concat().iter().map(|a| a.to_string()).collect::<Vec<_>>();
        ejecutar(&raiz, &args(&[])).unwrap();
        ejecutar(&raiz, &args(&["--comprobar"])).unwrap();
        let aviso = std::fs::read_to_string(raiz.join(AVISO)).unwrap();
        assert!(aviso.contains("Fecha del archivo:     2026-12-28") && aviso.contains("mozilla.org/MPL/2.0"), "{aviso}");
        std::fs::write(raiz.join(DATOS), b"otra cosa").unwrap();
        assert!(ejecutar(&raiz, &args(&["--comprobar"])).is_err());
        assert!(ejecutar(&raiz, &args(&[])[..1]).is_err(), "sin fecha");
        std::fs::remove_dir_all(&raiz).unwrap();
    }
}
