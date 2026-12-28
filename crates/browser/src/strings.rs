//! Textos de la interfaz que necesitan tipos del broker (red, procesos, pestanas). El resto esta en
//! `sillar-strings` y se reexporta aqui, asi que `crate::strings::X` sigue valiendo para todo. Los dos
//! idiomas van juntos, como alli.

pub use sillar_strings::*;

use crate::app::tab::Internal;
use crate::host::GoneReason;
use sillar_net::{CertErrorKind, CertificateInfo};
use sillar_protocol::PermissionKind;

/// Por que falla una descarga que no puede esperar turno (ver `download_queue`).
pub(crate) fn dl_too_many_waiting() -> &'static str {
    pick(
        "No se pudo descargar: hay demasiadas descargas esperando turno y esta no se puede volver a pedir",
        "Couldn't download: too many downloads are waiting their turn and this one can't be requested again",
    )
}

/// La barra de los ajustes que no se pueden leer (ver `notice`).
pub(crate) fn settings_unread_notice() -> &'static str {
    pick(
        "No se pueden leer los ajustes: otro programa puede tener el archivo. Hasta entonces, sin JavaScript.",
        "Your settings can't be read: another program may be using the file. JavaScript is off until then.",
    )
}

pub(crate) fn settings_retry() -> &'static str {
    pick("Reintentar", "Try again")
}

/// Una de las dos versiones segun el idioma actual.
fn pick(es: &'static str, en: &'static str) -> &'static str {
    if lang() == Lang::En { en } else { es }
}

pub fn permission_name(k: PermissionKind) -> &'static str {
    match k {
        PermissionKind::Geolocation => pick("Conocer tu ubicación", "Know your location"),
        PermissionKind::Notifications => pick("Mostrar notificaciones", "Show notifications"),
        PermissionKind::Camera => pick("Usar tu cámara", "Use your camera"),
        PermissionKind::Microphone => pick("Usar tu micrófono", "Use your microphone"),
        PermissionKind::ClipboardRead => pick("Ver el texto y las imágenes copiados en el portapapeles", "See text and images copied to the clipboard"),
        PermissionKind::Midi => pick("Usar tus dispositivos MIDI", "Use your MIDI devices"),
        PermissionKind::PersistentStorage => pick("Almacenar datos de forma persistente", "Store data persistently"),
        PermissionKind::StorageAccess => pick("Usar cookies e información del sitio", "Use cookies and site data"),
    }
}

/// Estado de la aceleración por hardware para Configuración.
pub fn gpu_status(status: &crate::host::gpu::GpuStatus, enabled: bool) -> String {
    use crate::host::gpu::GpuStatus;
    match status {
        GpuStatus::Off if enabled => pick("Se activará al reiniciar.", "It will turn on after a restart.").into(),
        GpuStatus::Off => pick("Desactivada: todo se dibuja y decodifica en el procesador.", "Off: everything is drawn and decoded on the CPU.").into(),
        GpuStatus::Starting => pick("Iniciando…", "Starting…").into(),
        GpuStatus::Idle => pick("Se iniciará cuando haga falta.", "It will start when needed.").into(),
        GpuStatus::Running(_) if !enabled => pick("Se desactivará al reiniciar.", "It will turn off after a restart.").into(),
        GpuStatus::Running(a) => format!(
            "{}{}{}",
            pick("En uso: ", "In use: "),
            a.description,
            match (a.dxva_h264, a.dxva_hevc) {
                (true, true) => pick(", con decodificación de vídeo H.264 y HEVC", ", with H.264 and HEVC video decoding"),
                (true, false) => pick(", con decodificación de vídeo H.264", ", with H.264 video decoding"),
                (false, true) => pick(", con decodificación de vídeo HEVC", ", with HEVC video decoding"),
                (false, false) => "",
            }
        ),
        GpuStatus::Unavailable(why) => format!("{}{why}", pick("No disponible: ", "Unavailable: ")),
    }
}

