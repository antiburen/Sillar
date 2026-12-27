//! Bytes escritos a mano desde la especificacion, en el orden de una maquina de extremo menor: el compositor de
//! mentira comparte el codec y un error en el se anularia consigo mismo.

use super::TestPlatform;
use crate::wire::{self, Arg, Header, Reader};
use crate::{Client, Error, Event};

#[rustfmt::skip]
const HELLO: [u8; 24] = [
    1, 0, 0, 0,   1, 0, 12, 0,   2, 0, 0, 0, // wl_display.get_registry(2)
    1, 0, 0, 0,   0, 0, 12, 0,   3, 0, 0, 0, // wl_display.sync(3)
];

#[rustfmt::skip]
const GLOBALS: &[u8] = &[
    // wl_registry(2).global(1, "wl_compositor", 4)
    2, 0, 0, 0,   0, 0, 36, 0,   1, 0, 0, 0,   14, 0, 0, 0,
    b'w', b'l', b'_', b'c', b'o', b'm', b'p', b'o', b's', b'i', b't', b'o', b'r', 0, 0, 0,   4, 0, 0, 0,
    // (2, "wl_shm", 1)
    2, 0, 0, 0,   0, 0, 28, 0,   2, 0, 0, 0,   7, 0, 0, 0,   b'w', b'l', b'_', b's', b'h', b'm', 0, 0,   1, 0, 0, 0,
    // (3, "xdg_wm_base", 2)
    2, 0, 0, 0,   0, 0, 32, 0,   3, 0, 0, 0,   12, 0, 0, 0,
    b'x', b'd', b'g', b'_', b'w', b'm', b'_', b'b', b'a', b's', b'e', 0,   2, 0, 0, 0,
    // (4, "wl_seat", 5)
    2, 0, 0, 0,   0, 0, 28, 0,   4, 0, 0, 0,   8, 0, 0, 0,   b'w', b'l', b'_', b's', b'e', b'a', b't', 0,   5, 0, 0, 0,
    // wl_callback(3).done(0) y wl_display.delete_id(3)
    3, 0, 0, 0,   0, 0, 12, 0,   0, 0, 0, 0,
    1, 0, 0, 0,   1, 0, 12, 0,   3, 0, 0, 0,
];

/// `wl_registry.bind(2, "wl_shm", 1, 5)`: el argumento sin tipo lleva nombre de interfaz y version.
#[rustfmt::skip]
const BIND_SHM: [u8; 32] = [
    2, 0, 0, 0,   0, 0, 32, 0,   2, 0, 0, 0,   7, 0, 0, 0,   b'w', b'l', b'_', b's', b'h', b'm', 0, 0,
    1, 0, 0, 0,   5, 0, 0, 0,
];

fn drain(client: &mut Client<TestPlatform>) -> Vec<u8> {
    let bytes = client.output().0.to_vec();
    client.sent(bytes.len(), 0);
    bytes
}

#[test]
fn a_handshake_byte_by_byte() {
    let mut client = Client::new(TestPlatform::default()).unwrap();
    assert_eq!(drain(&mut client), HELLO);
    // Los sucesos llegan troceados de cualquier manera: de uno en uno.
    for &byte in GLOBALS {
        client.receive(&[byte], []).unwrap();
    }
    let asked = drain(&mut client);
    assert!(asked.windows(BIND_SHM.len()).any(|w| w == BIND_SHM), "{asked:?}");
    // La segunda ida y vuelta, con el identificador 8.
    assert!(asked.ends_with(&[1, 0, 0, 0, 0, 0, 12, 0, 8, 0, 0, 0]), "{asked:?}");
    assert!(!client.ready());
    client.receive(&[8, 0, 0, 0, 0, 0, 12, 0, 0, 0, 0, 0], []).unwrap();
    assert!(client.ready());
}

#[test]
fn an_error_of_the_compositor_is_reported_with_its_text() {
    #[rustfmt::skip]
    let bytes = [
        1, 0, 0, 0,   0, 0, 24, 0,   6, 0, 0, 0,   3, 0, 0, 0,   2, 0, 0, 0,   b'x', 0, 0, 0,
    ];
    let mut client = Client::new(TestPlatform::default()).unwrap();
    let Err(Error::Server { object: 6, code: 3, message }) = client.receive(&bytes, []) else { panic!("deberia cortar") };
    assert_eq!(message, "x");
    assert!(client.broken());
    assert!(client.receive(&[], []).is_err());
    assert_eq!(client.poll_event(), None::<Event>);
}

#[test]
fn headers_and_arguments() {
    let bytes = [5, 0, 0, 0, 3, 0, 24, 0, 0x80, 0xFD, 0xFF, 0xFF, 4, 0, 0, 0, 1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF];
    assert_eq!(wire::header(&bytes).unwrap(), Some(Header { object: 5, opcode: 3, size: 24 }));
    assert_eq!(wire::header(&bytes[..7]).unwrap(), None);
    let mut r = Reader::new(&bytes[8..]);
    // Coma fija 24.8, lista de una palabra y un entero negativo.
    assert_eq!(r.fixed().unwrap(), -2.5);
    assert_eq!(r.array().unwrap(), [1, 0, 0, 0]);
    assert!(r.end().is_err());
    assert_eq!(r.int().unwrap(), -1);
    r.end().unwrap();
    assert!(r.uint().is_err());
}

#[test]
fn what_is_written() {
    let mut out = vec![0xAA];
    wire::write(&mut out, 7, 2, &[Arg::Int(-1), Arg::Str("ab"), Arg::Array(&[1, 2, 3, 4, 5]), Arg::Str("")]).unwrap();
    #[rustfmt::skip]
    let expected = [
        0xAA,
        7, 0, 0, 0,   2, 0, 40, 0,   0xFF, 0xFF, 0xFF, 0xFF,   3, 0, 0, 0,   b'a', b'b', 0, 0,
        5, 0, 0, 0,   1, 2, 3, 4,   5, 0, 0, 0,   1, 0, 0, 0,   0, 0, 0, 0,
    ];
    assert_eq!(out, expected);
    let long = "a".repeat(wire::MAX_MESSAGE);
    assert!(wire::write(&mut out, 7, 2, &[Arg::Str(&long)]).is_err());
    assert_eq!(out, expected, "lo que no cabe no deja rastro");
}
