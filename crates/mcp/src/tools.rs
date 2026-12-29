//! Las herramientas: como se describen a un modelo y como se leen sus argumentos.

use crate::json::{self, Json};

/// Lo mas largo de un texto o una expresion que se manda a una pagina.
const MAX_ARG: usize = 32 << 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TabAction {
    List,
    New(Option<String>),
    Close(Option<usize>),
    Select(usize),
}

/// Una llamada ya comprobada. `element` es el numero de una referencia `e12` de `snapshot`.
#[derive(Clone, Debug, PartialEq)]
pub enum Tool {
    Navigate { url: String },
    Snapshot,
    ReadPage,
    Click { element: u32, button: MouseButton, double: bool },
    Type { element: u32, text: String, submit: bool, append: bool },
    PressKey { key: String },
    SelectOption { element: u32, values: Vec<String> },
    Scroll { element: Option<u32>, direction: ScrollDirection, pixels: Option<u32> },
    WaitFor { text: Option<String>, gone: Option<String>, seconds: Option<f64>, timeout: f64 },
    Screenshot,
    Evaluate { expression: String },
    Console,
    Back,
    Forward,
    Tabs(TabAction),
}

struct Spec {
    name: &'static str,
    description: &'static str,
    /// Propiedades del esquema, ya en JSON, y las obligatorias.
    properties: &'static str,
    required: &'static [&'static str],
}

const REF: &str = r#""ref":{"type":"string","description":"Element reference from snapshot, like e12"}"#;

const TOOLS: [Spec; 15] = [
    Spec {
        name: "navigate",
        description: "Open a URL (http, https, about:blank or data:) in the current tab and wait for the page to settle.",
        properties: r#""url":{"type":"string"}"#,
        required: &["url"],
    },
    Spec {
        name: "snapshot",
        description: "Text tree of the current page with a reference (e1, e2...) for each element you can act on. References are only valid until the page changes.",
        properties: "",
        required: &[],
    },
    Spec { name: "read_page", description: "The readable content of the current page as Markdown.", properties: "", required: &[] },
    Spec {
        name: "click",
        description: "Click an element with the mouse.",
        properties: r#"REF,"button":{"type":"string","enum":["left","right","middle"]},"double":{"type":"boolean"}"#,
        required: &["ref"],
    },
    Spec {
        name: "type",
        description: "Type text into a field, replacing what it holds. submit presses Enter afterwards.",
        properties: r#"REF,"text":{"type":"string"},"submit":{"type":"boolean"},"append":{"type":"boolean","description":"Keep the current value"}"#,
        required: &["ref", "text"],
    },
    Spec {
        name: "press_key",
        description: "Press a key in the page: Enter, Escape, Tab, Backspace, ArrowDown, PageDown, a, Control+a, Shift+Tab...",
        properties: r#""key":{"type":"string"}"#,
        required: &["key"],
    },
    Spec {
        name: "select_option",
        description: "Choose options of a <select> by value or visible label.",
        properties: r#"REF,"values":{"type":"array","items":{"type":"string"}}"#,
        required: &["ref", "values"],
    },
    Spec {
        name: "scroll",
        description: "Scroll the page, or bring an element into view when ref is given.",
        properties: r#"REF,"direction":{"type":"string","enum":["up","down","left","right"]},"pixels":{"type":"integer"}"#,
        required: &[],
    },
    Spec {
        name: "wait_for",
        description: "Wait until a text appears or disappears, or for some seconds.",
        properties: r#""text":{"type":"string"},"text_gone":{"type":"string"},"seconds":{"type":"number"},"timeout":{"type":"number","description":"Seconds, 30 by default, 120 at most"}"#,
        required: &[],
    },
    Spec { name: "screenshot", description: "PNG image of the visible part of the current page.", properties: "", required: &[] },
    Spec {
        name: "evaluate",
        description: "Run JavaScript in the current page and return the result as JSON. A promise is awaited.",
        properties: r#""expression":{"type":"string"}"#,
        required: &["expression"],
    },
    Spec { name: "console_messages", description: "Console messages of the current tab since the last call.", properties: "", required: &[] },
    Spec { name: "back", description: "Go back in the history of the current tab.", properties: "", required: &[] },
    Spec { name: "forward", description: "Go forward in the history of the current tab.", properties: "", required: &[] },
    Spec {
        name: "tabs",
        description: "List, open, close or select tabs. index counts from 0, as in list.",
        properties: r#""action":{"type":"string","enum":["list","new","close","select"]},"index":{"type":"integer"},"url":{"type":"string"}"#,
        required: &["action"],
    },
];

pub(crate) fn exists(name: &str) -> bool {
    TOOLS.iter().any(|t| t.name == name)
}

/// El vector `tools` de `tools/list`.
pub(crate) fn list() -> String {
    let all: Vec<String> = TOOLS
        .iter()
        .map(|t| {
            let required: Vec<String> = t.required.iter().map(|r| json::cadena(r)).collect();
            format!(
                r#"{{"name":"{}","description":{},"inputSchema":{{"type":"object","properties":{{{}}},"required":[{}]}}}}"#,
                t.name,
                json::cadena(t.description),
                t.properties.replace("REF", REF),
                required.join(",")
            )
        })
        .collect();
    format!("[{}]", all.join(","))
}

