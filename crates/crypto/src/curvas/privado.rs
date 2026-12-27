//! Lo de curvas que toca secretos: generar claves, la publica a partir de la privada, ECDH (SP 800-56A, 5.7.1.2) y
//! firmar ECDSA (FIPS 186-5, 6.4.1) con el nonce de RFC 6979 y azar anadido (3.6).
//!
//! **Tiempo:** sin ramas ni indices que dependan de la privada, del nonce o del secreto compartido. El producto escalar
//! usa ventanas fijas de 4 bits, siempre las mismas, y lee la tabla entera con mascaras. Solo se ramifica sobre lo que
//! es publico o acaba siendolo: que un candidato se rechace (no por cuanto) y que `r` o `s` salgan cero.
//!
//! **Borrado:** escalares y nonces van en tipos que se borran al soltarse, los puntos tambien, y cada operacion publica
//! limpia al salir la pila que uso ([`borrar_pila`]). Registros y copias fuera de ese tramo no se alcanzan desde Rust.

use std::hint::black_box;

use sillar_sys::crypto::{Curve, EcPrivate};

use super::{Curva, P256, P384, P521, Punto};
use crate::num;
use crate::prim::{self, HashKind, Hmac};
use crate::{Error, Secret, wipe_u64, wipe_words};

/// Candidatos antes de rendirse. Cada uno se rechaza como mucho con probabilidad 2^-32: con una fuente sana no se llega.
const INTENTOS: usize = 64;

/// Un escalar secreto, o un valor del que se deduce uno. No es `Copy` y se borra al soltarse.
struct Escalar<const N: usize>([u64; N]);

impl<const N: usize> Drop for Escalar<N> {
    fn drop(&mut self) {
        wipe_u64(&mut self.0);
    }
}

fn clave_invalida() -> Error {
    Error::Data("Invalid EC private key")
}

fn sin_candidato() -> Error {
    Error::Operation("The random source did not produce a valid scalar")
}

/// Llama a `$e` con `$c`, la curva `$curva`.
macro_rules! con_curva {
    ($curva:expr, $c:ident => $e:expr) => {
        match $curva {
            Curve::P256 => {
                let $c = &*P256;
                $e
            }
            Curve::P384 => {
                let $c = &*P384;
                $e
            }
            Curve::P521 => {
                let $c = &*P521;
                $e
            }
        }
    };
}

/// El HMAC del que salen los nonces: el SHA-2 de la fuerza de la curva, sea cual sea el del mensaje.
fn clase_de_nonce(curva: Curve) -> HashKind {
    match curva {
        Curve::P256 => HashKind::Sha256,
        Curve::P384 => HashKind::Sha384,
        Curve::P521 => HashKind::Sha512,
    }
}

/// El generador de candidatos a nonce de RFC 6979, 3.2 (es HMAC_DRBG de SP 800-90A).
struct Nonces {
    clase: HashKind,
    k: Secret,
    v: Secret,
}

impl Nonces {
    /// Pasos b a g. `extra` es el dato adicional de 3.6, detras de `bits2octets(h1)` en los pasos d y f.
    fn nuevo(clase: HashKind, x: &[u8], h1: &[u8], extra: &[u8]) -> Nonces {
        let largo = clase.output_len();
        let mut n = Nonces { clase, k: Secret(vec![0; largo]), v: Secret(vec![1; largo]) };
        n.actualizar(0, &[x, h1, extra]);
        n.actualizar(1, &[x, h1, extra]);
        n
    }

    /// `K = HMAC_K(V || sep || datos)` y `V = HMAC_K(V)`. Sin datos y con `sep = 0`, el paso tras un rechazo.
    fn actualizar(&mut self, sep: u8, datos: &[&[u8]]) {
        let mut m = Hmac::new(self.clase, &self.k.0);
        m.update(&self.v.0);
        m.update(&[sep]);
        for d in datos {
            m.update(d);
        }
        self.k = Secret(m.finish());
        self.paso();
    }

    fn paso(&mut self) {
        self.v = Secret(prim::hmac(self.clase, &self.k.0, &self.v.0));
    }

    /// Paso h: los primeros bytes de `T = V_1 || V_2 || ...`.
    fn llenar(&mut self, t: &mut [u8]) {
        for trozo in t.chunks_mut(self.clase.output_len()) {
            self.paso();
            trozo.copy_from_slice(&self.v.0[..trozo.len()]);
        }
    }
}

impl<const N: usize> Curva<N> {
    /// El escalar privado de `d` (big-endian, del tamano de la curva) si esta en `[1, n - 1]`. Solo se sabe si se
    /// rechaza, no por que ni por cuanto.
    fn escalar_secreto(&self, d: &[u8]) -> Option<Escalar<N>> {
        if d.len() != self.largo {
            return None;
        }
        let mut v = Escalar([0; N]);
        let cabe = num::de_bytes(&mut v.0, d);
        let vale = u8::from(cabe) & u8::from(!num::es_cero(&v.0)) & u8::from(num::menor(&v.0, self.n.m()));
        (black_box(vale) == 1).then_some(v)
    }

