//! Lo que un ejecutable ELF de x86-64 pide al sistema: las bibliotecas que enlaza y las versiones de
//! sus simbolos. De aqui salen las dependencias del paquete. Gabi, secciones `SHT_DYNAMIC` y
//! `SHT_GNU_verneed`.

const SHT_SYMTAB: u32 = 2;
const SHT_DYNAMIC: u32 = 6;
const SHT_GNU_VERNEED: u32 = 0x6fff_fffe;
const DT_NEEDED: u64 = 1;
const EM_X86_64: u16 = 62;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Pide {
    /// `DT_NEEDED`, en el orden del archivo.
    pub bibliotecas: Vec<String>,
    /// Los nombres de version (`GLIBC_2.34`, `GCC_4.2.0`).
    pub versiones: Vec<String>,
    /// Lleva la tabla de simbolos (`SHT_SYMTAB`), que para ejecutarse no hace falta.
    pub simbolos: bool,
}

fn trozo(b: &[u8], desde: u64, n: u64) -> Result<&[u8], String> {
    let fin = desde.checked_add(n).and_then(|f| usize::try_from(f).ok());
    fin.and_then(|f| b.get(usize::try_from(desde).ok()?..f)).ok_or_else(|| "ejecutable ELF cortado o mal formado".into())
}

fn numero(b: &[u8], desde: u64, n: u64) -> Result<u64, String> {
    Ok(trozo(b, desde, n)?.iter().rev().fold(0, |v, &x| v << 8 | u64::from(x)))
}

fn cadena(tabla: &[u8], desde: u64) -> Result<String, String> {
    let resto = usize::try_from(desde).ok().and_then(|d| tabla.get(d..)).ok_or("nombre fuera de la tabla del ELF")?;
    let fin = resto.iter().position(|&c| c == 0).ok_or("nombre sin final en el ELF")?;
    String::from_utf8(resto[..fin].to_vec()).map_err(|_| "nombre no valido en el ELF".into())
}

