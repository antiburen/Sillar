//! Que camino siguen las primitivas que tienen dos: con instrucciones de la CPU (AES-NI, PCLMULQDQ y las extensiones SHA,
//! en `sillar-arch`) o portatil, que es el unico en una CPU sin ellas y en otra arquitectura. Cada clave o resumen lo
//! elige al crearse, y cada instruccion por separado.
//!
//! Solo en las pruebas (`cfg(test)` o la funcion `pruebas`) se puede forzar: [`con_camino`] en el hilo que la llama, o la
//! variable `SILLAR_CRIPTO_CPU=portatil` en todo el proceso.

#[cfg(target_arch = "x86_64")]
pub(super) use sillar_arch::{
    aes, ghash, sha,
    simd::{AesNi, Pclmulqdq, ShaNi},
};
#[cfg(not(target_arch = "x86_64"))]
pub(super) use sin_instrucciones::{AesNi, Pclmulqdq, ShaNi, aes, ghash, sha};

#[cfg(any(test, feature = "pruebas"))]
pub use pruebas::{Camino, con_camino, en_cada_camino};

/// Si las pruebas han apartado las instrucciones.
fn apartadas() -> bool {
    #[cfg(any(test, feature = "pruebas"))]
    return pruebas::actual() == Camino::Portatil;
    #[cfg(not(any(test, feature = "pruebas")))]
    false
}

pub(super) fn aesni() -> Option<AesNi> {
    AesNi::detect().filter(|_| !apartadas())
}

pub(super) fn pclmulqdq() -> Option<Pclmulqdq> {
    Pclmulqdq::detect().filter(|_| !apartadas())
}

pub(super) fn shani() -> Option<ShaNi> {
    ShaNi::detect().filter(|_| !apartadas())
}

#[cfg(any(test, feature = "pruebas"))]
mod pruebas {
    use std::cell::Cell;
    use std::sync::LazyLock;

    /// `Cpu` usa las instrucciones que la CPU tenga; las que no, siguen portatiles.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Camino {
        Portatil,
        Cpu,
    }

    thread_local! {
        static FORZADO: Cell<Option<Camino>> = const { Cell::new(None) };
    }

    static DEL_ENTORNO: LazyLock<Camino> = LazyLock::new(|| {
        let v = std::env::var("SILLAR_CRIPTO_CPU").unwrap_or_default();
        match v.as_str() {
            "" => Camino::Cpu,
            "portatil" => {
                eprintln!("sillar-crypto: SILLAR_CRIPTO_CPU={v}");
                Camino::Portatil
            }
            _ => panic!("SILLAR_CRIPTO_CPU: {v:?} no es `portatil`"),
        }
    });

    pub(super) fn actual() -> Camino {
        FORZADO.get().unwrap_or_else(|| *DEL_ENTORNO)
    }

    /// Lo que `f` cree en este hilo sigue el camino `c`.
    pub fn con_camino<R>(c: Camino, f: impl FnOnce() -> R) -> R {
        struct Antes(Option<Camino>);
        impl Drop for Antes {
            fn drop(&mut self) {
                FORZADO.set(self.0);
            }
        }
        let _antes = Antes(FORZADO.replace(Some(c)));
        f()
    }

    /// `f` una vez por cada camino.
    pub fn en_cada_camino(mut f: impl FnMut(Camino)) {
        for c in [Camino::Portatil, Camino::Cpu] {
            con_camino(c, || f(c));
        }
    }
}

/// En otras arquitecturas no hay justificantes: los tipos no tienen valores y los nucleos no se pueden llamar.
#[cfg(not(target_arch = "x86_64"))]
mod sin_instrucciones {
    macro_rules! justificante {
        ($($n:ident),+) => {$(
            #[derive(Clone, Copy)]
            pub enum $n {}
            impl $n {
                pub fn detect() -> Option<$n> {
                    None
                }
            }
        )+};
    }
    justificante!(AesNi, Pclmulqdq, ShaNi);

    pub mod aes {
        use super::AesNi;
        pub fn cifrar(t: AesNi, _: &[[u8; 16]], _: &mut [[u8; 16]]) {
            match t {}
        }
        pub fn descifrar(t: AesNi, _: &[[u8; 16]], _: &mut [[u8; 16]]) {
            match t {}
        }
        pub fn invertir(t: AesNi, _: &[[u8; 16]], _: &mut [[u8; 16]]) {
            match t {}
        }
        pub fn ctr32(t: AesNi, _: &[[u8; 16]], _: &[u8; 16], _: u32, _: &mut [u8]) {
            match t {}
        }
    }

    pub mod ghash {
        use super::Pclmulqdq;
        pub type Tabla = [[u8; 16]; 8];
        pub fn preparar(t: Pclmulqdq, _: &[u8; 16], _: &mut Tabla) {
            match t {}
        }
        pub fn acumular(t: Pclmulqdq, _: &Tabla, _: &mut [u8; 16], _: &[u8]) {
            match t {}
        }
    }

    pub mod sha {
        use super::ShaNi;
        pub fn sha256(t: ShaNi, _: &mut [u32; 8], _: &[[u8; 64]], _: &[u32; 64]) {
            match t {}
        }
        pub fn sha1(t: ShaNi, _: &mut [u32; 5], _: &[[u8; 64]]) {
            match t {}
        }
    }
}
