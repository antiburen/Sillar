//! Temporales en Linux: un archivo sin nombre. Se crea (solo para su usuario) y se le quita el
//! nombre en el acto, asi que nadie lo abre despues y el nucleo lo suelta con el ultimo
//! descriptor. Entre lo uno y lo otro solo el propio usuario podria verlo; si el proceso muere
//! justo ahi, lo quita el barrido.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::FileExt;
use std::path::Path;

pub(super) fn create(path: &Path) -> io::Result<File> {
    let file = crate::system::private(OpenOptions::new().read(true).write(true).create_new(true)).open(path)?;
    std::fs::remove_file(path)?;
    Ok(file)
}

pub(super) fn write_at(file: &File, data: &[u8], at: u64) -> io::Result<usize> {
    file.write_at(data, at)
}

pub(super) fn read_at(file: &File, out: &mut [u8], at: u64) -> io::Result<usize> {
    file.read_at(out, at)
}

#[cfg(test)]
pub(super) mod tests {
    /// No hay nombre que ver.
    pub(in super::super) const NAMES_WHILE_OPEN: usize = 0;
}
