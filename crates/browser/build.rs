//! Incrusta en el ejecutable el manifiesto de Windows y su ficha (nombre, version y licencia, lo que
//! ensenan las propiedades del archivo y el administrador de tareas).
#![forbid(unsafe_code)]

fn main() {
    println!("cargo:rerun-if-changed=rsmium.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    let var = |n: &str| std::env::var(n).unwrap_or_default();
    if var("CARGO_CFG_TARGET_OS") != "windows" || var("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}\\rsmium.manifest", var("CARGO_MANIFEST_DIR"));
    let part = |n: &str| var(n).parse::<u16>().unwrap_or(0);
    let version = [part("CARGO_PKG_VERSION_MAJOR"), part("CARGO_PKG_VERSION_MINOR"), part("CARGO_PKG_VERSION_PATCH"), 0];
    let path = std::path::Path::new(&var("OUT_DIR")).join("rsmium.res");
    match std::fs::write(&path, resources(version, &var("CARGO_PKG_VERSION"))) {
        Ok(()) => println!("cargo:rustc-link-arg-bins={}", path.display()),
        Err(e) => println!("cargo:warning=sin ficha del ejecutable: {e}"),
    }
}

/// Tipo de recurso de la ficha (`RT_VERSION`).
const RT_VERSION: u16 = 16;
/// Ingles de Estados Unidos en Unicode, el idioma de los textos.
const LANGUAGE: u16 = 0x0409;

/// Archivo `.res`: una entrada vacia que lo identifica y la ficha.
fn resources(version: [u16; 4], text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    entry(&mut out, 0, 0, 0, &[]);
    entry(&mut out, RT_VERSION, 1, LANGUAGE, &version_info(version, text));
    out
}

/// `RESOURCEHEADER` y sus datos, alineados a 4.
fn entry(out: &mut Vec<u8>, kind: u16, name: u16, language: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for id in [kind, name] {
        out.extend(0xffffu16.to_le_bytes());
        out.extend(id.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes()); // DataVersion
    out.extend(0u16.to_le_bytes()); // MemoryFlags
    out.extend(language.to_le_bytes());
    out.extend([0; 8]); // Version, Characteristics
    out.extend(data);
    pad(out);
}

/// `VS_VERSIONINFO`.
fn version_info(v: [u16; 4], text: &str) -> Vec<u8> {
    let (high, low) = ((v[0] as u32) << 16 | v[1] as u32, (v[2] as u32) << 16 | v[3] as u32);
    // Firma, version de la estructura, archivo, producto, mascara, marcas, sistema (NT), tipo
    // (aplicacion), subtipo y fecha.
    let fixed = [0xfeef_04bd, 0x0001_0000, high, low, high, low, 0x3f, 0, 0x0004_0004, 1, 0, 0, 0];
    let fixed: Vec<u8> = fixed.iter().flat_map(|n: &u32| n.to_le_bytes()).collect();
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "RSmium"),
        ("FileDescription", "RSmium"),
        ("FileVersion", text),
        ("InternalName", "rsmium"),
        ("LegalCopyright", "GPL-3.0-only"),
        ("OriginalFilename", "rsmium.exe"),
        ("ProductName", "RSmium"),
        ("ProductVersion", text),
    ]
    .iter()
    .map(|(k, v)| {
        let units: Vec<u8> = v.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        node(k, units.len() as u16 / 2, true, &units, &[])
    })
    .collect();
    let table = node(&format!("{LANGUAGE:04x}04b0"), 0, true, &[], &strings);
    let translation: Vec<u8> = [LANGUAGE, 1200].iter().flat_map(|n| n.to_le_bytes()).collect();
    let children = [
        node("StringFileInfo", 0, true, &[], &[table]),
        node("VarFileInfo", 0, true, &[], &[node("Translation", translation.len() as u16, false, &translation, &[])]),
    ];
    node("VS_VERSION_INFO", fixed.len() as u16, false, &fixed, &children)
}

/// Un nodo de la ficha: longitud, longitud del valor (`units`: en caracteres si es texto), tipo,
/// clave, valor e hijos, cada parte alineada a 4.
fn node(key: &str, units: u16, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0, 0];
    out.extend(units.to_le_bytes());
    out.extend(u16::from(text).to_le_bytes());
    out.extend(key.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    pad(&mut out);
    out.extend(value);
    for c in children {
        pad(&mut out);
        out.extend(c);
    }
    let len = (out.len() as u16).to_le_bytes();
    out[..2].copy_from_slice(&len);
    out
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}