    fn escalar_a_bytes(&self, v: &[u64; N]) -> Secret {
        let mut b = Secret(vec![0; self.largo]);
        num::a_bytes(v, &mut b.0);
        b
    }

    /// `k Q`, con `tabla` = `0 Q .. 15 Q`: en cada ventana cuatro doblados y una suma (las formulas completas valen
    /// tambien para sumar el infinito), y el sumando se elige recorriendo las 16 entradas.
    fn multiplicar(&self, k: &Escalar<N>, tabla: &[Punto<N>; 16]) -> Punto<N> {
        let mut r = self.infinito();
        for i in (0..num::bits_publico(self.n.m()).div_ceil(4)).rev() {
            for _ in 0..4 {
                r = self.doblar(&r);
            }
            let digito = k.0[i / 16] >> (4 * (i % 16)) & 15;
            let mut t = self.infinito();
            for (j, p) in (0u64..).zip(tabla) {
                // 1 si `digito == j` (los dos menores que 16).
                let es = (digito ^ j).wrapping_sub(1) >> 63;
                num::elegir(&mut t.x, &p.x, es);
                num::elegir(&mut t.y, &p.y, es);
                num::elegir(&mut t.z, &p.z, es);
            }
            r = self.sumar(&r, &t);
        }
        r
    }

    /// Coordenadas afines de un punto que no es el del infinito (`None` si lo es), fuera de la forma de Montgomery.
    fn a_afin(&self, q: &Punto<N>) -> Option<(Escalar<N>, Escalar<N>)> {
        if num::es_cero(&q.z) {
            return None;
        }
        let f = &self.p;
        // `p` es primo y publico: el tiempo del inverso no depende de `Z`.
        let inverso = Escalar(f.inverso_primo_publico(&q.z));
        let x = Escalar(f.salir(&f.mul(&q.x, &inverso.0)));
        let y = Escalar(f.salir(&f.mul(&q.y, &inverso.0)));
        Some((x, y))
    }

    fn clave(&self, d: &Escalar<N>) -> Result<EcPrivate, Error> {
        // `d` esta en `[1, n - 1]` y `G` tiene orden `n`: `d G` no es el infinito.
        let (x, y) = self.a_afin(&self.multiplicar(d, &self.tabla_g)).ok_or_else(clave_invalida)?;
        let mut d_bytes = self.escalar_a_bytes(&d.0);
        let (mut bx, mut by) = (vec![0; self.largo], vec![0; self.largo]);
        num::a_bytes(&x.0, &mut bx);
        num::a_bytes(&y.0, &mut by);
        Ok(EcPrivate { d: std::mem::take(&mut d_bytes.0), x: bx, y: by })
    }

    /// Muestreo por rechazo (FIPS 186-5, A.2.2; SP 800-56A, 5.6.1.2.2): tantos bits al azar como tiene `n`; si
    /// `c > n - 2` se descarta y `d = c + 1`.
    fn generar_escalar(&self, azar: &mut dyn FnMut(&mut [u8]) -> Result<(), Error>) -> Result<Escalar<N>, Error> {
        let mut b = Secret(vec![0; self.largo]);
        let sobran = 8 * self.largo - num::bits_publico(self.n.m());
        // `n` es impar: restar uno a la palabra baja no pide prestado.
        let mut limite = *self.n.m();
        limite[0] -= 1;
        for _ in 0..INTENTOS {
            azar(&mut b.0)?;
            b.0[0] &= 0xff >> sobran;
            let mut c = Escalar([0; N]);
            num::de_bytes(&mut c.0, &b.0);
            if num::menor(&c.0, &limite) {
                let mut uno = [0; N];
                uno[0] = 1;
                num::sumar(&mut c.0, &uno);
                return Ok(c);
            }
        }
        Err(sin_candidato())
    }

    fn acordar(&self, d: &[u8], x: &[u8], y: &[u8]) -> Result<Secret, Error> {
        let d = self.escalar_secreto(d).ok_or_else(clave_invalida)?;
        // Validacion completa de la clave ajena (SP 800-56A, 5.6.2.3.3; con cofactor 1 el orden no hace falta).
        let q = self.afin(x, y).ok_or(Error::Data("Invalid EC point"))?;
        let z = self.a_afin(&self.multiplicar(&d, &self.tabla(&q))).ok_or(Error::Operation("The shared secret is the point at infinity"))?;
        Ok(self.escalar_a_bytes(&z.0.0))
    }

    /// Firma con el nonce `k`, en `[1, n - 1]`; `None` si `r` o `s` salen cero.
    fn firmar_con_k(&self, d: &Escalar<N>, e: &[u64; N], k: &Escalar<N>) -> Option<Vec<u8>> {
        let n = &self.n;
        let (x, _) = self.a_afin(&self.multiplicar(k, &self.tabla_g))?;
        // `x < p < 2n`.
        let r = n.reducir_una(x.0);
        // `k^-1 R`; `n` es primo y publico.
        let inverso = Escalar(n.inverso_primo_publico(&n.entrar(&k.0)));
        let rd = Escalar(n.mul(&n.entrar(&r), &d.0));
        let suma = Escalar(n.sumar(e, &rd.0));
        let s = n.mul(&inverso.0, &suma.0);
        // Los dos son publicos.
        if num::es_cero(&r) | num::es_cero(&s) {
            return None;
        }
        let mut firma = vec![0; 2 * self.largo];
        let (fr, fs) = firma.split_at_mut(self.largo);
        num::a_bytes(&r, fr);
        num::a_bytes(&s, fs);
        Some(firma)
    }

