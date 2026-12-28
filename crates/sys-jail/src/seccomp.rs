//! El filtro `seccomp`: la tabla de llamadas y el programa BPF que sale de ella. Codigo seguro y sin
//! sistema: se prueba en cualquiera con un interprete.
//!
//! Lo que no esta en la tabla mata el proceso (salvo donde la tabla dice que contesta un error). Los numeros son los de `asm/unistd_64.h` (x86-64) y
//! `asm-generic/unistd.h` (AArch64) de Linux 7.0; `linux/{seccomp,filter,bpf_common,audit}.h` para el
//! programa; `linux/{sched,fcntl,prctl,mman}.h` para los argumentos.

/// El numero de llamada mas alto revisado. Los posteriores dan `ENOSYS`, para que la biblioteca de C
/// use lo que ya conoce.
pub(crate) const LAST_REVIEWED: u32 = 471;

/// Instrucciones que caben en el programa (el nucleo admite 4096).
const MAX_INSNS: usize = 512;

const AUDIT_ARCH_X86_64: u32 = 0xc000_003e;
const AUDIT_ARCH_AARCH64: u32 = 0xc000_00b7;
const X32_SYSCALL_BIT: u32 = 0x4000_0000;

pub(crate) const KILL: u32 = 0x8000_0000;
pub(crate) const ALLOW: u32 = 0x7fff_0000;
pub(crate) const ERRNO: u32 = 0x0005_0000;

const EPERM: u16 = 1;
const EACCES: u16 = 13;
const EINVAL: u16 = 22;
const ENOTTY: u16 = 25;
const ENOSYS: u16 = 38;

const LD: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
const JA: u16 = 0x05; // BPF_JMP | BPF_JA
const JEQ: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
const JGT: u16 = 0x25; // BPF_JMP | BPF_JGT | BPF_K
const JSET: u16 = 0x45; // BPF_JMP | BPF_JSET | BPF_K
const RET: u16 = 0x06; // BPF_RET | BPF_K

/// Donde estan el numero y la arquitectura en `struct seccomp_data`; los argumentos, desde el 16.
const NR: u32 = 0;
const ARCH: u32 = 4;
const ARGS: u32 = 16;

/// `struct sock_filter`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Insn {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}

const _: () = assert!(size_of::<Insn>() == 8);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Arch {
    X86_64,
    Aarch64,
}

/// Un valor admitido para un argumento.
#[derive(Clone, Copy)]
pub(crate) enum Val {
    Is(u64),
    /// El identificador del propio proceso cuando se pone el filtro.
    OwnPid,
}

/// Una condicion sobre un argumento. Se miran sus 64 bits, salvo en los que el nucleo lee como `int`.
pub(crate) enum Cond {
    /// El argumento es uno de estos.
    OneOf(u8, &'static [Val]),
    /// El argumento, un `int` (el nucleo no mira mas que sus 32 bits bajos), es uno de estos.
    Int(u8, &'static [u32]),
    /// El argumento no tiene ningun bit fuera de la mascara.
    Within(u8, u64),
}

pub(crate) enum Rule {
    Allow,
    /// Devuelve este error sin hacer nada.
    Deny(u16),
    /// Se permite si se cumplen todas las condiciones de alguna alternativa; si no, mata.
    If(&'static [&'static [Cond]]),
    /// Como `If`, pero si no se cumplen devuelve este error.
    IfElse(&'static [&'static [Cond]], u16),
    /// Se permite con las primeras; con las segundas devuelve el error; si no, mata.
    IfErrorElse(&'static [&'static [Cond]], &'static [&'static [Cond]], u16),
}

pub(crate) struct Call {
    /// Para leer la tabla; fuera de las pruebas no se usa.
    #[allow(dead_code)]
    pub name: &'static str,
    pub x86_64: u32,
    pub aarch64: u32,
    pub rule: Rule,
}

/// La llamada no existe en esa arquitectura.
pub(crate) const NO: u32 = u32::MAX;

const fn call(name: &'static str, x86_64: u32, aarch64: u32, rule: Rule) -> Call {
    Call { name, x86_64, aarch64, rule }
}

