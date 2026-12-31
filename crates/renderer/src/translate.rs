//! De los mensajes del navegador a lo que entiende el motor: la entrada del usuario y las novedades
//! del reproductor; las ventanas, en los dos sentidos, y las peticiones del motor.

use crate::engine::FetchRequest;
use sillar_engine::host as e;
use sillar_protocol as p;
use sillar_sys::ipc::{SharedAccess, SharedHandle, SharedMemory};
use sillar_sys::window::vk;

/// Los rangos de archivo de un cuerpo, en los terminos del protocolo.
pub(crate) fn spans(files: &[e::FileSpan]) -> Vec<p::FileSpan> {
    files.iter().map(|f| p::FileSpan { at: f.at, file: f.file, offset: f.offset, len: f.len }).collect()
}

/// Peticion del motor en los terminos del protocolo.
pub(crate) fn fetch_request(r: e::FetchRequest) -> FetchRequest {
    let mut req = FetchRequest::get(
        &r.url,
        match r.destination {
            e::Destination::Style => p::Destination::Style,
            e::Destination::Image => p::Destination::Image,
            e::Destination::Favicon => p::Destination::Favicon,
            e::Destination::Font => p::Destination::Font,
            e::Destination::Script => p::Destination::Script,
            e::Destination::AudioWorklet => p::Destination::AudioWorklet,
            e::Destination::Worker => p::Destination::Worker,
            e::Destination::Empty => p::Destination::Empty,
            e::Destination::Media => p::Destination::Media,
        },
    );
    req.method = r.method;
    req.keepalive = r.keepalive;
    req.paced = r.paced;
    req.progress = r.progress;
    req.priority = match r.priority {
        e::Priority::Auto => p::FetchPriority::Auto,
        e::Priority::Low => p::FetchPriority::Low,
        e::Priority::High => p::FetchPriority::High,
    };
    req.headers = r.headers;
    req.body = r.body;
    req.files = spans(&r.files);
    req.opaque_origin = r.opaque_origin;
    req.cache = match r.cache {
        e::CacheMode::Default => p::CacheMode::Default,
        e::CacheMode::NoStore => p::CacheMode::NoStore,
        e::CacheMode::Reload => p::CacheMode::Reload,
        e::CacheMode::NoCache => p::CacheMode::NoCache,
        e::CacheMode::ForceCache => p::CacheMode::ForceCache,
        e::CacheMode::OnlyIfCached => p::CacheMode::OnlyIfCached,
    };
    req.redirect = match r.redirect {
        e::RedirectMode::Follow => p::RedirectMode::Follow,
        e::RedirectMode::Error => p::RedirectMode::Error,
        e::RedirectMode::Manual => p::RedirectMode::Manual,
    };
    req.mode = match r.mode {
        e::RequestMode::NoCors => p::RequestMode::NoCors,
        e::RequestMode::Cors => p::RequestMode::Cors,
        e::RequestMode::SameOrigin => p::RequestMode::SameOrigin,
        e::RequestMode::Navigate => p::RequestMode::Navigate,
    };
    req.credentials = match r.credentials {
        e::Credentials::Omit => p::Credentials::Omit,
        e::Credentials::SameOrigin => p::Credentials::SameOrigin,
        e::Credentials::Include => p::Credentials::Include,
    };
    req.referrer_policy = referrer(r.referrer_policy);
    // Lo que no cabe en el mensaje: sin referente, y sin `integrity` para el service worker (la
    // comprobacion es del motor, que la tiene entera).
    req.referrer = r.referrer.map(|u| if u.len() <= p::limits::MAX_URL { u } else { String::new() });
    if r.integrity.len() <= p::limits::MAX_INTEGRITY {
        req.integrity = r.integrity;
    }
    req.worker = r.worker;
    req
}

