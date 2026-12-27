//! Vectores fijos, sin CNG: casos limite de las comprobaciones de PKCS #1 v1.5 y PSS. Claves y firmas salen de un
//! modelo propio (no son datos de terceros); el mensaje es `x`.

use super::*;

/// Modulo de 94 bytes: con SHA-512 quedan 8 bytes de relleno.
const N_OCHO: &str = "e1e93c0e3b5687a9ffce581e75f7425c0e2082079d95057fb0b23b3b7040a85092b08b5536387ec5e07ac91e5edaa51e9a3a6015f997276cd1c06dffe2d0d242b796a49fa92f6191818fddd8418c3ad9769546f0c13bde0ac02015a67bd3";
const F_OCHO: &str = "342c540972496c5bf6e81cdb950dab8cac07c15c74be891e00812ad07ee099a33ca88bbb433d00b5238d6d1e9a0e7593a24df9705cfdf26914eda4ad16490f053a0c55126e0066e528ba4967d63fc507803e13d436bfeaaa04dcdbd8c6e5";
/// Modulo de 93 bytes: con SHA-512 quedan 7 bytes de relleno.
const N_SIETE: &str = "e3c3808f5acc27565ea560d3806406a9253a89109084e2fd9d52025acc056186c480bef0f8d30d34e6f366f276c1f0c8e27171145e09f4b6df7bc9ffcadda5717a176b8792718a3d29d4d08f635fc759361f0df6522aa913474bb9e845";
const F_SIETE: &str = "b77e29a8b47597ec2b05169a35d4f235522b4a35e6715ef031abbd39cafb61ff0e9c24fc481b3561ec884af0c8fd645b21af4d95535c0c0e9e3cdead5e44ec1d8bc3a3239b620059517ad9f4a5819237de50eaf5be78ea574232c47288";
/// Modulo de 1024 bits y firmas PKCS #1 v1.5 con SHA-256 de un resumen de 32, 31 y 33 bytes.
const N_1024: &str = "f23a4edad17cff12578db68bee79ca30a242896356ddbdb41109b6679bc4984d5ab6389dd5f376f35d99b45e833c21c032cd0ee687300b706080273c24932a8687605dd8c1cba29431f11825a82fdfc3470409aca787b50d30aecf60887c5f67ee3a874efbf94ebdfbcddd946f6713ecfedafe61167b4fab83da1d599e8b3cf9";
const F_32: &str = "4e830b3baf8eea57490b956e0a4eff721847b901b7d6a46046853c2bb199ea5738f2ae72c10662a2bf2f190fb8996ce8ed367189f7fc394df461cefe376199937cb3197ee10e99aca84934797f0b642b5ec041caa67a79d390a2f621c1fb84d94f9875d7ac980a15f2ea691887fb875ac369c3b3dca1c84f57c02d8931fd8293";
const F_31: &str = "7da8ffdada140e37b33d8d8dbfcb11188e25b6078d0c18895f95ddb5f1902c82a2c51305b3d8a244b78d71c6963d7c55932152afb90b3effb365eead14a6199c69897cfbaf2546d255d0a193431559936c6664a3dd71192932d9bdcf3f173094b7adc712550318ff6fb8ea6122c60f9b5841eb8089fa3e0214aa8384b7817a7e";
const F_33: &str = "6e569c05d6f621087da6a22c503b9de95222b1c02dfadc9ab36e408f8bc6bcc56cb9ac6b44e36875b11874a1524e0c2cda74b8a235cb6cb5983e6a7ad4074166d5b95121e7531e5a740d570ea523785f6697232b4bd2c7c9f6bb96fa122ab2d461899af4e578f6bc9b060a5a70faf4871e4d43e6b0555d20fa881bb696c8adf3";
/// Modulo de 1024 bits para PSS con SHA-256 y sal de 32 bytes.
const N_PSS: &str = "df2d777ee5e4d77eb7239a348be6ee60bba19b1a28c794e484d268b00c1c4b9997e3d378a784c3a7abb996c11c9eebd891f30ad07e18509613ab91d1a6c8b97f27e25e1412f14a65c0c5dbaedc54ff50fc127c82f8a05d6b447102ec90b48e4b7903cab3fe40c108bcf46f85edb63f4c6b55ed2a43e53fcdf53cfed4953039e3";
const PSS_BUENA: &str = "d5ab343ffbd1fc4c50b4e6296d2d3558b2283d39b681e4a27553b401a386ffb61288eee382e5ac62e7180fa9d77a1b03d5429ea4c6e97aaef0fd2093899fc1c25db62027b4599680fc1e2e841d505e409ced7ab61e32d4bfbff13bd32c0b96ca682d562804631c091d01e1abeaee48b8fe74a460447d47ab7bd1a0c1e755da25";
const PSS_ALTOS: &str = "546ac9b85cfaf889fdcc3199e4686d2cfe769f50002a973f8dcacd6b54d8c3b7b47a3d111031b663a5aa2c837a471346497e637cf6404373d68f9f0d0abbda3608f5e046c84082a539f05dc9ea5afb20865386042556036f522ff5475f7c625492ac1d14f011b04d8c37a1753ef64e1de1f707d0f29778537ef7c73f4459d8ef";
const PSS_COLA: &str = "3357df4d774ba4cd4fd0239c3f6806f3b43168e30999122c45985249b05df4af2f2b366e7f92e76fc5903c0298d46af8b5c24481f93c7cf3b2cf633369a724b9e55cfa935fd684327d2ebf46481b4b1394e19f652da93f7b9a15c8a66f29a9ced06f1d74b06cd99fc4bf5f63b07200233ead7a17f722595c13f61a34d584568e";
const PSS_PS: &str = "8184c3b7e4584fcd4174ca8763353614f405cce7537b4881c8b89b5fe0763931f78b3eb4c8f78970640ab282e63f895f317fcdf5533aa6487c4cce3a5d13e1a196cf228431e1890b8cf95795b09c8006f371e9a28f406fa901abd6ec8edacc552920da7d2c01b70074b1cfc5c4f1d5ff0f64756b7f46464d5b505d83b7d64f95";
const PSS_SEPARADOR: &str = "2e38d2273ff73c1ef660a30735b2cb6389ff0fb2d45a8018b7dc7a6ff1f7909d9509b3576af7a5e84f6922e2dd9e0ba26667aa550020ba5ab18f5dd66edc51f9b10e1aebfd9b22716e6a040076a5f3ab30ba45e7c36f5656528da71e20fdf54a7f402ffbd63d2cdcba4fea0071d94d807b72cf87f3809d21de6debca48824bc2";
/// Modulo de 1025 bits: la misma EM de PSS y con el byte delantero, que sobra, a uno.
const N_PSS_1025: &str = "01893de2e12a652b31ccf64e915473edcb6cd0b32918932ecff8a97900a7c8cd76b293e8d86f7fbc3663a4837295f34d6717d1f59bfba779ef6404305ef9b610e35d9effb61623b1ed9b92aaa9e4fc17dbbf8206d673e5f1b87ce855e95b81e0647bac2a44a3280135612b7643b6a807c21e6319c83837f25cb7185f7b2a9c56f3";
const PSS_1025: &str = "00e46746edac1f8c72b775d1013b5c9519ad905ea243e0d60922d671de0700eea81590ec40928f4da360621dc64ae9bfe49f31c28a856bd0cca8f8e9a7b63e229410426601935a2a740364ddfafff659cc083c1993eaede50d1d5d5dd78019dcb05f17479cf2af49ad19bf96aee599841c94929b862b5cc6bae8c73a903be8083f";
const PSS_1025_DELANTE: &str = "005a68973290f12104b38561d7c30d1381b477e69747592f8495c0df0aff851f766e3075e291299c4c4bb04dcc0474e4febcfe7bc7d61b935e1a15a6bfc9470c0ef3b02e1bf49e8176cdfcc7cd513078884629e714d2f795704f0e184b4ee3b29908c7e46df9306948980716bcd7739cd0a3428994e46876553169d3d0ebfc1123";

