//! Temporales en Windows: abiertos sin compartir y con borrado al cerrar.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

const ACCESS: u32 = 0x8000_0000 | 0x4000_0000 | 0x0001_0000; // GENERIC_READ | GENERIC_WRITE | DELETE
const TEMPORARY: u32 = 0x100; // FILE_ATTRIBUTE_TEMPORARY: a disco solo si falta memoria
const DELETE_ON_CLOSE: u32 = 0x0400_0000;

pub(super) fn create(path: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create_new(true).share_mode(0).access_mode(ACCESS).attributes(TEMPORARY).custom_flags(DELETE_ON_CLOSE);
    o.open(path)
}

pub(super) fn write_at(file: &File, data: &[u8], at: u64) -> io::Result<usize> {
    file.seek_write(data, at)
}

pub(super) fn read_at(file: &File, out: &mut [u8], at: u64) -> io::Result<usize> {
    file.seek_read(out, at)
}

#[cfg(test)]
pub(super) mod tests {
    /// El temporal abierto se ve en su carpeta, y no se deja abrir.
    pub(in super::super) const NAMES_WHILE_OPEN: usize = 1;
}
