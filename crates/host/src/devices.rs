//! Los dispositivos del equipo (`navigator.geolocation`) entre los renderers y la interfaz. El
//! renderer solo dice que quiere una posicion: aqui se comprueba que su documento puede
//! ([`location::allowed`]), se pregunta a la interfaz por el permiso
//! ([`PageEvent::LocationRequest`], que contesta con [`Processes::location_decision`]) y es lo
//! unico que habla con el proveedor. La cuenta de peticiones es de `sillar-devices`; [`Processes`] le
//! dice que paginas se ven y manda lo que ella deja para enviar.

use crate::host::{Frozen, HostMsg, PageEvent, Processes};
use sillar_devices::Report;
use sillar_devices::gamepad::{Gamepads, Order};
use sillar_devices::location::{self, Location};
use sillar_devices::sensors::Sensing;
use sillar_devices::speech::{Speaking, Utterance};
use sillar_net::permissions_policy::Feature;
use sillar_protocol::devices::{DeviceEvent, DeviceOp, LocationError};
use sillar_protocol::{DocumentId, PageId, RequestId, ToRenderer};
use sillar_url::Origin;
use std::time::Duration;

impl Processes {
    /// La pestana de `page` se ve (y su documento no esta congelado).
    fn seen(&self, page: PageId) -> bool {
        self.pages.get(&page).is_some_and(|p| p.frozen == Frozen::No) && self.pages.get(&self.top_of(page)).is_some_and(|t| t.visible)
    }

    /// Quien recibe lecturas de los sensores: a la vista y, como pide la API de sensores ("focus and
    /// origin check"), solo si el documento con el teclado es de su origen, para que un marco ajeno
    /// no deduzca lo que se teclea en otro.
    fn reads_sensors(&self, page: PageId) -> bool {
        let focus = self.focus_page(self.top_of(page));
        let origin = |p| self.pages.get(&p).and_then(|p| p.ctx.as_ref()).map(|c| &c.origin);
        self.seen(page) && (focus == page || origin(page).zip(origin(focus)).is_some_and(|(a, b)| a.same_origin(b)))
    }

    /// Lo que se comprueba antes de preguntar. Da el origen de la pestana, que es el del permiso.
    fn location_check(&self, page: PageId) -> Result<Origin, LocationError> {
        if self.cfg.devices.location.is_none() {
            return Err(LocationError::Unavailable);
        }
        let ctx = self.pages.get(&page).and_then(|p| p.ctx.as_ref()).ok_or(LocationError::Denied)?;
        location::allowed(&ctx.origin, &self.ancestor_origins(page), ctx.policy.enabled(Feature::Geolocation))?;
        self.pages.get(&self.top_of(page)).and_then(|t| t.ctx.as_ref()).map(|c| c.origin.clone()).ok_or(LocationError::Denied)
    }

    /// Cambia la cuenta de peticiones, pone el proveedor en marcha o lo para y manda lo que haya.
    fn location_apply<R>(&mut self, f: impl FnOnce(&mut Location, &Processes) -> R) -> R {
        let mut location = std::mem::take(&mut self.devices.location);
        let result = f(&mut location, self);
        let inbox = self.inbox.clone();
        let report = move |generation, result| inbox.push(HostMsg::Device(Report::Location { generation, result }));
        location.update(&|page| self.seen(page), self.cfg.devices.location.as_deref(), report);
        for (host, page, doc, event) in location.take_out() {
            self.device_tell(host, page, doc, event);
        }
        self.devices.location = location;
        result
    }

    fn device_tell(&self, host: u32, page: PageId, doc: DocumentId, event: DeviceEvent) {
        let Some(h) = self.hosts.get(&host) else { return };
        let bytes = ToRenderer::Device { page, doc, event }.encode();
        // Perderla dejaria a la pagina esperando: son pequenas y van por la reserva de control.
        if h.chan.send_control(bytes.clone()).is_err() {
            let _ = h.chan.send(bytes);
        }
    }

    /// Cambia la cuenta de quien quiere los mandos, los lee o deja de hacerlo y manda lo que haya.
    fn gamepads_apply(&mut self, f: impl FnOnce(&mut Gamepads, &Processes)) {
        let mut gamepads = std::mem::take(&mut self.devices.gamepads);
        f(&mut gamepads, self);
        let inbox = self.inbox.clone();
        let report = move |generation, snapshot| inbox.push(HostMsg::Device(Report::Pads { generation, snapshot }));
        gamepads.update(&|page| self.seen(page), self.cfg.devices.gamepads.as_ref(), report);
        for (host, page, doc, event) in gamepads.take_out() {
            self.device_tell(host, page, doc, event);
        }
        self.devices.gamepads = gamepads;
    }

    fn sensing_apply(&mut self, f: impl FnOnce(&mut Sensing, &Processes)) {
        let mut sensing = std::mem::take(&mut self.devices.sensing);
        f(&mut sensing, self);
        let inbox = self.inbox.clone();
        let report = move |kind, generation, said| inbox.push(HostMsg::Device(Report::Sensed { kind, generation, said }));
        sensing.update(&|page| self.reads_sensors(page), self.cfg.devices.sensors.as_ref(), report);
        for (host, page, doc, event) in sensing.take_out() {
            self.device_tell(host, page, doc, event);
        }
        self.devices.sensing = sensing;
    }