pub fn cert_code(k: CertErrorKind) -> &'static str {
    match k {
        CertErrorKind::Expired => "NET::ERR_CERT_DATE_INVALID",
        CertErrorKind::NameMismatch => "NET::ERR_CERT_COMMON_NAME_INVALID",
        CertErrorKind::UntrustedRoot | CertErrorKind::Distrusted => "NET::ERR_CERT_AUTHORITY_INVALID",
        CertErrorKind::Revoked => "NET::ERR_CERT_REVOKED",
        CertErrorKind::CtRequired => "NET::ERR_CERTIFICATE_TRANSPARENCY_REQUIRED",
        CertErrorKind::Invalid(_) => "NET::ERR_CERT_INVALID",
    }
}

pub fn cert_page_text(k: CertErrorKind, host: &str) -> String {
    cert_warning(host, k == CertErrorKind::Distrusted, k == CertErrorKind::CtRequired)
}

pub fn cert_lines(c: &CertificateInfo) -> Vec<String> {
    let en = lang() == Lang::En;
    let date = |t: i64| {
        let (y, m, d, _, _) = crate::app::local_civil(t);
        if en { format!("{m:02}/{d:02}/{y}") } else { format!("{d:02}/{m:02}/{y}") }
    };
    let fp: String = c.sha256.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().chunks(8).map(|ch| ch.join(":")).collect::<Vec<_>>().join(" ");
    vec![
        format!("{} {}", pick("Emitido para:", "Issued to:"), c.subject),
        format!("{} {}", pick("Emitido por:", "Issued by:"), c.issuer),
        if en {
            format!("Valid from {} to {}", date(c.not_before), date(c.not_after))
        } else {
            format!("Válido desde el {} hasta el {}", date(c.not_before), date(c.not_after))
        },
        format!("{} {}", pick("Número de serie:", "Serial number:"), c.serial_hex),
        pick("Huella SHA-256:", "SHA-256 fingerprint:").to_string(),
        fp,
    ]
}

pub fn crash_text(r: &GoneReason) -> String {
    match r {
        GoneReason::Crashed(Some(c)) => tr(
            format!("El proceso de la página se ha cerrado (código {c:#x}). Vuelve a cargarla para intentarlo de nuevo."),
            format!("The page's process has closed (code {c:#x}). Reload it to try again."),
        ),
        GoneReason::Crashed(None) => {
            pick("El proceso de la página se ha cerrado. Vuelve a cargarla para intentarlo de nuevo.", "The page's process has closed. Reload it to try again.")
                .into()
        }
        GoneReason::Killed(why) => {
            let why = kill_detail(why, lang());
            tr(
                format!("Sillar ha cerrado el proceso de la página porque envió un mensaje no permitido{why}."),
                format!("Sillar closed the page's process because it sent a message that isn't allowed{why}."),
            )
        }
        GoneReason::OutOfMemory => pick(
            "Sin memoria: la página ha superado el límite de memoria y se ha cerrado.",
            "Out of memory: the page went over its memory limit and was closed.",
        )
        .into(),
        GoneReason::UserKilled => pick("Has salido de la página porque no respondía.", "You exited the page because it wasn't responding.").into(),
        GoneReason::LaunchFailed(e) => {
            tr(format!("No se ha podido iniciar el proceso aislado de la página: {e}"), format!("The page's isolated process couldn't be started: {e}"))
        }
    }
}

/// El motivo de una expulsion entre parentesis. Los de un mensaje invalido son textos internos,
/// solo en español: en ingles se dicen nada mas en la salida del programa.
fn kill_detail(why: &str, lang: Lang) -> String {
    if lang == Lang::En && why != sillar_strings::FRAME_HUNG.get() { String::new() } else { format!(" ({why})") }
}

/// El fallo al crear el proceso de una pagina, en el idioma de la interfaz. Los nuestros estan en
/// español: en ingles queda el numero de error del sistema, y el texto entero en la salida.
pub fn launch_detail(error: String, lang: Lang) -> String {
    if lang == Lang::Es {
        return error;
    }
    let number = error.rsplit_once("os error ").and_then(|(_, n)| n.trim_end_matches(')').parse::<i32>().ok());
    number.map_or_else(|| "internal error".to_string(), |n| format!("system error {n}"))
}

