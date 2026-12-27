//! Aleatoriedad del sistema: CNG en Windows y `getrandom` en Linux (no abre archivos, asi que vale con el proceso
//! aislado). Sin azar hay error; nunca un sustituto.

use std::io;

#[cfg(target_os = "linux")]
use sillar_sys_ffi::linux as os;
#[cfg(windows)]
use sillar_sys_ffi::w32 as os;

/// Rellena `buf` con bytes aleatorios criptograficamente seguros.
pub fn bytes(buf: &mut [u8]) -> io::Result<()> {
    // La llamada de Windows cuenta en 32 bits.
    buf.chunks_mut(1 << 30).try_for_each(os::random_bytes)
}

/// Un `u64` al azar.
pub fn u64() -> io::Result<u64> {
    os::random_u64()
}

#[cfg(test)]
mod tests {
    #[test]
    fn hay_azar() {
        let (mut a, mut b) = ([0u8; 64], [0u8; 64]);
        super::bytes(&mut a).unwrap();
        super::bytes(&mut b).unwrap();
        assert_ne!(a, b);
        assert_ne!(super::u64().unwrap(), super::u64().unwrap());
        super::bytes(&mut []).unwrap();
    }
}
