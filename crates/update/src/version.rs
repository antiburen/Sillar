/// La version de este programa, la de `[workspace.package]`: el unico sitio donde se escribe. No es
/// el numero que presenta el `User-Agent`.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// `MAYOR.MENOR.PARCHE`: tres numeros, sin sufijos. Se ordena como se lee.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.');
        let mut next = || number(parts.next()?).and_then(|n| u32::try_from(n).ok());
        let version = Version { major: next()?, minor: next()?, patch: next()? };
        parts.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Un numero decimal escrito de una sola forma: sin signo, sin ceros delante y que quepa.
pub(crate) fn number(text: &str) -> Option<u64> {
    let canonical = text.bytes().all(|b| b.is_ascii_digit()) && (text == "0" || !text.starts_with('0'));
    if canonical { text.parse().ok() } else { None }
}
