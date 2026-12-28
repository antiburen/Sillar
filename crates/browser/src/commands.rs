//! Ordenes de la interfaz, menus y atajos de teclado (los de Chrome en Windows).

use crate::app::tab::Internal;
use crate::strings as s;
use crate::ui::Icon;
use sillar_protocol::{EditCommand, InputEvent, MediaKind, MediaMenuAction, PageId, media_flags};
use sillar_sys::window::{KeyEvent, vk};

#[derive(Clone, Debug, PartialEq)]
pub enum SettingChange {
    Theme(u8),
    BookmarksBar(bool),
    HomeButton(bool),
    Engine(u8),
    Startup(u8),
    /// Guardar tambien lo escrito a medias en formularios (con «continuar donde lo dejaste»).
    FormText(bool),
    AskDownload(bool),
    /// «Abrir los PDF en Sillar»; si no, se descargan.
    OpenPdf(bool),
    Javascript(bool),
    /// Permite el video WebM/VP9, que se decodifica con un aislamiento menor.
    Webm(bool),
    /// «Usar aceleracion por hardware cuando este disponible» (se aplica al reiniciar).
    Gpu(bool),
    /// Idioma de la interfaz (`sillar_profile::locale::UI_LANGUAGE_*`; se aplica al reiniciar).
    Language(u32),
    /// Cookies de terceros (`sillar_host::storage_access::THIRD_PARTY_*`).
    ThirdPartyCookies(u32),
    /// «Borrar los datos de los sitios al cerrar todas las ventanas».
    ClearOnExit(bool),
    /// «Que pueden leer los archivos locales»: todo el disco, o solo su carpeta.
    LocalFiles(bool),
    /// «Buscar actualizaciones automaticamente».
    Updates(bool),
}

