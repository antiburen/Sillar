//! El atras y adelante del formato 4, anterior a guardar quien pidio cada entrada. Se lee para no
//! perderlo; como no se sabe quien las pidio, ninguna se vuelve a pedir como si fuera del usuario
//! ni de su propio sitio (ver `sillar_host::Asked::unknown`).

use super::{SessionAsked, SessionBack, SessionEntry, decode};
use sillar_protocol::{Bytes, wire_struct};

wire_struct! {
    pub struct Entry {
        pub url: String,
        pub title: String,
        pub key: String,
        pub id: String,
        pub origin: Option<String>,
        pub state: Bytes,
        pub history_state: Bytes,
        pub scroll: (f32, f32),
        pub skip: bool,
        pub visited: i64,
        pub group: u64,
        pub post: bool,
    }
}

wire_struct! {
    pub struct Back {
        pub window: u32,
        pub tab: u32,
        pub url: String,
        pub entries: Vec<Entry>,
        pub current: u32,
    }
}

impl From<Entry> for SessionEntry {
    fn from(e: Entry) -> SessionEntry {
        // Como otro sitio, sin negarle la red local.
        let asked = Some(SessionAsked { initiator: Some("null".into()), space: 0, referrer: None, policy: None });
        SessionEntry {
            url: e.url,
            title: e.title,
            key: e.key,
            id: e.id,
            origin: e.origin,
            state: e.state,
            history_state: e.history_state,
            scroll: e.scroll,
            skip: e.skip,
            visited: e.visited,
            group: e.group,
            post: e.post,
            asked,
        }
    }
}

pub(super) fn read(data: &[u8]) -> Option<Vec<SessionBack>> {
    let (format, tabs) = decode::<(u16, Vec<Back>)>(data).ok()?;
    let tab = |b: Back| SessionBack { window: b.window, tab: b.tab, url: b.url, current: b.current, entries: b.entries.into_iter().map(Into::into).collect() };
    (format == 4).then(|| tabs.into_iter().map(tab).collect())
}

#[cfg(test)]
mod tests {
    use super::{Back, Entry, read};
    use crate::profile::encode;
    use sillar_protocol::Bytes;

    #[test]
    fn a_session_saved_before_opens_without_saying_who_asked() {
        let entry = Entry {
            url: "https://a.example/".into(),
            title: "t".into(),
            key: "k".into(),
            id: "i".into(),
            origin: None,
            state: Bytes(vec![1]),
            history_state: Bytes(Vec::new()),
            scroll: (0.0, 10.0),
            skip: true,
            visited: 7,
            group: 3,
            post: false,
        };
        let back = vec![Back { window: 0, tab: 1, url: entry.url.clone(), entries: vec![entry], current: 0 }];
        let got = read(&encode(&(4u16, back.clone()))).unwrap();
        let e = &got[0].entries[0];
        assert_eq!((got[0].tab, e.url.as_str(), e.visited, e.skip, e.state.0.as_slice()), (1, "https://a.example/", 7, true, [1u8].as_slice()));
        assert_eq!(e.asked.as_ref().map(|a| (a.initiator.as_deref(), a.space)), Some((Some("null"), 0)));
        assert_eq!(read(&encode(&(3u16, back))), None);
    }
}
