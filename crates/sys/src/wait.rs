//! Canal como `std::sync::mpsc` cuya espera con plazo puede ser de alta resolucion.
//!
//! Sin `precise`, [`Receiver::recv_timeout`] es el de `mpsc`, que despierta con la resolucion del
//! reloj del sistema (en Windows, unos 15,6 ms). Con `precise` espera a la vez un evento y un
//! temporizador de alta resolucion, que afina solo esa espera, sin subir la frecuencia del reloj
//! de todo el equipo. Hay un evento y un temporizador por canal, creados en la primera espera
//! precisa; si no se pueden crear (limite de handles, politica, sistema antiguo), se espera como
//! siempre.
//!
//! Quien envia solo llama al sistema cuando el receptor puede estar dormido (`waiting`).

use std::cell::OnceCell;
use std::sync::atomic::{AtomicBool, Ordering, fence};
use std::sync::mpsc::{self, RecvError, RecvTimeoutError, SendError, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

/// Como acaba de dormir una espera precisa.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Woke {
    Event,
    Timer,
    Failed,
}

/// Quien espera un temporizador que vence antes de esto pide una espera precisa.
pub const SOON: Duration = Duration::from_millis(100);

/// Vueltas antes de dormir en una espera precisa: 127 `spin_loop` en total. Ninguna cede el turno
/// (`yield_now`): con el equipo cargado cada cesion puede entregar una rodaja entera, y la espera
/// se pasaba del plazo en decenas o cientos de ms.
const SPINS: u32 = 7;

#[derive(Default)]
struct Shared {
    /// El receptor va a dormir en una espera precisa y nadie le ha senalado todavia.
    waiting: AtomicBool,
    /// Evento de reinicio automatico, creado por el receptor antes de su primera espera precisa.
    event: OnceLock<Option<os::Event>>,
}

impl Shared {
    /// Tras dejar algo en el canal (un mensaje, o el cierre de un emisor).
    ///
    /// No se pierde ningun aviso. El receptor, cada vez antes de dormir: pone `waiting`, barrera,
    /// mira el canal. Aqui: se deja en el canal, barrera, se mira `waiting`. Las dos barreras
    /// `SeqCst` tienen un orden entre si: si la del receptor va despues, ve lo dejado y no duerme;
    /// si va antes, aqui se ve su `waiting` (y se senala) o el `false` de otro emisor que se lo
    /// quito despues, y ese senala. El evento queda senalado hasta que alguien lo espera.
    fn notify(&self) {
        fence(Ordering::SeqCst);
        if self.waiting.load(Ordering::SeqCst)
            && self.waiting.swap(false, Ordering::SeqCst)
            && let Some(Some(event)) = self.event.get()
        {
            #[cfg(test)]
            tests::signalled();
            event.set();
        }
    }
}

/// Extremo que envia. Al soltarse, despierta al receptor (que ve el canal cerrado si era el ultimo).
pub struct Sender<T> {
    /// Solo es `None` mientras se suelta.
    tx: Option<mpsc::Sender<T>>,
    shared: Arc<Shared>,
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Sender { tx: self.tx.clone(), shared: self.shared.clone() }
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        // El canal se cierra antes de avisar.
        self.tx = None;
        self.shared.notify();
    }
}

impl<T> Sender<T> {
    pub fn send(&self, message: T) -> Result<(), SendError<T>> {
        let Some(tx) = &self.tx else { return Err(SendError(message)) };
        tx.send(message)?;
        self.shared.notify();
        Ok(())
    }
}

/// Extremo que recibe.
pub struct Receiver<T> {
    rx: mpsc::Receiver<T>,
    shared: Arc<Shared>,
    timer: OnceCell<Option<os::Timer>>,
}

/// Un canal sin limite de mensajes, como `mpsc::channel`.
pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
    let (tx, rx) = mpsc::channel();
    let shared = Arc::new(Shared::default());
    (Sender { tx: Some(tx), shared: shared.clone() }, Receiver { rx, shared, timer: OnceCell::new() })
}

fn new_event() -> Option<os::Event> {
    #[cfg(test)]
    if tests::denied() {
        return None;
    }
    os::Event::new()
}

fn new_timer() -> Option<os::Timer> {
    #[cfg(test)]
    if tests::denied() {
        return None;
    }
    os::Timer::new()
}

impl<T> Receiver<T> {
    pub fn try_recv(&self) -> Result<T, TryRecvError> {
        self.rx.try_recv()
    }

    pub fn recv(&self) -> Result<T, RecvError> {
        self.rx.recv()
    }

    /// Como `mpsc::Receiver::recv_timeout`. Con `precise`, `Timeout` llega poco despues del plazo
    /// (nunca antes) en lugar de con la resolucion del reloj del sistema.
    pub fn recv_timeout(&self, timeout: Duration, precise: bool) -> Result<T, RecvTimeoutError> {
        if !precise || timeout.is_zero() {
            return self.rx.recv_timeout(timeout);
        }
        // Con mensajes en cola no hace falta ni mirar el reloj.
        if let Ok(m) = self.rx.try_recv() {
            return Ok(m);
        }
        let event = self.shared.event.get_or_init(new_event);
        let timer = self.timer.get_or_init(new_timer);
        let (Some(event), Some(timer), Some(deadline)) = (event, timer, Instant::now().checked_add(timeout)) else {
            return self.rx.recv_timeout(timeout);
        };
        let result = self.wait(event, timer, deadline);
        self.shared.waiting.store(false, Ordering::SeqCst);
        result
    }

    fn wait(&self, event: &os::Event, timer: &os::Timer, deadline: Instant) -> Result<T, RecvTimeoutError> {
        // Como `mpsc`, antes de dormir se insiste un poco: con mensajes seguidos sale mucho mas
        // barato que ir y volver del nucleo.
        for step in 0..SPINS {
            match self.rx.try_recv() {
                Ok(m) => return Ok(m),
                Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
                Err(TryRecvError::Empty) => (0..1 << step).for_each(|_| std::hint::spin_loop()),
            }
        }
        loop {
            // Antes de mirar el canal, cada vez (ver `Shared::notify`).
            self.shared.waiting.store(true, Ordering::SeqCst);
            fence(Ordering::SeqCst);
            match self.rx.try_recv() {
                Ok(m) => return Ok(m),
                Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
                Err(TryRecvError::Empty) => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(RecvTimeoutError::Timeout);
            }
            if !os::arm(timer, left) {
                self.shared.waiting.store(false, Ordering::SeqCst);
                return self.rx.recv_timeout(left);
            }
            #[cfg(test)]
            tests::before_wait();
            let woken = os::sleep(event, timer);
            #[cfg(test)]
            tests::woken(woken == Woke::Timer);
            if woken == Woke::Failed {
                self.shared.waiting.store(false, Ordering::SeqCst);
                return self.rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            }
        }
    }
}

#[cfg(test)]
mod tests;