use Cond::{Int, OneOf, Within};
use Rule::{Allow, Deny, If, IfElse, IfErrorElse};
use Val::{Is, OwnPid};

/// `mprotect` solo para dejar escribible (`PROT_READ | PROT_WRITE`), que es como la biblioteca de C y
/// `sys` comprometen memoria. Quitar la escritura descontaria de `RLIMIT_DATA` paginas que siguen
/// ocupadas: se podria llenar, proteger y volver a pedir sin fin.
const WRITABLE: &[&[Cond]] = &[&[OneOf(2, &[Is(0x1 | 0x2)])]];
/// Lo demas sin `PROT_EXEC` contesta que no; con el, mata.
const NOT_EXEC: &[&[Cond]] = &[&[Within(2, 0x1 | 0x2)]];
/// Los consejos de `madvise` que se usan: `MADV_DONTNEED` (la biblioteca de C, al soltar memoria y
/// pilas) y `MADV_GUARD_INSTALL` (las guardas de las pilas en las bibliotecas de C recientes). Los
/// demas contestan `EINVAL`, como en un nucleo que no los tenga.
const ADVICE: &[&[Cond]] = &[&[Int(2, &[4, 102])]];
/// Las operaciones de `futex` que usan la biblioteca estandar y la de C: `FUTEX_WAIT`, `FUTEX_WAKE`
/// y `FUTEX_WAIT_BITSET`, con `FUTEX_PRIVATE_FLAG` (128) y `FUTEX_CLOCK_REALTIME` (256). Ni las de
/// herencia de prioridad ni las que reencolan.
const FUTEX: &[&[Cond]] = &[&[Int(1, &[0, 128, 1, 129, 9, 137, 265, 393])]];
/// `mmap`: sin `PROT_EXEC` y solo con los indicadores que usan, ya encerrados, la biblioteca de C y `sys`:
/// `MAP_SHARED` (0x1), `MAP_PRIVATE` (0x2), `MAP_FIXED`, `MAP_ANONYMOUS` (0x20), `MAP_NORESERVE`,
/// `MAP_STACK` y `MAP_FIXED_NOREPLACE`. La memoria anonima compartida y la de `MAP_GROWSDOWN` no
/// cuentan en `RLIMIT_DATA` (y la compartida ni en lo residente, tras `MADV_DONTNEED`).
const MAP: &[&[Cond]] = &[
    // Privada, anonima o no.
    &[Within(2, 0x1 | 0x2), Within(3, 0x0012_4032)],
    // Compartida, solo de un descriptor: sin `MAP_ANONYMOUS`.
    &[Within(2, 0x1 | 0x2), Within(3, 0x0012_4013)],
];
/// Los indicadores con los que glibc crea un hilo: `CLONE_VM | FS | FILES | SIGHAND | THREAD |
/// SYSVSEM | SETTLS | PARENT_SETTID | CHILD_CLEARTID`.
const THREAD: &[&[Cond]] = &[&[OneOf(0, &[Is(0x003d_0f00)])]];
const OWN_GROUP: &[&[Cond]] = &[&[OneOf(0, &[OwnPid])]];
/// `F_GETFD`, `F_SETFD`, `F_GETFL`, `F_DUPFD_CLOEXEC`, `F_GET_SEALS`.
const FCNTL: &[&[Cond]] = &[&[OneOf(1, &[Is(1), Is(2), Is(3), Is(1030), Is(1034)])]];
const PRCTL: &[&[Cond]] = &[
    // PR_SET_NAME y las consultas de `verify`: PR_GET_DUMPABLE, PR_GET_SECCOMP, PR_CAPBSET_READ,
    // PR_GET_NO_NEW_PRIVS, PR_GET_SPECULATION_CTRL y PR_GET_MDWE.
    &[OneOf(0, &[Is(15), Is(3), Is(21), Is(23), Is(39), Is(52), Is(66)])],
    // De PR_CAP_AMBIENT, solo PR_CAP_AMBIENT_IS_SET.
    &[OneOf(0, &[Is(47)]), OneOf(1, &[Is(1)])],
];
/// `prlimit64` sobre si mismo y sin limite nuevo: leer.
const OWN_LIMITS: &[&[Cond]] = &[&[OneOf(0, &[Is(0)]), OneOf(2, &[Is(0)])]];
/// `sendto` sin direccion de destino (el `send` sobre un socket ya conectado) y solo con
/// `MSG_DONTWAIT | MSG_NOSIGNAL`: nada de `MSG_OOB`.
const SEND: &[&[Cond]] = &[&[OneOf(4, &[Is(0)]), Within(3, 0x40 | 0x4000)]];
/// `recvmsg` solo con `MSG_DONTWAIT | MSG_CMSG_CLOEXEC`.
const RECEIVE: &[&[Cond]] = &[&[Within(2, 0x40 | 0x4000_0000)]];
/// `PRIO_PROCESS` sobre el hilo que llama o sobre el proceso.
const OWN_PRIORITY: &[&[Cond]] = &[&[OneOf(0, &[Is(0)]), OneOf(1, &[Is(0), OwnPid])]];
const OWN_SCHEDULER: &[&[Cond]] = &[&[OneOf(0, &[Is(0), OwnPid])]];