    /// Un candidato a nonce (`largo` bytes de `T`): `bits2int`, los `bits(n)` de la izquierda sin reducir; `None` si no
    /// cae en `[1, n - 1]`.
    fn candidato_a_nonce(&self, t: &[u8]) -> Option<Escalar<N>> {
        let k = Escalar(self.de_la_izquierda(t));
        let en_rango = u8::from(!num::es_cero(&k.0)) & u8::from(num::menor(&k.0, self.n.m()));
        (black_box(en_rango) == 1).then_some(k)
    }

    /// Firma `r || s` con los nonces de RFC 6979 sobre el HMAC `clase` y el dato adicional `extra`. Con `extra` vacio es
    /// determinista: eso solo lo usan las pruebas, para los vectores.
    fn firmar(&self, d: &[u8], resumen: &[u8], clase: HashKind, extra: &[u8]) -> Result<Vec<u8>, Error> {
        if resumen.is_empty() {
            return Err(Error::Data("The digest is empty"));
        }
        let d = self.escalar_secreto(d).ok_or_else(clave_invalida)?;
        let e = self.entero_de_resumen(resumen);
        let x = self.escalar_a_bytes(&d.0);
        let mut nonces = Nonces::nuevo(clase, &x.0, &self.escalar_a_bytes(&e).0, extra);
        let mut t = Secret(vec![0; self.largo]);
        for _ in 0..INTENTOS {
            nonces.llenar(&mut t.0);
            if let Some(k) = self.candidato_a_nonce(&t.0)
                && let Some(firma) = self.firmar_con_k(&d, &e, &k)
            {
                return Ok(firma);
            }
            nonces.actualizar(0, &[]);
        }
        Err(sin_candidato())
    }
}

/// Palabras de pila que limpia [`borrar_pila`]: 32 KiB, el doble de lo mas hondo medido (15,3 KiB).
pub(crate) const TRAMO: usize = 4096;

/// Escribe ceros sobre la pila que dejan las operaciones de abajo: hay que llamarla desde la misma funcion que las
/// llamo, y ellas no pueden insertarse en esa funcion. Los temporales de la aritmetica (`[u64; N]` sin borrado) caen
/// en este tramo.
#[inline(never)]
fn borrar_pila() {
    let mut pila = [0u64; TRAMO];
    wipe_words(&mut pila);
}

#[inline(never)]
fn generar_en(curva: Curve) -> Result<EcPrivate, Error> {
    con_curva!(curva, c => c.clave(&c.generar_escalar(&mut prim::random)?))
}

#[inline(never)]
fn publica_en(curva: Curve, d: &[u8]) -> Result<EcPrivate, Error> {
    con_curva!(curva, c => c.clave(&c.escalar_secreto(d).ok_or_else(clave_invalida)?))
}

#[inline(never)]
fn acordar_en(curva: Curve, d: &[u8], x: &[u8], y: &[u8]) -> Result<Secret, Error> {
    con_curva!(curva, c => c.acordar(d, x, y))
}

#[inline(never)]
fn firmar_en(curva: Curve, d: &[u8], resumen: &[u8]) -> Result<Vec<u8>, Error> {
    // Azar del sistema en cada firma; sin el no se firma.
    let mut extra = Secret(vec![0; curva.size()]);
    prim::random(&mut extra.0)?;
    con_curva!(curva, c => c.firmar(d, resumen, clase_de_nonce(curva), &extra.0))
}

/// Genera una clave.
pub fn generar(curva: Curve) -> Result<EcPrivate, Error> {
    let r = generar_en(curva);
    borrar_pila();
    r
}

/// La clave completa a partir del escalar `d`, big-endian del tamano de la curva. Error si no esta en `[1, n - 1]`.
pub fn desde_privada(curva: Curve, d: &[u8]) -> Result<EcPrivate, Error> {
    let r = publica_en(curva, d);
    borrar_pila();
    r
}

/// ECDH: la abscisa de `d Q`. Valida siempre el punto ajeno `Q = (x, y)`.
pub fn ecdh(curva: Curve, clave: &EcPrivate, x: &[u8], y: &[u8]) -> Result<Secret, Error> {
    let r = acordar_en(curva, &clave.d, x, y);
    borrar_pila();
    r
}

/// Firma ECDSA `r || s` (IEEE P1363) de un resumen ya calculado. El nonce mezcla la privada, el resumen y azar nuevo del
/// sistema: un azar malo no lo repite entre mensajes distintos.
pub fn firmar_ecdsa(curva: Curve, clave: &EcPrivate, resumen: &[u8]) -> Result<Vec<u8>, Error> {
    let r = firmar_en(curva, &clave.d, resumen);
    borrar_pila();
    r
}

#[cfg(test)]
mod tests;
