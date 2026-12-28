//! Lo de las ventanas que usa piezas privadas; contra el compositor de mentira, en las pruebas de `sillar-sys`
//! (`tests/window_linux.rs`).

use super::*;
use crate::wayland_socket;
use crate::window::{Memory, Received};
use std::any::Any;
use std::os::fd::{AsRawFd, OwnedFd};

/// Sin compositor no se llega a pedir nada al nucleo.
struct Unused;

impl Kernel for Unused {
    fn euid(&self) -> u32 {
        unreachable!()
    }
    fn stream_fds(&self) -> usize {
        unreachable!()
    }
    fn set_nonblocking(&self, _: &OwnedFd) -> io::Result<()> {
        unreachable!()
    }
    fn send_stream(&self, _: &UnixStream, _: &[u8], _: &[OwnedFd]) -> io::Result<usize> {
        unreachable!()
    }
    fn receive_stream(&self, _: &UnixStream, _: &mut [u8], _: &mut Vec<OwnedFd>) -> io::Result<usize> {
        unreachable!()
    }
    fn wait_stream(&self, _: &UnixStream, _: bool, _: &UnixStream, _: &[(i32, bool)], _: Option<Duration>) -> io::Result<(bool, bool, bool)> {
        unreachable!()
    }
    fn create_memory(&self, _: usize) -> io::Result<(Box<dyn Memory>, OwnedFd)> {
        unreachable!()
    }
    fn listen(&self, _: &str, _: usize, _: Box<dyn FnMut(Box<dyn Received>) -> bool + Send>) -> io::Result<Box<dyn Any>> {
        unreachable!()
    }
}

#[test]
fn without_a_compositor_there_is_no_loop_and_the_rest_says_it_is_missing() {
    let kind = |e: io::Error| e.kind();
    let env = |name: &str| (name == "XDG_RUNTIME_DIR").then(|| "/no/existe".into());
    assert_eq!(wayland_socket(env).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(wayland_socket(|_| None).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(EventLoop::over(&Unused, || wayland_socket(env)).err().map(kind), Some(io::ErrorKind::Unsupported));
    // El fallo no deja el hilo marcado como si tuviera bucle.
    assert_eq!(EventLoop::over(&Unused, || wayland_socket(env)).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(clipboard::get_text().err().map(kind), Some(io::ErrorKind::Unsupported));
    assert_eq!(dialog::open_files(None, "", &[], false).err().map(kind), Some(io::ErrorKind::Unsupported));
    assert!(!dialog::message("", "", dialog::Buttons::Ok));
}

#[test]
fn only_regular_files_of_a_bounded_size_are_read() {
    let dir = std::env::temp_dir().join(format!("sillar-desktop-display-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("datos");
    std::fs::write(&file, b"12345").unwrap();
    let read = |path: &std::path::Path, max| crate::read_data(path.to_str().unwrap(), max);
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
