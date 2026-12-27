//! Que familia dice la configuracion de fontconfig para cada generica. Se leen sus archivos (`fonts.conf`, lo que
//! incluye y la del usuario); no se enlaza ni se ejecuta nada.
//!
//! De lo que describe `fonts-conf(5)` se atiende lo que decide familias: `include`, `alias` y `match` sobre el
//! patron, con `test` de `family` y `lang` y `edit` de `family`. Una regla que pregunta otra cosa se salta entera.
//! No se atienden `selectfont`, `dir` ni los `match` sobre la fuente o el barrido. Todo con topes.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 512;
const MAX_FILE_BYTES: u64 = 1 << 20;
const MAX_TOTAL_BYTES: u64 = 4 << 20;
/// Inclusiones anidadas.
const MAX_INCLUDE_DEPTH: usize = 8;
const MAX_ELEMENT_DEPTH: usize = 16;
const MAX_ELEMENTS: usize = 1 << 16;
const MAX_RULES: usize = 8192;
/// Familias de un patron mientras se le aplican las reglas.
const MAX_FAMILIES: usize = 512;
/// Comparaciones de familias que puede costar resolver una generica.
const MAX_STEPS: usize = 1 << 23;

/// El idioma del sistema como lo toma fontconfig (`FC_LANG`, `LC_ALL`, `LC_CTYPE`, `LANG`): `ja-jp`, `en-us`.
pub(crate) fn system_lang(var: impl Fn(&str) -> Option<OsString>) -> String {
    let value = ["FC_LANG", "LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(|name| var(name).and_then(|v| v.into_string().ok()).filter(|v| !v.is_empty()));
    let value = value.unwrap_or_default();
    let tag = value.split(['.', '@', ':']).next().unwrap_or("").replace('_', "-").to_ascii_lowercase();
    if tag.is_empty() || tag == "c" || tag == "posix" { "en".into() } else { tag }
}

/// Un elemento XML: lo justo para estas configuraciones.
#[derive(Default)]
struct Element {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Element>,
    text: String,
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == name).map(|a| a.1.as_str())
    }
    fn strings(&self) -> Vec<String> {
        self.children.iter().filter(|c| c.name == "string" || c.name == "family").map(|c| c.text.trim().to_string()).collect()
    }
}

/// Las entidades predefinidas y las numericas; las demas se dejan como estan.
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let found = rest.bytes().take(12).position(|b| b == b';').and_then(|end| {
            let c = match &rest[1..end] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                n => {
                    let n = n.strip_prefix('#')?;
                    let code = n.strip_prefix('x').map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
                    char::from_u32(code)?
                }
            };
            Some((c, end + 1))
        });
        let (c, used) = found.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[used..];
    }
    out.push_str(rest);
    out
}

/// El elemento raiz de un documento; `None` si esta mal formado o pasa de los topes.
fn parse_xml(text: &str) -> Option<Element> {
    let mut stack = vec![Element::default()];
    let mut elements = 0;
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let words = &rest[..open];
        if !words.trim().is_empty() {
            stack.last_mut()?.text.push_str(&unescape(words));
        }
        rest = &rest[open..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = &after[after.find("-->")? + 3..];
        } else if rest.starts_with("<?") {
            rest = &rest[rest.find("?>")? + 2..];
        } else if rest.starts_with("<!") {
            // `DOCTYPE`, quiza con un subconjunto interno entre corchetes.
            let close = rest.find('>')?;
            let end = match rest.find('[').filter(|&b| b < close) {
                Some(bracket) => bracket + rest[bracket..].find("]>")? + 1,
                None => close,
            };
            rest = &rest[end + 1..];
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>')?;
            let element = stack.pop()?;
            if element.name != after[..end].trim() {
                return None;
            }
            stack.last_mut()?.children.push(element);
            rest = &after[end + 1..];
        } else {
            // El `>` que cierra la etiqueta no es el que vaya entre comillas.
            let mut quote = None;
            let end = rest.bytes().position(|b| {
                match quote {
                    Some(q) if b == q => quote = None,
                    None if b == b'"' || b == b'\'' => quote = Some(b),
                    None => return b == b'>',
                    _ => {}
                }
                false
            })?;
            let mut tag = &rest[1..end];
            rest = &rest[end + 1..];
            let empty = tag.ends_with('/');
            tag = tag.strip_suffix('/').unwrap_or(tag);
            let name_end = tag.find(|c: char| c.is_ascii_whitespace()).unwrap_or(tag.len());
            let mut element = Element { name: tag[..name_end].to_string(), ..Element::default() };
            let mut attrs = tag[name_end..].trim_start();
            while let Some(eq) = attrs.find('=') {
                let value = attrs[eq + 1..].trim_start();
                let q = value.chars().next().filter(|&c| c == '"' || c == '\'')?;
                let close = value[1..].find(q)? + 1;
                element.attrs.push((attrs[..eq].trim().to_string(), unescape(&value[1..close])));
                attrs = value[close + 1..].trim_start();
                if element.attrs.len() > 16 {
                    return None;
                }
            }
            elements += 1;
            if elements > MAX_ELEMENTS || stack.len() > MAX_ELEMENT_DEPTH || element.name.is_empty() {
                return None;
            }
            if empty {
                stack.last_mut()?.children.push(element);
            } else {
                stack.push(element);
            }
        }
    }
    if stack.len() != 1 {
        return None;
    }
    stack.pop()?.children.pop()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Qual {
    Any,
    All,
    First,
    NotFirst,
}