pub(crate) const TABLE: &[Call] = &[
    // E/S sobre lo ya abierto.
    call("read", 0, 63, Allow),
    call("write", 1, 64, Allow),
    call("readv", 19, 65, Allow),
    call("writev", 20, 66, Allow),
    call("pread64", 17, 67, Allow),
    call("lseek", 8, 62, Allow),
    call("close", 3, 57, Allow),
    call("fstat", 5, 80, Allow),
    // Sin `sendmsg`: los descriptores solo van del navegador al hijo, y los que un hijo dejara en
    // vuelo cuentan contra todos los procesos de su usuario.
    call("recvmsg", 47, 212, If(RECEIVE)),
    call("sendto", 44, 206, If(SEND)),
    call("shutdown", 48, 210, Allow),
    call("poll", 7, NO, Allow),
    call("ppoll", 271, 73, Allow),
    // Memoria.
    call("mmap", 9, 222, If(MAP)),
    call("mprotect", 10, 226, IfErrorElse(WRITABLE, NOT_EXEC, EPERM)),
    call("mremap", 25, 216, Allow),
    call("munmap", 11, 215, Allow),
    call("madvise", 28, 233, IfElse(ADVICE, EINVAL)),
    call("brk", 12, 214, Allow),
    // Hilos y espera.
    call("clone", 56, 220, If(THREAD)),
    call("futex", 202, 98, If(FUTEX)),
    call("set_robust_list", 273, 99, Allow),
    call("rseq", 334, 293, Allow),
    call("sched_yield", 24, 124, Allow),
    call("sched_getaffinity", 204, 123, Allow),
    call("membarrier", 324, 283, Allow),
    call("exit", 60, 93, Allow),
    call("exit_group", 231, 94, Allow),
    call("restart_syscall", 219, 128, Allow),
    // Senales.
    call("rt_sigaction", 13, 134, Allow),
    call("rt_sigprocmask", 14, 135, Allow),
    call("rt_sigreturn", 15, 139, Allow),
    call("sigaltstack", 131, 132, Allow),
    call("tgkill", 234, 131, If(OWN_GROUP)),
    // Reloj y azar.
    call("clock_gettime", 228, 113, Allow),
    call("clock_nanosleep", 230, 115, Allow),
    call("nanosleep", 35, 101, Allow),
    call("clock_getres", 229, 114, Allow),
    call("gettimeofday", 96, 169, Allow),
    call("getrandom", 318, 278, Allow),
    // Sobre si mismo.
    call("getpid", 39, 172, Allow),
    call("gettid", 186, 178, Allow),
    call("fcntl", 72, 25, If(FCNTL)),
    call("prctl", 157, 167, If(PRCTL)),
    call("capget", 125, 90, Allow),
    call("prlimit64", 302, 261, If(OWN_LIMITS)),
    call("getpriority", 140, 141, IfElse(OWN_PRIORITY, EPERM)),
    call("setpriority", 141, 140, IfElse(OWN_PRIORITY, EPERM)),
    call("sched_getscheduler", 145, 120, IfElse(OWN_SCHEDULER, EPERM)),
    // Error y no muerte: la biblioteca estandar y la de C abren y miran archivos por su cuenta.
    call("open", 2, NO, Deny(EACCES)),
    call("openat", 257, 56, Deny(EACCES)),
    call("openat2", 437, 437, Deny(EACCES)),
    call("stat", 4, NO, Deny(EACCES)),
    call("lstat", 6, NO, Deny(EACCES)),
    call("newfstatat", 262, 79, Deny(EACCES)),
    call("statx", 332, 291, Deny(EACCES)),
    call("access", 21, NO, Deny(EACCES)),
    call("faccessat", 269, 48, Deny(EACCES)),
    call("faccessat2", 439, 439, Deny(EACCES)),
    call("readlink", 89, NO, Deny(EACCES)),
    call("readlinkat", 267, 78, Deny(EACCES)),
    // Lo pide la traza de un panico (`RUST_BACKTRACE`): sin esto moriria por imprimirla.
    call("getcwd", 79, 17, Deny(EACCES)),
    call("ioctl", 16, 29, Deny(ENOTTY)),
    // Con `ENOSYS` glibc crea los hilos con `clone`, cuyos indicadores si se pueden mirar.
    call("clone3", 435, 435, Deny(ENOSYS)),
];

