//! Lanza hijos reales aislados y comprueba, desde dentro y desde fuera, lo que pueden y no pueden.
//!
//! El mismo binario de prueba hace de hijo: `child_entry` no hace nada salvo que el proceso haya
//! sido lanzado por `sandbox::launch`. Todas necesitan poder usar espacios de usuario: donde el
//! sistema no deja (Ubuntu 23.10 en adelante, sin perfil de AppArmor para el binario) fallan.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
#![allow(clippy::disallowed_methods)] // en pruebas no hay renderers en creacion

use sillar_sys::ipc::{Channel, FrozenMemory, IpcError, Limits, SharedAccess, SharedHandle, SharedMemory};
use sillar_sys::sandbox::{self, SIGNALED, SandboxConfig, SandboxedProcess};
use sillar_sys_ffi::linux as libc;
use sillar_sys_ffi::linux_jail as k;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::time::{Duration, Instant};

const SHM_LEN: usize = 64 * 1024;
const PATIENCE: Duration = Duration::from_secs(120);
/// Muerto por el filtro (`SIGSYS`), por un fallo de memoria o `abort` (`SIGSEGV`) y por `kill`.
const BY_FILTER: u32 = SIGNALED + 31;
const BY_FAULT: u32 = SIGNALED + 11;
const BY_KILL: u32 = SIGNALED + 9;

/// Una llamada cruda: el valor, o menos el numero de error.
fn call(number: i64, a: [u64; 6]) -> i64 {
    // SAFETY: las sondas dan numeros, punteros nulos o a datos que viven durante la llamada; las que
    // el filtro deja pasar no escriben fuera de lo que se les da.
    let r = unsafe { libc::syscall(number, a[0], a[1], a[2], a[3], a[4], a[5]) };
    if r == -1 { -i64::from(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)) } else { r }
}

// ------------------------------------------------------------------------------------------ hijo

/// Lo que el filtro no deja pasar: cada una ha de matar al proceso. (nombre, numero, argumentos).
/// Ninguna manda una senal distinta de 0 ni nombra a `-1`.
fn forbidden(parent: u64) -> Vec<(&'static str, i64, [u64; 6])> {
    const NONE: u64 = u64::MAX;
    let n = |name, number, a: u64, b: u64, c: u64| (name, number, [a, b, c, 0, 0, 0]);
    vec![
        n("socket_inet", 41, 2, 1, 0),
        n("socket_unix", 41, 1, 1, 0),
        n("socketpair", 53, 1, 1, 0),
        n("connect", 42, 3, 0, 0),
        n("bind", 49, 3, 0, 0),
        n("listen", 50, 3, 0, 0),
        n("accept", 43, 3, 0, 0),
        n("recvfrom", 45, 3, 0, 0),
        n("getsockopt", 55, 3, 0, 0),
        ("sendto_con_destino", 44, [3, 0, 0, 0, 1, 16]),
        ("sendto_fuera_de_banda", 44, [3, 0, 0, 1, 0, 0]),
        ("recvmsg_fuera_de_banda", 47, [3, 0, 1, 0, 0, 0]),
        n("sendmsg", 46, 3, 0, 0),
        ("mmap_compartida_anonima", 9, [0, 4096, 3, 0x21, NONE, 0]),
        ("mmap_que_crece_hacia_abajo", 9, [0, 4096, 3, 0x122, NONE, 0]),
        n("fork", 57, 0, 0, 0),
        n("vfork", 58, 0, 0, 0),
        n("clone_proceso", 56, 17, 0, 0),
        n("clone_espacio", 56, 0x1000_0000 | 17, 0, 0),
        n("execve", 59, 0, 0, 0),
        n("execveat", 322, NONE, 0, 0),
        n("kill_propio", 62, 1, 0, 0),
        n("kill_padre", 62, parent, 0, 0),
        n("tkill", 200, 2, 0, 0),
        n("futex_con_herencia_de_prioridad", 202, 0, 6, 0),
        n("futex_reencolar", 202, 0, 3, 0),
        n("tgkill_ajeno", 234, 2, 2, 0),
        n("rt_sigqueueinfo", 129, parent, 0, 0),
        n("pidfd_open", 434, parent, 0, 0),
        n("pidfd_send_signal", 424, 3, 0, 0),
        n("pidfd_getfd", 438, 3, 0, 0),
        n("ptrace", 101, 16, parent, 0),
        n("process_vm_readv", 310, parent, 0, 0),
        n("process_vm_writev", 311, parent, 0, 0),
        n("unshare", 272, 0x1000_0000, 0, 0),
        n("setns", 308, 3, 0, 0),
        n("mount", 165, 0, 0, 0),
        n("umount2", 166, 0, 0, 0),
        n("pivot_root", 155, 0, 0, 0),
        n("chroot", 161, 0, 0, 0),
        n("fsopen", 430, 0, 0, 0),
        n("open_tree", 428, NONE, 0, 0),
        n("move_mount", 429, NONE, 0, 0),
        n("open_by_handle_at", 304, NONE, 0, 0),
        n("chdir", 80, 0, 0, 0),
        n("mkdir", 83, 0, 0, 0),
        n("unlink", 87, 0, 0, 0),
        n("rename", 82, 0, 0, 0),
        n("symlink", 88, 0, 0, 0),
        n("mknod", 133, 0, 0, 0),
        n("chmod", 90, 0, 0, 0),
        n("fchmod", 91, 3, 0o666, 0),
        n("ftruncate", 77, 3, 0, 0),
        n("dup", 32, 0, 0, 0),
        n("pipe2", 293, 0, 0, 0),
        n("fcntl_dupfd", 72, 0, 0, 10),
        n("capset", 126, 0, 0, 0),
        n("setrlimit", 160, 2, 0, 0),
        n("prlimit_poner", 302, 0, 2, 1),
        n("prlimit_otro", 302, parent, 2, 0),
        n("prctl_volcable", 157, 4, 1, 0),
        n("prctl_pdeathsig", 157, 1, 0, 0),
        n("seccomp", 317, 1, 0, 0),
        n("memfd_create", 319, 0, 0, 0),
        n("io_uring_setup", 425, 1, 0, 0),
        n("bpf", 321, 0, 0, 0),
        n("userfaultfd", 323, 0, 0, 0),
        n("keyctl", 250, 0, 0, 0),
        n("add_key", 248, 0, 0, 0),
        n("perf_event_open", 298, 0, 0, 0),
        ("mmap_escribible_y_ejecutable", 9, [0, 4096, 7, 0x22, NONE, 0]),
        ("mmap_ejecutable", 9, [0, 4096, 5, 0x22, NONE, 0]),
        n("mprotect_ejecutable", 10, 0, 4096, 5),
        n("x32", 0x4000_0000 | 39, 0, 0, 0),
        n("reboot", 169, 0, 0, 0),
        n("uname", 63, 0, 0, 0),
    ]
}