struct Test {
    lang: bool,
    qual: Qual,
    contains: bool,
    negated: bool,
    /// Normalizados.
    values: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
enum Mode {
    Prepend,
    PrependFirst,
    Append,
    AppendLast,
    Assign,
    AssignReplace,
    Delete,
    DeleteAll,
}

struct Rule {
    tests: Vec<Test>,
    edits: Vec<(Mode, Vec<String>)>,
}

/// Como compara fontconfig los nombres de familia: sin mayusculas ni espacios.
fn normal(name: &str) -> String {
    name.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

fn test(e: &Element) -> Option<Test> {
    let lang = match e.attr("name")? {
        "family" => false,
        "lang" => true,
        _ => return None,
    };
    let qual = match e.attr("qual").unwrap_or("any") {
        "any" => Qual::Any,
        "all" => Qual::All,
        "first" => Qual::First,
        "not_first" => Qual::NotFirst,
        _ => return None,
    };
    let (contains, negated) = match e.attr("compare").unwrap_or("eq") {
        "eq" => (false, false),
        "not_eq" => (false, true),
        "contains" => (true, false),
        "not_contains" => (true, true),
        _ => return None,
    };
    let values: Vec<String> = e.strings().iter().map(|v| normal(v)).collect();
    (!values.is_empty()).then_some(Test { lang, qual, contains, negated, values })
}

/// Las pruebas de un `alias` o un `match`; `None` si alguna no se entiende.
fn tests(e: &Element) -> Option<Vec<Test>> {
    e.children.iter().filter(|c| c.name == "test").map(test).collect()
}

fn match_rule(e: &Element) -> Option<Rule> {
    if e.attr("target").is_some_and(|t| t != "pattern") {
        return None;
    }
    let tests = tests(e)?;
    let mut edits = Vec::new();
    for edit in e.children.iter().filter(|c| c.name == "edit" && c.attr("name") == Some("family")) {
        let mode = match edit.attr("mode").unwrap_or("assign") {
            "prepend" => Mode::Prepend,
            "prepend_first" => Mode::PrependFirst,
            "append" => Mode::Append,
            "append_last" => Mode::AppendLast,
            "assign" => Mode::Assign,
            "assign_replace" => Mode::AssignReplace,
            "delete" => Mode::Delete,
            "delete_all" => Mode::DeleteAll,
            _ => continue,
        };
        edits.push((mode, edit.strings()));
    }
    (!edits.is_empty()).then_some(Rule { tests, edits })
}

/// `alias` es un `match` de su familia: `prefer` delante, `accept` detras y `default` al final.
fn alias_rule(e: &Element) -> Option<Rule> {
    let family = e.children.iter().find(|c| c.name == "family")?.text.trim();
    let mut tests = tests(e)?;
    tests.push(Test { lang: false, qual: Qual::Any, contains: false, negated: false, values: vec![normal(family)] });
    let edits: Vec<(Mode, Vec<String>)> = [("prefer", Mode::Prepend), ("accept", Mode::Append), ("default", Mode::AppendLast)]
        .iter()
        .filter_map(|&(name, mode)| Some((mode, e.children.iter().find(|c| c.name == name)?.strings())))
        .collect();
    (!edits.is_empty()).then_some(Rule { tests, edits })
}

/// Las reglas en el orden en que fontconfig las aplica.
#[derive(Default)]
pub(crate) struct Config {
    rules: Vec<Rule>,
}

struct Loader<'a, F> {
    var: &'a F,
    /// La carpeta del archivo principal, de la que cuelgan las rutas relativas.
    root: PathBuf,
    seen: HashSet<PathBuf>,
    bytes: u64,
    config: Config,
}

impl<F: Fn(&str) -> Option<OsString>> Loader<'_, F> {
    fn dir(&self, name: &str) -> Option<PathBuf> {
        (self.var)(name).map(PathBuf::from).filter(|p| p.is_absolute())
    }

