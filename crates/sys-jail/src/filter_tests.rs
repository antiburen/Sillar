//! El filtro, sin instalarlo: un interprete de BPF ejecuta el programa generado y se compara con lo
//! que cada llamada debe hacer, escrito aqui aparte con sus numeros.

use crate::seccomp::{ALLOW, Arch, ERRNO, Insn, KILL, LAST_REVIEWED, NO, TABLE, build};

const PID: u32 = 4242;
const X86: u32 = 0xc000_003e;
const ARM: u32 = 0xc000_00b7;

/// Ejecuta `program` sobre un `struct seccomp_data`. Una instruccion que no se genera, una lectura
/// descolocada o salirse del programa rompen la prueba.
fn run(program: &[Insn], nr: u32, arch: u32, args: [u64; 6]) -> u32 {
    let mut data = Vec::with_capacity(64);
    data.extend_from_slice(&nr.to_le_bytes());
    data.extend_from_slice(&arch.to_le_bytes());
    data.extend_from_slice(&0x1234_5678u64.to_le_bytes());
    for a in args {
        data.extend_from_slice(&a.to_le_bytes());
    }
    let mut a = 0u32;
    let mut pc = 0;
    loop {
        let i = program[pc];
        pc += 1;
        let jump = |taken: bool| usize::from(if taken { i.jt } else { i.jf });
        match i.code {
            0x20 => {
                assert_eq!(i.k % 4, 0);
                a = u32::from_le_bytes(data[i.k as usize..][..4].try_into().unwrap());
            }
            0x05 => pc += i.k as usize,
            0x15 => pc += jump(a == i.k),
            0x25 => pc += jump(a > i.k),
            0x45 => pc += jump(a & i.k != 0),
            0x06 => return i.k,
            code => panic!("instruccion {code:#x}"),
        }
    }
}

fn program(arch: Arch) -> Vec<Insn> {
    build(arch, PID).expect("cabe").instructions().to_vec()
}

fn errno(e: u16) -> u32 {
    ERRNO | u32::from(e)
}

/// Permitidas sin mirar argumentos.
const ALLOWED: [(Arch, &[u32]); 2] = [
    (
        Arch::X86_64,
        &[0, 1, 3, 5, 7, 8, 11, 12, 13, 14, 15, 17, 19, 20, 24, 25, 35, 39, 48, 60, 96, 125, 131, 186, 204, 219, 228, 229, 230, 231, 271, 273, 318, 324, 334],
    ),
    (
        Arch::Aarch64,
        &[
            57, 62, 63, 64, 65, 66, 67, 73, 80, 90, 93, 94, 99, 101, 113, 114, 115, 123, 124, 128, 132, 134, 135, 139, 169, 172, 178, 210, 214, 215, 216, 278,
            283, 293,
        ],
    ),
];

/// Contestan con un error sin hacer nada: (numero, error).
const DENIED: [(Arch, &[(u32, u16)]); 2] = [
    (
        Arch::X86_64,
        &[
            (2, 13),
            (4, 13),
            (6, 13),
            (21, 13),
            (89, 13),
            (257, 13),
            (262, 13),
            (267, 13),
            (269, 13),
            (332, 13),
            (437, 13),
            (439, 13),
            (79, 13),
            (16, 25),
            (435, 38),
        ],
    ),
    (Arch::Aarch64, &[(48, 13), (56, 13), (78, 13), (79, 13), (291, 13), (437, 13), (439, 13), (17, 13), (29, 25), (435, 38)]),
];

/// Las que miran sus argumentos, con el nombre con el que se prueban mas abajo.
const FILTERED: [(&str, u32, u32); 14] = [
    ("futex", 202, 98),
    ("madvise", 28, 233),
    ("sendto", 44, 206),
    ("recvmsg", 47, 212),
    ("mmap", 9, 222),
    ("mprotect", 10, 226),
    ("clone", 56, 220),
    ("tgkill", 234, 131),
    ("fcntl", 72, 25),
    ("prctl", 157, 167),
    ("prlimit64", 302, 261),
    ("getpriority", 140, 141),
    ("setpriority", 141, 140),
    ("sched_getscheduler", 145, 120),
];

fn number(name: &str, arch: Arch) -> u32 {
    let row = FILTERED.iter().find(|r| r.0 == name).unwrap();
    if arch == Arch::X86_64 { row.1 } else { row.2 }
}

fn audit(arch: Arch) -> u32 {
    if arch == Arch::X86_64 { X86 } else { ARM }
}