/// Lo que contesta con un error en vez de matar: (nombre, numero, argumentos, error).
fn refused() -> Vec<(&'static str, i64, [u64; 6], i64)> {
    const NONE: u64 = u64::MAX;
    let path = c"/etc/passwd".as_ptr() as u64;
    let cwd = -100i64 as u64;
    vec![
        ("open", 2, [path, 0, 0, 0, 0, 0], 13),
        ("open_para_crear", 2, [c"/nuevo".as_ptr() as u64, 0o101, 0o600, 0, 0, 0], 13),
        ("openat", 257, [cwd, path, 0, 0, 0, 0], 13),
        ("openat2", 437, [cwd, path, 0, 24, 0, 0], 13),
        ("stat", 4, [path, 0, 0, 0, 0, 0], 13),
        ("statx", 332, [cwd, path, 0, 0, 0, 0], 13),
        ("access", 21, [path, 0, 0, 0, 0, 0], 13),
        ("readlink", 89, [c"/proc/self/exe".as_ptr() as u64, 0, 0, 0, 0, 0], 13),
        ("ioctl_tiocsti", 16, [0, 0x5412, path, 0, 0, 0], 25),
        ("clone3", 435, [0, 0, 0, 0, 0, 0], 38),
        ("mprotect_solo_lectura", 10, [0, 0, 1, 0, 0, 0], 1),
        ("mprotect_sin_acceso", 10, [0, 0, 0, 0, 0, 0], 1),
        ("madvise_juntar_paginas", 28, [0, 0, 12, 0, 0, 0], 22),
        ("llamada_nueva", 500, [0, 0, 0, 0, 0, 0], 38),
        ("getpriority_ajena", 140, [0, 2, 0, 0, 0, 0], 1),
        ("setpriority_ajena", 141, [0, 2, 0, 0, 0, 0], 1),
        ("sched_ajeno", 145, [2, NONE, 0, 0, 0, 0], 1),
    ]
}

fn open_descriptors() -> Vec<u64> {
    // `F_GETFD`: 72.
    (0..4096).filter(|&fd| call(72, [fd, 1, 0, 0, 0, 0]) >= 0).collect()
}

/// El dispositivo al que apunta un descriptor de caracteres (`st_rdev` de `struct stat`).
fn device(fd: u64) -> u64 {
    let mut stat = [0u64; 18];
    // `fstat`: 5.
    assert_eq!(call(5, [fd, stat.as_mut_ptr() as u64, 0, 0, 0, 0]), 0);
    stat[5]
}

fn survey(chan: &Channel) {
    let say = |name: &str, value: String| chan.send(format!("{name}|{value}").as_bytes()).unwrap();
    say("verify", format!("{:?}", sandbox::verify_current().map(|s| s.sealed.is_some() && s.pid_one && s.seccomp && s.no_new_privs)));
    say("media", sandbox::verify_current_media(sandbox::MediaProfile::Extensions).is_ok().to_string());
    say("estado", format!("{:?}", sandbox::current_status().unwrap()));
    say("pid", std::process::id().to_string());
    say("descriptores", format!("{:?}", open_descriptors()));
    say("nulos", format!("{:?}", [device(0), device(1), device(2)]));
    // `F_GETFD` del canal: `FD_CLOEXEC`.
    say("canal", call(72, [3, 1, 0, 0, 0, 0]).to_string());
    for (name, value) in std::env::vars_os() {
        say("entorno", format!("{}={}", name.to_string_lossy(), value.to_string_lossy()));
    }
    for (name, number, args, expected) in refused() {
        let got = call(number, args);
        say("error", format!("{name} {got} {}", -expected));
    }
    let blocked = [
        ("leer", std::fs::read("/etc/passwd").is_err()),
        ("listar_raiz", std::fs::read_dir("/").is_err()),
        ("listar_proc", std::fs::read_dir("/proc").is_err()),
        ("escribir", std::fs::write("/fuga", b"x").is_err()),
        ("datos", std::fs::metadata("/").is_err()),
        ("ejecutable", std::env::current_exe().is_err()),
    ];
    for (name, ok) in blocked {
        say("archivo", format!("{name} {ok}"));
    }
    say("memoria", format!("{}", sillar_sys::system::memory_status().is_ok_and(|m| m.total_physical > 0)));
    say("prioridad", format!("{:?}", sillar_sys::process::lower_current_thread().map_err(|e| e.kind())));
    say("azar", format!("{}", sillar_sys::random::u64().is_ok()));
    say("hora", format!("{:?}", sillar_sys::time::offsets_at(0).map(|o| o.total_minutes).map_err(|e| e.to_string())));
    // Hilos como los de los *workers* de una pagina: 16 con 4 MiB de pila, usada de verdad.
    let threads: Vec<_> = (0..16)
        .map(|i| {
            std::thread::Builder::new().stack_size(4 << 20).spawn(move || std::hint::black_box([i as u8; 3 << 20]).iter().map(|&b| b as usize).sum::<usize>())
        })
        .collect();
    let sum: usize = threads.into_iter().map(|t| t.unwrap().join().unwrap()).sum();
    say("hilos", sum.to_string());
    say("fin", String::new());
}