/// La politica de referente del motor en los terminos del protocolo.
pub(crate) fn referrer(r: Option<e::ReferrerPolicy>) -> p::ReferrerPolicy {
    match r {
        None => p::ReferrerPolicy::Default,
        Some(e::ReferrerPolicy::NoReferrer) => p::ReferrerPolicy::NoReferrer,
        Some(e::ReferrerPolicy::NoReferrerWhenDowngrade) => p::ReferrerPolicy::NoReferrerWhenDowngrade,
        Some(e::ReferrerPolicy::SameOrigin) => p::ReferrerPolicy::SameOrigin,
        Some(e::ReferrerPolicy::Origin) => p::ReferrerPolicy::Origin,
        Some(e::ReferrerPolicy::StrictOrigin) => p::ReferrerPolicy::StrictOrigin,
        Some(e::ReferrerPolicy::OriginWhenCrossOrigin) => p::ReferrerPolicy::OriginWhenCrossOrigin,
        Some(e::ReferrerPolicy::StrictOriginWhenCrossOrigin) => p::ReferrerPolicy::StrictOriginWhenCrossOrigin,
        Some(e::ReferrerPolicy::UnsafeUrl) => p::ReferrerPolicy::UnsafeUrl,
    }
}

fn mods(m: &p::Modifiers) -> e::Modifiers {
    e::Modifiers { shift: m.shift, ctrl: m.ctrl, alt: m.alt, meta: m.meta }
}

fn button(b: p::MouseButton) -> e::MouseButton {
    match b {
        p::MouseButton::Left => e::MouseButton::Left,
        p::MouseButton::Right => e::MouseButton::Right,
        p::MouseButton::Middle => e::MouseButton::Middle,
        _ => e::MouseButton::Other,
    }
}

pub(crate) fn key(k: u16) -> e::Key {
    match k {
        vk::TAB => e::Key::Tab,
        vk::RETURN => e::Key::Enter,
        vk::ESCAPE => e::Key::Escape,
        vk::SPACE => e::Key::Space,
        vk::BACK => e::Key::Backspace,
        vk::DELETE => e::Key::Delete,
        vk::LEFT => e::Key::Left,
        vk::RIGHT => e::Key::Right,
        vk::UP => e::Key::Up,
        vk::DOWN => e::Key::Down,
        vk::HOME => e::Key::Home,
        vk::END => e::Key::End,
        vk::PAGE_UP => e::Key::PageUp,
        vk::PAGE_DOWN => e::Key::PageDown,
        k if k == vk::F1 + 3 => e::Key::F4,
        _ => e::Key::Other,
    }
}

pub(crate) fn input(ev: &p::InputEvent) -> Option<e::InputEvent> {
    use p::InputEvent as I;
    Some(match ev {
        I::MouseMove { x, y, buttons, mods: m } => e::InputEvent::MouseMove { x: *x, y: *y, left: buttons & 1 != 0, mods: mods(m) },
        I::MouseDown { button: b, x, y, clicks, mods: m } => e::InputEvent::MouseDown { button: button(*b), x: *x, y: *y, clicks: *clicks, mods: mods(m) },
        I::MouseUp { button: b, x, y, mods: m } => e::InputEvent::MouseUp { button: button(*b), x: *x, y: *y, mods: mods(m) },
        I::MouseLeave {} => e::InputEvent::MouseLeave,
        I::MouseMotion { dx, dy, buttons, mods: m } => e::InputEvent::MouseMotion { dx: *dx, dy: *dy, left: buttons & 1 != 0, mods: mods(m) },
        I::Wheel { x, y, dx, dy, precise, mods: m } => e::InputEvent::Wheel { x: *x, y: *y, dx: *dx, dy: *dy, precise: *precise, mods: mods(m) },
        I::Key { key: k, pressed: true, mods: m, .. } => e::InputEvent::KeyDown { key: key(*k), vk: *k, mods: mods(m) },
        I::Key { key: k, mods: m, .. } => e::InputEvent::KeyUp { key: key(*k), vk: *k, mods: mods(m) },
        I::SystemMediaKey { key: k, mods: m } => e::InputEvent::SystemMediaKey { key: key(*k), vk: *k, mods: mods(m) },
        I::Text { text } => e::InputEvent::Text(text.clone()),
        I::ImeStart {} => return None,
        I::ImePreedit { text, cursor } => e::InputEvent::ImePreedit { text: text.clone(), cursor: cursor.map(|c| c as usize) },
        I::ImeCommit { text } => e::InputEvent::ImeCommit(text.clone()),
        I::ImeEnd {} => e::InputEvent::ImeEnd,
        I::ImeDelete { before, after } => e::InputEvent::ImeDelete { before: *before as usize, after: *after as usize },
        I::Focus { focused } => e::InputEvent::Focus(*focused),
    })
}

