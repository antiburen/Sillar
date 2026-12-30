//! Los dos trabajos: una pagina y salir, o atender herramientas hasta que se cierre la entrada.

use crate::cli::{Job, Mode, Once};
use crate::page::{Browser, MARKDOWN, MAX_TABS, SNAPSHOT};
use crate::session::{Command, Remote, TabState};
use sillar_mcp::{Driver, Reply, TabAction, Tool};
use std::fs::File;
use std::io::{self, Write};

const DOM: &str = "(document.doctype?'<!DOCTYPE '+document.doctype.name+'>\\n':'')+(document.documentElement?document.documentElement.outerHTML:'')";
const TEXT: &str = "document.body?document.body.innerText:document.documentElement.textContent";

pub(crate) fn work(job: Job, out: Option<File>, version: String) -> impl FnOnce(Remote) -> i32 + Send + 'static {
    move |remote| {
        let done = Browser::new(remote, job.size, job.allow_files, job.timeout).and_then(|mut browser| match (job.mode, out) {
            (Mode::Once(what), _) => once(&mut browser, &what),
            (Mode::Mcp, Some(out)) => sillar_mcp::serve(io::stdin().lock(), out, &version, &mut browser).map_err(|e| e.to_string()),
            (Mode::Mcp, None) => Err("no standard output".into()),
        });
        match done {
            Ok(()) => 0,
            Err(why) => {
                let _ = writeln!(io::stderr(), "sillar: {why}");
                1
            }
        }
    }
}

fn once(browser: &mut Browser, what: &Once) -> Result<(), String> {
    let url = browser.address(&what.url)?;
    browser.navigate(url)?;
    if let Some(path) = &what.screenshot {
        let png = browser.screenshot()?;
        std::fs::write(path, png).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    }
    if let Some(path) = &what.pdf {
        browser.pdf(path)?;
    }
    let print = |text: String| {
        let mut out = io::stdout().lock();
        writeln!(out, "{text}").and_then(|()| out.flush()).map_err(|e| format!("standard output: {e}"))
    };
    if what.dom {
        print(browser.js(DOM)?)?;
    }
    if what.text {
        print(browser.js(TEXT)?)?;
    }
    Ok(())
}

fn header(tab: &TabState) -> String {
    format!("URL: {}\nTitle: {}", tab.url, tab.title)
}

impl Browser {
    /// Lo que se ha descartado desde la respuesta anterior, para quien maneja el navegador.
    fn notes(&self) -> String {
        let dismissed = std::mem::take(&mut self.remote.seen().dismissed);
        dismissed.into_iter().map(|d| format!("\nDismissed {d}")).collect()
    }

    fn here(&self, done: &str) -> Result<String, String> {
        Ok(format!("{done}\n{}", header(&self.active()?)))
    }

    /// La pagina contada por `script`, con su direccion delante.
    fn describe(&mut self, script: &str) -> Result<String, String> {
        let tab = self.active()?;
        let body = if tab.url == "about:blank" && tab.error.is_none() { "(empty page)".to_string() } else { self.js(script)? };
        Ok(format!("{}\n\n{body}", header(&tab)))
    }

    fn console(&mut self) -> Result<String, String> {
        let page = self.active()?.page;
        let mut seen = self.remote.seen();
        let mut mine = Vec::new();
        seen.console.retain(|(p, line)| {
            if Some(*p) == page {
                mine.push(line.replacen("[marco]", "[frame]", 1));
            }
            Some(*p) != page
        });
        Ok(if mine.is_empty() { "no new console messages".into() } else { mine.join("\n") })
    }

    fn list_tabs(&self) -> Result<String, String> {
        let all = self.tabs()?;
        let line = |(i, t): (usize, &TabState)| format!("{i}{} {} - {}", if t.active { " (current)" } else { "" }, t.title, t.url);
        Ok(all.iter().enumerate().map(line).collect::<Vec<_>>().join("\n"))
    }

    fn tab(&mut self, action: TabAction) -> Result<String, String> {
        let count = self.tabs()?.len();
        let check = |i: usize| if i < count { Ok(i) } else { Err(format!("there is no tab {i}")) };
        match action {
            TabAction::List => {}
            TabAction::New(url) => {
                if count >= MAX_TABS {
                    return Err(format!("too many tabs (at most {MAX_TABS})"));
                }
                let url = url.map(|u| self.address(&u)).transpose()?;
                self.remote.ui(|s| s.command(Command::NewTab))?;
                match url {
                    Some(url) => self.navigate(url)?,
                    None => self.settle(self.timeout, self.timeout, std::time::Duration::from_millis(100))?,
                }
            }
            TabAction::Close(i) => {
                let active = self.tabs()?.iter().position(|t| t.active).unwrap_or(0);
                let i = check(i.unwrap_or(active))?;
                let fresh = self.remote.ui(move |s| {
                    // Sin pestanas se cerraria el navegador.
                    let last = s.tabs().len() == 1;
                    if last {
                        s.command(Command::NewTab);
                    }
                    s.command(Command::CloseTab(i));
                    last
                })?;
                // La nueva aun no tiene direccion ni pagina: lo que se pida despues las necesita.
                if fresh {
                    self.settle(self.timeout, self.timeout, std::time::Duration::from_millis(100))?;
                }
            }
            TabAction::Select(i) => {
                let i = check(i)?;
                self.remote.ui(move |s| s.command(Command::SelectTab(i)))?;
            }
        }
        self.list_tabs()
    }

    fn tool(&mut self, tool: Tool) -> Result<Reply, String> {
        let text = match tool {
            Tool::Navigate { url } => {
                let url = self.address(&url)?;
                self.navigate(url)?;
                self.here("Loaded.")?
            }
            Tool::Snapshot => self.describe(SNAPSHOT)?,
            Tool::ReadPage => self.describe(MARKDOWN)?,
            Tool::Click { element, button, double } => {
                self.click(element, button, double)?;
                self.here(&format!("Clicked e{element}."))?
            }
            Tool::Type { element, text, submit, append } => {
                self.type_text(element, &text, submit, append)?;
                self.here(&format!("Typed into e{element}."))?
            }
            Tool::PressKey { key } => {
                self.press(&key)?;
                self.here("Key pressed.")?
            }
            Tool::SelectOption { element, values } => {
                let chosen = self.select(element, &values)?;
                format!("Selected: {chosen}")
            }
            Tool::Scroll { element, direction, pixels } => self.scroll(element, direction, pixels)?,
            Tool::WaitFor { text, gone, seconds, timeout } => self.wait_for(text.as_deref(), gone.as_deref(), seconds, timeout)?,
            Tool::Screenshot => {
                let png = self.screenshot()?;
                let note = format!("{}{}", header(&self.active()?), self.notes());
                return Ok(Reply::Png { png, note });
            }
            Tool::Evaluate { expression } => self.evaluate(&expression)?,
            Tool::Console => self.console()?,
            Tool::Back => {
                self.history(Command::Back)?;
                self.here("Went back.")?
            }
            Tool::Forward => {
                self.history(Command::Forward)?;
                self.here("Went forward.")?
            }
            Tool::Tabs(action) => self.tab(action)?,
        };
        Ok(Reply::Text(format!("{text}{}", self.notes())))
    }
}

impl Driver for Browser {
    fn call(&mut self, tool: Tool) -> Result<Reply, String> {
        self.tool(tool).map_err(|e| format!("{e}{}", self.notes()))
    }
}