fn regions(chan: &Channel, mut parts: std::str::Split<'_, char>) {
    let mut handle = || SharedHandle(parts.next().unwrap().parse().unwrap());
    let (rw, ro, again, frozen) = (handle(), handle(), handle(), handle());
    let m = SharedMemory::open_received(rw, SHM_LEN, SharedAccess::ReadWrite).unwrap();
    let mut got = [0u8; 16];
    m.read(0, &mut got).unwrap();
    m.write(1024, b"respuesta-del-hijo").unwrap();
    m.atomic_u32(4096).unwrap().fetch_add(41, Ordering::AcqRel);
    let r = SharedMemory::open_received(ro, SHM_LEN, SharedAccess::ReadOnly).unwrap();
    let wrote = r.write(0, b"x").is_ok();
    // `mprotect` (10) a escribible una vista de un descriptor de solo lectura.
    let page = r.base_ptr() as u64;
    let protect = call(10, [page, 4096, 3, 0, 0, 0]);
    let upgraded = SharedMemory::open_received(again, SHM_LEN, SharedAccess::ReadWrite).is_ok();
    let f = FrozenMemory::from_broker(frozen, 4).unwrap();
    let said = format!("{}|{wrote}|{protect}|{upgraded}|{}", String::from_utf8_lossy(&got), String::from_utf8_lossy(f.as_ref()));
    chan.send(said.as_bytes()).unwrap();
}

fn child_main() -> ! {
    let Ok(chan) = sandbox::child_channel(Limits::default()) else { std::process::exit(3) };
    // El canal heredado se toma una sola vez.
    if sandbox::child_channel(Limits::default()).err().map(|e| e.kind()) != Some(std::io::ErrorKind::AlreadyExists) {
        std::process::exit(5);
    }
    // Un panico acaba el proceso y se cuenta, como en `release`.
    let chan = Arc::new(chan);
    let report = chan.clone();
    std::panic::set_hook(Box::new(move |info| {
        let _ = report.send(format!("panico|{info}").as_bytes());
        std::process::exit(101);
    }));
    loop {
        let Ok(order) = chan.recv() else { std::process::exit(4) };
        let order = String::from_utf8_lossy(&order).into_owned();
        let mut parts = order.split(' ');
        let verb = parts.next().unwrap_or("");
        let mut number = || parts.next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        match verb {
            "examen" => survey(&chan),
            "herencia" => {
                let mut blocked = u64::MAX;
                // `rt_sigprocmask` (14) sin conjunto nuevo: la mascara.
                assert_eq!(call(14, [0, 0, (&raw mut blocked) as u64, 8, 0, 0]), 0);
                chan.send(format!("{:?} {blocked}", open_descriptors()).as_bytes()).unwrap();
            }
            "regiones" => regions(&chan, parts),
            "eco" => chan.send(order.as_bytes()).unwrap(),
            "hora" => chan.send(time_report().as_bytes()).unwrap(),
            "sonda" => {
                let index = number() as usize;
                let (_, nr, args) = forbidden(number())[index];
                let r = call(nr, args);
                chan.send(format!("sobrevivio {r}").as_bytes()).unwrap();
            }
            "duerme" => loop {
                std::thread::sleep(Duration::from_secs(3600));
            },
            "aborta" => std::process::abort(),
            "desborda" => {
                let n = recurse(std::hint::black_box(0));
                chan.send(n.to_string().as_bytes()).unwrap();
            }
            "reserva" => {
                let mut v: Vec<u8> = Vec::new();
                let ok = v.try_reserve_exact(number() as usize).is_ok();
                chan.send(ok.to_string().as_bytes()).unwrap();
            }
            "hilos" => chan.send(threads_until_refused().to_string().as_bytes()).unwrap(),
            "toca" => {
                // Memoria usada de verdad, que se queda hasta el final.
                let touched = std::hint::black_box(vec![1u8; number() as usize]);
                chan.send(touched.len().to_string().as_bytes()).unwrap();
                std::mem::forget(touched);
            }
            "esquiva" => chan.send(mapped_by_taking_writing_away().to_string().as_bytes()).unwrap(),
            "pilas" => {
                let n = stacks();
                chan.send(n.to_string().as_bytes()).unwrap();
            }
            "sal" => std::process::exit(number() as i32),
            _ => std::process::exit(9),
        }
    }
}

/// Todo lo que se puede saber de la hora y la zona: ha de ser igual a los dos lados.
fn time_report() -> String {
    use sillar_sys::time::{ZoneDatabase, offsets_at, offsets_at_local, utc_to_local};
    let database = ZoneDatabase::open().expect("la base de zonas");
    let name = database.local_name();
    let mut out = format!("nombre {name:?}\n");
    // De antes de las zonas horarias a muy despues del ultimo cambio escrito, a los lados de
    // varios cambios, y en los extremos.
    let instants = [
        -8_640_000_000_000_000,
        -5_000_000_000_000,
        -2_208_988_800_000,
        -1_000_000_000_000,
        -773_280_000_000,
        -299_160_000_000,
        -37_000_000_000,
        0,
        174_657_600_000,
        1_711_846_799_999,
        1_711_846_800_000,
        1_729_990_799_999,
        1_729_990_800_000,
        2_140_000_000_000,
        4_103_654_400_000,
        4_119_292_800_000,
        8_640_000_000_000_000,
    ];
    for t in instants {
        out += &format!("{t}: {:?} {:?} {:?}\n", offsets_at(t).ok(), offsets_at_local(t).ok(), utc_to_local(t).ok().map(|l| l.time));
    }
    // Un ano entero, hora a hora y de una en una zona sin nombre tambien.
    let mut year = 0i64;
    for hour in 0..366 * 24 {
        let t = 1_704_067_200_000 + hour * 3_600_000;
        let (a, b) = (offsets_at(t).unwrap(), offsets_at_local(t).unwrap());
        year = year.wrapping_mul(31).wrapping_add(i64::from(a.total_minutes) + 7 * i64::from(a.dst_minutes) + 11 * i64::from(b.total_minutes));
    }
    out += &format!("2024 {year}\n");
    for zone in name.as_deref().into_iter().chain(["Europe/Madrid", "Australia/Lord_Howe", "Europe/Dublin", "America/Godthab", "Ninguna/Zona"]) {
        out += &format!("{zone}: {:?}\n", database.changes(zone, -5_364_662_400_000, 4_133_980_800_000, 1024));
    }
    out
}

