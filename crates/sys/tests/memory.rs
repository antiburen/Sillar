//! `Region`: lo que no cabe en lo reservado no cambia nada, y lo que deja de verse vuelve a cero.
#![forbid(unsafe_code)]

use sillar_sys::memory::Region;

#[test]
fn a_region_keeps_its_bytes_and_zeroes_what_it_drops() {
    let mut r = Region::new(10, 1 << 20).unwrap();
    let base = r.as_ptr();
    assert_eq!((r.len(), r.committed(), r.max_len()), (10, 1 << 16, 1 << 20));
    r[9] = 9;
    assert!(!r.try_resize((1 << 20) + 1), "no cabe en lo reservado");
    assert_eq!((r.len(), r[9]), (10, 9));
    assert!(r.try_resize(5));
    assert!(r.try_resize(1 << 20));
    assert_eq!((r.as_ptr(), r[9]), (base, 0));
}

#[test]
fn what_cannot_be_reserved_is_refused_and_an_empty_region_has_a_base() {
    assert!(Region::new(usize::MAX, usize::MAX).is_none());
    assert!(Region::new(isize::MAX as usize, 0).is_none());
    assert!(Region::new(0, 0).is_none());
    let mut r = Region::new(0, 1 << 20).unwrap();
    assert!(r.is_empty() && r.as_ptr().addr() != 0 && r.as_ptr().addr().is_multiple_of(1 << 16));
    assert!(!r.try_resize(usize::MAX));
    assert_eq!((r.len(), r.committed()), (0, 0));
}