/// El programa, en un bufer propio: se construye sin reservar memoria.
pub(crate) struct Program {
    insns: [Insn; MAX_INSNS],
    len: usize,
    /// Si algo no ha cabido (o un salto no llega): el programa no vale.
    broken: bool,
}

impl Program {
    /// Solo con `pruebas`: lo que mataria manda `SIGSYS`, para saber que llamada era.
    #[cfg(all(target_os = "linux", feature = "pruebas"))]
    pub(crate) fn trap(&mut self) {
        const TRAP: u32 = 0x0003_0000;
        for i in self.insns[..self.len].iter_mut().filter(|i| i.code == RET && i.k == KILL) {
            i.k = TRAP;
        }
    }

    pub(crate) fn instructions(&self) -> &[Insn] {
        &self.insns[..self.len]
    }

    /// Anade una instruccion y dice donde ha quedado.
    fn push(&mut self, code: u16, jt: u8, jf: u8, k: u32) -> usize {
        let at = self.len;
        match self.insns.get_mut(at) {
            Some(slot) => {
                *slot = Insn { code, jt, jf, k };
                self.len += 1;
            }
            None => self.broken = true,
        }
        at
    }

    fn ret(&mut self, action: u32) {
        self.push(RET, 0, 0, action);
    }

    /// Los dos trozos (bajo y alto; las dos arquitecturas son `little endian`) del argumento `arg`.
    fn words(arg: u8) -> (u32, u32) {
        let low = ARGS + 8 * u32::from(arg);
        (low, low + 4)
    }

    /// Deja pasar si se cumple `cond`; si no, salta donde diga [`Program::land`] para lo devuelto.
    fn require(&mut self, cond: &Cond, pid: u32) -> usize {
        match *cond {
            OneOf(arg, values) => {
                let (low, high) = Program::words(arg);
                let mut left = values.len();
                for v in values {
                    left -= 1;
                    let v = match *v {
                        Is(v) => v,
                        OwnPid => u64::from(pid),
                    };
                    self.push(LD, 0, 0, high);
                    self.push(JEQ, 0, 2, (v >> 32) as u32);
                    self.push(LD, 0, 0, low);
                    // Acierto: por encima de los valores que quedan y del salto del fallo.
                    let over = u8::try_from(left * 4 + 1).unwrap_or_else(|_| {
                        self.broken = true;
                        0
                    });
                    self.push(JEQ, over, 0, v as u32);
                }
                self.push(JA, 0, 0, 0)
            }
            Int(arg, values) => {
                let (low, _) = Program::words(arg);
                self.push(LD, 0, 0, low);
                let mut left = values.len();
                for &v in values {
                    left -= 1;
                    // Acierto: por encima de los valores que quedan y del salto del fallo.
                    let over = u8::try_from(left + 1).unwrap_or_else(|_| {
                        self.broken = true;
                        0
                    });
                    self.push(JEQ, over, 0, v);
                }
                self.push(JA, 0, 0, 0)
            }
            Within(arg, mask) => {
                let (low, high) = Program::words(arg);
                self.push(LD, 0, 0, low);
                self.push(JSET, 2, 0, !mask as u32);
                self.push(LD, 0, 0, high);
                self.push(JSET, 0, 1, (!mask >> 32) as u32);
                self.push(JA, 0, 0, 0)
            }
        }
    }