#[allow(unconditional_recursion)]
fn recurse(n: u64) -> u64 {
    let frame = std::hint::black_box([n; 512]);
    recurse(n + 1) + frame[7]
}

/// Las pilas de una pagina al maximo, todas a la vez: 64 *workers* de 32 MiB, la de la pagina y dos
/// del compilador de guiones.
fn stacks() -> usize {
    let sizes: Vec<usize> = std::iter::repeat_n(32 << 20, 64).chain([64 << 20, 192 << 20, 192 << 20]).collect();
    let barrier = Arc::new(Barrier::new(sizes.len() + 1));
    let threads: Vec<_> = sizes
        .iter()
        .filter_map(|&size| {
            let barrier = barrier.clone();
            std::thread::Builder::new()
                .stack_size(size)
                .spawn(move || {
                    barrier.wait();
                })
                .ok()
        })
        .collect();
    let n = threads.len();
    if n == sizes.len() {
        barrier.wait();
        threads.into_iter().for_each(|t| t.join().unwrap());
    }
    n
}

/// Crea hilos que no acaban hasta que se niegue uno (o hasta 4096); los acaba y dice cuantos fueron.
fn threads_until_refused() -> usize {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let mut threads = Vec::new();
    while threads.len() < 4096 {
        let gate = gate.clone();
        let wait = move || drop(gate.1.wait_while(gate.0.lock().unwrap(), |open| !*open).unwrap());
        match std::thread::Builder::new().stack_size(64 << 10).spawn(wait) {
            Ok(t) => threads.push(t),
            Err(_) => break,
        }
    }
    let n = threads.len();
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    threads.into_iter().for_each(|t| t.join().unwrap());
    n
}

/// Pide tramos escribibles y les quita la escritura, para que dejen de contar, hasta que no haya
/// mas o pase de 16 GiB: cuanto ha llegado a tener.
fn mapped_by_taking_writing_away() -> u64 {
    const STEP: u64 = 256 << 20;
    let mut held = 0;
    while held < 64 * STEP {
        // `mmap` (9) privada y anonima, `mprotect` (10) a solo lectura.
        let at = call(9, [0, STEP, 3, 0x22, u64::MAX, 0]);
        if at < 0 {
            break;
        }
        held += STEP;
        call(10, [at as u64, STEP, 1, 0, 0, 0]);
    }
    held
}

#[test]
fn child_entry() {
    if sandbox::is_sandboxed_child() {
        child_main();
    }
}

// ----------------------------------------------------------------------------------------- padre