/// Todas las llamadas de las dos arquitecturas, incluidas las que no estan en la tabla.
#[test]
fn every_number_does_what_the_list_says() {
    for (arch, allowed) in ALLOWED {
        let denied = DENIED.iter().find(|d| d.0 == arch).unwrap().1;
        let p = program(arch);
        for nr in 0..=LAST_REVIEWED {
            if FILTERED.iter().any(|r| nr == number(r.0, arch)) {
                continue;
            }
            let expected = if allowed.contains(&nr) { ALLOW } else { denied.iter().find(|d| d.0 == nr).map_or(KILL, |d| errno(d.1)) };
            assert_eq!(run(&p, nr, audit(arch), [0; 6]), expected, "{arch:?} {nr}");
            // Los argumentos no cambian lo que no se filtra.
            assert_eq!(run(&p, nr, audit(arch), [u64::MAX; 6]), expected, "{arch:?} {nr}");
        }
    }
}

/// La tabla y las listas de esta prueba nombran las mismas llamadas, sin repetidas.
#[test]
fn the_table_has_no_other_calls() {
    for (arch, allowed) in ALLOWED {
        let denied = DENIED.iter().find(|d| d.0 == arch).unwrap().1;
        let mut numbers: Vec<u32> = TABLE.iter().map(|c| if arch == Arch::X86_64 { c.x86_64 } else { c.aarch64 }).filter(|&n| n != NO).collect();
        numbers.sort_unstable();
        let mut expected: Vec<u32> = allowed.iter().copied().chain(denied.iter().map(|d| d.0)).chain(FILTERED.iter().map(|r| number(r.0, arch))).collect();
        expected.sort_unstable();
        assert_eq!(numbers, expected, "{arch:?}");
        assert!(numbers.iter().all(|&n| n <= LAST_REVIEWED));
    }
    let mut names: Vec<&str> = TABLE.iter().map(|c| c.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), TABLE.len());
}

#[test]
fn foreign_architectures_and_x32_die_first() {
    for arch in [Arch::X86_64, Arch::Aarch64] {
        let p = program(arch);
        let own = audit(arch);
        // i386, ARM de 32 bits, la otra de 64 y ninguna.
        for other in [0x4000_0003, 0x4000_0028, X86, ARM, 0].into_iter().filter(|&a| a != own) {
            for nr in [0, 1, 39, 60, 63, 64, 93, 257, 500, 0x4000_0000] {
                assert_eq!(run(&p, nr, other, [0; 6]), KILL, "{arch:?} {other:#x} {nr}");
            }
        }
    }
    let p = program(Arch::X86_64);
    for c in TABLE.iter().filter(|c| c.x86_64 != NO) {
        assert_eq!(run(&p, c.x86_64 | 0x4000_0000, X86, [0; 6]), KILL, "x32 {}", c.name);
    }
    assert_eq!(run(&p, u32::MAX, X86, [0; 6]), KILL);
    assert_eq!(run(&p, 0x4000_0000 | 1000, X86, [0; 6]), KILL);
}

#[test]
fn numbers_newer_than_the_review_say_enosys() {
    assert_eq!(LAST_REVIEWED, 471);
    for (arch, last_bit) in [(Arch::X86_64, 0x3fff_ffff), (Arch::Aarch64, u32::MAX)] {
        let p = program(arch);
        for nr in [472, 473, 600, 1000, 100_000, last_bit] {
            assert_eq!(run(&p, nr, audit(arch), [0; 6]), errno(38), "{arch:?} {nr}");
        }
        assert_eq!(run(&p, 471, audit(arch), [0; 6]), KILL);
    }
}

/// Recorre un argumento: `good` pasa; cada `good` con un bit cambiado (de los 64) y cada `bad` no,
/// salvo que sea otro de los buenos.
fn edges(name: &str, position: usize, base: [u64; 6], good: &[u64], bad: &[u64], otherwise: u32) {
    let flipped = good.iter().flat_map(|g| (0..64).map(move |bit| g ^ (1 << bit)));
    let near = good.iter().flat_map(|g| [g.wrapping_add(1), g.wrapping_sub(1), g | 1 << 32, g | 0xffff_ffff_0000_0000]);
    let cases: Vec<u64> = good.iter().copied().chain(flipped).chain(near).chain(bad.iter().copied()).collect();
    for arch in [Arch::X86_64, Arch::Aarch64] {
        let p = program(arch);
        for &value in &cases {
            let mut args = base;
            args[position] = value;
            let expected = if good.contains(&value) { ALLOW } else { otherwise };
            assert_eq!(run(&p, number(name, arch), audit(arch), args), expected, "{arch:?} {name} arg{position} = {value:#x}");
        }
    }
}

