//! Dormir al hilo dueno de un socket hasta que llegue algo por el, otro hilo le deje una orden o
//! venza un plazo (`sillar_sys::net::wait_readable`). El aviso es un datagrama de un socket UDP de
//! 127.0.0.1 conectado consigo mismo, que solo admite lo que el mismo manda.

use std::net::{TcpStream, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SendError};
use std::time::{Duration, Instant};

/// Sin con que avisar o esperar, lo mas que se duerme de una vez.
const BLIND: Duration = Duration::from_millis(20);

pub(crate) struct Waker {
    socket: Option<UdpSocket>,
    /// Hay un aviso mandado y sin recoger: no hace falta otro.
    pending: AtomicBool,
}

/// El socket del aviso, ya probado: si el equipo no deja pasar el datagrama, mejor saberlo aqui.
fn socket() -> Option<UdpSocket> {
    let s = UdpSocket::bind("127.0.0.1:0").ok()?;
    s.connect(s.local_addr().ok()?).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    s.send(&[0]).ok()?;
    s.recv(&mut [0]).ok()?;
    Some(s)
}

impl Waker {
    pub(crate) fn new() -> Arc<Waker> {
        Arc::new(Waker { socket: socket(), pending: AtomicBool::new(false) })
    }

    /// Acaba la espera en curso o la siguiente. Lo que se haya dejado antes de llamar lo ve el hilo
    /// despierto.
    pub(crate) fn wake(&self) {
        if let Some(s) = &self.socket
            && !self.pending.swap(true, Ordering::SeqCst)
            && s.send(&[0]).is_err()
        {
            self.pending.store(false, Ordering::SeqCst);
        }
    }

    /// Duerme hasta que haya algo que leer en `tcp`, un aviso o llegue `until`. Puede volver sin
    /// ninguna de las tres: quien llama mira lo que hay y vuelve a esperar.
    pub(crate) fn wait(&self, tcp: &TcpStream, until: Option<Instant>) {
        let mut left = until.map(|u| u.saturating_duration_since(Instant::now()));
        if self.socket.is_none() {
            left = Some(left.map_or(BLIND, |l| l.min(BLIND)));
        }
        match sillar_sys::net::wait_readable(tcp, self.socket.as_ref(), left) {
            Ok((_, true)) => {
                if let Some(s) = &self.socket {
                    let _ = s.recv(&mut [0]);
                }
                // Se baja antes de mirar lo que se dejo. Leyendo a la vez que se escribe (`swap`),
                // lo de quien no mando aviso por verlo puesto ya se ve aqui.
                self.pending.swap(false, Ordering::SeqCst);
            }
            Ok(_) => {}
            Err(_) => std::thread::sleep(BLIND),
        }
    }
}

/// Un `mpsc::Sender` que despierta a quien recibe, tambien al soltarse (para que vea el canal
/// cerrado).
pub(crate) struct Sender<T> {
    /// Solo es `None` mientras se suelta.
    tx: Option<mpsc::Sender<T>>,
    waker: Arc<Waker>,
}

impl<T> Sender<T> {
    pub(crate) fn new(tx: mpsc::Sender<T>, waker: Arc<Waker>) -> Sender<T> {
        Sender { tx: Some(tx), waker }
    }

    pub(crate) fn send(&self, message: T) -> Result<(), SendError<T>> {
        let Some(tx) = &self.tx else { return Err(SendError(message)) };
        tx.send(message)?;
        self.waker.wake();
        Ok(())
    }

    pub(crate) fn wake(&self) {
        self.waker.wake();
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Sender { tx: self.tx.clone(), waker: self.waker.clone() }
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        // El canal se cierra antes de avisar.
        self.tx = None;
        self.waker.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc::TryRecvError;

    /// Mil ordenes que llegan justo al empezar a esperar, sin plazo que las rescate: una perdida
    /// deja la prueba colgada, y salta el plazo largo de quien la vigila.
    #[test]
    fn a_message_sent_as_the_wait_starts_is_never_lost() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let _peer = listener.accept().unwrap();
        let waker = Waker::new();
        assert!(waker.socket.is_some());
        let (tx, rx) = mpsc::channel();
        let tx = Sender::new(tx, waker.clone());
        let (seen, taken) = mpsc::channel();
        let receiver = std::thread::spawn(move || {
            loop {
                match rx.try_recv() {
                    Ok(n) => seen.send(n).unwrap(),
                    Err(TryRecvError::Empty) => waker.wait(&tcp, None),
                    // El ultimo emisor, al soltarse, tambien despierta.
                    Err(TryRecvError::Disconnected) => return,
                }
            }
        });
        for n in 0..1000 {
            // Dos emisores a la vez de cuando en cuando: el segundo encuentra el aviso puesto.
            let other = (n % 7 == 0).then(|| {
                let tx = tx.clone();
                std::thread::spawn(move || tx.send(n).unwrap())
            });
            tx.send(n).unwrap();
            for _ in 0..1 + usize::from(other.is_some()) {
                assert_eq!(taken.recv_timeout(Duration::from_secs(60)), Ok(n));
            }
            if let Some(t) = other {
                t.join().unwrap();
            }
        }
        drop(tx);
        assert_eq!(taken.recv_timeout(Duration::from_secs(60)), Err(mpsc::RecvTimeoutError::Disconnected));
        receiver.join().unwrap();
    }
}
