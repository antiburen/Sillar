//! RSA con la privada (RFC 8017): RSADP/RSASP1 con CRT (5.1.2, 5.2.1), firmar PKCS #1 v1.5 (8.2.1) y PSS (8.1.1),
//! cifrar y descifrar OAEP (7.1), comprobar que una privada importada es coherente y generar claves ([`primos`]). La
//! [`fachada`](crate::fachada) lo usa donde no hay CNG.
//!
//! **Operacion privada:** Montgomery de longitud fija ([`num::secreto`](crate::num::secreto)), ventana fija que lee toda
//! la tabla, cegado de la base con un `r` nuevo en cada operacion y CRT. El resultado se eleva al exponente publico y
//! se compara con la entrada antes de entregarlo: si no cuadra hay error y la firma mala no sale.
//!
//! **Tiempo:** sin ramas ni indices que dependan de la privada, del texto en claro o del relleno OAEP. Solo se ramifica
//! sobre longitudes (tambien las de `p` y `q`), sobre rechazar un valor al azar, sobre aceptar o no una clave y sobre el
//! resultado final de cada comprobacion. La excepcion buscada es el inverso del cegado, de tiempo variable sobre un
//! valor enmascarado (ver `Privada::cegar`).
//!
//! **Borrado:** los enteros secretos van en [`Num`] y los bytes en [`Secret`], que se borran al soltarse; cada operacion
//! publica de este modulo limpia al salir la pila que uso ([`borrar_pila`]).

mod primos;

use std::hint::black_box;

use sillar_sys::crypto::{RsaPrivate, RsaPublic, RsaSignPad};

use crate::curvas::privado::TRAMO;
use crate::num;
use crate::num::secreto::{Mont, Num, cero_bit, dividir, igual_bit, inverso_impar_de_enmascarado, menor_bit, producto, sumar_si};
use crate::prim::{self, sha1::Resumen};
use crate::rsa_nucleo::{Publica, codificar_pkcs1};
use crate::{Error, Hash, Secret, op_err, wipe, wipe_words};

/// Fuente de azar: la del sistema, salvo en las pruebas.
type Azar<'a> = dyn FnMut(&mut [u8]) -> Result<(), Error> + 'a;

/// Mayor modulo, en bytes (16384 bits): acota el trabajo de una clave importada.
const MAX_N: usize = 2048;
/// Intentos de sacar un factor de cegado. Cada uno sirve con probabilidad de al menos un medio.
const INTENTOS: usize = 128;

fn sin_ceros(b: &[u8]) -> &[u8] {
    &b[b.iter().position(|&x| x != 0).unwrap_or(b.len())..]
}

/// Si el entero big-endian `v` cabe en `largo` bytes, sin mirar donde empieza.
fn cabe(v: &[u8], largo: usize) -> bool {
    black_box(v[..v.len().saturating_sub(largo)].iter().fold(0, |t, &x| t | x)) == 0
}

fn a_bytes(v: &[u64], largo: usize) -> Secret {
    let mut b = Secret(vec![0; largo]);
    num::a_bytes(v, &mut b.0);
    b
}

/// Una privada lista para operar. `n` y `e` son publicos; lo demas, no.
struct Privada {
    n: Mont,
    e: Vec<u8>,
    /// Bits y bytes del modulo.
    bits: usize,
    k: usize,
    p: Mont,
    q: Mont,
    dp: Num,
    dq: Num,
    qi: Num,
}

