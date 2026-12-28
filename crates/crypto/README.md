# sillar-crypto

WebCrypto (`crypto.subtle`) without JavaScript: registered algorithms and their normalization, `CryptoKey` (type, `extractable`,
usages and material), key formats (raw, SPKI, PKCS #8 and JWK) and the operations of the W3C specification with their exact
errors. `sillar-webapi` only converts the JavaScript values and creates the promises.

It is also the cryptographic base of TLS (`prim`, `x509`): primitives behind an interface that does not depend on the operating
system, and X.509 certificates with Chrome's checks for a server leaf. RULES, rule 2: our own cryptography only lives here and in
`sillar-tls`; CNG is a temporary backend until each primitive has its own version.

This crate is the only door to hashing, MAC, key derivation and public-key operations: `fachada` asks
`sillar_sys::crypto::system_crypto()` and uses CNG when there is one and our own code when there is not (Linux),
including RSA key generation, signing and OAEP. In tests (`cfg(test)` or the feature `pruebas`) `SILLAR_CRIPTO=propio`
behaves like a system without CNG; `SILLAR_CRIPTO=parcial` keeps CNG only for what has no version of ours, which today
is nothing.

## Allowed dependencies
`sillar-arch` (AES-NI, PCLMULQDQ and SHA instructions), `sillar-sys` (the system backend, randomness and memory
wiping) and `sillar-url` (the Public Suffix
List, for certificate wildcards in `x509::policy`).

## Public interface
- `dictionary(op, nombre)`: registered algorithm and the members of its dictionary in WebIDL order; `Normalized`.
- `encrypt`, `decrypt`, `sign`, `verify`, `digest`, `generate_key`, `derive_bits`, `derive_key`, `import_key`, `export_key`,
  `wrap_key`, `unwrap_key`: the `SubtleCrypto` methods on already-normalized algorithms.
- `Key` (`serialize`/`deserialize` for structured cloning), `KeyAlgorithm`, `Usages`, `Format`, `KeyData`, `Jwk`.
- `der`, `jwk`: DER and JWK readers and writers.
- `seal`: what protects the secrets of the profile (`open`, `protect`, `unprotect`, `protection`): DPAPI on Windows; on
  Linux `seal::profile_key`, a key kept in a file of the profile that only its user can read (it does not protect
  against other programs of that user; format and rules in its module and in `docs/estado/crypto.md`).
- `keccak` (FIPS 202): `sha3_256`, `sha3_512`, `shake256` over several pieces, and `Keccak` / `Xof` to absorb and squeeze
  incrementally (SHA3-256/512, SHAKE128/256).
- `mlkem` (FIPS 203, ML-KEM-768 only): `generate`, `encapsulate`, `DecapsKey` (`from_bytes`, `decapsulate`),
  `SharedSecret`. Used by the `X25519MLKEM768` group of `sillar-tls`; not exposed to WebCrypto. `from_seed` and
  `encapsulate_with` (chosen randomness) only exist with the test-only feature `pruebas`.
- `eddsa`: Ed25519 outside WebCrypto (`public_key`, `sign`, strict `verify`), for what the program itself signs and checks
  (signed updates). Signing computes the public key from the seed.
- `fachada`: the choice between the system backend and our own code; `ec_generate`, `ec_public_from_private`,
  `ecdsa_sign`, `Curve`, `EcPrivate`.
- `prim`: `Sha1`, `HashKind`/`Hasher`/`Sha256`/`Sha512` (cloneable), `Hmac`, `hkdf_extract`, `hkdf_expand`, `hkdf_expand_label`,
  `derive_secret`, `Aes` (block cipher), `Aead` (`AeadAlg`: AES-128/256-GCM, ChaCha20-Poly1305; in place, tag apart), `X25519Key`, `EcdhKey`
  (P-256, P-384), `PublicKey::from_spki`, `verify` (`SigAlg`: ECDSA with DER signatures, RSA PKCS #1 v1.5 and PSS), `random`.
- `x509`: `Certificate::parse` (strict DER, `signed_by`), `policy::check_leaf` (name, wildcards
  never over an ICANN public suffix, dates, EKU, key usage, RSA of 2048 bits or more, critical extensions), `policy::matches_host`, `policy::validity_too_long`;
  `chain::verify_server` also enforces must-staple (RFC 7633) and, for leaves that say a public CA issued them (CA/B
  policy or embedded SCTs), the CA/B validity limits.

## Security invariants
- `#![forbid(unsafe_code)]`. WebCrypto's AES (CBC with PKCS #7, CTR, GCM with any IV length and short tags, AES-KW) runs on
  our own constant-time AES (encryption and decryption) and AES-GCM of `prim`: AES-NI and PCLMULQDQ where the CPU has
  them, bitsliced otherwise; Ed25519 (CNG does not have it)
  and X25519 (the CNG one rejects valid RFC 7748 keys) are ours too. `prim` has its own SHA-2, HMAC, HKDF,
  ChaCha20-Poly1305, AES and AES-GCM. SHA-1, MD5, PBKDF2, ECDSA, ECDH and RSA verification go through `fachada`. CBC padding is checked without branches on its content. Constant-time for everything secret (selection by
  masks, no branches or indices that depend on secrets; checked by `seleccion_sin_ramas` and `secretos_sin_ramas`). AEAD
  tags are checked before decrypting; a bad tag leaves the data untouched.
- Certificates and server keys are hostile: strict DER, `x509::MAX_CERT`, RSA moduli of 1024 to 8192 bits with an odd exponent
  below 2^32, P-256/P-384 points checked to be on the curve, no SHA-1 signatures.
- DER, JWK, JSON and serialized bytes are hostile: no panics, no unbounded recursion (JSON capped at 16 levels), bounded
  sizes (`der::MAX_DER`, `jwk::MAX_JSON`).
- ML-KEM: no branches, indices, `/` or `%` on secrets (reduction and compression are multiply-and-shift), implicit
  rejection with a mask; the input checks of FIPS 203 7.2 and 7.3; a malformed length is an error, a tampered ciphertext is
  not. Seeds, keys, polynomials and Keccak states are wiped when dropped (compiler copies on the stack are out of reach).
- Own RSA private operations (`rsa_privado`): fixed-length Montgomery, fixed window over the whole table, base blinding,
  CRT, and the result is checked with the public key before it is returned; OAEP decoding accumulates every check without
  branches. The one variable-time step is the inverse of the blinding factor, computed over a masked value. What cannot be
  guaranteed is listed in `docs/estado/crypto.md`.
- Tag and MAC comparisons are constant-time. Key material is overwritten when dropped (`Key`, `Jwk`,
  `KeyData`, intermediates) and is not shown in `Debug`.
- `Key::serialize` carries the material even if the key is not extractable (like Chrome, for `postMessage` and IndexedDB); on
  reading it is validated like an import.

## Two paths
`prim::camino`: AES, GHASH, SHA-1 and SHA-256 use `sillar-arch` when the CPU has the instructions (each one detected on
its own) and the portable code otherwise. Tests force a path with `camino::con_camino` / `en_cada_camino` (`cfg(test)` or
the feature `pruebas`), or the whole process with `SILLAR_CRIPTO_CPU=portatil`.

## How to test
`cargo test -p sillar-crypto` (RFC 8032, 5869, 6234/FIPS 180-4, 4231, 8439, 7748, the GCM specification, the first RFC 8448
key schedule secrets, RFC 1321 A.5, RFC 2202 section 3 and RFC 6070 section 2, the NIST examples of SHA-3 and SHAKE, the ML-KEM-768 key of RFC 9935, comparison with CNG, certificates built in the test, hostile DER and JSON, serialization);
`cargo test -p sillar-sys crypto::keys` (primitive vectors). `SILLAR_WYCHEPROOF_DIR=<dir> cargo test -p sillar-crypto`
also runs Wycheproof against the own code (including RSA private-key operations and primality). External suites: `cargo x suites` (`crypto-vectores`: Wycheproof
through WebCrypto, and the `tls-*` families through `prim` and `mlkem`) and the `WebCryptoAPI` WPT in `crates/engine/tests/wpt.rs`.

## Key files
`src/ops.rs` (common steps), `src/alg.rs` (registry), `src/aes.rs`, `src/hmac.rs`, `src/ec.rs`, `src/rsa.rs`, `src/okp.rs`,
`src/ed25519.rs` (Ed25519 and X25519), `src/keccak.rs`, `src/mlkem.rs`, `src/ecpoint.rs` (compressed points), `src/der.rs`, `src/pkix.rs`, `src/jwk.rs`, `src/store.rs`,
`src/fachada.rs`, `src/prim/` (`camino.rs` (which path), `aes.rs`, `sha1.rs`, `sha2.rs`, `pbkdf2.rs`, `heredado.rs` (MD5), `hkdf.rs`, `chacha.rs`, `gcm.rs`,
`sig.rs`), `src/x509/` (`mod.rs`, `policy.rs`).
Own public-key code, used only where there is no CNG: `src/num.rs` (bignums), `src/curvas.rs` (NIST curves,
ECDSA verification), `src/curvas/privado.rs` (key generation, ECDH, ECDSA signing), `src/rsa_nucleo.rs` (RSA
verification), compared with CNG in `src/propio_tests.rs`; `src/rsa_privado.rs` (RSA signing, OAEP, import checks),
`src/rsa_privado/primos.rs` (key generation) and `src/num/secreto.rs` (constant-time fixed-length integers).
