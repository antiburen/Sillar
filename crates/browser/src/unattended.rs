//! Lo que `sillar-headless` necesita de la aplicacion: sus pestanas, la entrada de siempre y la
//! negativa a todo lo que se pregunte.

use crate::app::cmd::Cmd;
use crate::app::nav::ErrorKind;
use crate::app::tab::{Transition, View};
use crate::app::window::Focus;
use crate::app::{self, App};
use crate::host::GoneReason;
use sillar_headless::{Command, Launch, MAX_TABS, Shell, TabState};
use sillar_protocol::DialogKind;
use sillar_sys::window::{EventLoop, WindowEvent};
use sillar_url::Url;

pub(crate) fn run(launch: Launch, started: std::time::Instant) -> i32 {
    let opts = app::Options {
        headless: true,
        hidden: true,
        profile_dir: Some(launch.profile_dir),
        custom_profile: true,
        scale: Some(1.0),
        window_size: Some(launch.size),
        lang: launch.lang,
        no_gpu: true,
        urls: vec!["about:blank".into()],
        ..Default::default()
    };
    app::run_kept(opts, started, Default::default(), Some(launch.session))
}

pub(crate) struct Adapter<'a> {
    pub app: &'a mut App,
    pub el: &'a EventLoop,
}

impl Adapter<'_> {
    /// La ventana en la que se trabaja: la ultima que se abrio o se eligio.
    fn last(&self) -> usize {
        self.app.windows.len().saturating_sub(1)
    }

    /// Ventana y posicion de la pestana `i` de las de todas las ventanas.
    fn at(&self, i: usize) -> Option<(usize, usize)> {
        self.app.windows.iter().enumerate().flat_map(|(w, x)| (0..x.tabs.len()).map(move |t| (w, t))).nth(i)
    }

    /// La pestana activa, con el teclado en su pagina.
    fn front(&mut self) -> Option<(usize, usize)> {
        let w = self.last();
        let win = self.app.windows.get_mut(w)?;
        (win.focus, win.omni.focused, win.focused) = (Focus::Content, false, true);
        Some((w, win.active))
    }
}

impl Shell for Adapter<'_> {
    fn procs(&mut self) -> &mut crate::host::Processes {
        &mut self.app.s.procs
    }

    fn tabs(&mut self) -> Vec<TabState> {
        let last = self.last();
        let windows = self.app.windows.iter().enumerate();
        let tabs = windows.flat_map(|(w, win)| win.tabs.iter().enumerate().map(move |(i, t)| (w == last && i == win.active, t)));
        tabs.map(|(active, t)| TabState {
            page: t.page.filter(|_| matches!(t.view, View::Web)),
            url: t.url().map(|u| u.as_str().to_string()).unwrap_or_default(),
            title: t.title(),
            loading: t.loading || t.nav.as_ref().is_some_and(|n| n.doc.is_none()),
            error: match &t.view {
                View::Error(ErrorKind::Net { code, .. }) => Some(code.to_string()),
                View::Error(ErrorKind::Cert { .. }) => Some("certificate error".into()),
                View::Error(ErrorKind::HttpWarning) => Some("the site has no HTTPS".into()),
                View::Error(ErrorKind::Crashed(GoneReason::LaunchFailed(why))) => Some(format!("its isolated process could not start: {why}")),
                View::Error(ErrorKind::Crashed(GoneReason::OutOfMemory)) => Some("the page ran out of memory".into()),
                View::Error(ErrorKind::Crashed(_)) => Some("the page's process closed unexpectedly".into()),
                View::Error(e) => Some(format!("{e:?}")),
                _ => None,
            },
            active,
            can_back: t.can_back(),
            can_forward: t.can_forward(),
        })
        .collect()
    }

    fn input(&mut self, event: WindowEvent) {
        let Some((w, _)) = self.front() else { return };
        // Las zonas de la ventana (donde esta la pagina) salen de pintarla.
        if matches!(event, WindowEvent::MouseMove { .. }) {
            self.app.paint(w);
        }
        self.app.window_event(self.el, w, event);
    }

    fn navigate(&mut self, url: Url) {
        if let Some((w, t)) = self.front() {
            self.app.navigate(w, t, url, Transition::Typed, None);
        }
    }

    fn command(&mut self, command: Command) {
        let Some((w, _)) = self.front() else { return };
        match command {
            Command::Back => self.app.exec(self.el, w, Cmd::Back),
            Command::Forward => self.app.exec(self.el, w, Cmd::Forward),
            Command::NewTab => {
                let t = self.app.new_tab(w, self.app.windows[w].tabs.len(), true);
                if let Ok(url) = Url::parse("about:blank") {
                    self.app.navigate(w, t, url, Transition::Typed, None);
                }
            }
            Command::CloseTab(i) => {
                if let Some((w, t)) = self.at(i) {
                    self.app.close_tab(w, t);
                }
            }
            Command::SelectTab(i) => {
                if let Some((w, t)) = self.at(i) {
                    self.app.activate_tab(w, t);
                    let chosen = self.app.windows.remove(w);
                    self.app.windows.push(chosen);
                }
            }
        }
    }

    fn settle(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for w in 0..self.app.windows.len() {
            let Some(win) = self.app.windows.get(w) else { break };
            // Recien creada, aun sin medidas.
            if win.bare.is_some_and(|(width, _)| win.layout.content_px.2 != width) {
                self.app.paint(w);
            }
            let tab = self.app.windows[w].tab();
            if let Some(d) = &tab.dialog {
                out.push(format!("{:?} dialog: {}", d.kind, d.message));
                let accepted = d.kind == DialogKind::BeforeUnload;
                self.app.exec(self.el, w, Cmd::DialogReply { accepted, text: None });
            } else if tab.permission.is_some() || tab.download_prompt.is_some() {
                out.push("permission request: denied".into());
                self.app.exec(self.el, w, Cmd::PermissionReply(false));
            }
        }
        // Las que abren las paginas tambien cuentan.
        while self.app.windows.iter().map(|w| w.tabs.len()).sum::<usize>() > MAX_TABS {
            let w = self.last();
            let t = self.app.windows[w].tabs.len() - 1;
            self.app.close_tab(w, t);
        }
        out
    }

    fn quit(&mut self) {
        self.app.exiting = true;
    }
}
