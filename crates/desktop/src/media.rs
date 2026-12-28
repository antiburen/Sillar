//! El reproductor en el panel de medios del escritorio (`sillar_dbus::mpris`): su conexion al bus y el hilo que
//! contesta. Dura lo que este valor; lo que pida el escritorio queda aqui hasta que se recoja.

use crate::bus;
use sillar_dbus::{Conn, Message, Order, Player, Track};
use std::io::{self, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

/// Lo que puede tardar el bus: se le habla desde el hilo de la interfaz.
const REACH: Duration = Duration::from_secs(2);
/// Ordenes sin recoger; de mas se pierden.
const WAITING: usize = 16;
/// Los numeros de lo que se manda, lejos de los de la conexion al publicarse.
const SERIALS: u32 = 1000;

/// Por donde escriben los dos hilos.
struct Out {
    socket: UnixStream,
    serial: u32,
    player: Player,
}

impl Out {
    fn send(&mut self, message: &Message) -> io::Result<()> {
        self.serial = self.serial.checked_add(1).unwrap_or(SERIALS);
        self.socket.write_all(&message.encode(self.serial)?)
    }
}

pub struct Media {
    socket: UnixStream,
    out: Arc<Mutex<Out>>,
    orders: mpsc::Receiver<Order>,
    thread: Option<JoinHandle<()>>,
}

impl Media {
    /// Publica `name` (lo que ve el usuario). `uid` es con quien identificarse y `wake` avisa, desde el hilo,
    /// de que hay una orden. Sin bus de sesion, `Unsupported`.
    pub fn start(uid: u32, name: &str, wake: impl Fn() + Send + 'static) -> io::Result<Media> {
        Media::over(bus::connect(REACH)?, uid, name, wake)
    }

    fn over(socket: UnixStream, uid: u32, name: &str, wake: impl Fn() + Send + 'static) -> io::Result<Media> {
        // Cada publicacion con su nombre: el bus puede no haber soltado aun el de la anterior.
        static MADE: AtomicU32 = AtomicU32::new(0);
        let instance = format!("sillar.instance{}_{}", std::process::id(), MADE.fetch_add(1, Ordering::Relaxed));
        let mut conn: Conn<UnixStream> = sillar_dbus::publish(socket.try_clone()?, uid, &instance)?;
        // Desde aqui se espera a que alguien llame.
        conn.stream().set_read_timeout(None)?;
        let out = Arc::new(Mutex::new(Out { socket: socket.try_clone()?, serial: SERIALS, player: Player::new(name) }));
        let (send, orders) = mpsc::sync_channel(WAITING);
        let theirs = Arc::clone(&out);
        let thread = std::thread::Builder::new().name("panel de medios".into()).spawn(move || {
            while let Ok(call) = conn.receive() {
                let order = {
                    let mut out = theirs.lock().unwrap_or_else(PoisonError::into_inner);
                    let Some((reply, order)) = out.player.handle(&call) else { continue };
                    if out.send(&reply).is_err() {
                        return;
                    }
                    order
                };
                if order.is_some_and(|o| send.try_send(o).is_ok()) {
                    wake();
                }
            }
        })?;
        Ok(Media { socket, out, orders, thread: Some(thread) })
    }

    /// Lo que suena ahora. Un fallo al avisar no se repite: se ha ido el bus.
    pub fn update(&self, track: Track) {
        let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        for signal in out.player.update(track) {
            if out.send(&signal).is_err() {
                return;
            }
        }
    }

    /// Lo pedido desde la ultima vez.
    pub fn take(&self) -> Vec<Order> {
        self.orders.try_iter().collect()
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        // Al cerrarse la conexion el bus suelta el nombre, y el hilo acaba.
        let _ = self.socket.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_dbus::fake::{Bus, serve};
    use sillar_dbus::{Kind, PLAYER_PATH, Value};
    use std::io::Read;

    /// El siguiente mensaje que manda el reproductor.
    fn read(bus: &mut UnixStream) -> Message {
        let mut bytes = vec![0; 16];
        bus.read_exact(&mut bytes).unwrap();
        let number = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize;
        let total = 16 + number(12).next_multiple_of(8) + number(4);
        bytes.resize(total, 0);
        bus.read_exact(&mut bytes[16..]).unwrap();
        Message::decode(&bytes).unwrap()
    }

    #[test]
    fn what_the_desktop_asks_arrives_and_what_plays_is_announced() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let mut bus = Bus::default();
            serve(&mut theirs, &mut bus, "RequestName").unwrap();
            let name = bus.calls.iter().find(|c| c.member.as_deref() == Some("RequestName")).and_then(Message::first_str).unwrap();
            (theirs, name)
        });
        let (woken, wakes) = mpsc::channel();
        let media = Media::over(ours, 1000, "Sillar", move || {
            let _ = woken.send(());
        })
        .unwrap();
        let (mut bus, name) = server.join().unwrap();
        assert!(name.starts_with("org.mpris.MediaPlayer2.sillar.instance"), "{name}");
        bus.set_read_timeout(Some(Duration::from_secs(600))).unwrap();
        media.update(Track { title: "Uno".into(), rate_milli: 1000, ..Track::default() });
        assert_eq!(read(&mut bus).member.as_deref(), Some("PropertiesChanged"));
        let call = Message::call("x.y", PLAYER_PATH, "org.mpris.MediaPlayer2.Player", "Play", &[]).unwrap();
        bus.write_all(&call.encode(7).unwrap()).unwrap();
        let reply = read(&mut bus);
        assert_eq!((reply.kind, reply.reply_serial), (Kind::Return, Some(7)));
        wakes.recv().unwrap();
        assert_eq!(media.take(), [Order::Play]);
        let odd = Message::call("x.y", PLAYER_PATH, "org.mpris.MediaPlayer2.Player", "Seek", &[Value::Str("x".into())]).unwrap();
        bus.write_all(&odd.encode(8).unwrap()).unwrap();
        assert_eq!(read(&mut bus).kind, Kind::Error);
        assert_eq!(media.take(), []);
        // Al soltarlo se corta la conexion.
        drop(media);
        assert_eq!(bus.read(&mut [0; 1]).unwrap(), 0);
    }
}