/// Traduce una novedad del reproductor. La memoria compartida se abre aqui, de solo lectura.
pub(crate) fn media_update(ev: p::MediaEvent) -> Option<sillar_engine::MediaUpdate> {
    use p::MediaEvent as E;
    use sillar_engine::MediaUpdate as U;
    use sillar_media::element::Update as S;
    let open_as = |handle: u64, len: usize, access| {
        let shm = SharedMemory::open_received(SharedHandle(handle), len, access).ok()?;
        Some(Box::new(crate::media::Shm(shm)))
    };
    let open = |handle: u64, len: usize| open_as(handle, len, SharedAccess::ReadOnly);
    Some(match ev {
        E::Control { handle } => U::Control(open(handle, sillar_media::shared::CONTROL_LEN)?),
        E::Frames { handle, len, width, height } => U::Frames { memory: open(handle, usize::try_from(len).ok()?)?, width, height },
        E::Metadata { duration, width, height, has_audio, has_video, seekable } => {
            U::State(S::Metadata { duration, width, height, has_audio, has_video, seekable })
        }
        E::Ready { state } => U::State(S::Ready(state)),
        E::Resize { width, height } => U::State(S::Resize { width, height }),
        E::Buffered { ranges, done, suspended } => U::State(S::Buffered { ranges, done, suspended }),
        E::Seeked { seq, ticks } => U::State(S::Seeked { seq, ticks }),
        E::Ended {} => U::State(S::Ended),
        E::Looped {} => U::State(S::Looped),
        E::Error { code, message } => U::State(S::Error { code, message }),
        E::Origin { opaque } => U::Origin { opaque },
        E::Decoder { gpu } => U::Decoder { gpu },
        // La escribe el renderer: es lo unico que abre con escritura.
        E::AudioRing { handle, len } => U::AudioRing(open_as(handle, usize::try_from(len).ok()?, SharedAccess::ReadWrite)?),
        // Aqui se apunta por donde va la lectura: el anillo tambien se abre con escritura.
        E::CaptureRing { handle, len, control } => U::CaptureRing {
            ring: open_as(handle, usize::try_from(len).ok()?, SharedAccess::ReadWrite)?,
            control: open(control, sillar_media::shared::CONTROL_LEN)?,
        },
    })
}

/// Los marcos de la pestana que un documento puede tocar; `None` si el mensaje es otro.
pub(crate) fn frame_tree(m: p::ToRenderer) -> Option<e::FrameTree> {
    let p::ToRenderer::FrameTree {
        self_index,
        top,
        parent,
        children,
        same_top,
        same_parent,
        same_siblings,
        same_children,
        same_grandchildren,
        elsewhere,
        alive,
        next_frame,
        ..
    } = m
    else {
        return None;
    };
    Some(e::FrameTree {
        self_index,
        top,
        parent,
        children,
        same_top,
        same_parent,
        same_siblings,
        same_children,
        same_grandchildren,
        elsewhere,
        alive,
        next_frame,
    })
}

/// La ventana de la que habla un script, para el navegador.
pub(crate) fn window_ref(w: e::WindowRef) -> p::WindowRef {
    match w {
        e::WindowRef::Top => p::WindowRef::Top {},
        e::WindowRef::Parent => p::WindowRef::Parent {},
        e::WindowRef::Child(frame) => p::WindowRef::Child { frame },
        e::WindowRef::Frame(id) => p::WindowRef::Frame { id },
        e::WindowRef::Opener => p::WindowRef::Opener {},
        e::WindowRef::Popup(key) => p::WindowRef::Popup { key },
        e::WindowRef::Window(id) => p::WindowRef::Window { id },
        e::WindowRef::Member(page) => p::WindowRef::Member { page },
        e::WindowRef::Named(base, sel) => {
            use p::window_base as b;
            let (base, id) = match base {
                e::NamedBase::Top => (b::TOP, 0),
                e::NamedBase::Parent => (b::PARENT, 0),
                e::NamedBase::Child(k) => (b::CHILD, k),
                e::NamedBase::Frame(id) => (b::FRAME, id),
            };
            let (index, name) = match sel {
                e::FrameSel::Index(i) => (i, String::new()),
                e::FrameSel::Name(n) => (u32::MAX, n.to_string()),
            };
            p::WindowRef::Named { base, id, index, name }
        }
    }
}

