//! Sitio en la cola de eventos de una peticion: el hilo que la descarga, con la cola llena,
//! espera aqui a que quien la lee recoja algo.
//!
//! Antes se miraba cada [`ROOM_FALLBACK`]. La cola admite 64 eventos (1 MiB de cuerpo) y en la
//! propia maquina se llena en menos de un milisegundo, asi que una respuesta grande pasaba
//! dormida casi todo lo que tardaba: unos 200 MB/s como mucho, fuera la red que fuera.

use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Lo que se espera como mucho sin aviso antes de volver a mirar (la marca de cancelada se puede
/// poner sin pasar por aqui).
const ROOM_FALLBACK: Duration = Duration::from_millis(5);

pub(crate) struct Room {
    lock: Mutex<()>,
    freed: Condvar,
    fallback: Duration,
}

impl Default for Room {
    fn default() -> Room {
        Room { lock: Mutex::new(()), freed: Condvar::new(), fallback: ROOM_FALLBACK }
    }
}

impl Room {
    /// Hay sitio, o ya no interesa: quien espera vuelve a probar.
    pub(crate) fn freed(&self) {
        // Pasar por el cerrojo: quien envia lo tiene desde que prueba hasta que espera, y sin ello
        // el aviso podria llegar entre las dos cosas y perderse.
        drop(self.lock.lock().unwrap_or_else(PoisonError::into_inner));
        self.freed.notify_all();
    }

    /// Mete `item` en la cola, esperando a que haya sitio. `false`: `stop` dice que ya no
    /// interesa, o no queda quien lea.
    pub(crate) fn send<T>(&self, tx: &SyncSender<T>, mut item: T, stop: impl Fn() -> bool) -> bool {
        // El caso corriente, con sitio, sin cerrojo.
        if stop() {
            return false;
        }
        match tx.try_send(item) {
            Ok(()) => return true,
            Err(TrySendError::Full(back)) => item = back,
            Err(TrySendError::Disconnected(_)) => return false,
        }
        let mut held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if stop() {
                return false;
            }
            match tx.try_send(item) {
                Ok(()) => return true,
                Err(TrySendError::Full(back)) => item = back,
                Err(TrySendError::Disconnected(_)) => return false,
            }
            held = self.freed.wait_timeout(held, self.fallback).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Sin el repaso periodico, para probar que los avisos bastan.
    #[cfg(test)]
    pub(crate) fn without_fallback() -> Room {
        Room { fallback: Duration::from_secs(3600), ..Room::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::response::{Event, Fetch};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, sync_channel};

    /// Lo que se espera a que acabe un hilo que no deberia tardar nada.
    const PATIENCE: Duration = Duration::from_secs(60);

    /// Envia `items` por una cola de uno desde otro hilo y devuelve por donde dice como acabo.
    fn sender(room: &Arc<Room>, stop: &Arc<AtomicBool>, items: u32) -> (std::sync::mpsc::Receiver<u32>, std::sync::mpsc::Receiver<bool>) {
        let (tx, rx) = sync_channel(1);
        let (done, ended) = channel();
        let (room, stop) = (room.clone(), stop.clone());
        std::thread::spawn(move || {
            let all = (0..items).all(|i| room.send(&tx, i, || stop.load(Ordering::SeqCst)));
            let _ = done.send(all);
        });
        (rx, ended)
    }

    #[test]
    fn the_sender_goes_on_as_soon_as_the_reader_makes_room() {
        let room = Arc::new(Room::without_fallback());
        let (rx, ended) = sender(&room, &Arc::default(), 500);
        // Sin repaso periodico: un solo aviso perdido y el envio no acaba.
        for i in 0..500 {
            assert_eq!(rx.recv_timeout(PATIENCE), Ok(i));
            room.freed();
        }
        assert_eq!(ended.recv_timeout(PATIENCE), Ok(true));
    }

    #[test]
    fn reading_a_fetch_wakes_its_download() {
        let mut abort = crate::client::Abort::default();
        abort.room = Room::without_fallback();
        let abort = Arc::new(abort);
        let (tx, rx) = sync_channel(1);
        let (done, ended) = channel();
        let download = abort.clone();
        std::thread::spawn(move || {
            let all = (0..500u32).all(|i| download.room.send(&tx, Event::Data(i.to_le_bytes().to_vec()), || false));
            let _ = done.send(all);
        });
        let mut fetch = Fetch { rx, cancel: abort.cancel.clone(), finished: false, source: None, abort: Some(abort) };
        let (read, reading) = channel();
        std::thread::spawn(move || {
            for _ in 0..500 {
                let Some(Event::Data(d)) = fetch.recv() else { break };
                let _ = read.send(d);
            }
        });
        for i in 0..500u32 {
            assert_eq!(reading.recv_timeout(PATIENCE), Ok(i.to_le_bytes().to_vec()));
        }
        assert_eq!(ended.recv_timeout(PATIENCE), Ok(true));
    }

    #[test]
    fn cancelling_a_fetch_wakes_its_waiting_download() {
        let mut abort = crate::client::Abort::default();
        abort.room = Room::without_fallback();
        let abort = Arc::new(abort);
        let (tx, _rx) = sync_channel(1);
        let (done, ended) = channel();
        let download = abort.clone();
        std::thread::spawn(move || {
            let stop = || download.cancel.load(Ordering::SeqCst);
            let all = (0..500u32).all(|i| download.room.send(&tx, i, stop));
            let _ = done.send(all);
        });
        abort.cancel();
        assert_eq!(ended.recv_timeout(PATIENCE), Ok(false));
    }

    #[test]
    fn a_cancelled_sender_stops_waiting_when_told() {
        let room = Arc::new(Room::without_fallback());
        let stop = Arc::new(AtomicBool::new(false));
        let (_rx, ended) = sender(&room, &stop, 500);
        stop.store(true, Ordering::SeqCst);
        room.freed();
        assert_eq!(ended.recv_timeout(PATIENCE), Ok(false));
    }

    #[test]
    fn without_a_reader_the_sender_gives_up() {
        let room = Arc::new(Room::default());
        let (rx, ended) = sender(&room, &Arc::default(), 500);
        drop(rx);
        assert_eq!(ended.recv_timeout(PATIENCE), Ok(false));
    }
}