impl Privada {
    /// `None` si la publica se sale de los limites, si algun numero no tiene la forma que debe (`p` y `q` impares, `dp` y
    /// `qi` no mas largos que `p`, `dq` que `q`, `d` que `n`) o si `n` no es `p q`.
    fn nueva(k: &RsaPrivate) -> Option<Privada> {
        Publica::nueva(&k.n, &k.e)?;
        let (n, e, p, q) = (sin_ceros(&k.n), sin_ceros(&k.e), sin_ceros(&k.p), sin_ceros(&k.q));
        if n.len() > MAX_N || p.len() > n.len() || q.len() > n.len() {
            return None;
        }
        let formas = cabe(&k.d, n.len()) & cabe(&k.dp, p.len()) & cabe(&k.dq, q.len()) & cabe(&k.qi, p.len());
        if !formas {
            return None;
        }
        let (kn, kp, kq) = (n.len().div_ceil(8), p.len().div_ceil(8), q.len().div_ceil(8));
        let modulo = Num::de_bytes(kn, n)?;
        let (p, q) = (Mont::nuevo(&Num::de_bytes(kp, p)?)?, Mont::nuevo(&Num::de_bytes(kq, q)?)?);
        let pq = producto(p.m(), q.m());
        let largo = pq.len().max(kn);
        if black_box(igual_bit(&Num::de(largo, &pq), &Num::de(largo, &modulo))) != 1 {
            return None;
        }
        let (dp, dq, qi) = (Num::de_bytes(kp, &k.dp)?, Num::de_bytes(kq, &k.dq)?, Num::de_bytes(kp, &k.qi)?);
        let bits = n.len() * 8 - n[0].leading_zeros() as usize;
        Some(Privada { n: Mont::nuevo(&modulo)?, e: e.to_vec(), bits, k: n.len(), p, q, dp, dq, qi })
    }

    /// `dp` y `dq` son los inversos de `e` modulo `p - 1` y `q - 1`, reducidos, y `qi` el de `q` modulo `p`: lo mismo que
    /// recalcularlos desde `p`, `q` y `e` y compararlos.
    fn coherente(&self) -> bool {
        let Some(e) = Num::de_bytes(1, &self.e) else { return false };
        let exponente = |f: &Mont, df: &Num| {
            let mut menos = Num::de(f.n(), f.m());
            menos[0] &= !1;
            let (_, resto) = dividir(&producto(df, &e), &menos);
            menor_bit(df, &menos) & igual_bit(&resto, &Num::de(f.n(), &[1]))
        };
        let (_, resto) = dividir(&producto(&self.qi, self.q.m()), self.p.m());
        let qi = menor_bit(&self.qi, self.p.m()) & igual_bit(&resto, &Num::de(self.p.n(), &[1]));
        black_box(exponente(&self.p, &self.dp) & exponente(&self.q, &self.dq) & qi) == 1
    }

    /// Un numero al azar menor que `n`, o `None` si el que sale no lo es (se descarta y se pide otro).
    fn menor_que_n(&self, b: &mut [u8], azar: &mut Azar) -> Result<Option<Num>, Error> {
        azar(b)?;
        b[0] &= 0xff >> (8 * self.k - self.bits);
        let r = Num::de_bytes(self.n.n(), b).ok_or_else(|| op_err(()))?;
        Ok((black_box(menor_bit(&r, self.n.m())) == 1).then_some(r))
    }

    /// Cegado de la base: con `r` al azar e invertible, `c r^e` y `r^-1` (este en la forma de Montgomery). Sin azar no
    /// hay operacion.
    ///
    /// El inverso se saca de `r s`, con otro `s` al azar: `r^-1 = s (r s)^-1`. Asi puede ir en tiempo variable, que es
    /// varias veces mas rapido, porque `r s` no dice nada de `r`.
    fn cegar(&self, c: &[u64], azar: &mut Azar) -> Result<(Num, Num), Error> {
        let mut b = Secret(vec![0; self.k]);
        for _ in 0..INTENTOS {
            let Some(r) = self.menor_que_n(&mut b.0, azar)? else { continue };
            let Some(s) = self.menor_que_n(&mut b.0, azar)? else { continue };
            let s = self.n.entrar(&s);
            let mut rs = Num::cero(self.n.n());
            self.n.mul(&mut rs, &r, &s);
            let Some(inverso_de_rs) = inverso_impar_de_enmascarado(&rs, self.n.m()) else { continue };
            let mut inverso = Num::cero(self.n.n());
            self.n.mul(&mut inverso, &inverso_de_rs, &s);
            let re = self.n.potencia_exp_publico(&self.n.entrar(&r), &self.e);
            let mut cegado = Num::cero(self.n.n());
            self.n.mul(&mut cegado, c, &re);
            return Ok((cegado, self.n.entrar(&inverso)));
        }
        Err(Error::Operation("The random source did not produce a valid blinding factor"))
    }