/// Accion de un elemento de una pagina interna o de error.
#[derive(Clone, Debug, PartialEq)]
pub enum PageAction {
    Open(String),
    OpenNewTab(String),
    RemoveHistory(String),
    RemoveBookmark(String),
    FocusOmnibox,
    Setting(SettingChange),
    Reload,
    Back,
    ContinueHttp,
    ToggleAdvanced,
    ClearRange(u8),
    ClearFlag(u8),
    DoClear,
    CancelDownload(u64),
    ResumeDownload(u64),
    ClearDownloads,
    /// Elegir la carpeta de descargas con el selector del sistema.
    ChooseDownloadDir,
    FocusSearch,
    CopyText(String),
    /// Gestor de contrasenas y direcciones.
    Pw(crate::autofill_ui::PwAction),
    /// Quita una excepcion de cookies de terceros o una decision de acceso al almacenamiento
    /// (su clave entre los permisos del perfil).
    RemoveCookieSetting(String),
    /// Anade la regla para el sitio escrito en su campo de los ajustes.
    AddSiteRule(sillar_net::cookies::SiteRule),
    CheckUpdates,
    /// Baja la version nueva aunque la red sea de uso medido.
    DownloadUpdate,
    /// Abre la web de la version nueva en una pestana.
    GetUpdate,
    /// Reiniciar para actualizar.
    Restart,
    /// Los botones de la barra de avisos: `true`, restaurar la sesion; si no, enterado.
    Notice(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// El tabulador vuelve de la barra a la pagina: por el principio o, sin esto, por el final.
    TabInto(bool),
    /// Una tecla que el navegador tambien usa: va antes a la pagina.
    AskPage(KeyEvent),
    /// Volver a leer los ajustes, desde la barra que avisa de que no se puede.
    RetrySettings,
    NewTab,
    NewWindow,
    NewIncognito,
    CloseTab(Option<usize>),
    /// Silencia una pestana o le devuelve el sonido.
    MuteTab(usize),
    /// Cierra lo que capta la pestana activa.
    StopCapture,
    /// Lo cierra y lo bloquea en el sitio.
    BlockCapture,
    /// Del indicador: olvidar que el sitio puede capturar.
    ForgetCapture,
    ReopenClosed,
    SelectTab(usize),
    NextTab,
    PrevTab,
    LastTab,
    MoveTab(usize, usize),
    MoveActive(i32),
    Back,
    Forward,
    Reload,
    HardReload,
    Stop,
    Home,
    /// Texto escrito en el omnibox (URL o busqueda); `bool` = en pestana nueva.
    Go(String, bool),
    OpenUrl(String),
    OpenInNewTab(String, bool),
    OpenInNewWindow(String, bool),
    Search(String),
    ToggleBookmark,
    ToggleBookmarksBar,
    Show(Internal),
    Find {
        text: String,
        forward: bool,
        next: bool,
    },
    StopFind,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Fullscreen,
    /// Escape con una pagina a pantalla completa.
    ExitPageFullscreen,
    /// Suelta el puntero que tiene bloqueado una pagina.
    ReleasePointer,
    /// Lo mismo, pulsando Escape.
    EscapePointer,
    Exit,
    /// «Guardar como PDF».
    Print,
    CloseWindow,
    Edit(EditCommand),
    /// Lo elegido en el menu contextual de un medio, para el marco que lo abrio.
    MediaMenu(PageId, MediaMenuAction),
    PageInput(InputEvent),
    CopyText(String),
    PinTab(usize),
    DuplicateTab(usize),
    /// Ir a una entrada del historial de la pestana activa (menu de atras y adelante): su
    /// posicion y su clave, que manda si mientras tanto han cambiado.
    GoToEntry(usize, String),
    ReloadTab(usize),
    CloseOthers(usize),
    CloseRight(usize),
    NewTabRight(usize),
    DialogReply {
        accepted: bool,
        text: Option<String>,
    },
    PermissionReply(bool),
    /// «Permitir esta vez»: la de la camara y el microfono, sin recordarlo para el sitio.
    PermissionOnce,
    /// Cerrar sin contestar la pregunta de permiso o de descargas a la vista.
    QuestionDismiss,
    /// Respuesta a la pregunta de descargas automaticas de la pestana activa.
    DownloadsReply(bool),
    KillHung,
    WaitHung,
    Page(PageAction),
    RemoveHistory(String),
    ClearSiteData,
    ResetPermissions,
    /// Permite o bloquea JavaScript en el sitio de la pestana activa.
    ToggleSiteScripts,
    /// Da o quita al sitio de la pestana activa la excepcion de cookies de terceros.
    ToggleThirdPartyCookies,
    /// Pone al sitio de la pestana activa la regla de permitir (`true`) o bloquear sus cookies y
    /// datos, o se la quita si ya la tiene.
    SiteCookieRule(sillar_net::cookies::SiteRule),
    OpenPopup,
    Paste,
    /// Fila de la lista de autorrelleno.
    Autofill(usize),
    /// Boton de la burbuja de contrasenas (0 guardar, 1 nunca, 2 ahora no).
    PasswordBubble(u8),
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MenuItem {
    pub label: String,
    pub accel: String,
    pub cmd: Option<Cmd>,
    pub enabled: bool,
    pub separator: bool,
    /// Fila de zoom (- 100 % + pantalla completa).
    pub zoom_row: bool,
    pub icon: Option<Icon>,
    pub checked: bool,
}

impl MenuItem {
    pub fn new(label: &str, accel: &str, cmd: Cmd) -> MenuItem {
        MenuItem { label: label.into(), accel: crate::strings::shortcut(accel), cmd: Some(cmd), enabled: true, ..Default::default() }
    }
    pub fn sep() -> MenuItem {
        MenuItem { separator: true, ..Default::default() }
    }
    pub fn disabled(mut self, off: bool) -> MenuItem {
        self.enabled = !off;
        self
    }
    pub fn icon(mut self, i: Icon) -> MenuItem {
        self.icon = Some(i);
        self
    }
    pub fn checked(mut self, c: bool) -> MenuItem {
        self.checked = c;
        self
    }
}

pub fn app_menu(incognito: bool, bookmarks_bar: bool) -> Vec<MenuItem> {
    let _ = incognito;
    vec![
        MenuItem::new(s::NEW_TAB, "Ctrl+T", Cmd::NewTab).icon(Icon::Plus),
        MenuItem::new(s::NEW_WINDOW, "Ctrl+N", Cmd::NewWindow).icon(Icon::NewWindow),
        MenuItem::new(s::NEW_INCOGNITO, "Ctrl+Shift+N", Cmd::NewIncognito).icon(Icon::Incognito),
        MenuItem::sep(),
        MenuItem::new(s::HISTORY, "Ctrl+H", Cmd::Show(Internal::History)).icon(Icon::History),
        MenuItem::new(s::DOWNLOADS, "Ctrl+J", Cmd::Show(Internal::Downloads)).icon(Icon::Download),
        MenuItem::new(s::BOOKMARK_THIS, "Ctrl+D", Cmd::ToggleBookmark).icon(Icon::Star),
        MenuItem::new(s::SHOW_BOOKMARKS_BAR, "Ctrl+Shift+B", Cmd::ToggleBookmarksBar).icon(Icon::Bookmark).checked(bookmarks_bar),
        MenuItem::new(s::BOOKMARK_MANAGER, "Ctrl+Shift+O", Cmd::Show(Internal::Bookmarks)).icon(Icon::Folder),
        MenuItem::sep(),
        MenuItem { zoom_row: true, enabled: true, label: s::ZOOM.into(), ..Default::default() },
        MenuItem::sep(),
        MenuItem::new(s::PRINT, "Ctrl+P", Cmd::Print).icon(Icon::Document),
        MenuItem::new(s::FIND, "Ctrl+F", Cmd::Find { text: String::new(), forward: true, next: false }).icon(Icon::Search),
        MenuItem::new(s::CLEAR_DATA, "Ctrl+Shift+Del", Cmd::Show(Internal::ClearData)).icon(Icon::Trash),
        MenuItem::new(s::SETTINGS, "", Cmd::Show(Internal::Settings)).icon(Icon::Settings),
        MenuItem::sep(),
        MenuItem::new(s::EXIT, "", Cmd::Exit),
    ]
}

pub fn tab_menu(i: usize, pinned: bool, muted: bool, count: usize, can_reopen: bool) -> Vec<MenuItem> {
    vec![
        MenuItem::new(s::TAB_NEW_RIGHT, "", Cmd::NewTabRight(i)),
        MenuItem::sep(),
        MenuItem::new(s::RELOAD, "Ctrl+R", Cmd::ReloadTab(i)),
        MenuItem::new(s::DUPLICATE, "", Cmd::DuplicateTab(i)),
        MenuItem::new(if pinned { s::UNPIN } else { s::PIN }, "", Cmd::PinTab(i)),
        MenuItem::new(if muted { s::UNMUTE_TAB } else { s::MUTE_TAB }, "", Cmd::MuteTab(i)),
        MenuItem::sep(),
        MenuItem::new(s::CLOSE, "Ctrl+W", Cmd::CloseTab(Some(i))),
        MenuItem::new(s::CLOSE_OTHERS, "", Cmd::CloseOthers(i)).disabled(count < 2),
        MenuItem::new(s::CLOSE_RIGHT, "", Cmd::CloseRight(i)).disabled(i + 1 >= count),
        MenuItem::sep(),
        MenuItem::new(s::REOPEN_CLOSED, "Ctrl+Shift+T", Cmd::ReopenClosed).disabled(!can_reopen),
    ]
}

/// Lo de un `<video>` o un `<audio>`, en el orden de Chrome.
fn media_menu(v: &mut Vec<MenuItem>, info: &sillar_protocol::ContextMenuInfo, frame: PageId) {
    let video = info.media == MediaKind::Video;
    let has = |bit: u8| info.media_flags & bit != 0;
    let item = |label, action, on| MenuItem::new(label, "", Cmd::MediaMenu(frame, action)).checked(on);
    v.push(item(s::MEDIA_LOOP, MediaMenuAction::Loop, has(media_flags::LOOP)));
    v.push(item(s::MEDIA_CONTROLS, MediaMenuAction::Controls, has(media_flags::CONTROLS)));
    v.push(MenuItem::sep());
    let url = info.src_url.clone().unwrap_or_default();
    let (open, copy) = if video { (s::OPEN_VIDEO_TAB, s::COPY_VIDEO_URL) } else { (s::OPEN_AUDIO_TAB, s::COPY_AUDIO_URL) };
    v.push(MenuItem::new(open, "", Cmd::OpenInNewTab(url.clone(), false)).disabled(url.is_empty()));
    v.push(MenuItem::new(copy, "", Cmd::CopyText(url.clone())).disabled(url.is_empty()));
    if video {
        let shown = has(media_flags::IN_PICTURE_IN_PICTURE);
        let pip = item(s::PIP_TITLE, MediaMenuAction::PictureInPicture, shown);
        v.push(pip.disabled(!shown && !has(media_flags::PICTURE_IN_PICTURE)));
    }
}

/// Menu contextual de la pagina segun su contexto.
pub fn page_menu(info: &sillar_protocol::ContextMenuInfo, frame: PageId, can_back: bool, can_fwd: bool, engine: &str, incognito: bool) -> Vec<MenuItem> {
    use sillar_protocol::edit_flags as f;
    let mut v = Vec::new();
    if let Some(link) = &info.link_url {
        v.push(MenuItem::new(s::OPEN_LINK_TAB, "", Cmd::OpenInNewTab(link.clone(), false)));
        v.push(MenuItem::new(s::OPEN_LINK_WINDOW, "", Cmd::OpenInNewWindow(link.clone(), incognito)));
        if !incognito {
            v.push(MenuItem::new(s::OPEN_LINK_INCOGNITO, "", Cmd::OpenInNewWindow(link.clone(), true)));
        }
        v.push(MenuItem::sep());
        v.push(MenuItem::new(s::COPY_LINK, "", Cmd::CopyText(link.clone())));
        v.push(MenuItem::sep());
    }
    if matches!(info.media, MediaKind::Video | MediaKind::Audio) {
        media_menu(&mut v, info, frame);
        return v;
    }
    if info.media == MediaKind::Image
        && let Some(src) = &info.src_url
    {
        v.push(MenuItem::new(s::OPEN_IMAGE_TAB, "", Cmd::OpenInNewTab(src.clone(), false)));
        v.push(MenuItem::new(s::COPY_IMAGE_URL, "", Cmd::CopyText(src.clone())));
        v.push(MenuItem::sep());
    }
    if info.editable {
        v.push(MenuItem::new(s::UNDO, "Ctrl+Z", Cmd::Edit(EditCommand::Undo)).disabled(info.edit_flags & f::CAN_UNDO == 0));
        v.push(MenuItem::new(s::REDO, "Ctrl+Y", Cmd::Edit(EditCommand::Redo)).disabled(info.edit_flags & f::CAN_REDO == 0));
        v.push(MenuItem::sep());
        v.push(MenuItem::new(s::CUT, "Ctrl+X", Cmd::Edit(EditCommand::Cut)).disabled(info.edit_flags & f::CAN_CUT == 0));
        v.push(MenuItem::new(s::COPY, "Ctrl+C", Cmd::Edit(EditCommand::Copy)).disabled(info.edit_flags & f::CAN_COPY == 0));
        v.push(MenuItem::new(s::PASTE, "Ctrl+V", Cmd::Paste).disabled(info.edit_flags & f::CAN_PASTE == 0));
        v.push(MenuItem::new(s::SELECT_ALL, "Ctrl+A", Cmd::Edit(EditCommand::SelectAll)));
        return v;
    }
    if !info.selection.is_empty() {
        v.push(MenuItem::new(s::COPY, "Ctrl+C", Cmd::Edit(EditCommand::Copy)));
        let short: String = info.selection.chars().take(24).collect();
        let label = s::search_for(short.trim(), engine);
        v.push(MenuItem::new(&label, "", Cmd::Search(info.selection.chars().take(512).collect())));
        v.push(MenuItem::sep());
    }
    if v.is_empty() || info.link_url.is_none() && info.selection.is_empty() {
        v.push(MenuItem::new(s::BACK, "Alt+Left", Cmd::Back).disabled(!can_back));
        v.push(MenuItem::new(s::FORWARD, "Alt+Right", Cmd::Forward).disabled(!can_fwd));
        v.push(MenuItem::new(s::RELOAD, "Ctrl+R", Cmd::Reload));
        v.push(MenuItem::sep());
        v.push(MenuItem::new(s::SELECT_ALL, "Ctrl+A", Cmd::Edit(EditCommand::SelectAll)));
    }
    while v.last().is_some_and(|i| i.separator) {
        v.pop();
    }
    v
}

/// Los que la pagina nunca ve, como en Chrome (cerrar y abrir pestanas y ventanas, reabrir y
/// cambiar de pestana); en pantalla completa, solo salir de ella.
pub fn reserved(c: &Cmd, fullscreen: bool) -> bool {
    if fullscreen {
        return *c == Cmd::Fullscreen;
    }
    matches!(c, Cmd::NewTab | Cmd::ReopenClosed | Cmd::NewWindow | Cmd::NewIncognito | Cmd::CloseTab(_) | Cmd::CloseWindow | Cmd::NextTab | Cmd::PrevTab)
}

/// Atajos globales de la ventana. `content` indica que el foco esta en la pagina.
pub fn accelerator(k: &KeyEvent, content: bool) -> Option<Cmd> {
    if !k.pressed {
        return None;
    }
    let m = k.mods;
    let (c, sh, a) = (m.ctrl, m.shift, m.alt);
    let key = k.key;
    // AltGr llega como Ctrl+Alt: escribe (@, #, €, ]...) y ningun atajo lleva las dos.
    if c && a {
        return None;
    }
    Some(match key {
        0x54 if c && sh => Cmd::ReopenClosed,
        0x54 if c => Cmd::NewTab,
        0x4E if c && sh => Cmd::NewIncognito,
        0x4E if c => Cmd::NewWindow,
        0x57 if c && sh => Cmd::CloseWindow,
        0x57 if c => Cmd::CloseTab(None),
        0x73 if c => Cmd::CloseTab(None),
        vk::TAB if c && sh => Cmd::PrevTab,
        vk::TAB if c => Cmd::NextTab,
        vk::PAGE_DOWN if c && sh => Cmd::MoveActive(1),
        vk::PAGE_UP if c && sh => Cmd::MoveActive(-1),
        vk::PAGE_DOWN if c => Cmd::NextTab,
        vk::PAGE_UP if c => Cmd::PrevTab,
        0x31..=0x38 if c && !sh => Cmd::SelectTab((key - 0x31) as usize),
        0x61..=0x68 if c && !sh => Cmd::SelectTab((key - 0x61) as usize),
        0x39 | 0x69 if c => Cmd::LastTab,
        vk::LEFT if a && !c => Cmd::Back,
        vk::RIGHT if a && !c => Cmd::Forward,
        vk::HOME if a => Cmd::Home,
        0x74 if sh || c => Cmd::HardReload,
        0x74 => Cmd::Reload,
        0x52 if c && sh => Cmd::HardReload,
        0x52 if c => Cmd::Reload,
        0x44 if c && !sh => Cmd::ToggleBookmark,
        0x42 if c && sh => Cmd::ToggleBookmarksBar,
        0x4F if c && sh => Cmd::Show(Internal::Bookmarks),
        0x48 if c => Cmd::Show(Internal::History),
        0x4A if c && !sh => Cmd::Show(Internal::Downloads),
        vk::DELETE if c && sh => Cmd::Show(Internal::ClearData),
        0x46 if c => Cmd::Find { text: String::new(), forward: true, next: false },
        0x50 if c && !sh => Cmd::Print,
        0x72 | 0x47 if (key == 0x72 || c) && sh => Cmd::Find { text: String::new(), forward: false, next: true },
        0x72 => Cmd::Find { text: String::new(), forward: true, next: true },
        0x47 if c => Cmd::Find { text: String::new(), forward: true, next: true },
        0xBB | 0x6B if c => Cmd::ZoomIn,
        0xBD | 0x6D if c => Cmd::ZoomOut,
        0x30 | 0x60 if c => Cmd::ZoomReset,
        vk::F11 => Cmd::Fullscreen,
        vk::ESCAPE if content => Cmd::Stop,
        0x43 if c && content => Cmd::Edit(EditCommand::Copy),
        0x58 if c && content => Cmd::Edit(EditCommand::Cut),
        0x56 if c && content => Cmd::Paste,
        0x41 if c && content => Cmd::Edit(EditCommand::SelectAll),
        0x5A if c && sh && content => Cmd::Edit(EditCommand::Redo),
        0x5A if c && content => Cmd::Edit(EditCommand::Undo),
        0x59 if c && content => Cmd::Edit(EditCommand::Redo),
        _ => return None,
    })
}

/// Con que cache recarga: la forzada (`Reload`) sigue sin preguntar a la cache ni al service
/// worker; las demas revalidan.
pub(crate) fn reload_cache(asked: sillar_net::CacheMode) -> sillar_net::CacheMode {
    match asked {
        sillar_net::CacheMode::Reload => asked,
        _ => sillar_net::CacheMode::NoCache,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_sys::window::Modifiers;

    #[test]
    fn a_hard_reload_stays_hard() {
        use sillar_net::CacheMode;
        assert_eq!(reload_cache(CacheMode::Reload), CacheMode::Reload);
        assert_eq!(reload_cache(CacheMode::Default), CacheMode::NoCache);
    }

    /// Como `kReservedCommandIds` de Chrome: el resto lo ve antes la pagina.
    #[test]
    fn only_tabs_and_windows_are_kept_from_the_page() {
        let k = |key, shift| KeyEvent {
            key,
            scancode: 0,
            extended: false,
            pressed: true,
            repeat: false,
            mods: Modifiers { shift, ctrl: true, alt: false, win: false },
        };
        let kept = |key, shift, fullscreen| accelerator(&k(key, shift), true).is_some_and(|c| reserved(&c, fullscreen));
        for (key, shift) in [
            (0x54, false),
            (0x54, true),
            (0x4E, false),
            (0x4E, true),
            (0x57, false),
            (0x57, true),
            (0x73, false),
            (0x09, false),
            (0x09, true),
            (0x21, false),
            (0x22, false),
        ] {
            assert!(kept(key, shift, false), "{key:#x}");
            assert!(!kept(key, shift, true), "en pantalla completa, {key:#x}");
        }
        // Buscar, imprimir, recargar, pestana 1 y la ultima, mover la pestana, ampliar, pantalla completa.
        for (key, shift) in [(0x46, false), (0x50, false), (0x52, false), (0x31, false), (0x39, false), (0x22, true), (0xBB, false), (0x7A, false)] {
            assert!(!kept(key, shift, false), "{key:#x}");
        }
        assert!(kept(0x7A, false, true));
    }

    /// AltGr llega como Ctrl+Alt (tambien con el Ctrl y el Alt izquierdos): escribe, no es un atajo
    /// ni del navegador ni de sus campos de texto.
    #[test]
    fn altgr_is_never_a_shortcut() {
        let key = |key, shift, alt| KeyEvent {
            key,
            scancode: 0,
            extended: false,
            pressed: true,
            repeat: false,
            mods: Modifiers { shift, ctrl: true, alt, win: false },
        };
        // Los digitos, las letras y los signos que en alguna distribucion escriben algo con AltGr
        // (en la espanola: 1-6, E y las teclas de [ ] { } \\), y el cero del teclado numerico.
        let signs = [0xBA, 0xBB, 0xBD, 0xBF, 0xC0, 0xDB, 0xDC, 0xDD, 0xDE, 0x60];
        for vk in (0x30..=0x39).chain(0x41..=0x5A).chain(signs) {
            for shift in [false, true] {
                assert_eq!(accelerator(&key(vk, shift, true), true), None, "{vk:#x}");
            }
        }
        assert_eq!(accelerator(&key(0x32, false, false), true), Some(Cmd::SelectTab(1)));
        for vk in [0x41, 0x43, 0x56, 0x58, 0x5A] {
            let mut field = crate::ui::edit::TextEdit::new("texto");
            field.end(false);
            let used = crate::chrome::window::BrowserWindow::edit_key(&mut field, &key(vk, false, true), false);
            assert_eq!((used, field.has_selection(), field.text.as_str()), ((false, false), false, "texto"), "{vk:#x}");
        }
    }
}
