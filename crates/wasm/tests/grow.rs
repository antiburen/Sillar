//! Crecer una memoria propia no la mueve: se reserva hasta su maximo y se compromete al crecer.
#![forbid(unsafe_code)]

use sillar_wasm::Store;

const PAGE: usize = 65536;

fn grown_in_place(max: Option<u64>, to: u64) {
    let mut s = Store::new();
    let m = s.alloc_memory(1, max, false, false).unwrap();
    let d = s.memory_data_mut(m).unwrap();
    d[PAGE - 1] = 9;
    let base = d.as_ptr();
    for _ in 1..to.min(40) {
        assert!(s.memory_grow(m, 1).is_some());
    }
    assert!(s.memory_grow(m, to - to.min(40)).is_some());
    let d = s.memory_data_mut(m).unwrap();
    assert_eq!((d.as_ptr(), d.len(), d.capacity()), (base, to as usize * PAGE, to as usize * PAGE), "maximo {max:?}");
    assert_eq!((d[PAGE - 1], d[PAGE], d[d.len() - 1]), (9, 0, 0));
}

#[test]
#[cfg(windows)]
fn a_memory_grows_without_moving() {
    grown_in_place(Some(1000), 1000);
    grown_in_place(Some(65536), 3000);
    grown_in_place(None, 3000);
}

#[test]
fn a_grow_past_the_maximum_changes_nothing() {
    let mut s = Store::new();
    let m = s.alloc_memory(2, Some(3), false, false).unwrap();
    s.memory_data_mut(m).unwrap()[0] = 1;
    assert_eq!(s.memory_grow(m, 2), None);
    let d = s.memory_data_mut(m).unwrap();
    assert_eq!((d.len(), d[0]), (2 * PAGE, 1));
    assert_eq!(s.memory_grow(m, 1), Some(2));
}