    /// `x^df mod f`, con `x` de cualquier longitud.
    fn rama(f: &Mont, x: &[u64], df: &[u64]) -> Num {
        f.salir(&f.potencia(&f.entrar(&f.reducir(x)), df))
    }

    /// `c^d mod n` por CRT (RFC 8017, 5.1.2, con la formula de Garner).
    fn crt(&self, c: &[u64]) -> Num {
        let (m1, m2) = (Self::rama(&self.p, c, &self.dp), Self::rama(&self.q, c, &self.dq));
        let mut h = m1;
        self.p.restar(&mut h, &self.p.reducir(&m2));
        let mut hq = Num::cero(self.p.n());
        self.p.mul(&mut hq, &h, &self.p.entrar(&self.qi));
        let mut m = producto(&hq, self.q.m());
        sumar_si(&mut m, &m2, 1);
        // `m < n`: las palabras de mas estan a cero.
        Num::de(self.n.n(), &m[..self.n.n()])
    }

    /// La operacion privada sobre `c` (tantos bytes como el modulo, y menor que el): cegar, CRT, descegar y comprobar con
    /// la publica.
    fn operar(&self, c: &[u8], azar: &mut Azar) -> Result<Secret, Error> {
        if c.len() != self.k {
            return Err(op_err(()));
        }
        let c = Num::de_bytes(self.n.n(), c).ok_or_else(|| op_err(()))?;
        if black_box(menor_bit(&c, self.n.m())) != 1 {
            return Err(op_err(()));
        }
        let (cegado, descegar) = self.cegar(&c, azar)?;
        let mut s = Num::cero(self.n.n());
        self.n.mul(&mut s, &self.crt(&cegado), &descegar);
        let vuelta = self.n.salir(&self.n.potencia_exp_publico(&self.n.entrar(&s), &self.e));
        if black_box(igual_bit(&vuelta, &c)) != 1 {
            return Err(Error::Operation("The RSA private key operation failed its check"));
        }
        Ok(a_bytes(&s, self.k))
    }
}

/// MGF1 (RFC 8017, B.2.1) de `semilla`, sumada (XOR) a `out`.
fn mgf1_xor(h: Hash, semilla: &[u8], out: &mut [u8]) {
    let mut bloque = [0u8; 64];
    for (i, trozo) in (0u32..).zip(out.chunks_mut(h.len())) {
        resumir_en(h, &[semilla, &i.to_be_bytes()], &mut bloque[..h.len()]);
        for (o, m) in trozo.iter_mut().zip(bloque) {
            *o ^= m;
        }
    }
    wipe(&mut bloque);
}

fn resumir_en(h: Hash, partes: &[&[u8]], out: &mut [u8]) {
    let mut r = Resumen::nuevo(h);
    partes.iter().for_each(|p| r.update(p));
    r.finish_en(out);
}

/// EMSA-PSS-ENCODE (RFC 8017, 9.1.1) con `sal` bytes de sal, en los `k` bytes del modulo de `bits` bits.
fn codificar_pss(h: Hash, sal: usize, resumen: &[u8], bits: usize, azar: &mut Azar) -> Result<Secret, Error> {
    let (hl, k) = (h.len(), bits.div_ceil(8));
    let em_bits = bits - 1;
    let em_len = em_bits.div_ceil(8);
    if resumen.len() != hl || em_len < hl + 2 || sal > em_len - hl - 2 {
        return Err(op_err(()));
    }
    let mut em = Secret(vec![0; k]);
    let (db, cola) = em.0[k - em_len..].split_at_mut(em_len - hl - 1);
    let donde = db.len() - sal;
    azar(&mut db[donde..])?;
    db[donde - 1] = 1;
    resumir_en(h, &[&[0; 8], resumen, &db[donde..]], &mut cola[..hl]);
    cola[hl] = 0xbc;
    mgf1_xor(h, &cola[..hl], db);
    db[0] &= 0xff >> (8 * em_len - em_bits);
    Ok(em)
}