/// Lo que puede valer un argumento del que solo se miran los bits: cualquier mezcla de `bits`.
fn masked(name: &str, position: usize, good: &[u64]) {
    edges(name, position, [0; 6], good, &[4, 5, 6, 7, 8, 0x0100_0000, 0x0200_0000, 1 << 32, 1 << 63, u64::MAX], KILL);
}

#[test]
fn memory_is_never_executable() {
    masked("mmap", 2, &[0, 1, 2, 3]);
}

/// `mprotect` solo deja escribible. Quitar la escritura (que descontaria del tope paginas ocupadas)
/// contesta `EPERM`; lo ejecutable y lo demas, mata.
#[test]
fn mprotect_cannot_take_writing_away() {
    for arch in [Arch::X86_64, Arch::Aarch64] {
        let p = program(arch);
        let all = (0..=16).chain([1 << 24, 1 << 25, 1 << 32, 3 | 1 << 32, u64::MAX]);
        for prot in all {
            let expected = match prot {
                3 => ALLOW,
                0..=2 => errno(1),
                _ => KILL,
            };
            assert_eq!(run(&p, number("mprotect", arch), audit(arch), [0, 4096, prot, 0, 0, 0]), expected, "{arch:?} {prot:#x}");
        }
    }
}

/// Un `int`: el nucleo no mira los 32 bits altos y el filtro tampoco.
fn int_argument(name: &str, position: usize, good: &[u32], otherwise: u32) {
    for arch in [Arch::X86_64, Arch::Aarch64] {
        let p = program(arch);
        let near = good.iter().flat_map(|&g| (0..32).map(move |bit| g ^ (1 << bit)));
        for value in (0..=1024).chain(near).chain(good.iter().copied()).chain([u32::MAX]) {
            let expected = if good.contains(&value) { ALLOW } else { otherwise };
            for high in [0, 1 << 32, 0xffff_ffff_0000_0000] {
                let mut args = [0x7000; 6];
                args[position] = u64::from(value) | high;
                assert_eq!(run(&p, number(name, arch), audit(arch), args), expected, "{arch:?} {name} {value:#x} {high:#x}");
            }
        }
    }
}

/// Esperar y despertar; nada de herencia de prioridad (6 a 8, 11 a 13) ni de reencolar (3, 4).
#[test]
fn futex_only_waits_and_wakes() {
    int_argument("futex", 1, &[0, 128, 1, 129, 9, 137, 265, 393], KILL);
}

#[test]
fn madvise_only_releases_and_guards() {
    int_argument("madvise", 2, &[4, 102], errno(22));
}

/// La memoria anonima compartida y la que crece hacia abajo se salen de `RLIMIT_DATA`.
#[test]
fn memory_stays_under_the_limit() {
    let good = [0x22, 0x32, 0x4022, 0x20022, 0x10_0022, 0x01, 0x11, 0x02, 0x12];
    // Compartida y anonima (tambien con `MAP_SHARED_VALIDATE` o fija), `MAP_GROWSDOWN` y lo demas.
    let bad = [0x21, 0x23, 0x31, 0x20021, 0x122, 0x101, 0x40022, 0x2022, 0x8022, 0x2a, 1 << 32 | 0x22, u64::MAX];
    for arch in [Arch::X86_64, Arch::Aarch64] {
        let p = program(arch);
        for (cases, expected) in [(&good[..], ALLOW), (&bad[..], KILL)] {
            for &flags in cases {
                let args = [0, 4096, 3, flags, 0, 0];
                assert_eq!(run(&p, number("mmap", arch), audit(arch), args), expected, "{arch:?} {flags:#x}");
            }
        }
    }
}

/// Ni datos fuera de banda ni nada que el canal no use.
#[test]
fn the_channel_takes_only_the_flags_it_uses() {
    for arch in [Arch::X86_64, Arch::Aarch64] {
        let p = program(arch);
        for (name, position, good) in [("sendto", 3, [0, 0x40, 0x4000, 0x4040]), ("recvmsg", 2, [0, 0x40, 0x4000_0000, 0x4000_0040])] {
            let bits = good.iter().fold(0, |a, b| a | b);
            for bit in 0..64 {
                for base in good {
                    let flags = base | 1 << bit;
                    let mut args = [3, 0x7000, 4, 0, 0, 0];
                    args[position] = flags;
                    let expected = if flags & !bits == 0 { ALLOW } else { KILL };
                    assert_eq!(run(&p, number(name, arch), audit(arch), args), expected, "{arch:?} {name} {flags:#x}");
                }
            }
        }
    }
}