fn config() -> SandboxConfig {
    SandboxConfig {
        args: ["child_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect(),
        memory_limit: 2 << 30,
        limits: Limits { read_timeout: Some(PATIENCE), ..Limits::default() },
        ..SandboxConfig::default()
    }
}

fn start() -> (SandboxedProcess, Channel) {
    sandbox::launch(&config()).expect("el aislamiento debe poder aplicarse (falla cerrado)")
}

fn ask(chan: &Channel, order: &str) -> Result<String, IpcError> {
    chan.send(order.as_bytes())?;
    chan.recv().map(|m| String::from_utf8_lossy(&m).into_owned())
}

fn end(child: &SandboxedProcess) -> u32 {
    child.wait(Some(PATIENCE)).unwrap().expect("el hijo sigue vivo")
}

#[test]
fn a_child_is_contained() {
    // Cosas del navegador sin `O_CLOEXEC`, que no deben llegar al hijo.
    let secret = std::env::temp_dir().join(format!("sillar-secreto-{}", std::process::id()));
    std::fs::write(&secret, b"secreto").unwrap();
    let file = std::fs::File::open(&secret).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    // SAFETY: `F_DUPFD` (0) de descriptores abiertos a partir del 200.
    let leaked = unsafe { [libc::fcntl(file.as_raw_fd(), 0, 200), libc::fcntl(listener.as_raw_fd(), 0, 200)] };
    assert!(leaked.iter().all(|&fd| fd >= 200));
    let mut cfg = config();
    cfg.env = vec![("PEDIDA".into(), "si".into())];
    let (child, chan) = sandbox::launch(&cfg).unwrap();
    chan.send(b"examen").unwrap();
    let mut got: Vec<(String, String)> = Vec::new();
    loop {
        let m = String::from_utf8(chan.recv().expect("el hijo se ha caido")).unwrap();
        let (name, value) = m.split_once('|').unwrap();
        println!("{name}: {value}");
        if name == "fin" {
            break;
        }
        got.push((name.into(), value.into()));
    }
    std::fs::remove_file(&secret).unwrap();
    let all = |name: &str| got.iter().filter(|(n, _)| n == name).map(|(_, v)| v.as_str()).collect::<Vec<_>>();
    let one = |name: &str| *all(name).first().unwrap_or_else(|| panic!("falta {name}"));
    assert_eq!(one("verify"), "Ok(true)");
    assert_eq!(one("media"), "true");
    assert_eq!(one("pid"), "1");
    // Las tres estandar a `/dev/null` (1:3), el canal, las zonas y `/proc/meminfo`.
    assert_eq!(one("descriptores"), "[0, 1, 2, 3, 4, 5]");
    assert_eq!(one("nulos"), "[259, 259, 259]");
    assert_eq!(one("canal"), "1");
    let env: BTreeSet<&str> = all("entorno").iter().map(|e| e.split('=').next().unwrap()).collect();
    // `TZ`, con el nombre de la zona del equipo si su archivo es el de una de la base.
    let named = sillar_sys::time::ZoneDatabase::open().and_then(|d| d.local_name()).is_some();
    let mut expected = BTreeSet::from(["PEDIDA", "SILLAR_SANDBOX"]);
    expected.extend(named.then_some("TZ"));
    assert_eq!(env, expected);
    assert_eq!(all("error").len(), refused().len());
    for e in all("error") {
        let mut parts = e.split(' ');
        let (name, got, expected) = (parts.next().unwrap(), parts.next(), parts.next());
        assert_eq!(got, expected, "{name}");
    }
    assert_eq!(all("archivo").len(), 6);
    for f in all("archivo") {
        assert!(f.ends_with(" true"), "{f}");
    }
    assert_eq!(one("memoria"), "true");
    assert_eq!(one("prioridad"), "Ok(())");
    assert_eq!(one("azar"), "true");
    assert_eq!(one("hora"), format!("{:?}", sillar_sys::time::offsets_at(0).map(|o| o.total_minutes).map_err(|e| e.to_string())));
    assert_eq!(one("hilos"), ((0..16usize).sum::<usize>() * (3 << 20)).to_string());
    assert_eq!(ask(&chan, "eco ya").unwrap(), "eco ya");
    assert_eq!(ask(&chan, "sal 0").unwrap_err().to_string(), IpcError::Disconnected.to_string());
    assert_eq!(end(&child), 0);
}

#[test]
fn every_call_outside_the_list_kills() {
    let parent = u64::from(std::process::id());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    for (index, (name, ..)) in forbidden(parent).iter().enumerate() {
        let (child, chan) = start();
        let said = ask(&chan, &format!("sonda {index} {parent}"));
        assert!(said.is_err(), "{name}: {said:?}");
        assert_eq!(end(&child), BY_FILTER, "{name}");
    }
    assert!(listener.accept().is_err());
}

#[test]
fn regions_go_to_the_child_with_only_their_rights() {
    let (child, chan) = start();
    let rw = SharedMemory::create(SHM_LEN).unwrap();
    rw.write(0, b"hola-desde-padre").unwrap();
    rw.atomic_u32(4096).unwrap().store(1, Ordering::Release);
    let ro = SharedMemory::create(SHM_LEN).unwrap();
    let file = std::env::temp_dir().join(format!("sillar-fuente-{}", std::process::id()));
    std::fs::write(&file, b"fijo").unwrap();
    let frozen = FrozenMemory::open_file(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    let handles = [
        child.share(&rw, SharedAccess::ReadWrite).unwrap(),
        child.share(&ro, SharedAccess::ReadOnly).unwrap(),
        child.share(&ro, SharedAccess::ReadOnly).unwrap(),
        frozen.share_with(child.peer()).unwrap(),
    ];
    let order = handles.iter().fold("regiones".to_string(), |s, h| format!("{s} {}", h.0));
    // No escribe, `mprotect` da `EACCES` (-13) y no se abre con mas derechos de los dados.
    assert_eq!(ask(&chan, &order).unwrap(), "hola-desde-padre|false|-13|false|fijo");
    let mut back = [0u8; 18];
    rw.read(1024, &mut back).unwrap();
    assert_eq!((&back, rw.load_u32(4096).unwrap()), (b"respuesta-del-hijo", 42));
    drop(chan);
    assert_eq!(end(&child), 4);
    assert!(child.share(&rw, SharedAccess::ReadOnly).is_err(), "con el canal cerrado no se comparte");
}

#[test]
fn a_crash_never_looks_like_an_exit() {
    for (order, expected) in [("aborta", BY_FAULT), ("desborda", BY_FAULT), ("sal 7", 7)] {
        let (child, chan) = start();
        assert!(ask(&chan, order).is_err(), "{order}");
        assert_eq!(end(&child), expected, "{order}");
    }
    let (child, chan) = start();
    chan.send(b"duerme").unwrap();
    assert_eq!(child.wait(Some(Duration::from_millis(1))).unwrap(), None);
    child.kill().unwrap();
    assert_eq!(end(&child), BY_KILL);
    assert!(chan.recv().is_err());
}

fn proc_file(pid: u32, name: &str) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/{name}")).unwrap()
}

#[test]
fn from_outside_it_has_nothing() {
    let (a, chan_a) = start();
    let (b, chan_b) = start();
    assert_eq!(ask(&chan_a, "eco a").unwrap(), "eco a");
    assert_eq!(ask(&chan_b, "eco b").unwrap(), "eco b");
    for child in [&a, &b] {
        let pid = child.pid();
        let status = proc_file(pid, "status");
        for line in ["CapInh:\t0000000000000000", "CapPrm:\t0000000000000000", "CapEff:\t0000000000000000", "CapBnd:\t0000000000000000"] {
            assert!(status.contains(line), "{line}\n{status}");
        }
        assert!(status.contains("NoNewPrivs:\t1") && status.contains("Seccomp:\t2"), "{status}");
        assert_eq!(std::fs::read_dir(format!("/proc/{pid}/root")).unwrap().count(), 0);
        assert_eq!(proc_file(pid, "mountinfo").lines().count(), 1);
        assert_eq!(proc_file(pid, "oom_score_adj").trim(), "300");
        // Ni quien lo ha lanzado, del mismo usuario, puede abrir su memoria o su entorno.
        for name in ["mem", "environ"] {
            let opened = std::fs::File::open(format!("/proc/{pid}/{name}")).map(drop).map_err(|e| e.kind());
            assert_eq!(opened, Err(std::io::ErrorKind::PermissionDenied), "{name}");
        }
        let limits = proc_file(pid, "limits");
        for (name, soft, hard) in [("Max file size", "0", "0"), ("Max core file size", "0", "0"), ("Max open files", "1088", "1088")] {
            let line = limits.lines().find_map(|l| l.strip_prefix(name)).unwrap();
            let mut fields = line.split_whitespace();
            assert_eq!((fields.next(), fields.next()), (Some(soft), Some(hard)), "{name}");
        }
    }
    // Cada uno en sus espacios, tambien respecto al vecino.
    for name in ["user", "pid", "net", "ipc", "mnt", "uts", "cgroup"] {
        let of = |who: String| std::fs::read_link(format!("/proc/{who}/ns/{name}")).unwrap();
        let all = BTreeSet::from([of("self".into()), of(a.pid().to_string()), of(b.pid().to_string())]);
        assert_eq!(all.len(), 3, "{name}");
    }
    assert!(a.memory_usage().unwrap().working_set > 0);
    a.cpu_time().unwrap();
    assert_eq!(a.set_background(true).unwrap_err().kind(), std::io::ErrorKind::Unsupported);
    assert_eq!(a.set_realtime_media().unwrap_err().kind(), std::io::ErrorKind::Unsupported);
    let pid = a.pid();
    drop(a);
    assert!(!PathBuf::from(format!("/proc/{pid}")).exists(), "soltarlo lo mata y lo recoge");
    assert_eq!(ask(&chan_b, "eco sigo").unwrap(), "eco sigo");
}

#[test]
fn the_memory_limit_holds_and_can_be_raised() {
    let mut cfg = config();
    cfg.memory_limit = 256 << 20;
    let (child, chan) = sandbox::launch(&cfg).unwrap();
    let reserve = |bytes: u64| ask(&chan, &format!("reserva {bytes}")).unwrap();
    assert_eq!(reserve(1 << 30), "true", "el margen de las pilas");
    assert_eq!(reserve(4 << 30), "false");
    child.set_memory_limit(2 << 30).unwrap();
    assert_eq!(reserve(4 << 30), "true");
    child.set_memory_limit(256 << 20).unwrap();
    assert_eq!(reserve(4 << 30), "false");
    child.set_memory_limit(2 << 30).unwrap();
    assert_eq!(reserve(4 << 30), "true", "bajarlo no impide volver a subirlo");
    assert_eq!(child.set_memory_limit(64 << 30).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
}

#[test]
fn the_stacks_of_a_full_page_fit() {
    let (_child, chan) = start();
    assert_eq!(ask(&chan, "pilas").unwrap(), "67");
}

/// El nucleo cuenta lo pedido, no lo usado, y deja sitio a las pilas: el tope en uso lo vigila el
/// navegador.
#[test]
fn a_child_using_more_than_its_limit_is_killed() {
    for profile in [config(), sandbox::media_config(sandbox::MediaProfile::Extensions), sandbox::capture_config()] {
        let cfg = SandboxConfig { memory_limit: 64 << 20, ..SandboxConfig { args: config().args, limits: config().limits, ..profile } };
        let (child, chan) = sandbox::launch(&cfg).unwrap();
        let _ = chan.send(format!("toca {}", 512 << 20).as_bytes());
        assert_eq!(end(&child), BY_KILL);
    }
}

#[test]
fn a_lowered_limit_is_watched_too() {
    let mut cfg = config();
    cfg.memory_limit = 1 << 30;
    let (child, chan) = sandbox::launch(&cfg).unwrap();
    assert_eq!(ask(&chan, &format!("toca {}", 300 << 20)).unwrap(), (300 << 20).to_string());
    assert_eq!(child.wait(Some(Duration::ZERO)).unwrap(), None);
    child.set_memory_limit(64 << 20).unwrap();
    assert_eq!(end(&child), BY_KILL);
}

#[test]
fn taking_writing_away_does_not_free_the_memory_limit() {
    let mut cfg = config();
    cfg.memory_limit = 256 << 20;
    let (_child, chan) = sandbox::launch(&cfg).unwrap();
    let held: u64 = ask(&chan, "esquiva").unwrap().parse().unwrap();
    // El tope mas el margen de las pilas.
    assert!(held <= (256 << 20) + (3 << 30), "{held}");
}

#[test]
fn the_number_of_threads_is_capped_and_reaching_it_is_not_fatal() {
    let (_child, chan) = start();
    for _ in 0..2 {
        let threads: usize = ask(&chan, "hilos").unwrap().parse().unwrap();
        assert!((900..1024).contains(&threads), "{threads}");
    }
}

#[test]
fn a_child_launched_without_waiting_works() {
    let (child, chan) = sandbox::launch_without_waiting(&config()).unwrap();
    assert_eq!(ask(&chan, "eco ya").unwrap(), "eco ya");
    assert_eq!(child.wait(Some(Duration::ZERO)).unwrap(), None);
}

#[test]
fn launch_rejects_reserved_env() {
    for name in ["SILLAR_SANDBOX", "SILLAR_SANDBOX_TRACE", "A=B", ""] {
        let cfg = SandboxConfig { env: vec![(name.into(), "1".into())], ..config() };
        assert_eq!(sandbox::launch(&cfg).unwrap_err().kind(), std::io::ErrorKind::InvalidInput, "{name}");
    }
}

#[test]
fn a_child_outlives_the_thread_that_launched_it() {
    let (child, chan) = std::thread::spawn(start).join().unwrap();
    // El hilo ya no existe: si la senal de muerte colgara de el, el hijo habria muerto.
    for i in 0..50 {
        assert_eq!(ask(&chan, &format!("eco {i}")).unwrap(), format!("eco {i}"));
    }
    assert_eq!(child.wait(Some(Duration::ZERO)).unwrap(), None);
}

#[test]
fn many_children_at_once() {
    let threads: Vec<_> = (0..8)
        .map(|t| {
            std::thread::spawn(move || {
                for i in 0..6 {
                    let (child, chan) = start();
                    let order = format!("eco {t}-{i}");
                    assert_eq!(ask(&chan, &order).unwrap(), order);
                    // Mientras otros crean los suyos, procesos corrientes.
                    assert!(std::process::Command::new("true").status().unwrap().success());
                    if i % 2 == 0 {
                        drop(chan);
                        assert_eq!(end(&child), 4);
                    }
                }
            })
        })
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());
}

const AS_HEIR: &str = "SILLAR_TEST_HEIR";

/// Hace de navegador que hereda descriptores sin `O_CLOEXEC` en numeros bajos, senales bloqueadas y
/// un limite blando de descriptores corriente.
#[test]
fn heir_entry() {
    if std::env::var_os(AS_HEIR).is_none() {
        return;
    }
    // SIGUSR1 (10) y SIGTERM (15) bloqueadas en el hilo que hara crear el lanzador.
    let blocked: u64 = 1 << 9 | 1 << 14;
    assert_eq!(call(14, [0, (&raw const blocked) as u64, 0, 8, 0, 0]), 0);
    let (_child, chan) = start();
    assert_eq!(ask(&chan, "herencia").unwrap(), "[0, 1, 2, 3, 4, 5] 0");
    let limits = std::fs::read_to_string("/proc/self/limits").unwrap();
    let mut open = limits.lines().find_map(|l| l.strip_prefix("Max open files")).unwrap().split_whitespace();
    assert_eq!(open.next(), open.next(), "el navegador sube su limite blando");
    println!("\nheredado");
}

/// Ejecuta esta misma prueba desde un interprete de ordenes, que deja puestas sus redirecciones.
fn through_shell(script: &str) -> std::process::Command {
    let mut command = std::process::Command::new("/bin/sh");
    command.arg("-c").arg(script).arg(std::env::current_exe().unwrap());
    command
}

#[test]
fn nothing_the_browser_holds_is_inherited() {
    let script = "ulimit -S -n 1024; exec \"$0\" heir_entry --exact --nocapture --test-threads=1 4</dev/null 7</dev/null";
    let run = through_shell(script).env(AS_HEIR, "1").output().unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success() && said.contains("heredado"), "{}\n{said}{}", run.status, String::from_utf8_lossy(&run.stderr));
}