/// EME-OAEP (RFC 8017, 7.1.1, paso 2) de `datos` en `k` bytes. Error si no caben.
fn codificar_oaep(h: Hash, etiqueta: &[u8], datos: &[u8], k: usize, azar: &mut Azar) -> Result<Secret, Error> {
    let hl = h.len();
    if k < 2 * hl + 2 || datos.len() > k - 2 * hl - 2 {
        return Err(op_err(()));
    }
    let mut em = Secret(vec![0; k]);
    let (semilla, db) = em.0[1..].split_at_mut(hl);
    resumir_en(h, &[etiqueta], &mut db[..hl]);
    let donde = db.len() - datos.len();
    db[donde - 1] = 1;
    db[donde..].copy_from_slice(datos);
    azar(semilla)?;
    mgf1_xor(h, semilla, db);
    mgf1_xor(h, db, semilla);
    Ok(em)
}

/// EME-OAEP al reves (RFC 8017, 7.1.2, paso 3): donde empieza el mensaje en `em`, que queda destapado. Todo lo que
/// puede estar mal (el primer byte, el resumen de la etiqueta, el relleno de ceros y el separador) se junta sin ramas en
/// un solo valor: ni el tiempo ni el resultado dicen cual fallo.
fn descodificar_oaep(h: Hash, etiqueta: &[u8], em: &mut [u8]) -> Option<usize> {
    let hl = h.len();
    let mut esperado = [0u8; 64];
    resumir_en(h, &[etiqueta], &mut esperado[..hl]);
    let (primero, resto) = em.split_at_mut(1);
    let (semilla, db) = resto.split_at_mut(hl);
    mgf1_xor(h, db, semilla);
    mgf1_xor(h, semilla, db);
    let mut mal = u64::from(primero[0]);
    for (&a, &b) in db.iter().zip(&esperado[..hl]) {
        mal |= u64::from(a ^ b);
    }
    let (mut visto, mut separador) = (0u64, 0u64);
    for (i, &b) in (0u64..).zip(db.iter()).skip(hl) {
        let uno = cero_bit(u64::from(b ^ 1));
        let cero = cero_bit(u64::from(b));
        separador |= i & black_box(uno & (visto ^ 1)).wrapping_neg();
        mal |= (visto ^ 1) & (uno ^ 1) & (cero ^ 1);
        visto |= uno;
    }
    mal |= visto ^ 1;
    (black_box(mal) == 0).then_some(1 + hl + separador as usize + 1)
}

/// Palabras de pila que limpia [`borrar_pila`]: las mismas que en las curvas.
#[inline(never)]
fn borrar_pila() {
    let mut pila = [0u64; TRAMO];
    wipe_words(&mut pila);
}

fn clave_invalida() -> Error {
    Error::Data("Invalid RSA key")
}

#[inline(never)]
fn valida_en(clave: &RsaPrivate) -> bool {
    Privada::nueva(clave).is_some()
}

#[inline(never)]
fn comprobada_en(clave: &RsaPrivate) -> Result<RsaPrivate, Error> {
    if !Privada::nueva(clave).ok_or_else(clave_invalida)?.coherente() {
        return Err(Error::Data("The RSA private key is inconsistent"));
    }
    let k = clave;
    Ok(RsaPrivate { n: k.n.clone(), e: k.e.clone(), d: k.d.clone(), p: k.p.clone(), q: k.q.clone(), dp: k.dp.clone(), dq: k.dq.clone(), qi: k.qi.clone() })
}

#[inline(never)]
fn firmar_en(clave: &RsaPrivate, h: Hash, resumen: &[u8], relleno: RsaSignPad) -> Result<Vec<u8>, Error> {
    let k = Privada::nueva(clave).ok_or_else(clave_invalida)?;
    let em = match relleno {
        RsaSignPad::Pkcs1 => Secret(codificar_pkcs1(h, resumen, k.k).ok_or_else(|| op_err(()))?),
        RsaSignPad::Pss { salt } => codificar_pss(h, salt as usize, resumen, k.bits, &mut prim::random)?,
    };
    let mut firma = k.operar(&em.0, &mut prim::random)?;
    Ok(std::mem::take(&mut firma.0))
}

