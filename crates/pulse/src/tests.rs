use super::*;

/// Un paquete de control del servidor.
fn packet(body: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut w = Writer::default();
    body(&mut w);
    [&descriptor(w.0.len(), CONTROL)[..], &w.0].concat()
}

fn reply(tag: u32, body: impl FnOnce(&mut Writer)) -> Vec<u8> {
    packet(|w| {
        w.u32(REPLY);
        w.u32(tag);
        body(w);
    })
}

fn notice(command: u32, words: &[u32]) -> Vec<u8> {
    packet(|w| {
        w.u32(command);
        w.u32(u32::MAX);
        for &v in words {
            w.u32(v);
        }
    })
}

/// Lo que el cliente envia, separado en paquetes: canal y cuerpo.
fn sent(bytes: &[u8]) -> Vec<(u32, Vec<u8>)> {
    let mut rest = bytes;
    let mut out = Vec::new();
    while let Some((head, after)) = rest.split_first_chunk::<DESCRIPTOR>() {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let channel = u32::from_be_bytes([head[4], head[5], head[6], head[7]]);
        assert_eq!(&head[8..], &[0; 12], "sin posicion ni marcas");
        out.push((channel, after[..len].to_vec()));
        rest = &after[len..];
    }
    assert!(rest.is_empty(), "un paquete a medias");
    out
}

fn command(body: &[u8]) -> (u32, u32) {
    let mut r = Reader(body);
    (r.u32().unwrap(), r.u32().unwrap())
}

fn spec() -> Spec {
    Spec { rate: 48_000, channels: 2, target: 15_360, minimum: 3840 }
}

/// Saluda: responde a la autenticacion y al nombre.
fn greet(c: &mut Client) {
    let auth = sent(&c.output());
    assert_eq!(command(&auth[0].1).0, Request::Auth as u32);
    assert!(c.receive(&reply(command(&auth[0].1).1, |w| w.u32(35))).unwrap().is_empty());
    let name = sent(&c.output());
    assert_eq!(command(&name[0].1).0, Request::SetClientName as u32);
    assert_eq!(c.receive(&reply(command(&name[0].1).1, |w| w.u32(7))).unwrap(), [Event::Ready]);
}

fn open(c: &mut Client, channel: u32, missing: u32) -> StreamId {
    let id = c.create(spec()).unwrap();
    let out = sent(&c.output());
    let (cmd, tag) = command(&out.last().unwrap().1);
    assert_eq!(cmd, Request::CreatePlaybackStream as u32);
    let events = c
        .receive(&reply(tag, |w| {
            w.u32(channel);
            w.u32(3);
            w.u32(missing);
        }))
        .unwrap();
    assert_eq!(events, [Event::Created(id)]);
    id
}

#[test]
fn the_authentication_carries_the_version_and_the_cookie() {
    let mut c = Client::new(&[7; 300], "prueba");
    let out = sent(&c.output());
    assert_eq!(out.len(), 1);
    let mut r = Reader(&out[0].1);
    assert_eq!((r.u32().unwrap(), r.u32().unwrap(), r.u32().unwrap()), (8, 1, VERSION));
    assert_eq!(&r.0[..5], &[b'x', 0, 0, 1, 0]);
    assert_eq!(&r.0[5..], &[7; COOKIE_LEN]);
}

#[test]
fn only_what_the_server_asks_for_is_sent_in_whole_frames() {
    let mut c = Client::new(&[], "prueba");
    greet(&mut c);
    let id = open(&mut c, 4, 40_000);
    assert_eq!(c.writable(id), 40_000);
    let data = vec![1u8; 100_003];
    assert_eq!(c.write(id, &data), 40_000);
    let out = sent(&c.output());
    assert!(out.iter().all(|(channel, body)| *channel == 4 && body.len() <= MAX_DATA && body.len().is_multiple_of(8)));
    assert_eq!(out.iter().map(|p| p.1.len()).sum::<usize>(), 40_000);
    assert_eq!(c.write(id, &data), 0, "nada pedido");
    assert_eq!(c.receive(&notice(DATA_REQUEST, &[4, 19])).unwrap(), [Event::Requested(id)]);
    assert_eq!(c.write(id, &data), 16, "solo tramas enteras");
    // Una peticion enorme tiene tope.
    for _ in 0..4 {
        c.receive(&notice(DATA_REQUEST, &[4, u32::MAX])).unwrap();
    }
    assert_eq!(c.writable(id) as u64, MAX_MISSING);
    // De un flujo que no es nuestro no se hace caso.
    assert!(c.receive(&notice(DATA_REQUEST, &[9, 10])).unwrap().is_empty());
}

