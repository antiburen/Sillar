//! Un `pipewire` + `pipewire-pulse` propios para las pruebas, en un directorio temporal y con un
//! sumidero nulo como unica salida: nunca un dispositivo real y nada se graba. Solo para las pruebas
//! que necesitan un servidor de sonido (con la caracteristica `pruebas`).

// Lanza los servidores de sonido de la prueba, no procesos del navegador.
#![allow(clippy::disallowed_methods)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Configuracion de sistema de WirePlumber 0.4; con otra version no se sabe quitar sus monitores de
/// dispositivos y la prueba se omite.
const POLICY: &str = "/usr/share/wireplumber";

pub struct Servers {
    pub dir: PathBuf,
    children: Vec<Child>,
}

impl Drop for Servers {
    fn drop(&mut self) {
        for c in self.children.iter_mut().rev() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

impl Servers {
    fn spawn(&mut self, program: &str) -> std::io::Result<()> {
        let dir = &self.dir;
        let child = Command::new(program)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.join("home"))
            .env("XDG_RUNTIME_DIR", dir.join("run"))
            .env("XDG_CONFIG_HOME", dir.join("home/.config"))
            .env("XDG_STATE_HOME", dir.join("state"))
            // Sin buses: nada de reservar dispositivos ni hablar con el escritorio.
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("WIREPLUMBER_CONFIG_DIR", dir.join("wp"))
            .env("WIREPLUMBER_DATA_DIR", dir.join("wp"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        self.children.push(child);
        Ok(())
    }

    pub fn start() -> std::io::Result<Servers> {
        let dir = std::env::temp_dir().join(format!("sillar-sonido-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut servers = Servers { dir: dir.clone(), children: Vec::new() };
        for sub in ["run", "state", "home/.config/pipewire/pipewire.conf.d"] {
            std::fs::create_dir_all(dir.join(sub))?;
        }
        let wp = dir.join("wp");
        copy_tree(Path::new(POLICY), &wp)?;
        // Ningun monitor de dispositivos: ni ALSA, ni camaras, ni Bluetooth. Lo demas, como viene.
        for name in ["30-alsa-monitor", "30-libcamera-monitor", "30-v4l2-monitor", "50-alsa-config", "50-libcamera-config", "50-v4l2-config"] {
            // El que no este (no todos los paquetes traen libcamera) ya no hay que quitarlo.
            match std::fs::remove_file(wp.join(format!("main.lua.d/{name}.lua"))) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        std::fs::write(
            wp.join("main.lua.d/90-enable-all.lua"),
            "load_module(\"metadata\")\ndefault_access.properties[\"enable-flatpak-portal\"] = false\ndefault_access.enable()\ndevice_defaults.enable()\nstream_defaults.enable()\nload_script(\"suspend-node.lua\")\n",
        )?;
        let main = std::fs::read_to_string(wp.join("wireplumber.conf"))?;
        let main: String = main.lines().filter(|l| !l.contains("bluetooth.lua")).map(|l| format!("{l}\n")).collect();
        std::fs::write(wp.join("wireplumber.conf"), main)?;
        std::fs::write(
            dir.join("home/.config/pipewire/pipewire.conf.d/10-nulo.conf"),
            "context.objects = [ { factory = adapter args = { factory.name = support.null-audio-sink node.name = sumidero-nulo media.class = Audio/Sink object.linger = true audio.position = [ FL FR ] } } ]\n",
        )?;
        servers.spawn("pipewire")?;
        wait_for(&dir.join("run/pipewire-0"))?;
        servers.spawn("wireplumber")?;
        servers.spawn("pipewire-pulse")?;
        wait_for(&dir.join("run/pulse/native"))?;
        // Con el socket puesto, WirePlumber puede no haber acabado de arrancar, y un flujo creado
        // antes se queda sin enlazar: se espera a que haya salida predeterminada.
        until(|| dump(&dir.join("run")).contains("\"default.audio.sink\""))?;
        Ok(servers)
    }
}

/// Los nodos del servidor cuyo directorio de ejecucion es `runtime`, segun `pw-dump`.
pub fn dump(runtime: &Path) -> String {
    dump_with("pw-dump", runtime)
}

/// Si el programa no se puede ejecutar, devuelve por que en vez de entrar en panico: quien llama puede ser el hilo
/// que atiende a las peticiones de la pagina, y la prueba se quedaria esperandolo.
fn dump_with(program: &str, runtime: &Path) -> String {
    match Command::new(program).env_clear().env("PATH", "/usr/bin:/bin").env("XDG_RUNTIME_DIR", runtime).output() {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(e) => format!("{program}: {e}"),
    }
}

fn wait_for(path: &Path) -> std::io::Result<()> {
    until(|| path.exists())
}

fn until(mut done: impl FnMut() -> bool) -> std::io::Result<()> {
    let start = Instant::now();
    while !done() {
        if start.elapsed() > Duration::from_secs(60) {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Arranca los servidores, o dice por que la prueba `name` se omite.
pub fn servers_for(name: &str) -> Option<Servers> {
    let omit = |motivo: &str| {
        let _ = std::io::stderr().write_all(format!("OMITIDA {name}: {motivo}\n").as_bytes());
        None
    };
    let found = |p: &str| Path::new("/usr/bin").join(p).exists();
    if !["pipewire", "wireplumber", "pipewire-pulse", "pw-dump"].iter().all(|p| found(p)) {
        return omit("sin pipewire, wireplumber o pipewire-pulse");
    }
    if !Path::new(POLICY).join("main.lua.d/30-alsa-monitor.lua").exists() {
        return omit("la configuracion de WirePlumber no es la de la serie 0.4");
    }
    Some(Servers::start().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_dump_tool_is_reported_without_a_panic() {
        let said = dump_with("sillar-no-existe", Path::new("/nonexistent"));
        assert!(said.starts_with("sillar-no-existe: "), "{said}");
    }
}
