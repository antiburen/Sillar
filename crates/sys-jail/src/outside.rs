//! La comprobacion del navegador, desde fuera, de un hijo que espera parado: lo que dice el nucleo
//! de el, sin fiarse de lo que el diga. Landlock no se ve desde fuera: se comprueba al ponerlo.

use crate::seal::MAX_TASKS;
use sillar_sys_ffi::linux;
use std::os::unix::fs::MetadataExt;

/// Los espacios de nombres que ha de tener propios.
const NAMESPACES: [&str; 7] = ["user", "pid", "net", "ipc", "mnt", "uts", "cgroup"];

/// Error: la primera cosa del proceso `pid` que no esta como debe.
pub(crate) fn check(pid: u32) -> Result<(), String> {
    let read = |file: &str| std::fs::read_to_string(format!("/proc/{pid}/{file}")).map_err(|e| format!("no se puede leer {file}: {e}"));
    check_status(&read("status")?)?;
    check_tasks(&read("limits")?)?;
    for name in NAMESPACES {
        let of = |who: &str| std::fs::read_link(format!("/proc/{who}/ns/{name}")).map_err(|e| format!("no se puede mirar ns/{name}: {e}"));
        if of(&pid.to_string())? == of("thread-self")? {
            return Err(format!("comparte el espacio de nombres `{name}`"));
        }
    }
    check_mounts(&read("mountinfo")?)?;
    let mut root = std::fs::read_dir(format!("/proc/{pid}/root")).map_err(|e| format!("no se puede mirar su raiz: {e}"))?;
    if root.next().is_some() {
        return Err("su raiz no esta vacia".into());
    }
    // Lo de un proceso no volcable es del administrador, no de su usuario.
    let own = linux::geteuid();
    let mem = std::fs::metadata(format!("/proc/{pid}/mem")).map_err(|e| format!("no se puede mirar mem: {e}"))?;
    if own != 0 && mem.uid() == own {
        return Err("es volcable".into());
    }
    Ok(())
}

fn check_status(status: &str) -> Result<(), String> {
    let field = |key: &str| status.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')).map(str::trim).ok_or_else(|| format!("status no dice {key}"));
    for set in ["CapInh", "CapPrm", "CapEff", "CapBnd", "CapAmb"] {
        if u64::from_str_radix(field(set)?, 16) != Ok(0) {
            return Err(format!("le quedan capacidades ({set})"));
        }
    }
    for (key, expected, why) in [("NoNewPrivs", "1", "sin no_new_privs"), ("Seccomp", "2", "sin filtro seccomp"), ("Threads", "1", "mas de un hilo")] {
        if field(key)? != expected {
            return Err(why.into());
        }
    }
    // De fuera adentro: el ultimo es el suyo.
    if field("NSpid")?.split_whitespace().last() != Some("1") {
        return Err("no es el primero de su espacio de PID".into());
    }
    Ok(())
}

/// El tope de hilos: blando y duro, los dos puestos.
fn check_tasks(limits: &str) -> Result<(), String> {
    let line = limits.lines().find_map(|l| l.strip_prefix("Max processes")).ok_or("limits no dice los procesos")?;
    let mut values = line.split_whitespace().map(|v| v.parse::<u64>().ok().filter(|&v| v <= MAX_TASKS));
    match (values.next().flatten(), values.next().flatten()) {
        (Some(_), Some(_)) => Ok(()),
        _ => Err("sin tope de hilos".into()),
    }
}

/// Un solo montaje: un `tmpfs` en `/`, de solo lectura y sin nada ejecutable.
fn check_mounts(mountinfo: &str) -> Result<(), String> {
    let mut lines = mountinfo.lines();
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return Err("no tiene un solo montaje".into());
    };
    // `id padre disp raiz punto opciones [campos]... - tipo origen opciones`.
    let (mount, filesystem) = line.split_once(" - ").ok_or("mountinfo ilegible")?;
    let mount: Vec<&str> = mount.split(' ').collect();
    let (Some(&point), Some(&options)) = (mount.get(4), mount.get(5)) else {
        return Err("mountinfo ilegible".into());
    };
    if point != "/" || filesystem.split(' ').next() != Some("tmpfs") {
        return Err("su raiz no es un tmpfs propio".into());
    }
    for wanted in ["ro", "nosuid", "nodev", "noexec"] {
        if !options.split(',').any(|o| o == wanted) {
            return Err(format!("su raiz no es `{wanted}`"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "Name:\tx\nNSpid:\t812\t1\nThreads:\t1\nCapInh:\t0000000000000000\nCapPrm:\t0000000000000000\n\
                        CapEff:\t0000000000000000\nCapBnd:\t0000000000000000\nCapAmb:\t0000000000000000\nNoNewPrivs:\t1\nSeccomp:\t2\n";

    #[test]
    fn every_line_of_the_status_is_required() {
        assert_eq!(check_status(GOOD), Ok(()));
        for (from, to) in [
            ("CapInh:\t0000000000000000", "CapInh:\t0000000000200000"),
            ("CapPrm:\t0000000000000000", "CapPrm:\t0000000000000100"),
            ("CapEff:\t0000000000000000", "CapEff:\t000001ffffffffff"),
            ("CapBnd:\t0000000000000000", "CapBnd:\t0000000000000001"),
            ("CapAmb:\t0000000000000000", "CapAmb:\tx"),
            ("NoNewPrivs:\t1", "NoNewPrivs:\t0"),
            ("Seccomp:\t2", "Seccomp:\t0"),
            ("Threads:\t1", "Threads:\t2"),
            ("NSpid:\t812\t1", "NSpid:\t812"),
            ("NSpid:\t812\t1", "NSpid:\t812\t2"),
        ] {
            assert!(check_status(&GOOD.replace(from, to)).is_err(), "{to}");
            let key = from.split(':').next().unwrap();
            assert!(check_status(&GOOD.replace(key, "Otra")).is_err(), "sin {key}");
        }
    }

    #[test]
    fn both_task_limits_are_required() {
        let line =
            |soft: &str, hard: &str| format!("Limit  Soft  Hard  Units\nMax processes             {soft}                 {hard}                 processes \n");
        assert_eq!(check_tasks(&line("1024", "1024")), Ok(()));
        for (soft, hard) in [("1025", "1024"), ("1024", "1025"), ("unlimited", "1024"), ("1024", "unlimited")] {
            assert!(check_tasks(&line(soft, hard)).is_err(), "{soft} {hard}");
        }
        assert!(check_tasks("Max open files 8 8 files\n").is_err());
    }

    #[test]
    fn the_only_mount_is_an_empty_read_only_tmpfs() {
        let good = "90 61 0:52 / / ro,nosuid,nodev,noexec,relatime - tmpfs tmpfs rw,size=4k,mode=555\n";
        assert_eq!(check_mounts(good), Ok(()));
        for bad in [
            String::new(),
            format!("{good}{good}"),
            good.replace("ro,", "rw,"),
            good.replace("nosuid,", ""),
            good.replace("nodev,", ""),
            good.replace("noexec,", ""),
            good.replace("- tmpfs", "- ext4"),
            good.replace("/ / ", "/ /proc "),
            good.replace(" - ", " "),
        ] {
            assert!(check_mounts(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn this_process_is_not_isolated() {
        assert!(check(std::process::id()).is_err());
    }
}
