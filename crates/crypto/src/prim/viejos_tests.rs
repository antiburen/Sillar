//! SHA-1, MD5, HMAC con SHA-1 y PBKDF2 propios: los vectores de las normas y, donde hay CNG, el contraste con
//! entradas de un generador con semilla (se imprime; `SILLAR_SEMILLA=<numero>` la cambia).

use super::heredado::Md5;
use super::hkdf::Hmac;
use super::pbkdf2::derivar;
use super::sha1::Sha1;
use super::tests::hex;
use crate::Hash;

fn mac(h: Hash, key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut m = Hmac::con(h, key);
    m.update(data);
    m.finish()
}

fn pbkdf2(h: Hash, password: &[u8], salt: &[u8], iterations: u64, len: usize) -> Vec<u8> {
    let mut out = vec![0; len];
    assert_eq!(derivar(h, password, salt, iterations, &mut out, &|| false), Some(true));
    out
}

#[test]
fn md5_rfc_1321() {
    // RFC 1321, apendice A.5.
    for (data, want) in [
        ("", "d41d8cd98f00b204e9800998ecf8427e"),
        ("a", "0cc175b9c0f1b6a831c399e269772661"),
        ("abc", "900150983cd24fb0d6963f7d28e17f72"),
        ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
        ("abcdefghijklmnopqrstuvwxyz", "c3fcd3d76192e4007dfb496cca67e13b"),
        ("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789", "d174ab98d277d9f5a5611c2c9f419d9f"),
        ("12345678901234567890123456789012345678901234567890123456789012345678901234567890", "57edf4a22be3c955ac49da2e2107b67a"),
    ] {
        assert_eq!(Md5::digest(data.as_bytes()).to_vec(), hex(want), "{data:?}");
    }
}

#[test]
pub(super) fn hmac_sha1_rfc_2202() {
    // RFC 2202, apartado 3, casos 1 a 7.
    let largo = [0xaa; 80];
    let cuatro: Vec<u8> = (1..=25).collect();
    let casos: [(&[u8], &[u8], &str); 7] = [
        (&[0x0b; 20], b"Hi There", "b617318655057264e28bc0b6fb378c8ef146be00"),
        (b"Jefe", b"what do ya want for nothing?", "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"),
        (&[0xaa; 20], &[0xdd; 50], "125d7342b9ac11cd91a39af48aa17b4f63f175d3"),
        (&cuatro, &[0xcd; 50], "4c9007f4026250c6bc8414f9bf50c86c2d7235da"),
        (&[0x0c; 20], b"Test With Truncation", "4c1a03424b55e07fe7f27be1d58bb9324a9a5a04"),
        (&largo, b"Test Using Larger Than Block-Size Key - Hash Key First", "aa4ae5e15272d00e95705637ce8a3b55ed402112"),
        (&largo, b"Test Using Larger Than Block-Size Key and Larger Than One Block-Size Data", "e8e99d0f45237d786d6bbaa7965c7808bbff1a91"),
    ];
    for (i, (key, data, want)) in casos.iter().enumerate() {
        assert_eq!(mac(Hash::Sha1, key, data), hex(want), "caso {}", i + 1);
    }
}

#[test]
pub(super) fn pbkdf2_rfc_6070() {
    // RFC 6070, apartado 2, casos 1, 2, 3, 5 y 6 (el 4 son 2^24 iteraciones: demasiado para una prueba).
    assert_eq!(pbkdf2(Hash::Sha1, b"password", b"salt", 1, 20), hex("0c60c80f961f0e71f3a9b524af6012062fe037a6"));
    assert_eq!(pbkdf2(Hash::Sha1, b"password", b"salt", 2, 20), hex("ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957"));
    assert_eq!(pbkdf2(Hash::Sha1, b"password", b"salt", 4096, 20), hex("4b007901b765489abead49d926f721d065a429c1"));
    assert_eq!(
        pbkdf2(Hash::Sha1, b"passwordPASSWORDpassword", b"saltSALTsaltSALTsaltSALTsaltSALTsalt", 4096, 25),
        hex("3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038")
    );
    assert_eq!(pbkdf2(Hash::Sha1, b"pass\0word", b"sa\0lt", 4096, 16), hex("56fa6aa75548099dcc37d7f03425e0c3"));
}

