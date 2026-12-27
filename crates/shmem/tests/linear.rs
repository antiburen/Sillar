//! `LinearBytes`: crecer en su sitio, fallar sin cambiar nada y devolver las direcciones.
//! Las regiones son de `sillar-sys`.
#![forbid(unsafe_code)]

use sillar_shmem::LinearBytes;
use sillar_sys::memory::MAX_REGION;

const MB: usize = 1 << 20;
/// El tramo en que se compromete.
const CHUNK: usize = 1 << 16;

#[test]
fn a_region_grows_in_place_and_new_bytes_are_zero() {
    let mut b = LinearBytes::reserve(CHUNK, 64 * MB).unwrap();
    let base = b.as_ptr();
    assert!(b.stays_put(64 * MB) && b.iter().all(|&x| x == 0));
    b[0] = 1;
    b[CHUNK - 1] = 2;
    assert!(b.try_resize(32 * MB));
    assert_eq!((b.as_ptr(), b.len(), b.capacity()), (base, 32 * MB, 32 * MB));
    assert_eq!((b[0], b[CHUNK - 1]), (1, 2));
    assert!(b[CHUNK..].iter().all(|&x| x == 0));
    // Encoger y volver a crecer: lo nuevo, a cero.
    b[20 * MB] = 3;
    assert!(b.try_resize(MB));
    assert!(b.try_resize(32 * MB));
    assert_eq!((b.as_ptr(), b[20 * MB], b[0]), (base, 0, 1));
}

#[test]
fn past_its_region_it_moves_and_keeps_the_bytes() {
    let mut b = LinearBytes::reserve(10, CHUNK).unwrap();
    b[9] = 9;
    assert!(!b.stays_put(2 * CHUNK));
    assert!(b.try_resize(3 * CHUNK));
    assert_eq!((b.len(), b[9], b[3 * CHUNK - 1]), (3 * CHUNK, 9, 0));
}

#[test]
fn a_failed_grow_changes_nothing() {
    let mut b = LinearBytes::reserve(CHUNK, CHUNK).unwrap();
    b[5] = 5;
    let base = b.as_ptr();
    assert!(!b.try_resize(usize::MAX));
    assert!(!b.try_resize(isize::MAX as usize));
    assert_eq!((b.as_ptr(), b.len(), b[5]), (base, CHUNK, 5));
    let mut v = LinearBytes::from(vec![1, 2, 3]);
    assert!(!v.try_resize(isize::MAX as usize));
    assert_eq!(&*v, [1, 2, 3]);
}

#[test]
fn making_and_dropping_regions_does_not_run_out_of_addresses() {
    // Cada una reserva 4 GiB: si no se descontaran al soltar, a las 256 se pasaria el tope.
    for i in 0..10_000 {
        let b = LinearBytes::reserve(CHUNK, MAX_REGION).unwrap();
        assert!(b.stays_put(MAX_REGION), "vuelta {i}");
    }
}

#[test]
fn the_heap_form_behaves_like_the_vec_it_holds() {
    let mut b = LinearBytes::new();
    assert!(b.is_empty() && b.as_ptr().addr() != 0);
    assert!(b.try_resize(5));
    b.copy_from_slice(&[1, 2, 3, 4, 5]);
    assert!(b.try_resize(2));
    assert!(b.try_resize(4));
    assert_eq!(&*b, [1, 2, 0, 0]);
    assert!(!b.stays_put(1));
    assert!(b.try_resize(0));
    b.shrink_to_fit();
    assert_eq!(b.capacity(), 0);
    let v = vec![7; 100];
    let p = v.as_ptr();
    let b = LinearBytes::from(v);
    let v = b.into_vec();
    assert_eq!((v.as_ptr(), v.len()), (p, 100), "sin copiar");
}

#[test]
fn it_can_be_used_from_another_thread() {
    let mut b = LinearBytes::reserve(CHUNK, 2 * CHUNK).unwrap();
    std::thread::spawn(move || {
        assert!(b.try_resize(2 * CHUNK));
        b[2 * CHUNK - 1] = 1;
        b
    })
    .join()
    .map(|b| assert_eq!(b[2 * CHUNK - 1], 1))
    .unwrap();
}
