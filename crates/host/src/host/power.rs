//! Lo que el equipo no deberia apagar ni suspender ahora. Lo decide el navegador con lo que el
//! sabe de sus pestanas; quien se lo pide a Windows es la interfaz.

use super::Processes;
use sillar_protocol::PageId;

impl Processes {
    /// La pantalla, si una pagina a la vista la pide con `navigator.wakeLock` o ensena un video
    /// que se reproduce (o esta en la ventana flotante); el equipo sin suspender, si algo suena.
    /// Un renderer colgado no puede soltar nada: lo suyo no sujeta la pantalla.
    pub fn power_wanted(&self) -> (bool, bool) {
        let alive = |host: u32| !self.hosts.get(&host).is_some_and(|h| h.hung);
        let locked = self.pages.values().any(|p| p.visible && alive(p.host) && p.wake_lock == Some(p.doc));
        let shown = |(page, floating): (PageId, bool)| self.pages.get(&page).is_some_and(|p| (floating || p.visible) && alive(p.host));
        let video = self.media.playing_videos().into_iter().any(shown);
        (locked || video, self.pages.values().any(|p| p.tree.audible || p.tree.speaking))
    }
}