/// La marca puesta a mano no aisla a nadie ni le hace escribir nada: sin ser el primero de su
/// espacio de PID, el proceso acaba antes de `main`.
#[test]
fn a_mark_set_by_hand_ends_the_process_without_a_word() {
    let run = through_shell("exec \"$0\" --list 5>&1").env("SILLAR_SANDBOX", "1,2").output().unwrap();
    assert_eq!((run.status.code(), String::from_utf8_lossy(&run.stdout).into_owned()), (Some(121), String::new()));
}

const AS_BROWSER: &str = "SILLAR_TEST_BROWSER";

/// Hace de navegador que muere: lanza un hijo que ni mira su canal, dice su PID y se queda.
#[test]
fn browser_entry() {
    if std::env::var_os(AS_BROWSER).is_none() {
        return;
    }
    let (child, chan) = start();
    chan.send(b"duerme").unwrap();
    println!("\nhijo {}", child.pid());
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

#[test]
fn killing_the_browser_leaves_no_child() {
    let mut browser = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["browser_entry", "--exact", "--nocapture", "--test-threads=1"])
        .env(AS_BROWSER, "1")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(browser.stdout.take().unwrap()).lines();
    let pid: u32 = lines.map(Result::unwrap).find_map(|l| l.split_once("hijo ")?.1.parse().ok()).expect("el PID del hijo");
    let alive = || std::fs::read_to_string(format!("/proc/{pid}/status")).is_ok_and(|s| !s.contains("State:\tZ"));
    assert!(alive());
    browser.kill().unwrap();
    browser.wait().unwrap();
    let start = Instant::now();
    while alive() {
        assert!(start.elapsed() < PATIENCE, "el hijo sigue vivo sin navegador");
        std::thread::sleep(Duration::from_millis(5));
    }
}