/// La ventana de la que habla el navegador, como la conoce el motor.
pub(crate) fn incoming_ref(r: p::WindowRef) -> Option<e::WindowRef> {
    Some(match r {
        p::WindowRef::Top {} => e::WindowRef::Top,
        p::WindowRef::Parent {} => e::WindowRef::Parent,
        p::WindowRef::Child { frame } => e::WindowRef::Child(frame),
        p::WindowRef::Frame { id } => e::WindowRef::Frame(id),
        // Un hermano con nombre: el mismo objeto que `parent.frames[nombre]`.
        p::WindowRef::Named { base, index: u32::MAX, name, .. } if base == p::window_base::PARENT => {
            e::WindowRef::Named(e::NamedBase::Parent, e::FrameSel::Name(name.into()))
        }
        p::WindowRef::Named { .. } => return None,
        p::WindowRef::Opener {} => e::WindowRef::Opener,
        p::WindowRef::Popup { key } => e::WindowRef::Popup(key),
        p::WindowRef::Window { id } => e::WindowRef::Window(id),
        p::WindowRef::Member { page } => e::WindowRef::Member(page),
    })
}

pub(crate) fn tab_step(step: Option<e::TabStep>) -> p::TabStep {
    match step {
        Some(e::TabStep::Child(frame)) => p::TabStep::Child { frame },
        Some(e::TabStep::Out) => p::TabStep::Out {},
        _ => p::TabStep::Stayed {},
    }
}

/// Novedad de Web Locks del navegador, para la pagina.
pub(crate) fn lock_event(ev: p::LockEvent) -> sillar_webapi::CoordEvent {
    use sillar_webapi::CoordEvent as C;
    let entries = |l: Vec<p::LockInfo>| l.into_iter().map(|i| sillar_webapi::LockEntry { name: i.name, exclusive: i.exclusive, client: i.client }).collect();
    match ev {
        p::LockEvent::Granted { id } => C::Granted(id),
        p::LockEvent::NotAvailable { id } => C::NotAvailable(id),
        p::LockEvent::Stolen { id } => C::Stolen(id),
        p::LockEvent::Failed { id } => C::Failed(id),
        p::LockEvent::Snapshot { id, held, pending } => C::Snapshot { id, held: entries(held), pending: entries(pending) },
    }
}

/// Codec de una pista de Media Source Extensions en el protocolo.
pub(crate) fn mse_codec(c: e::MseCodec) -> u8 {
    match c {
        e::MseCodec::H264 => p::MSE_CODEC_H264,
        e::MseCodec::Hevc => p::MSE_CODEC_HEVC,
        e::MseCodec::Aac => p::MSE_CODEC_AAC,
        e::MseCodec::Vp8 => p::MSE_CODEC_VP8,
        e::MseCodec::Vp9 => p::MSE_CODEC_VP9,
        e::MseCodec::Opus => p::MSE_CODEC_OPUS,
        e::MseCodec::Flac => p::MSE_CODEC_FLAC,
        e::MseCodec::Mp3 => p::MSE_CODEC_MP3,
        e::MseCodec::Vorbis => p::MSE_CODEC_VORBIS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_events() {
        assert_eq!(key(vk::RETURN), e::Key::Enter);
        assert_eq!(key(0x73), e::Key::F4);
        assert_eq!(key(0x41), e::Key::Other);
        let m = p::Modifiers::default();
        assert!(matches!(input(&p::InputEvent::MouseMove { x: 1, y: 2, buttons: 5, mods: m }), Some(e::InputEvent::MouseMove { left: true, .. })));
        assert!(matches!(
            input(&p::InputEvent::Key { key: vk::TAB, scancode: 0, pressed: false, repeat: false, mods: m, ask: 0 }),
            Some(e::InputEvent::KeyUp { key: e::Key::Tab, .. })
        ));
        assert!(input(&p::InputEvent::ImeStart {}).is_none());
    }
}
