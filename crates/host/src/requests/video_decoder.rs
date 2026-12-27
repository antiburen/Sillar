//! `VideoDecoder`: lo que un documento hace con los suyos va al proceso de medios de su renderer
//! (ver `sillar_mediahost::media`), con las cuentas de su pestana.

use crate::host::{PageEvent, Processes};
use sillar_mediahost::media::Caller;
use sillar_protocol::codecs::CodecOp;
use sillar_protocol::{DocumentId, PageId};

impl Processes {
    pub(crate) fn on_codec(&mut self, page: PageId, doc: DocumentId, decoder: u32, op: CodecOp, out: &mut Vec<PageEvent>) {
        let tab = self.top_of(page);
        let Some(host) = self.pages.get(&page).map(|p| p.host) else { return };
        let Some(h) = self.hosts.get(&host) else { return };
        let who = Caller { host, tab, page, doc, renderer: h.process.clone(), chan: h.chan.clone() };
        if let Err(why) = self.media.codec(who, decoder, op) {
            self.violation(host, why.into(), out);
        }
    }
}