#[test]
pub(super) fn pbkdf2_para_y_borra() {
    let mut out = [7u8; 48];
    assert_eq!(derivar(Hash::Sha256, b"p", b"s", 1 << 20, &mut out, &|| true), Some(false));
    assert_eq!(out, [0; 48]);
    assert_eq!(derivar(Hash::Sha256, b"p", b"s", 0, &mut out, &|| false), None);
    // Sin salida no hay nada que derivar.
    assert_eq!(derivar(Hash::Sha1, b"p", b"s", 1, &mut [], &|| false), Some(true));
}

#[test]
pub(super) fn por_trozos_da_lo_mismo() {
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 31) as u8).collect();
    for cut in [0, 1, 55, 56, 63, 64, 65, 500, 1000] {
        let mut s = Sha1::new();
        let mut m = Md5::new();
        for part in [&data[..cut], &data[cut..]] {
            s.update(part);
            m.update(part);
        }
        assert_eq!(s.finish(), Sha1::digest(&data), "{cut}");
        assert_eq!(m.finish(), Md5::digest(&data), "{cut}");
    }
}

// Contraste con CNG, que solo esta en Windows.
#[cfg(windows)]
mod contra_cng {
    use sillar_sys::crypto::{HashAlg, hash, keys};

    use super::*;
    use crate::aes::cbc_raw;
    use crate::azar_tests::Azar;
    use crate::prim::heredado::rc4;

    #[test]
    fn sha1_y_md5_en_todas_las_longitudes() {
        let mut azar = Azar::con_semilla("resumenes");
        for len in (0..400).chain([1000, 4095, 4096, 4097, 100_000]) {
            let d = azar.bytes(len);
            assert_eq!(Sha1::digest(&d).to_vec(), hash(HashAlg::Sha1, &d).unwrap(), "{len} {d:02x?}");
            assert_eq!(Md5::digest(&d).to_vec(), hash(HashAlg::Md5, &d).unwrap(), "{len} {d:02x?}");
        }
    }

    #[test]
    fn hmac_con_claves_alrededor_del_bloque() {
        let mut azar = Azar::con_semilla("hmac");
        for h in [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512] {
            for klen in [0, 1, 20, 63, 64, 65, 127, 128, 129, 300] {
                for len in [0, 1, 55, 64, 200] {
                    let (key, data) = (azar.bytes(klen), azar.bytes(len));
                    assert_eq!(mac(h, &key, &data), keys::hmac(h.sys(), &key, &data).unwrap(), "{h:?} {key:02x?} {data:02x?}");
                }
            }
        }
    }

    #[test]
    fn pbkdf2_con_varias_salidas() {
        let mut azar = Azar::con_semilla("pbkdf2");
        for h in [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512] {
            for i in 0..24 {
                let (plen, slen) = (azar.hasta(200), azar.hasta(80));
                let (password, salt) = (azar.bytes(plen), azar.bytes(slen));
                let iterations = 1 + azar.hasta(50) as u64;
                let len = 1 + azar.hasta(3 * h.len());
                let mut want = vec![0; len];
                keys::pbkdf2(h.sys(), &password, &salt, iterations, &mut want).unwrap();
                assert_eq!(pbkdf2(h, &password, &salt, iterations, len), want, "{h:?} {i} {password:02x?} {salt:02x?} {iterations}");
            }
        }
    }

    #[test]
    fn rc4_y_cbc_sin_relleno() {
        let mut azar = Azar::con_semilla("rc4");
        for len in (0..80).chain([255, 256, 257, 4096]) {
            let klen = 5 + azar.hasta(11);
            let (key, data) = (azar.bytes(klen), azar.bytes(len));
            assert_eq!(rc4(&key, &data).unwrap(), keys::rc4_legacy_pdf(&key, &data).unwrap(), "{key:02x?} {len}");
        }
        for klen in [16, 24, 32] {
            for blocks in [0, 1, 3, 4, 5, 64] {
                let (key, iv, data) = (azar.bytes(klen), azar.bytes(16), azar.bytes(16 * blocks));
                for encrypt in [true, false] {
                    let cng = keys::aes_cbc_raw(&key, &iv, &data, encrypt).unwrap();
                    assert_eq!(cbc_raw(&key, &iv, &data, encrypt).unwrap(), cng, "{klen} {blocks} {encrypt}");
                }
            }
        }
    }
}