#[test]
fn clone_only_makes_threads() {
    let thread = 0x003d_0f00;
    // Con la senal de un proceso nuevo, un espacio de usuarios, o como `fork` y `vfork`.
    edges("clone", 0, [0; 6], &[thread], &[0, 17, thread | 17, thread | 0x1000_0000, 0x1200_0011, 0x4111, u64::MAX], KILL);
}

#[test]
fn signals_only_go_to_the_own_group() {
    edges("tgkill", 0, [0, 5, 6, 0, 0, 0], &[u64::from(PID)], &[0, 1, u64::MAX, 0xffff_ffff], KILL);
    // Con otro identificador, el filtro es otro.
    let p = build(Arch::X86_64, 1).unwrap();
    assert_eq!(run(p.instructions(), 234, X86, [1, 1, 6, 0, 0, 0]), ALLOW);
    assert_eq!(run(p.instructions(), 234, X86, [u64::from(PID), 1, 6, 0, 0, 0]), KILL);
}

#[test]
fn fcntl_only_reads_flags_and_duplicates() {
    edges("fcntl", 1, [3, 0, 0, 0, 0, 0], &[1, 2, 3, 1030, 1034], &(0..=40).chain(1024..=1040).chain([u64::MAX]).collect::<Vec<_>>(), KILL);
}

#[test]
fn prctl_only_names_and_queries() {
    let all: Vec<u64> = (0..=128).chain([u64::MAX, 0x5356_4d41]).collect();
    // Las que se permiten con cualquier segundo argumento, y 47 solo con 1.
    let free = [3, 15, 21, 23, 39, 52, 66];
    for second in [0, 2, 4, u64::MAX] {
        edges("prctl", 0, [0, second, 0, 0, 0, 0], &free, &all, KILL);
    }
    edges("prctl", 0, [0, 1, 0, 0, 0, 0], &[3, 15, 21, 23, 39, 47, 52, 66], &all, KILL);
    edges("prctl", 1, [47, 0, 0, 0, 0, 0], &[1], &[0, 2, 3, 4, u64::MAX], KILL);
}

#[test]
fn limits_can_only_be_read_and_sends_have_no_address() {
    edges("prlimit64", 0, [0, 2, 0, 0x7000, 0, 0], &[0], &[1, u64::from(PID), u64::MAX], KILL);
    edges("prlimit64", 2, [0, 2, 0, 0x7000, 0, 0], &[0], &[1, 0x7fff_f000_0000, u64::MAX], KILL);
    edges("sendto", 4, [3, 0x7000, 4, 0x4000, 0, 0], &[0], &[1, 0x7fff_f000_0000, u64::MAX], KILL);
}

/// Aqui no se mata: quien pide la prioridad de otro recibe `EPERM`.
#[test]
fn priorities_of_others_say_eperm() {
    let own = u64::from(PID);
    for name in ["getpriority", "setpriority"] {
        for who in [0, own] {
            edges(name, 0, [0, who, 0, 0, 0, 0], &[0], &[1, 2], errno(1));
        }
        edges(name, 1, [0; 6], &[0, own], &[1, 2, own + 1, u64::MAX], errno(1));
    }
    edges("sched_getscheduler", 0, [0; 6], &[0, own], &[1, 2, own + 1, u64::MAX], errno(1));
}

/// Lo que el nucleo exige al cargarlo: saltos hacia delante y dentro, y que acabe en `RET`.
#[test]
fn the_program_is_well_formed() {
    for arch in [Arch::X86_64, Arch::Aarch64] {
        let p = program(arch);
        assert!(p.len() < 512);
        for (at, i) in p.iter().enumerate() {
            let far = match i.code {
                0x05 => i.k as usize,
                0x15 | 0x25 | 0x45 => usize::from(i.jt.max(i.jf)),
                _ => 0,
            };
            assert!(at + 1 + far < p.len() || i.code == 0x06, "{arch:?} salto en {at}");
        }
        assert_eq!(p.last().unwrap().code, 0x06);
    }
}