const WITH_ZONE: &str = "SILLAR_TEST_ZONE";

/// Con la zona que le hayan puesto, compara lo que dice un hijo aislado con lo que dice el.
#[test]
fn zone_entry() {
    if std::env::var_os(WITH_ZONE).is_none() || sandbox::is_sandboxed_child() {
        return;
    }
    let (_child, chan) = start();
    let (inside, outside) = (ask(&chan, "hora").unwrap(), time_report());
    assert_eq!(inside, outside);
    println!("\nigual {}", outside.lines().next().unwrap());
}

#[test]
fn a_child_tells_the_same_time_and_zone() {
    let zones = [
        None,
        Some(""),
        Some("Europe/Madrid"),
        Some(":Australia/Lord_Howe"),
        Some("Europe/Dublin"),
        Some("America/Havana"),
        Some("Asia/Kathmandu"),
        Some("CET-1CEST,M3.5.0,M10.5.0/3"),
        Some("<+0545>-5:45"),
        Some("Ninguna/Zona"),
        Some(":/usr/share/zoneinfo/America/Santiago"),
        Some(":/etc/localtime"),
    ];
    for tz in zones {
        let mut run = std::process::Command::new(std::env::current_exe().unwrap());
        run.args(["zone_entry", "--exact", "--nocapture", "--test-threads=1"]).env(WITH_ZONE, "1").env_remove("TZ");
        if let Some(tz) = tz {
            run.env("TZ", tz);
        }
        let run = run.output().unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("igual nombre"), "{tz:?}: {}\n{said}{}", run.status, String::from_utf8_lossy(&run.stderr));
        println!("{tz:?}: {}", said.lines().find(|l| l.starts_with("igual ")).unwrap());
    }
}