pub fn leer(b: &[u8]) -> Result<Pide, String> {
    if !b.starts_with(b"\x7fELF\x02\x01") || numero(b, 18, 2)? != u64::from(EM_X86_64) || !matches!(numero(b, 16, 2)?, 2 | 3) {
        return Err("no es un ejecutable ELF de x86-64".into());
    }
    let (tabla, ancho, cuantas) = (numero(b, 40, 8)?, numero(b, 58, 2)?, numero(b, 60, 2)?);
    let cabecera = |i: u64| trozo(b, tabla.saturating_add(i.saturating_mul(ancho)), 64);
    let mut pide = Pide::default();
    let mut dinamico = false;
    for i in 0..cuantas {
        let c = cabecera(i)?;
        let tipo = numero(c, 4, 4)? as u32;
        pide.simbolos |= tipo == SHT_SYMTAB;
        if tipo != SHT_DYNAMIC && tipo != SHT_GNU_VERNEED {
            continue;
        }
        let datos = trozo(b, numero(c, 24, 8)?, numero(c, 32, 8)?)?;
        // Las cadenas de una seccion estan en la que dice su `sh_link`.
        let s = cabecera(numero(c, 40, 4)?)?;
        let nombres = trozo(b, numero(s, 24, 8)?, numero(s, 32, 8)?)?;
        if tipo == SHT_DYNAMIC {
            dinamico = true;
            for e in datos.as_chunks::<16>().0 {
                match numero(e, 0, 8)? {
                    0 => break,
                    DT_NEEDED => pide.bibliotecas.push(cadena(nombres, numero(e, 8, 8)?)?),
                    _ => {}
                }
            }
        } else {
            // `sh_info` entradas `Verneed`, cada una con `vn_cnt` entradas `Vernaux`.
            let mut en = 0;
            for _ in 0..numero(c, 44, 4)?.min(datos.len() as u64 / 16) {
                let mut aux = en + numero(datos, en + 8, 4)?;
                for _ in 0..numero(datos, en + 2, 2)? {
                    pide.versiones.push(cadena(nombres, numero(datos, aux + 8, 4)?)?);
                    aux += numero(datos, aux + 12, 4)?;
                }
                en += numero(datos, en + 12, 4)?;
            }
        }
    }
    if !dinamico {
        return Err("el ejecutable no tiene seccion dinamica".into());
    }
    Ok(pide)
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;

    /// Un ELF minimo que enlaza `bibliotecas` y pide `versiones` (todas en una entrada `Verneed`).
    pub fn fabricar(bibliotecas: &[&str], versiones: &[&str]) -> Vec<u8> {
        let mut nombres = vec![0u8];
        let mut en_tabla = |s: &str| {
            let en = nombres.len() as u64;
            nombres.extend_from_slice(s.as_bytes());
            nombres.push(0);
            en
        };
        let mut dinamico = Vec::new();
        for b in bibliotecas {
            dinamico.extend_from_slice(&DT_NEEDED.to_le_bytes());
            dinamico.extend_from_slice(&en_tabla(b).to_le_bytes());
        }
        dinamico.extend_from_slice(&[0; 16]);
        let mut necesita = Vec::new();
        necesita.extend_from_slice(&1u16.to_le_bytes());
        necesita.extend_from_slice(&(versiones.len() as u16).to_le_bytes());
        for v in [0u32, 16, 0] {
            necesita.extend_from_slice(&v.to_le_bytes());
        }
        for v in versiones {
            necesita.extend_from_slice(&[0; 8]);
            necesita.extend_from_slice(&(en_tabla(v) as u32).to_le_bytes());
            necesita.extend_from_slice(&16u32.to_le_bytes());
        }
        let mut b = b"\x7fELF\x02\x01\x01".to_vec();
        b.resize(64, 0);
        b[16..18].copy_from_slice(&3u16.to_le_bytes());
        b[18..20].copy_from_slice(&EM_X86_64.to_le_bytes());
        let mut secciones = vec![[0u8; 64]];
        for (tipo, datos, info) in [(3u32, &nombres, 0u32), (SHT_DYNAMIC, &dinamico, 0), (SHT_GNU_VERNEED, &necesita, 1)] {
            let mut c = [0u8; 64];
            c[4..8].copy_from_slice(&tipo.to_le_bytes());
            c[24..32].copy_from_slice(&(b.len() as u64).to_le_bytes());
            c[32..40].copy_from_slice(&(datos.len() as u64).to_le_bytes());
            c[40..44].copy_from_slice(&1u32.to_le_bytes());
            c[44..48].copy_from_slice(&info.to_le_bytes());
            secciones.push(c);
            b.extend_from_slice(datos);
        }
        let tabla = b.len() as u64;
        b[40..48].copy_from_slice(&tabla.to_le_bytes());
        b[58..60].copy_from_slice(&64u16.to_le_bytes());
        b[60..62].copy_from_slice(&(secciones.len() as u16).to_le_bytes());
        b.extend(secciones.concat());
        b
    }

    #[test]
    fn se_leen_las_bibliotecas_y_las_versiones() {
        let p = leer(&fabricar(&["libm.so.6", "libc.so.6"], &["GLIBC_2.2.5", "GLIBC_2.34"])).unwrap();
        assert_eq!(p.bibliotecas, ["libm.so.6", "libc.so.6"]);
        assert_eq!(p.versiones, ["GLIBC_2.2.5", "GLIBC_2.34"]);
    }

    #[test]
    fn se_ve_la_tabla_de_simbolos() {
        let mut b = fabricar(&["libc.so.6"], &["GLIBC_2.34"]);
        assert!(!leer(&b).unwrap().simbolos);
        // La seccion 1 pasa a ser de simbolos.
        let tipo = u64::from_le_bytes(b[40..48].try_into().unwrap()) as usize + 64 + 4;
        b[tipo..tipo + 4].copy_from_slice(&SHT_SYMTAB.to_le_bytes());
        assert!(leer(&b).unwrap().simbolos);
    }

    #[test]
    fn lo_cortado_o_ajeno_es_un_error_y_no_un_panico() {
        let bueno = fabricar(&["libc.so.6"], &["GLIBC_2.34"]);
        for n in 0..bueno.len() {
            assert!(leer(&bueno[..n]).is_err(), "cortado en {n}");
        }
        for i in 0..bueno.len() {
            let mut malo = bueno.clone();
            malo[i] = 0xff;
            let _ = leer(&malo);
        }
        assert!(leer(b"MZ un ejecutable de otro sistema").is_err());
    }
}