    /// Cambia la cola de frases, empieza la siguiente si toca, calla las de las pestanas
    /// silenciadas, manda lo que haya y pone o quita el altavoz de la pestana que habla.
    fn speaking_apply(&mut self, f: impl FnOnce(&mut Speaking)) {
        let Some(speech) = self.cfg.devices.speech.clone() else { return };
        let mut speaking = std::mem::take(&mut self.devices.speaking);
        f(&mut speaking);
        let inbox = self.inbox.clone();
        let muted = |page| self.tab_frames_muted(self.top_of(page)).is_some_and(|(muted, _)| muted);
        speaking.update(&speech, &muted, move |said| inbox.push(HostMsg::Device(Report::Speech(said))));
        for (host, page, doc, event) in speaking.take_out() {
            self.device_tell(host, page, doc, event);
        }
        if let Some((was, now)) = speaking.sounding_changed() {
            let mut out = std::mem::take(&mut self.deferred);
            for (page, sounds) in [(was, false), (now, true)] {
                if let Some(page) = page {
                    self.page_speaking(page, sounds, &mut out);
                }
            }
            self.deferred = out;
        }
        self.devices.speaking = speaking;
    }

    /// Deja a los documentos cuyo proceso y pagina (o la pestana de esta) cumplan `keep`.
    fn devices_retain(&mut self, keep: impl Fn(u32, PageId) -> bool) {
        if !self.devices.location.is_empty() {
            self.location_apply(|l, p| l.retain(|host, asking| keep(host, asking) && keep(host, p.top_of(asking))));
        }
        if !self.devices.gamepads.is_empty() {
            self.gamepads_apply(|g, p| g.retain(|host, asking| keep(host, asking) && keep(host, p.top_of(asking))));
        }
        if !self.devices.sensing.is_empty() {
            self.sensing_apply(|g, p| g.retain(|host, asking| keep(host, asking) && keep(host, p.top_of(asking))));
        }
        if !self.devices.speaking.is_empty() {
            // Se habla tambien con la pestana oculta, como Chrome: solo calla el documento que se va.
            let mut speaking = std::mem::take(&mut self.devices.speaking);
            speaking.retain(|host, asking| keep(host, asking) && keep(host, self.top_of(asking)));
            self.devices.speaking = speaking;
            self.speaking_apply(|_| {});
        }
    }

    /// El documento de `page` cambia o desaparece (tambien si es la pestana de quien pidio).
    pub(crate) fn devices_page_gone(&mut self, page: PageId) {
        self.devices_retain(|_, asking| asking != page);
    }

    pub(crate) fn devices_host_gone(&mut self, host: u32) {
        self.devices_retain(|asking, _| asking != host);
    }

    /// Algo cambio en lo que se ve o en quien tiene el teclado.
    pub(crate) fn devices_update(&mut self) {
        if !self.devices.location.is_empty() {
            self.location_apply(|_, _| {});
        }
        if !self.devices.gamepads.is_empty() {
            self.gamepads_apply(|_, _| {});
        }
        if !self.devices.sensing.is_empty() {
            self.sensing_apply(|_, _| {});
        }
        if !self.devices.speaking.is_empty() {
            self.speaking_apply(|_| {});
        }
    }

    /// Un hilo de los aparatos dice algo.
    pub(crate) fn on_device_report(&mut self, report: Report) {
        match report {
            Report::Location { generation, result } => self.location_apply(|l, p| l.report(generation, result, &|page| p.seen(page))),
            Report::Pads { generation, snapshot } => self.gamepads_apply(|g, _| g.sample(generation, snapshot)),
            Report::Sensed { kind, generation, said } => self.sensing_apply(|s, _| s.sample(kind, generation, said)),
            Report::Speech(said) => self.speaking_apply(|s| s.said(said)),
        }
    }

    /// Los sensores no piden permiso, como en Chrome: contexto seguro y la politica del documento.
    fn sensor_wanted(&mut self, host: u32, page: PageId, doc: DocumentId, kind: u8, interval_ms: u32) {
        let features: &[Feature] = match kind {
            0 => &[Feature::Accelerometer],
            1 => &[Feature::Gyroscope],
            2 => &[Feature::Accelerometer, Feature::Gyroscope, Feature::Magnetometer],
            _ => &[Feature::Accelerometer, Feature::Gyroscope],
        };
        let ctx = self.pages.get(&page).and_then(|p| p.ctx.as_ref());
        let may = ctx.is_some_and(|c| location::allowed(&c.origin, &self.ancestor_origins(page), features.iter().all(|&f| c.policy.enabled(f))).is_ok());
        if self.cfg.devices.sensors.is_some() && (may || interval_ms == 0) {
            self.sensing_apply(|s, _| s.want(host, page, doc, kind, interval_ms));
        }
    }