// ----------------------------------------------------------------- una capa que no se puede poner

/// Un filtro puesto en quien lanza, que hereda el hijo: contesta a `number` sin hacer la llamada,
/// solo cuando el argumento `arg` vale `value`. `errno` 0 es decir que si.
fn lie(number: u32, only: Option<(u32, u64)>, errno: u32) {
    #[repr(C)]
    struct Insn(u16, u8, u8, u32);
    let mut filter = vec![Insn(0x20, 0, 0, 0)];
    match only {
        None => filter.push(Insn(0x15, 0, 1, number)),
        Some((arg, value)) => {
            filter.push(Insn(0x15, 0, 3, number));
            filter.push(Insn(0x20, 0, 0, 16 + 8 * arg));
            filter.push(Insn(0x15, 0, 1, value as u32));
        }
    }
    filter.push(Insn(0x06, 0, 0, 0x0005_0000 | errno));
    filter.push(Insn(0x06, 0, 0, 0x7fff_0000));
    let program = k::sock_fprog { len: filter.len() as u16, filter: filter.as_ptr().cast() };
    assert_eq!(call(157, [38, 1, 0, 0, 0, 0]), 0, "no_new_privs");
    assert_eq!(call(317, [1, 0, (&raw const program) as u64, 0, 0, 0]), 0, "el filtro de la prueba");
}

/// (llamada, argumento que la distingue, error que contesta, lo que debe decir `launch`).
type Lie = (u32, Option<(u32, u64)>, u32, &'static str);

const EPERM: u32 = 1;
const ENOSYS: u32 = 38;
/// Los indicadores de `clone` de un hijo aislado.
const CLONE_FLAGS: u64 = 0x7e02_1011;

const LIES: &[Lie] = &[
    (56, Some((0, CLONE_FLAGS)), EPERM, "espacios de usuario: el sistema no deja crearlos a este programa (clone, error 1)"),
    (157, Some((0, 1)), EPERM, "morir con el navegador (error 1)"),
    (126, None, EPERM, "las capacidades para montar la raiz (error 1)"),
    (126, None, 0, "las capacidades para montar la raiz"),
    (436, None, EPERM, "los descriptores (error 1)"),
    (59, None, EPERM, "execve (error 1)"),
    (165, None, EPERM, "la raiz: hacer privados los montajes (error 1)"),
    (165, Some((3, 14)), EPERM, "la raiz: montar el tmpfs (error 1)"),
    (165, Some((3, 14)), 0, "aislamiento"),
    (165, Some((3, 0x102f)), EPERM, "la raiz: dejarla de solo lectura (error 1)"),
    (165, Some((3, 0x102f)), 0, "visto desde fuera: su raiz no es `ro`"),
    (155, None, EPERM, "la raiz: pivot_root (error 1)"),
    (155, None, 0, "aislamiento"),
    (166, None, EPERM, "la raiz: soltar la anterior (error 1)"),
    (166, None, 0, "visto desde fuera: no tiene un solo montaje"),
    (302, Some((1, 2)), EPERM, "limites: leer un limite (error 1)"),
    (157, Some((0, 24)), EPERM, "capacidades: vaciar el conjunto limite (error 1)"),
    (157, Some((0, 24)), 0, "capacidades: queda algo en el conjunto limite"),
    (157, Some((0, 4)), 0, "no volcable: sigue siendo volcable"),
    (157, Some((0, 38)), EPERM, "no_new_privs: poner `no_new_privs` (error 1)"),
    (444, None, ENOSYS, "Landlock: este nucleo no tiene Landlock o esta apagado (error 38)"),
    (446, None, EPERM, "Landlock: aplicar el dominio (error 1)"),
    (446, None, 0, "Landlock: `/` sigue abriendose tras aplicarlo"),
    (317, None, EPERM, "seccomp: poner el filtro (error 1)"),
    (317, None, 0, "seccomp: el filtro que hay no es este"),
];

const LYING: &str = "SILLAR_TEST_LIE";

#[test]
fn where_isolation_works_nothing_is_refused() {
    let refusal = sandbox::refusal();
    assert!(refusal.is_none(), "{refusal:?}");
}

/// Con el filtro que miente puesto, `launch` falla diciendo que capa y no deja ningun hijo.
#[test]
fn lying_entry() {
    let Some(index) = std::env::var(LYING).ok().and_then(|v| v.parse::<usize>().ok()) else { return };
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (number, only, errno, expected) = LIES[index];
    lie(number, only, errno);
    let error = sandbox::launch(&config()).map(drop).expect_err("ha lanzado sin una capa").to_string();
    assert!(error.contains(expected), "se esperaba «{expected}»: {error}");
    // Lo mismo se sabe sin lanzar nada que ejecute; ninguna de estas la arregla un perfil.
    let refusal = sandbox::refusal().expect("dice que si se puede");
    assert!(refusal.why.contains(expected) && !refusal.profile, "{refusal:?}");
    let mut status = 0;
    // SAFETY: `status` es escribible; `WNOHANG` (1) no espera.
    let left = unsafe { k::waitpid(-1, &mut status, 1) };
    assert_eq!(left, -1, "queda un hijo sin recoger");
    println!("\ndicho: {error}");
}

#[test]
fn a_layer_that_cannot_be_put_kills_the_child_and_says_which() {
    for (index, (.., expected)) in LIES.iter().enumerate() {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["lying_entry", "--exact", "--nocapture", "--test-threads=1"])
            .env(LYING, index.to_string())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("dicho: "), "{index} {expected}: {}\n{said}{}", run.status, String::from_utf8_lossy(&run.stderr));
        println!("{}", said.lines().find(|l| l.starts_with("dicho: ")).unwrap());
    }
}
