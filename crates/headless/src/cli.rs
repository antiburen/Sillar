//! La linea de ordenes de los modos sin ventana. Lo que no se entiende se rechaza.

use sillar_strings::Lang;
use std::path::PathBuf;
use std::time::Duration;

/// Lado mayor de la vista.
const MAX_SIDE: u32 = 4096;
const MIN_SIDE: u32 = 16;

/// Lo que se saca de la pagina en `--headless`.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Once {
    pub url: String,
    pub screenshot: Option<PathBuf>,
    pub pdf: Option<PathBuf>,
    pub dom: bool,
    pub text: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Mode {
    Once(Once),
    Mcp,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Job {
    pub mode: Mode,
    pub size: (u32, u32),
    pub timeout: Duration,
    pub allow_files: bool,
    pub lang: Option<Lang>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Asked {
    Version,
    Help,
    Run(Job),
}

impl Asked {
    pub fn lang(&self) -> Option<Lang> {
        match self {
            Asked::Run(j) => j.lang,
            _ => None,
        }
    }
}

/// `None`: no piden nada de aqui y arranca el navegador de siempre.
pub(crate) fn parse(args: &[String]) -> Option<Result<Asked, String>> {
    // Lo que sigue a `--single-argument` es una direccion que abre el sistema: no son opciones.
    let args = &args[..args.iter().position(|a| a == "--single-argument").unwrap_or(args.len())];
    let mcp = args.first().is_some_and(|a| a == "mcp");
    if !mcp && !args.iter().any(|a| a == "--headless") {
        let has = |name: &str| args.iter().any(|a| a == name);
        return if has("--help") {
            Some(Ok(Asked::Help))
        } else if has("--version") {
            Some(Ok(Asked::Version))
        } else {
            None
        };
    }
    Some(job(if mcp { &args[1..] } else { args }, mcp))
}

fn job(args: &[String], mcp: bool) -> Result<Asked, String> {
    let mut once = Once::default();
    let mut job = Job { mode: Mode::Mcp, size: (1280, 720), timeout: Duration::from_secs(30), allow_files: !mcp, lang: None };
    for arg in args {
        let (name, value) = arg.split_once('=').map_or((arg.as_str(), None), |(n, v)| (n, Some(v)));
        let path = |default: &str| {
            let p = PathBuf::from(value.filter(|v| !v.is_empty()).unwrap_or(default));
            std::path::absolute(&p).map_err(|e| format!("{}: {e}", p.display()))
        };
        match (name, value) {
            ("--headless", None) if !mcp => {}
            ("--help", None) => return Ok(Asked::Help),
            ("--version", None) => return Ok(Asked::Version),
            ("--screenshot", _) if !mcp => once.screenshot = Some(path("screenshot.png")?),
            ("--print-to-pdf", _) if !mcp => once.pdf = Some(path("output.pdf")?),
            ("--dump-dom", None) if !mcp => once.dom = true,
            ("--dump-text", None) if !mcp => once.text = true,
            ("--allow-files", None) => job.allow_files = true,
            ("--window-size", Some(v)) => {
                let side = |s: &str| s.parse::<u32>().ok().filter(|n| (MIN_SIDE..=MAX_SIDE).contains(n));
                job.size = v
                    .split_once([',', 'x'])
                    .and_then(|(w, h)| Some((side(w)?, side(h)?)))
                    .ok_or_else(|| format!("--window-size takes width,height from {MIN_SIDE} to {MAX_SIDE}"))?;
            }
            ("--timeout", Some(v)) => {
                let ms = v.parse::<u64>().ok().filter(|n| (1..=600_000).contains(n));
                job.timeout = Duration::from_millis(ms.ok_or("--timeout takes milliseconds, up to 600000")?);
            }
            ("--lang", Some(v)) => job.lang = Lang::parse(v),
            _ if !mcp && !arg.starts_with('-') && once.url.is_empty() => once.url = arg.clone(),
            _ => return Err(format!("unknown argument: {arg} (see --help)")),
        }
    }
    if !mcp {
        if once.url.is_empty() {
            return Err("--headless needs a URL (see --help)".into());
        }
        job.mode = Mode::Once(once);
    }
    Ok(Asked::Run(job))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(args: &[&str]) -> Option<Result<Asked, String>> {
        parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn only_what_asks_for_it_leaves_the_usual_browser() {
        assert_eq!(said(&[]), None);
        assert_eq!(said(&["http://a.example/", "--incognito"]), None);
        assert_eq!(said(&["--single-argument", "--headless"]), None);
        assert_eq!(said(&["--single-argument", "mcp"]), None);
        assert_eq!(said(&["http://a.example/mcp", "mcp"]), None);
        assert_eq!(said(&["--version"]), Some(Ok(Asked::Version)));
        assert_eq!(said(&["mcp", "--help"]), Some(Ok(Asked::Help)));
    }

    #[test]
    fn options_are_read_and_the_unknown_is_refused() {
        let Some(Ok(Asked::Run(j))) = said(&["--headless", "--window-size=800,600", "--timeout=5", "--dump-dom", "http://127.0.0.1/"]) else {
            panic!("no se entendio")
        };
        assert_eq!((j.size, j.timeout, j.allow_files), ((800, 600), Duration::from_millis(5), true));
        assert_eq!(j.mode, Mode::Once(Once { url: "http://127.0.0.1/".into(), dom: true, ..Once::default() }));
        let Some(Ok(Asked::Run(j))) = said(&["mcp"]) else { panic!("mcp") };
        assert_eq!((j.mode, j.allow_files), (Mode::Mcp, false));
        for wrong in [
            &["--headless"][..],
            &["--headless", "--perfil=p", "a"],
            &["--headless", "a", "b"],
            &["--headless", "--window-size=1,1", "a"],
            &["--headless", "--window-size=99999,600", "a"],
            &["--headless", "--timeout=0", "a"],
            &["mcp", "http://a.example/"],
            &["mcp", "--dump-dom"],
        ] {
            assert!(matches!(said(wrong), Some(Err(_))), "{wrong:?}");
        }
    }
}