struct Args<'a>(&'a Json);

impl Args<'_> {
    /// `null` cuenta como ausente.
    fn get(&self, k: &str) -> Option<&Json> {
        self.0.get(k).filter(|v| **v != Json::Nulo)
    }

    fn text(&self, k: &str) -> Result<Option<String>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(Json::Cad(s)) if s.len() <= MAX_ARG => Ok(Some(s.clone())),
            Some(Json::Cad(_)) => Err(format!("`{k}` is too long")),
            Some(_) => Err(format!("`{k}` must be a string")),
        }
    }

    fn need(&self, k: &str) -> Result<String, String> {
        self.text(k)?.ok_or_else(|| format!("`{k}` is required"))
    }

    fn flag(&self, k: &str) -> Result<bool, String> {
        match self.get(k) {
            None => Ok(false),
            Some(Json::Bool(b)) => Ok(*b),
            Some(_) => Err(format!("`{k}` must be true or false")),
        }
    }

    fn number(&self, k: &str, max: f64) -> Result<Option<f64>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(Json::Num(n)) if (0.0..=max).contains(n) => Ok(Some(*n)),
            Some(_) => Err(format!("`{k}` must be a number from 0 to {max}")),
        }
    }

    fn whole(&self, k: &str, max: f64) -> Result<Option<u32>, String> {
        match self.number(k, max)? {
            Some(n) if n.fract() != 0.0 => Err(format!("`{k}` must be a whole number")),
            n => Ok(n.map(|n| n as u32)),
        }
    }

    fn element(&self) -> Result<Option<u32>, String> {
        let Some(r) = self.text("ref")? else { return Ok(None) };
        let digits = r.strip_prefix('e').filter(|d| !d.is_empty() && d.len() < 8 && d.bytes().all(|b| b.is_ascii_digit()));
        digits.and_then(|d| d.parse().ok()).map(Some).ok_or_else(|| "`ref` must be a reference from snapshot, like e12".to_string())
    }
}

pub(crate) fn parse(name: &str, args: &Json) -> Result<Tool, String> {
    let a = Args(args);
    let element = || a.element()?.ok_or_else(|| "`ref` is required".to_string());
    Ok(match name {
        "navigate" => Tool::Navigate { url: a.need("url")? },
        "snapshot" => Tool::Snapshot,
        "read_page" => Tool::ReadPage,
        "click" => {
            let button = match a.text("button")?.as_deref() {
                None | Some("left") => MouseButton::Left,
                Some("right") => MouseButton::Right,
                Some("middle") => MouseButton::Middle,
                Some(_) => return Err("`button` must be left, right or middle".into()),
            };
            Tool::Click { element: element()?, button, double: a.flag("double")? }
        }
        "type" => Tool::Type { element: element()?, text: a.need("text")?, submit: a.flag("submit")?, append: a.flag("append")? },
        "press_key" => Tool::PressKey { key: a.need("key")? },
        "select_option" => {
            let values = match a.get("values") {
                Some(Json::Arr(v)) if v.len() <= 100 => v.iter().map(|x| x.cad().map(str::to_string)).collect::<Option<Vec<_>>>(),
                _ => None,
            };
            Tool::SelectOption { element: element()?, values: values.ok_or("`values` must be a list of strings")? }
        }
        "scroll" => {
            let direction = match a.text("direction")?.as_deref() {
                None | Some("down") => ScrollDirection::Down,
                Some("up") => ScrollDirection::Up,
                Some("left") => ScrollDirection::Left,
                Some("right") => ScrollDirection::Right,
                Some(_) => return Err("`direction` must be up, down, left or right".into()),
            };
            Tool::Scroll { element: a.element()?, direction, pixels: a.whole("pixels", 100_000.0)? }
        }
        "wait_for" => {
            let (text, gone) = (a.text("text")?, a.text("text_gone")?);
            let seconds = a.number("seconds", 120.0)?;
            if text.is_none() && gone.is_none() && seconds.is_none() {
                return Err("give `text`, `text_gone` or `seconds`".into());
            }
            Tool::WaitFor { text, gone, seconds, timeout: a.number("timeout", 120.0)?.unwrap_or(30.0) }
        }
        "screenshot" => Tool::Screenshot,
        "evaluate" => Tool::Evaluate { expression: a.need("expression")? },
        "console_messages" => Tool::Console,
        "back" => Tool::Back,
        "forward" => Tool::Forward,
        "tabs" => {
            let index = a.whole("index", 1000.0)?.map(|i| i as usize);
            Tool::Tabs(match a.need("action")?.as_str() {
                "list" => TabAction::List,
                "new" => TabAction::New(a.text("url")?),
                "close" => TabAction::Close(index),
                "select" => TabAction::Select(index.ok_or("`index` is required")?),
                _ => return Err("`action` must be list, new, close or select".into()),
            })
        }
        _ => return Err("unknown tool".into()),
    })
}
