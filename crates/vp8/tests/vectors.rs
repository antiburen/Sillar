//! Conformidad con los vectores oficiales de VP8 (`vp80-00-comprehensive-*.ivf` de libvpx, con el MD5
//! de cada fotograma mostrado en el `.md5` de al lado) si `SILLAR_VP8_VECTORES` dice donde estan. No
//! estan en el repositorio.

#![forbid(unsafe_code)]

use sillar_vp8::{Decoder, Picture};

fn md5(p: &Picture) -> String {
    let mut h = sillar_sys::crypto::Hasher::new(sillar_sys::crypto::HashAlg::Md5).expect("md5");
    for y in 0..p.height {
        h.update(&p.y()[y * p.y_stride()..][..p.width]);
    }
    for plane in [p.u(), p.v()] {
        for y in 0..p.height.div_ceil(2) {
            h.update(&plane[y * p.uv_stride()..][..p.width.div_ceil(2)]);
        }
    }
    h.finish().expect("md5").iter().map(|b| format!("{b:02x}")).collect()
}

/// Fotogramas de un IVF: cabecera de 32 bytes y, por fotograma, tamano de 4 y marca de 8.
fn ivf_frames(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 32;
    while let Some(head) = data.get(at..at + 12) {
        let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let Some(f) = data.get(at + 12..at + 12 + len) else { break };
        out.push(f);
        at += 12 + len;
    }
    out
}

#[test]
fn official_vectors() {
    let Ok(dir) = std::env::var("SILLAR_VP8_VECTORES") else {
        let _ = std::io::Write::write_all(&mut std::io::stderr(), b"OMITIDA official_vectors: sin SILLAR_VP8_VECTORES\n");
        return;
    };
    let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ivf")).collect();
    names.sort();
    let mut pass = 0;
    let mut failures = Vec::new();
    for path in &names {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let data = std::fs::read(path).unwrap();
        let mut md5_path = path.clone().into_os_string();
        md5_path.push(".md5");
        let expected = std::fs::read_to_string(md5_path).unwrap();
        let expected: Vec<&str> = expected.lines().filter_map(|l| l.split_whitespace().next()).collect();
        let mut decoder = Decoder::new(1 << 26);
        let mut got = Vec::new();
        for (k, packet) in ivf_frames(&data).into_iter().enumerate() {
            match decoder.decode(packet) {
                Ok(Some(p)) => got.push(md5(&p)),
                Ok(None) => {}
                Err(e) => {
                    failures.push(format!("{name}: paquete {k}: {e}"));
                    break;
                }
            }
        }
        let same = got.iter().zip(&expected).take_while(|(a, b)| a.as_str() == **b).count();
        if same == expected.len() && got.len() == expected.len() {
            pass += 1;
        } else {
            failures.push(format!("{name}: {same}/{} iguales, {} decodificados", expected.len(), got.len()));
        }
    }
    for f in &failures {
        println!("FALLA {f}");
    }
    println!("VP8: {pass} de {} vectores identicos", names.len());
    // Cifra para `pruebas/minimos.txt` (la recoge `cargo x suites`).
    println!("SUITE codec-vp8 vectores {pass}");
    assert!(failures.is_empty() && !names.is_empty(), "{failures:?}");
}
