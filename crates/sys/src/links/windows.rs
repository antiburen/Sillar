//! Windows: las llamadas de siempre.

use super::Pinned;
use std::fs::File;
use std::io;
use std::path::Path;

pub(super) fn open(path: &Path) -> io::Result<File> {
    File::open(path)
}

pub(super) fn pin(path: &Path) -> io::Result<Pinned> {
    Ok(Pinned { path: path.to_path_buf(), _folder: None })
}