#[test]
fn a_stream_asked_before_being_ready_is_created_and_started_later() {
    let mut c = Client::new(&[], "prueba");
    let id = c.create(spec()).unwrap();
    c.cork(id, false);
    assert_eq!((c.writable(id), c.write(id, &[0; 80]), c.timing(id, 0, 0)), (0, 0, None));
    let auth = sent(&c.output());
    assert_eq!(auth.len(), 1, "nada mas hasta autenticar");
    c.receive(&reply(1, |w| w.u32(13))).unwrap();
    c.output();
    assert_eq!(c.receive(&reply(2, |w| w.u32(0))).unwrap(), [Event::Ready]);
    let create = sent(&c.output());
    assert_eq!(command(&create[0].1), (3, 3));
    c.receive(&reply(3, |w| {
        w.u32(0);
        w.u32(0);
        w.u32(800);
    }))
    .unwrap();
    let cork = sent(&c.output());
    let mut r = Reader(&cork[0].1);
    assert_eq!((r.u32().unwrap(), r.u32().unwrap(), r.u32().unwrap(), r.boolean().unwrap()), (41, 4, 0, false));
    // Borrado antes de que exista: se borra al saber su numero.
    let gone = c.create(spec()).unwrap();
    c.output();
    c.delete(gone);
    assert!(c.output().is_empty());
    let events = c.receive(&reply(5, |w| {
        w.u32(2);
        w.u32(0);
        w.u32(0);
    }));
    assert!(events.unwrap().is_empty());
    assert_eq!(command(&sent(&c.output())[0].1).0, Request::DeletePlaybackStream as u32);
    assert_eq!(c.streams(), 1);
}

#[test]
fn the_position_of_a_stream_is_asked_once_at_a_time() {
    let mut c = Client::new(&[], "prueba");
    greet(&mut c);
    let id = open(&mut c, 0, 0);
    let serial = c.timing(id, 10, 20).unwrap();
    assert_eq!(c.timing(id, 10, 30), None);
    let (cmd, tag) = command(&sent(&c.output())[0].1);
    assert_eq!(cmd, Request::GetPlaybackLatency as u32);
    let answer = reply(tag, |w| {
        w.0.push(b'U');
        w.0.extend_from_slice(&21_333u64.to_be_bytes());
        w.0.push(b'U');
        w.0.extend_from_slice(&0u64.to_be_bytes());
        w.boolean(true);
        w.timeval(10, 20);
        w.timeval(10, 21);
        for v in [9600i64, 1920] {
            w.0.push(b'r');
            w.0.extend_from_slice(&v.to_be_bytes());
        }
    });
    let timing = Timing { sink_usec: 21_333, playing: true, write_index: 9600, read_index: 1920 };
    assert_eq!(c.receive(&answer).unwrap(), [Event::Timing(id, serial, timing)]);
    assert!(c.timing(id, 11, 0).is_some());
}

#[test]
fn refusals_and_closings_are_told() {
    let mut c = Client::new(&[], "prueba");
    let auth_error = packet(|w| {
        w.u32(ERROR);
        w.u32(1);
        w.u32(1);
    });
    assert_eq!(c.receive(&auth_error), Err(Error::Refused(1)));
    let mut c = Client::new(&[], "prueba");
    greet(&mut c);
    let id = c.create(spec()).unwrap();
    c.output();
    let refused = packet(|w| {
        w.u32(ERROR);
        w.u32(3);
        w.u32(2);
    });
    assert_eq!(c.receive(&refused).unwrap(), [Event::Failed(id, 2)]);
    let id = open(&mut c, 1, 0);
    assert_eq!(c.receive(&notice(UNDERFLOW, &[1])).unwrap(), [Event::Underflow(id)]);
    assert_eq!(c.receive(&notice(STREAM_KILLED, &[1])).unwrap(), [Event::Killed(id)]);
    assert_eq!(c.streams(), 0);
}