    /// Los mandos se piden sin permiso: basta con la politica del documento. Lo que protege es que
    /// no se dice nada hasta que el usuario pulsa un boton con la pagina a la vista.
    fn gamepads_watch(&mut self, host: u32, page: PageId, doc: DocumentId) {
        let ctx = self.pages.get(&page).and_then(|p| p.ctx.as_ref());
        if self.cfg.devices.gamepads.is_some() && ctx.is_some_and(|c| c.policy.enabled(Feature::Gamepad)) {
            self.gamepads_apply(|g, _| g.watch(host, page, doc));
        }
    }

    /// `navigator.wakeLock`: contexto seguro y la politica del documento. Que se vea lo dice el
    /// navegador en cada momento ([`Self::power_wanted`]).
    fn wake_lock(&mut self, page: PageId, doc: DocumentId, held: bool) {
        let may = held
            && self
                .pages
                .get(&page)
                .and_then(|p| p.ctx.as_ref())
                .is_some_and(|c| location::allowed(&c.origin, &self.ancestor_origins(page), c.policy.enabled(Feature::ScreenWakeLock)).is_ok());
        if let Some(p) = self.pages.get_mut(&page) {
            p.wake_lock = may.then_some(doc);
        }
    }

    pub(crate) fn on_device(&mut self, host: u32, page: PageId, doc: DocumentId, op: DeviceOp, out: &mut Vec<PageEvent>) {
        match op {
            DeviceOp::WatchPads {} => self.gamepads_watch(host, page, doc),
            DeviceOp::WakeLock { held } => self.wake_lock(page, doc, held),
            DeviceOp::Sense { kind, interval_ms } => self.sensor_wanted(host, page, doc, kind, interval_ms),
            DeviceOp::Speak { id, text, voice, lang, rate, pitch, volume } => {
                // Como Chrome, solo habla quien el usuario ha tocado.
                let touched = self.pages.get(&page).is_some_and(|p| p.activated == Some(doc));
                let within = |v: f64, low: f32, high: f32| if v.is_finite() { (v as f32).clamp(low, high) } else { 1.0 };
                let utterance =
                    Utterance { text, voice, lang, rate: within(rate, 0.1, 10.0), pitch: within(pitch, 0.0, 2.0), volume: within(volume, 0.0, 1.0) };
                self.speaking_apply(|s| s.speak(host, page, doc, id, utterance, touched));
            }
            DeviceOp::CancelSpeech {} => self.speaking_apply(|s| s.cancel(page, doc)),
            DeviceOp::PauseSpeech { paused } => self.speaking_apply(|s| s.pause(page, doc, paused)),
            DeviceOp::ListVoices {} => self.speaking_apply(|s| s.list(host, page, doc)),
            DeviceOp::Rumble { slot, delay_ms, duration_ms, strong, weak } => {
                let order = Order { slot: usize::from(slot), delay_ms, duration_ms, strong, weak };
                self.gamepads_apply(|g, p| g.rumble(page, doc, order, &|page| p.seen(page)));
            }
            DeviceOp::StopLocating { id } => self.location_apply(|l, _| l.stop(page, doc, id)),
            DeviceOp::Locate { id, high_accuracy, watch, maximum_age_ms } => {
                let checked = self.location_check(page);
                let ask = self.location_apply(|l, p| {
                    let request = location::New {
                        host,
                        page,
                        top: p.top_of(page),
                        doc,
                        id,
                        watch,
                        high_accuracy,
                        max_age: Duration::from_millis(u64::from(maximum_age_ms)),
                    };
                    match checked {
                        Ok(origin) => l.add(request).map(|token| (request.top, token, origin)),
                        Err(error) => {
                            l.refuse(&request, error);
                            None
                        }
                    }
                });
                if let Some((page, token, origin)) = ask {
                    out.push(PageEvent::LocationRequest { page, token, origin });
                }
            }
        }
    }

    /// La interfaz contesta a [`PageEvent::LocationRequest`].
    pub fn location_decision(&mut self, token: RequestId, granted: bool) {
        self.location_apply(|l, _| l.decide(token, granted));
        self.inbox.wake();
    }

    /// El usuario retiro el permiso de `origin`.
    pub fn location_revoked(&mut self, origin: &str, incognito: bool) {
        self.location_apply(|l, p| {
            l.revoke(&|page| {
                p.pages.get(&p.top_of(page)).is_some_and(|t| t.net.incognito == incognito && t.ctx.as_ref().is_some_and(|c| c.origin.serialize() == origin))
            });
        });
        self.inbox.wake();
    }

    /// Dice a la interfaz que pestanas estan usando la ubicacion, cuando cambia.
    pub(crate) fn location_report(&mut self, out: &mut Vec<PageEvent>) {
        for (page, on) in self.devices.location.changed_users() {
            out.push(PageEvent::LocationInUse { page, on });
        }
    }

    /// Si el proveedor esta en marcha (pruebas y diagnostico).
    pub fn location_watching(&self) -> bool {
        self.devices.location.watching()
    }
}