    /// Apunta aqui el salto `from`.
    fn land(&mut self, from: usize) {
        let distance = self.len.saturating_sub(from + 1) as u32;
        if let Some(i) = self.insns.get_mut(from) {
            i.k = distance;
        }
    }

    /// Las instrucciones de una llamada: todos los caminos acaban en `RET`.
    fn body(&mut self, rule: &Rule, pid: u32) {
        match *rule {
            Allow => self.ret(ALLOW),
            Deny(e) => self.ret(ERRNO | u32::from(e)),
            If(a) => {
                self.when(a, pid, ALLOW);
                self.ret(KILL);
            }
            IfElse(a, e) => {
                self.when(a, pid, ALLOW);
                self.ret(ERRNO | u32::from(e));
            }
            IfErrorElse(a, b, e) => {
                self.when(a, pid, ALLOW);
                self.when(b, pid, ERRNO | u32::from(e));
                self.ret(KILL);
            }
        }
    }

    /// Devuelve `action` si se cumplen todas las condiciones de alguna alternativa; si no, sigue.
    fn when(&mut self, alternatives: &[&[Cond]], pid: u32, action: u32) {
        for conditions in alternatives {
            let mut misses = [0usize; 4];
            if conditions.len() > misses.len() {
                self.broken = true;
                return;
            }
            for (miss, c) in misses.iter_mut().zip(*conditions) {
                *miss = self.require(c, pid);
            }
            self.ret(action);
            for &miss in &misses[..conditions.len()] {
                self.land(miss);
            }
        }
    }
}

/// El filtro para `arch` de un proceso cuyo identificador es `pid`. `None` si no cabe.
pub(crate) fn build(arch: Arch, pid: u32) -> Option<Program> {
    let mut p = Program { insns: [Insn { code: RET, jt: 0, jf: 0, k: KILL }; MAX_INSNS], len: 0, broken: false };
    // Antes que nada, la arquitectura: con otra, los numeros significan otra cosa.
    p.push(LD, 0, 0, ARCH);
    p.push(JEQ, 1, 0, if arch == Arch::X86_64 { AUDIT_ARCH_X86_64 } else { AUDIT_ARCH_AARCH64 });
    p.ret(KILL);
    p.push(LD, 0, 0, NR);
    if arch == Arch::X86_64 {
        // La ABI x32 entra por la misma puerta con otra numeracion.
        p.push(JSET, 0, 1, X32_SYSCALL_BIT);
        p.ret(KILL);
    }
    p.push(JGT, 0, 1, LAST_REVIEWED);
    p.ret(ERRNO | u32::from(ENOSYS));
    for c in TABLE {
        let number = if arch == Arch::X86_64 { c.x86_64 } else { c.aarch64 };
        if number == NO {
            continue;
        }
        // Si no es esta llamada, por encima de sus instrucciones; el acumulador sigue con el numero.
        let test = p.push(JEQ, 0, 0, number);
        p.body(&c.rule, pid);
        let skip = u8::try_from(p.len.saturating_sub(test + 1));
        match (p.insns.get_mut(test), skip) {
            (Some(i), Ok(skip)) => i.jf = skip,
            _ => p.broken = true,
        }
    }
    p.ret(KILL);
    (!p.broken).then_some(p)
}