#[test]
fn what_a_server_cannot_send_ends_the_connection_before_its_body() {
    let bad = |d: [u8; DESCRIPTOR]| Client::new(&[], "p").receive(&d);
    assert!(matches!(bad(descriptor(MAX_PACKET + 1, CONTROL)), Err(Error::Malformed(_))));
    // Muestras: solo las recibiria un flujo de grabacion.
    assert!(matches!(bad(descriptor(8, 0)), Err(Error::Malformed(_))));
    let mut shm = descriptor(8, CONTROL);
    shm[16] = 0x80;
    assert!(matches!(bad(shm), Err(Error::Malformed(_))));
    // Un campo que no cabe o de otro tipo.
    let mut c = Client::new(&[], "p");
    assert!(c.receive(&packet(|w| w.string("hola"))).is_err());
    assert!(c.receive(&packet(|_| {})).is_err());
}

#[test]
fn streams_are_capped() {
    let mut c = Client::new(&[], "p");
    for _ in 0..MAX_STREAMS {
        c.create(spec()).unwrap();
    }
    assert_eq!(c.create(spec()), Err(Error::Full));
    assert!(c.create(Spec { channels: 3, ..spec() }).is_err());
}

#[test]
fn half_packets_wait() {
    let mut c = Client::new(&[], "prueba");
    c.output();
    let bytes = reply(1, |w| w.u32(35));
    for b in &bytes[..bytes.len() - 1] {
        assert!(c.receive(&[*b]).unwrap().is_empty() && c.output().is_empty());
    }
    c.receive(&bytes[bytes.len() - 1..]).unwrap();
    assert!(!c.output().is_empty());
}

/// Numeros pseudoaleatorios reproducibles.
struct Random(u64);

impl Random {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % u64::from(below.max(1))) as u32
    }
}

/// Miles de conversaciones al azar, con respuestas buenas, rotas y a medias: sin panico, y cada
/// byte de control que sale es un mando de la lista, ninguno de grabacion.
#[test]
fn whatever_the_server_says_only_playback_is_ever_requested() {
    let allowed = [3, 4, 8, 9, 12, 14, 41, 42];
    // `native-common.h`: crear y borrar flujos de grabacion, subir muestras, posicion y pausa de
    // una grabacion.
    let recording = [5, 6, 15, 57, 58, 59];
    assert!(recording.iter().all(|r| !allowed.contains(r)));
    let mut checked = [0u32; 128];
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for _ in 0..3000 {
        let mut c = Client::new(&[1, 2, 3], "p");
        let mut ids = Vec::new();
        let mut last_tag = 1;
        for _ in 0..60 {
            let id = ids.get(random.next(ids.len() as u32) as usize).copied();
            match (random.next(10), id) {
                (0, _) => ids.extend(c.create(spec()).ok()),
                (1, Some(id)) => c.cork(id, random.next(2) == 0),
                (2, Some(id)) => c.flush(id),
                (3, Some(id)) => c.delete(id),
                (4, Some(id)) => drop(c.timing(id, 1, 2)),
                (5, Some(id)) => drop(c.write(id, &[0; 64])),
                (6, Some(id)) => c.drain(id),
                _ => {
                    let back = random.next(4);
                    let tag = last_tag - back.min(last_tag - 1);
                    let mut bytes = match random.next(4) {
                        0 => notice([DATA_REQUEST, UNDERFLOW, STREAM_KILLED, STARTED, 999][random.next(5) as usize], &[random.next(4), 500]),
                        1 => packet(|w| {
                            w.u32(ERROR);
                            w.u32(tag);
                            w.u32(1);
                        }),
                        _ => reply(tag, |w| {
                            w.u32(if last_tag == 1 { 13 } else { random.next(5) });
                            w.u32(1);
                            w.u32(4000);
                        }),
                    };
                    if random.next(8) == 0 {
                        let at = random.next(bytes.len() as u32) as usize;
                        bytes[at] ^= 1 << random.next(8);
                    }
                    if c.receive(&bytes).is_err() {
                        break;
                    }
                }
            }
            for (channel, body) in sent(&c.output()) {
                if channel == CONTROL {
                    let (cmd, tag) = command(&body);
                    assert!(allowed.contains(&cmd) && !recording.contains(&cmd), "mando {cmd}");
                    checked[cmd as usize] += 1;
                    last_tag = tag;
                }
            }
        }
    }
    // La prueba llego a todos los mandos.
    assert!(allowed.iter().all(|&c| checked[c as usize] > 0), "{checked:?}");
}