fn hx(t: &str) -> Vec<u8> {
    (0..t.len() / 2).map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn clave(n: &str) -> Publica {
    Publica::nueva(&hx(n), &[1, 0, 1]).unwrap()
}

#[test]
fn fijo_pkcs1_ocho_bytes_de_relleno() {
    let resumen = resumir(Hash::Sha512, &[b"x"]).unwrap();
    assert!(clave(N_OCHO).verificar_pkcs1_publico(Hash::Sha512, &resumen, &hx(F_OCHO)));
    assert!(!clave(N_SIETE).verificar_pkcs1_publico(Hash::Sha512, &resumen, &hx(F_SIETE)));
}

#[test]
fn fijo_pkcs1_longitud_del_resumen() {
    let resumen = resumir(Hash::Sha256, &[b"x"]).unwrap();
    let k = clave(N_1024);
    assert!(k.verificar_pkcs1_publico(Hash::Sha256, &resumen, &hx(F_32)));
    assert!(!k.verificar_pkcs1_publico(Hash::Sha256, &resumen[..31], &hx(F_31)));
    assert!(!k.verificar_pkcs1_publico(Hash::Sha256, &[&resumen[..], &[0]].concat(), &hx(F_33)));
}

#[test]
fn fijo_pss_cada_comprobacion() {
    let resumen = resumir(Hash::Sha256, &[b"x"]).unwrap();
    let k = clave(N_PSS);
    let vale = |f: &str| k.verificar_pss_publico(Hash::Sha256, 32, &resumen, &hx(f));
    assert!(vale(PSS_BUENA));
    assert!(!vale(PSS_ALTOS), "bits altos");
    assert!(!vale(PSS_COLA), "0xbc");
    assert!(!vale(PSS_PS), "ceros de PS");
    assert!(!vale(PSS_SEPARADOR), "separador");
}

#[test]
fn fijo_pss_byte_delantero_con_modulo_de_8j_mas_1_bits() {
    let resumen = resumir(Hash::Sha256, &[b"x"]).unwrap();
    let k = clave(N_PSS_1025);
    let vale = |f: &str| k.verificar_pss_publico(Hash::Sha256, 32, &resumen, &hx(f));
    assert!(vale(PSS_1025));
    assert!(!vale(PSS_1025_DELANTE));
}