    fn resolve(&self, include: &Element, from: &Path) -> Option<PathBuf> {
        let path = include.text.trim();
        if path.is_empty() {
            return None;
        }
        if let Some(under_home) = path.strip_prefix('~') {
            return Some(self.dir("HOME")?.join(under_home.trim_start_matches('/')));
        }
        match include.attr("prefix") {
            Some("xdg") => Some(self.dir("XDG_CONFIG_HOME").or_else(|| Some(self.dir("HOME")?.join(".config")))?.join(path)),
            Some("relative") => Some(from.parent()?.join(path)),
            _ => Some(self.root.join(path)),
        }
    }

    /// Un archivo, o los `[0-9]*.conf` de una carpeta en orden.
    fn load(&mut self, path: &Path, depth: usize) {
        if depth > MAX_INCLUDE_DEPTH || self.seen.len() >= MAX_FILES {
            return;
        }
        let Ok(meta) = std::fs::metadata(path) else { return };
        if !std::fs::canonicalize(path).is_ok_and(|real| self.seen.insert(real)) {
            return;
        }
        if meta.is_dir() {
            let Ok(entries) = std::fs::read_dir(path) else { return };
            let mut files: Vec<PathBuf> = entries
                .flatten()
                .take(MAX_FILES * 4)
                .map(|e| e.path())
                .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()) && n.ends_with(".conf")))
                .collect();
            files.sort();
            for f in files {
                self.load(&f, depth + 1);
            }
            return;
        }
        // Solo archivos normales: abrir una tuberia colgaria.
        if !meta.is_file() || meta.len() > MAX_FILE_BYTES || self.bytes + meta.len() > MAX_TOTAL_BYTES {
            return;
        }
        let Ok(file) = std::fs::File::open(path) else { return };
        let mut text = String::new();
        if file.take(MAX_FILE_BYTES).read_to_string(&mut text).is_err() {
            return;
        }
        self.bytes += text.len() as u64;
        let Some(document) = parse_xml(&text).filter(|d| d.name == "fontconfig") else { return };
        for e in &document.children {
            let rule = match e.name.as_str() {
                "include" => {
                    if let Some(p) = self.resolve(e, path) {
                        self.load(&p, depth + 1);
                    }
                    None
                }
                "alias" => alias_rule(e),
                "match" => match_rule(e),
                _ => None,
            };
            if let Some(rule) = rule
                && self.config.rules.len() < MAX_RULES
            {
                self.config.rules.push(rule);
            }
        }
    }
}

impl Config {
    /// La configuracion que usaria fontconfig con esas variables de entorno (`FONTCONFIG_FILE`, `FONTCONFIG_PATH`,
    /// `HOME`, `XDG_CONFIG_HOME`). Vacia si no hay ninguna.
    pub(crate) fn load(var: impl Fn(&str) -> Option<OsString>) -> Config {
        let base = var("FONTCONFIG_PATH").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| "/etc/fonts".into());
        let main = base.join(var("FONTCONFIG_FILE").map(PathBuf::from).unwrap_or_else(|| "fonts.conf".into()));
        let root = main.parent().map(Path::to_path_buf).unwrap_or(base);
        let mut loader = Loader { var: &var, root, seen: HashSet::new(), bytes: 0, config: Config::default() };
        loader.load(&main, 0);
        loader.config
    }

    /// Las familias que se probarian, en orden, para `generic` en el idioma `lang` (en minusculas).
    pub(crate) fn families(&self, generic: &str, lang: &str) -> Vec<String> {
        // (normalizado, tal como se escribio).
        let mut list = vec![(normal(generic), generic.to_string())];
        let mut steps = 0;
        for rule in &self.rules {
            steps += list.len() * rule.tests.len().max(1);
            if steps > MAX_STEPS {
                break;
            }
            apply(rule, &mut list, lang);
        }
        list.into_iter().map(|f| f.1).collect()
    }
}

