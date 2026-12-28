//! El reparto entre hilos no puede cambiar ni un bit: fotogramas escritos a mano (cabecera valida y
//! teselas de bytes pseudoaleatorios, que dan modos, coeficientes y vectores cualesquiera) y los
//! vectores oficiales si hay `SILLAR_VP9_VECTORES`, decodificados con uno y con varios hilos.

use super::tests::{Rng, check_vector_with};
use super::*;
use crate::omitida;

/// Decodificador que reparte tambien los fotogramas pequenos.
fn decoder(threads: usize) -> Decoder {
    let mut dec = Decoder::new();
    dec.set_threads(threads);
    dec.threading.min_pixels = 0;
    dec
}

/// Un hilo de pila imposible no se puede crear.
const NO_THREAD: usize = usize::MAX / 2;

struct Bits(Vec<bool>);

impl Bits {
    fn put(&mut self, v: u32, n: u32) {
        self.0.extend((0..n).rev().map(|i| (v >> i) & 1 == 1));
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.0.len().div_ceil(8)];
        for (i, b) in self.0.iter().enumerate() {
            out[i / 8] |= u8::from(*b) << (7 - i % 8);
        }
        out
    }
}

struct Packet {
    data: Vec<u8>,
    /// Donde empiezan los tamanos de tesela (4 bytes cada uno).
    sizes: Vec<usize>,
}

/// Fotograma clave o inter de `w` x `h` con `4` columnas de teselas como mucho y `1 << rows_log2`
/// filas.
fn packet(rng: &mut Rng, key: bool, w: u32, h: u32, rows_log2: u32) -> Packet {
    let sb_cols = w.div_ceil(64);
    let mut max_log2 = 1;
    while (sb_cols >> max_log2) >= 4 {
        max_log2 += 1;
    }
    let cols_log2 = (max_log2 - 1).min(2);
    let mut b = Bits(Vec::new());
    b.put(2, 2); // frame_marker
    b.put(0, 3); // perfil 0, fotograma nuevo
    b.put(u32::from(!key), 1);
    b.put(1, 1); // show_frame
    b.put(0, 1); // error_resilient
    if key {
        b.put(0x49_83_42, 24);
        b.put(2, 4); // BT.709, rango limitado
        b.put(w - 1, 16);
        b.put(h - 1, 16);
        b.put(0, 1);
    } else {
        b.put(0, 2); // reset_frame_context
        b.put(1, 8); // refresh_frame_flags
        for i in 0..3 {
            b.put(i, 3);
            b.put(u32::from(i == 2), 1); // altref con el otro signo: hay compuestas
        }
        b.put(1, 1); // tamano de la primera referencia
        b.put(0, 1); // render
        b.put(1, 1); // allow_hp
        b.put(1, 1); // filtro por bloque
    }
    b.put(1, 1); // refresh_frame_context
    b.put(0, 1); // frame_parallel: con adaptacion, que depende de los recuentos
    b.put(0, 2);
    b.put(40, 6); // nivel del filtro
    b.put(0, 3);
    b.put(2, 2); // deltas sin cambios
    b.put(60, 8); // base_q_idx
    b.put(0, 3);
    b.put(0, 1); // sin segmentos
    for _ in 0..cols_log2 {
        b.put(1, 1);
    }
    if cols_log2 < max_log2 - 1 {
        b.put(0, 1);
    }
    match rows_log2 {
        0 => b.put(0, 1),
        n => b.put(2 | (n - 1), 2),
    }
    let mut random = |n: usize| -> Vec<u8> {
        let mut v: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
        v[0] &= 0x7F; // el marcador del decodificador booleano
        v
    };
    let compressed = random(64);
    b.put(compressed.len() as u32, 16);
    let mut data = b.bytes();
    data.extend(compressed);
    let tiles = 1usize << (cols_log2 + rows_log2);
    let mut sizes = Vec::new();
    for i in 0..tiles {
        let tile = random(600 + (i * 37) % 200);
        if i + 1 < tiles {
            sizes.push(data.len());
            data.extend((tile.len() as u32).to_be_bytes());
        }
        data.extend(tile);
    }
    Packet { data, sizes }
}

/// Un clave y varios inter de un tamano.
fn stream(seed: u64, w: u32, h: u32, rows_log2: u32) -> Vec<Packet> {
    let mut rng = Rng(seed);
    (0..6).map(|i| packet(&mut rng, i == 0, w, h, rows_log2)).collect()
}

/// Lo que sale de cada paquete: las muestras visibles o el error.
fn outputs<'a>(dec: &mut Decoder, packets: impl IntoIterator<Item = &'a [u8]>) -> Vec<Result<Option<Vec<u8>>, Error>> {
    let visible = |f: &Frame| (0..3).flat_map(|p| f.rows(p)).flatten().copied().collect();
    packets.into_iter().map(|p| dec.decode(p).map(|f| f.as_deref().map(visible))).collect()
}

fn data(s: &[Packet]) -> impl Iterator<Item = &[u8]> {
    s.iter().map(|p| p.data.as_slice())
}

