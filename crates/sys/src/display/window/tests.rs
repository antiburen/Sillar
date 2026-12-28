//! Lo de las ventanas que usa piezas privadas; contra el compositor de mentira, en `tests/window_linux.rs`.

use super::*;
use std::os::fd::AsRawFd;

#[test]
fn without_a_compositor_there_is_no_loop_and_the_rest_says_it_is_missing() {
    let kind = |e: io::Error| e.kind();
    let env = |name: &str| (name == "XDG_RUNTIME_DIR").then(|| "/no/existe".into());
    assert_eq!(display::connect_with(env).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(display::connect_with(|_| None).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(EventLoop::over(|| display::connect_with(env)).err().map(kind), Some(io::ErrorKind::Unsupported));
    // El fallo no deja el hilo marcado como si tuviera bucle.
    assert_eq!(EventLoop::over(|| display::connect_with(env)).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(clipboard::get_text().err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(dialog::open_files(None, "", &[], false).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert!(!dialog::message("", "", dialog::Buttons::Ok));
    assert!(!auth::available());
}

#[test]
fn only_regular_files_of_a_bounded_size_are_read() {
    let dir = std::env::temp_dir().join(format!("sillar-sys-display-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("datos");
    std::fs::write(&file, b"12345").unwrap();
    let read = |path: &std::path::Path, max| display::read_data(path.to_str().unwrap(), max);
    assert_eq!(read(&file, 5), Some(b"12345".to_vec()));
    assert_eq!(read(&file, 4), None);
    // Una tuberia no se lee, ni siquiera con quien pueda escribir en ella.
    let (pipe, _writer) = std::io::pipe().unwrap();
    assert_eq!(read(std::path::Path::new(&format!("/proc/self/fd/{}", pipe.as_raw_fd())), 5), None);
    assert_eq!(read(&dir, 5), None);
    assert_eq!(read(std::path::Path::new("/dev/zero"), 5), None);
    assert_eq!(read(&dir.join("no"), 5), None);
    std::fs::remove_dir_all(&dir).unwrap();
}