/// Por que no se abre ninguna pagina (ver [`crash_text`]): el sistema no deja aislarlas. Con lo que
/// hay que instalar o cambiar.
#[cfg(target_os = "linux")]
pub fn unisolated_text(r: &sillar_sys::sandbox::Refusal) -> String {
    let detail = refusal_detail(r, lang());
    let how = if r.profile {
        pick(
            "Falta el perfil de AppArmor de Sillar: instala su paquete, que lo deja en /opt/sillar con el perfil. Si ya está ahí, cárgalo con: sudo apparmor_parser -r /etc/apparmor.d/sillar",
            "Sillar's AppArmor profile is missing: install its package, which puts it in /opt/sillar with the profile. If it's already there, load it with: sudo apparmor_parser -r /etc/apparmor.d/sillar",
        )
    } else {
        pick(
            "Hacen falta Linux 5.15 o posterior con Landlock, seccomp y espacios de usuario sin privilegios. En un contenedor los suele impedir su perfil de seguridad; en un Debian antiguo se activan con: sudo sysctl kernel.unprivileged_userns_clone=1",
            "Linux 5.15 or later with Landlock, seccomp and unprivileged user namespaces is needed. In a container its security profile usually prevents them; on an old Debian, enable them with: sudo sysctl kernel.unprivileged_userns_clone=1",
        )
    };
    tr(
        format!("Este sistema no deja aislar las páginas, y sin aislarlas no se abre ninguna. {how}{detail}"),
        format!("This system doesn't allow pages to be isolated, and none is opened without isolation. {how}{detail}"),
    )
}

/// La linea del detalle tecnico, en el idioma de la interfaz; ninguna si no hay nada que decir.
#[cfg(target_os = "linux")]
fn refusal_detail(r: &sillar_sys::sandbox::Refusal, lang: Lang) -> String {
    match lang {
        Lang::Es => format!("\nDetalle: {}", r.why),
        Lang::En if r.cause.is_empty() => String::new(),
        Lang::En => format!("\nDetails: {}", r.cause),
    }
}

pub fn internal_title(i: Internal) -> &'static str {
    match i {
        Internal::NewTab => NEW_TAB,
        Internal::History => HISTORY,
        Internal::Bookmarks => BOOKMARKS,
        Internal::Downloads => DOWNLOADS,
        Internal::Settings => SETTINGS,
        Internal::ClearData => CLEAR_DATA,
        Internal::Passwords => PASSWORDS,
        Internal::Addresses => ADDRESSES,
    }
}

#[cfg(all(test, target_os = "linux"))]
mod isolation_tests {
    use super::*;

    /// Solo lo que arregla un perfil pide instalarlo; siempre se dice que capa ha fallado.
    #[test]
    fn a_refusal_says_how_to_install_and_which_layer_failed() {
        for profile in [true, false] {
            let text = unisolated_text(&sillar_sys::sandbox::Refusal { profile, why: "la capa que sea".into(), cause: String::new() });
            assert_eq!(text.contains("sudo apparmor_parser -r /etc/apparmor.d/sillar"), profile, "{text}");
            assert!(text.contains("la capa que sea"), "{text}");
        }
    }

    /// Con la interfaz en ingles el detalle no sale en español.
    #[test]
    fn the_technical_detail_follows_the_interface_language() {
        let refusal = |cause: &str| sillar_sys::sandbox::Refusal { profile: true, why: "la capa que sea".into(), cause: cause.into() };
        assert_eq!(refusal_detail(&refusal("errno 13"), Lang::Es), "\nDetalle: la capa que sea");
        assert_eq!(refusal_detail(&refusal("errno 13"), Lang::En), "\nDetails: errno 13");
        assert_eq!(refusal_detail(&refusal(""), Lang::En), "");
        assert_eq!(kill_detail("trozo de mensaje fuera de sitio", Lang::En), "");
        assert_eq!(kill_detail("trozo de mensaje fuera de sitio", Lang::Es), " (trozo de mensaje fuera de sitio)");
        assert_eq!(launch_detail("no se pudo (os error 1450)".into(), Lang::En), "system error 1450");
        assert_eq!(launch_detail("el perfil no coincide".into(), Lang::En), "internal error");
    }
}