fn check_same(packets: &[Packet], what: &str) -> Vec<Result<Option<Vec<u8>>, Error>> {
    let expected = outputs(&mut decoder(1), data(packets));
    // Sin hilos auxiliares y con el reparto desordenado por una semilla: determinista.
    for seed in 1..=8u64 {
        let mut dec = decoder(8);
        dec.threading.stack = NO_THREAD;
        dec.threading.shuffle = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        assert!(outputs(&mut dec, data(packets)) == expected, "{what}: depende del orden (semilla {seed})");
    }
    for threads in [2, 4, 8] {
        assert!(outputs(&mut decoder(threads), data(packets)) == expected, "{what}: distinto con {threads} hilos");
    }
    expected
}

#[test]
fn threads_do_not_change_a_bit() {
    for (i, (w, h, rows_log2)) in [(1090, 300, 0), (1090, 300, 2), (520, 130, 1), (1024, 64, 2), (200, 202, 0)].into_iter().enumerate() {
        let s = stream(0x1234_5678 + i as u64, w, h, rows_log2);
        let out = check_same(&s, &format!("{w}x{h}"));
        assert!(out.iter().all(|r| matches!(r, Ok(Some(_)))), "{w}x{h}: todos se decodifican: {:?}", out.iter().filter_map(|r| r.as_ref().err()).next());
    }
}

/// El tamano cambia a mitad, con los mismos hilos pedidos: fotogramas y tiras de otro ancho.
#[test]
fn size_changes_with_threads() {
    let mut s = stream(7, 1090, 300, 1);
    s.extend(stream(8, 520, 400, 0));
    s.extend(stream(9, 100, 50, 0));
    s.extend(stream(10, 1280, 200, 2));
    let out = check_same(&s, "cambios de tamano");
    assert!(out.iter().all(|r| matches!(r, Ok(Some(_)))));
}

/// Tamanos de tesela que mienten y paquetes cortados: el mismo error (o la misma imagen) que con un
/// hilo, y el decodificador sigue sirviendo.
#[test]
fn lying_tile_sizes_with_threads() {
    let good = stream(11, 1090, 130, 1);
    let key = &good[0];
    let mut errors = std::collections::BTreeSet::new();
    for (n, &at) in key.sizes.iter().enumerate() {
        for lie in [0, 5, 599, u32::MAX - 2] {
            let mut bad = stream(11, 1090, 130, 1);
            bad[0].data[at..at + 4].copy_from_slice(&lie.to_be_bytes());
            bad.extend(stream(12, 1090, 130, 1));
            let out = check_same(&bad, &format!("tesela {n} de {lie} bytes"));
            errors.extend(out[0].as_ref().err().map(|e| format!("{e:?}")));
            assert!(matches!(out[6], Ok(Some(_))), "el siguiente clave se decodifica");
        }
    }
    assert!(errors.len() >= 2, "{errors:?}");
    for cut in (0..key.data.len()).step_by(key.data.len() / 7) {
        let mut bad = stream(11, 1090, 130, 1);
        bad[0].data.truncate(cut);
        check_same(&bad, &format!("cortado en {cut}"));
    }
}

#[test]
fn without_threads_it_still_decodes() {
    assert!(std::thread::Builder::new().stack_size(NO_THREAD).spawn(|| {}).is_err(), "la pila de la prueba tiene que ser imposible");
    let s = stream(13, 1090, 300, 0);
    let mut dec = decoder(4);
    dec.threading.stack = NO_THREAD;
    let got = outputs(&mut dec, data(&s));
    assert!(got.iter().all(|r| matches!(r, Ok(Some(_)))));
    assert!(got == outputs(&mut decoder(1), data(&s)));
}

#[test]
fn official_vectors_with_threads() {
    let Ok(dir) = std::env::var("SILLAR_VP9_VECTORES") else {
        omitida("sin SILLAR_VP9_VECTORES");
        return;
    };
    let filter = std::env::var("SILLAR_VP9_FILTRO").unwrap_or_default();
    let mut names: Vec<_> =
        std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "webm" || x == "ivf")).collect();
    names.sort();
    let mut failures = Vec::new();
    let mut total = 0;
    for path in names {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let mut md5_path = path.clone().into_os_string();
        md5_path.push(".md5");
        let Ok(md5) = std::fs::read_to_string(md5_path) else { continue };
        if !name.contains(&filter) {
            continue;
        }
        let data = std::fs::read(&path).unwrap();
        total += 1;
        // Con un hilo es la referencia: los vectores fuera del perfil 0 dan lo mismo en todos.
        let expected = check_vector_with(&mut Decoder::new(), &data, &md5);
        for threads in [2, 4, 8] {
            let got = check_vector_with(&mut decoder(threads), &data, &md5);
            if got != expected {
                failures.push(format!("{name} con {threads} hilos: {got:?}, con uno {expected:?}"));
            }
        }
    }
    println!("VP9 con 2, 4 y 8 hilos: {total} vectores; {} diferencias", failures.len());
    assert!(failures.is_empty(), "{failures:#?}");
}