fn apply(rule: &Rule, list: &mut Vec<(String, String)>, lang: &str) {
    // Donde caso la familia: las ediciones van respecto a ella.
    let mut at = None;
    for t in &rule.tests {
        if t.lang {
            let spoken = t.values.iter().any(|v| lang == v || lang.strip_prefix(v.as_str()).is_some_and(|rest| rest.starts_with('-')));
            if spoken == t.negated {
                return;
            }
            continue;
        }
        let holds = |f: &(String, String)| t.values.iter().any(|v| if t.contains { f.0.contains(v.as_str()) } else { &f.0 == v }) != t.negated;
        let found = match t.qual {
            Qual::Any => list.iter().position(holds),
            Qual::All => {
                if !list.iter().all(holds) {
                    return;
                }
                continue;
            }
            Qual::First => list.first().filter(|f| holds(f)).map(|_| 0),
            Qual::NotFirst => list.iter().skip(1).position(holds).map(|i| i + 1),
        };
        let Some(found) = found else { return };
        at = Some(found);
    }
    for (mode, values) in &rule.edits {
        let new = values.iter().map(|v| (normal(v), v.clone()));
        let len = list.len();
        let here = at.filter(|&i| i < len);
        match mode {
            Mode::Prepend => {
                let i = here.unwrap_or(0);
                list.splice(i..i, new);
                // La que caso se corre.
                at = here.map(|i| i + values.len());
            }
            Mode::PrependFirst => {
                list.splice(0..0, new);
                at = here.map(|i| i + values.len());
            }
            Mode::Append => {
                let i = here.map_or(len, |i| i + 1);
                list.splice(i..i, new);
            }
            Mode::AppendLast => list.extend(new),
            Mode::Assign => {
                list.splice(here.map_or(0..len, |i| i..i + 1), new);
            }
            Mode::AssignReplace => {
                list.splice(.., new);
            }
            Mode::Delete => {
                if let Some(i) = here {
                    list.remove(i);
                    at = None;
                }
            }
            Mode::DeleteAll => list.clear(),
        }
        list.truncate(MAX_FAMILIES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sillar-fontconfig-{name}-{}", std::process::id()));
        fs::create_dir(&dir).expect("la carpeta temporal no existia");
        dir
    }

    fn env(pairs: &[(&'static str, PathBuf)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        let pairs = pairs.to_vec();
        move |name| pairs.iter().find(|p| p.0 == name).map(|p| p.1.clone().into_os_string())
    }

    fn conf(body: &str) -> String {
        format!("<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"fonts.dtd\" [ <!ENTITY x \"y\"> ]>\n<fontconfig>{body}</fontconfig>\n")
    }

    fn first(c: &Config, generic: &str, lang: &str) -> String {
        c.families(generic, lang).remove(0)
    }

    #[test]
    fn includes_aliases_matches_and_the_user_config_are_applied_in_order() {
        let root = scratch("reglas");
        let user = root.join("usuario");
        fs::create_dir_all(root.join("conf.d")).unwrap();
        fs::create_dir_all(user.join("fontconfig")).unwrap();
        let main = "<include ignore_missing='yes'>conf.d</include><include prefix=\"xdg\">fontconfig/fonts.conf</include>\
                    <include ignore_missing='yes'>no-esta.conf</include>";
        fs::write(root.join("fonts.conf"), conf(main)).unwrap();
        // Sin numero delante no cuenta.
        fs::write(root.join("conf.d/otro.conf"), conf("<alias><family>serif</family><prefer><family>No</family></prefer></alias>")).unwrap();
        fs::write(
            root.join("conf.d/49-sans.conf"),
            conf(
                "<match><test qual='all' name='family' compare='not_eq'><string>sans-serif</string></test>\
                 <test qual='all' name='family' compare='not_eq'><string>monospace</string></test>\
                 <edit name='family' mode='append_last'><string>sans-serif</string></edit></match>",
            ),
        )
        .unwrap();
        fs::write(
            root.join("conf.d/60-latin.conf"),
            conf(
                "<!-- <alias> comentado --><alias binding=\"same\"><family>Sans-Serif</family><prefer><family>Primera Sans</family>\
                 <family>Segunda &amp; Sans</family></prefer></alias>\
                 <alias><family>monospace</family><prefer><family>Mono</family></prefer></alias>\
                 <match target='font'><edit name='family'><string>No</string></edit></match>\
                 <match><test name='prgname'><string>x</string></test><edit name='family'><string>No</string></edit></match>\
                 <match><test name='lang'><string>ja</string></test><test name='family'><string>sans-serif</string></test>\
                 <edit name='family' mode='prepend' binding='strong'><string>Sans JA</string></edit></match>",
            ),
        )
        .unwrap();
        let system = Config::load(env(&[("FONTCONFIG_PATH", root.clone())]));
        assert_eq!(first(&system, "sans-serif", "en-us"), "Primera Sans");
        assert_eq!(system.families("sans-serif", "en-us")[1], "Segunda & Sans");
        assert_eq!(first(&system, "monospace", "en-us"), "Mono");
        // `system-ui` no esta configurada: cae en la de `sans-serif`.
        assert_eq!(system.families("system-ui", "en-us"), ["system-ui", "Primera Sans", "Segunda & Sans", "sans-serif"]);
        assert_eq!(first(&system, "serif", "en-us"), "serif");
        // Las de un idioma, donde estaba la que caso: despues de las que ya se habian puesto delante.
        assert_eq!(system.families("sans-serif", "ja-jp"), ["Primera Sans", "Segunda & Sans", "Sans JA", "sans-serif"]);

        let mine = "<match><test name='family'><string>monospace</string></test>\
                    <edit name='family' mode='assign_replace'><string>La Mia</string></edit></match>";
        fs::write(user.join("fontconfig/fonts.conf"), conf(mine)).unwrap();
        let both = Config::load(env(&[("FONTCONFIG_PATH", root.clone()), ("XDG_CONFIG_HOME", user.clone())]));
        assert_eq!(both.families("monospace", "en"), ["La Mia"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn broken_huge_and_circular_files_are_ignored() {
        let root = scratch("hostil");
        let env = env(&[("FONTCONFIG_PATH", root.clone())]);
        let alias = "<alias><family>serif</family><prefer><family>Buena</family></prefer></alias>";
        // Se incluye a si mismo y a dos que se incluyen entre si.
        fs::write(root.join("fonts.conf"), conf(&format!("<include>fonts.conf</include><include>a.conf</include>{alias}"))).unwrap();
        fs::write(root.join("a.conf"), conf("<include>b.conf</include>")).unwrap();
        fs::write(root.join("b.conf"), conf("<include>a.conf</include>")).unwrap();
        assert_eq!(first(&Config::load(&env), "serif", "en"), "Buena");
        let deep = "<a>".repeat(100_000);
        let huge = format!("<fontconfig>{alias}{}</fontconfig>", " ".repeat(MAX_FILE_BYTES as usize));
        for bad in [deep.as_str(), huge.as_str(), "<fontconfig><alias>", "<fontconfig></otro>", "<", "<!-- sin fin", "<a b=>", "<a b='x>", "\u{0}\u{1}"] {
            fs::write(root.join("fonts.conf"), bad).unwrap();
            assert_eq!(Config::load(&env).families("serif", "en"), ["serif"], "{}", &bad[..bad.len().min(40)]);
        }
        // Reglas que crecen sin parar: la lista tiene tope.
        let grow = "<match><edit name='family' mode='append'><string>x</string><string>y</string></edit></match>".repeat(2000);
        fs::write(root.join("fonts.conf"), conf(&grow)).unwrap();
        assert_eq!(Config::load(&env).families("serif", "en").len(), MAX_FAMILIES);
        // Mutaciones de un archivo bueno: sin panicos.
        let good = conf(&format!("{alias}<match><test name='lang'><string>ja</string></test><edit name='family'><string>&#x41;&amp;</string></edit></match>"));
        for i in 0..good.len() {
            for c in ["<", ">", "&", "\"", "'", "/", "é", ""] {
                if good.is_char_boundary(i) && good.is_char_boundary(i + 1) {
                    let _ = parse_xml(&format!("{}{c}{}", &good[..i], &good[i + 1..]));
                }
            }
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_system_language_comes_from_the_locale() {
        let lang = |pairs: &[(&'static str, &str)]| system_lang(env(&pairs.iter().map(|p| (p.0, PathBuf::from(p.1))).collect::<Vec<_>>()));
        assert_eq!(lang(&[("LANG", "ja_JP.UTF-8")]), "ja-jp");
        assert_eq!(lang(&[("LANG", "en_US.UTF-8"), ("LC_CTYPE", "zh_TW.UTF-8")]), "zh-tw");
        assert_eq!(lang(&[("LANG", "en_US.UTF-8"), ("LC_ALL", "C.UTF-8")]), "en");
        assert_eq!(lang(&[("LC_ALL", ""), ("LANG", "ca_ES@valencia")]), "ca-es");
        assert_eq!(lang(&[]), "en");
    }
}