#[inline(never)]
fn cifrar_en(clave: &RsaPublic, h: Hash, etiqueta: &[u8], datos: &[u8]) -> Result<Vec<u8>, Error> {
    Publica::nueva(&clave.n, &clave.e).ok_or_else(clave_invalida)?;
    let (n, e) = (sin_ceros(&clave.n), sin_ceros(&clave.e));
    let em = codificar_oaep(h, etiqueta, datos, n.len(), &mut prim::random)?;
    let modulo = Num::de_bytes(n.len().div_ceil(8), n).ok_or_else(|| op_err(()))?;
    let modulo = Mont::nuevo(&modulo).ok_or_else(clave_invalida)?;
    // El primer byte de `em` es cero y el de `n` no: `em < n`.
    let m = Num::de_bytes(modulo.n(), &em.0).ok_or_else(|| op_err(()))?;
    let c = modulo.salir(&modulo.potencia_exp_publico(&modulo.entrar(&m), e));
    let mut out = a_bytes(&c, n.len());
    Ok(std::mem::take(&mut out.0))
}

#[inline(never)]
fn descifrar_en(clave: &RsaPrivate, h: Hash, etiqueta: &[u8], datos: &[u8]) -> Result<Vec<u8>, Error> {
    let k = Privada::nueva(clave).ok_or_else(clave_invalida)?;
    if k.k < 2 * h.len() + 2 {
        return Err(op_err(()));
    }
    let mut em = k.operar(datos, &mut prim::random)?;
    let inicio = descodificar_oaep(h, etiqueta, &mut em.0).ok_or_else(|| op_err(()))?;
    Ok(em.0[inicio..].to_vec())
}

#[inline(never)]
fn generar_en(bits: u32) -> Result<RsaPrivate, Error> {
    let clave = primos::generar(bits, &mut prim::random, &crate::hmac::stop_check())?;
    // Comprobacion de la pareja antes de entregarla: coherente, y lo que hace la privada lo deshace la publica.
    let k = Privada::nueva(&clave).filter(Privada::coherente).ok_or_else(|| op_err(()))?;
    let mut prueba = vec![0x5a; k.k];
    prueba[0] = 0;
    k.operar(&prueba, &mut prim::random)?;
    Ok(clave)
}

/// Si la privada tiene la forma que debe (limites, tamanos y `n = p q`).
pub(crate) fn valida(clave: &RsaPrivate) -> bool {
    let r = valida_en(clave);
    borrar_pila();
    r
}

/// La misma clave si sus parametros CRT son los que salen de `p`, `q` y `e` (lo que comprueba la importacion).
pub(crate) fn comprobada(clave: &RsaPrivate) -> Result<RsaPrivate, Error> {
    let r = comprobada_en(clave);
    borrar_pila();
    r
}

/// Firma PKCS #1 v1.5 o PSS de un resumen ya calculado con `h`.
pub(crate) fn firmar(clave: &RsaPrivate, h: Hash, resumen: &[u8], relleno: RsaSignPad) -> Result<Vec<u8>, Error> {
    let r = firmar_en(clave, h, resumen, relleno);
    borrar_pila();
    r
}

/// RSAES-OAEP-ENCRYPT.
pub(crate) fn cifrar_oaep(clave: &RsaPublic, h: Hash, etiqueta: &[u8], datos: &[u8]) -> Result<Vec<u8>, Error> {
    let r = cifrar_en(clave, h, etiqueta, datos);
    borrar_pila();
    r
}

/// RSAES-OAEP-DECRYPT. Todo fallo del texto cifrado o de su relleno da el mismo error.
pub(crate) fn descifrar_oaep(clave: &RsaPrivate, h: Hash, etiqueta: &[u8], datos: &[u8]) -> Result<Vec<u8>, Error> {
    let r = descifrar_en(clave, h, etiqueta, datos);
    borrar_pila();
    r
}

/// Genera una clave de `bits` bits (de 512 a 8192 en pasos de 64) con exponente 65537.
pub(crate) fn generar(bits: u32) -> Result<RsaPrivate, Error> {
    let r = generar_en(bits);
    borrar_pila();
    r
}

#[cfg(test)]
mod tests;
