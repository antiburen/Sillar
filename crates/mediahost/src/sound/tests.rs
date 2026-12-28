//! Con un servidor de mentira al otro lado de un par de sockets: que se porta bien, que no contesta,
//! que deja de avanzar, que se va o que dice algo que no vale.

use super::*;
use std::sync::mpsc;

fn packet(channel: u32, body: &[u8]) -> Vec<u8> {
    let mut d = vec![0u8; 20];
    d[..4].copy_from_slice(&(body.len() as u32).to_be_bytes());
    d[4..8].copy_from_slice(&channel.to_be_bytes());
    d.extend_from_slice(body);
    d
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| [&b"L"[..], &v.to_be_bytes()].concat()).collect()
}

fn answer(tag: u32, rest: &[u8]) -> Vec<u8> {
    packet(u32::MAX, &[words(&[2, tag]), rest.to_vec()].concat())
}

/// Posicion: 20 ms de latencia del dispositivo, sonando, y los bytes escritos y leidos.
fn timing(tag: u32, write: u64, read: u64) -> Vec<u8> {
    let mut b = vec![b'U'];
    b.extend_from_slice(&20_000u64.to_be_bytes());
    b.push(b'U');
    b.extend_from_slice(&0u64.to_be_bytes());
    b.push(b'1');
    b.extend_from_slice(&[b'T', 0, 0, 0, 0, 0, 0, 0, 0, b'T', 0, 0, 0, 0, 0, 0, 0, 0]);
    for v in [write, read] {
        b.push(b'r');
        b.extend_from_slice(&v.to_be_bytes());
    }
    answer(tag, &b)
}

#[derive(Clone, Copy, PartialEq)]
enum Mood {
    /// Hace de servidor: pide muestras y las va consumiendo.
    Good,
    /// Saluda y crea el flujo, pero no lee nada de su bufer.
    Stuck,
}

/// Atiende la conexion hasta que se corte. Cuenta los mandos y entrega las muestras recibidas.
fn serve(mut s: UnixStream, mood: Mood, seen: mpsc::Sender<(u32, Vec<u8>)>) {
    let mut head = [0u8; 20];
    let mut received = 0u64;
    while s.read_exact(&mut head).is_ok() {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let channel = u32::from_be_bytes([head[4], head[5], head[6], head[7]]);
        let mut body = vec![0u8; len];
        if s.read_exact(&mut body).is_err() {
            return;
        }
        let out = if channel == u32::MAX {
            let word = |i: usize| u32::from_be_bytes([body[i + 1], body[i + 2], body[i + 3], body[i + 4]]);
            let (command, tag) = (word(0), word(5));
            let _ = seen.send((command, Vec::new()));
            match command {
                8 => answer(tag, &words(&[35])),
                9 => answer(tag, &words(&[1])),
                3 => answer(tag, &words(&[0, 0, 4096])),
                14 => timing(tag, received, if mood == Mood::Good { received } else { 0 }),
                _ => Vec::new(),
            }
        } else {
            received += len as u64;
            let _ = seen.send((u32::MAX, body));
            if mood == Mood::Good { packet(u32::MAX, &words(&[61, u32::MAX, 0, len as u32])) } else { Vec::new() }
        };
        if s.write_all(&out).is_err() {
            return;
        }
    }
}

fn server(mood: Mood) -> (Sound, mpsc::Receiver<(u32, Vec<u8>)>) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || serve(theirs, mood, tx));
    (Sound::new(Box::new(move || Ok(ours)), &[1; 256]).unwrap(), rx)
}

/// Espera algo sin medir tiempos: el tope solo evita quedarse colgado.
fn until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(120), "no llego");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_samples_reach_the_server_as_written_and_the_queue_drains() {
    let (sound, seen) = server(Mood::Good);
    let out = sound.output(48_000, 2, 300).unwrap();
    let samples: Vec<f32> = (0..9600).map(|i| i as f32 / 9600.0).collect();
    assert_eq!(out.write(&samples).unwrap(), 4800);
    assert_eq!(out.queued_frames().unwrap(), 4800);
    out.start().unwrap();
    until(|| out.queued_frames().unwrap() == 0 && out.pending_frames() == 0);
    let (mut data, mut commands) = (Vec::new(), Vec::new());
    while let Ok((command, body)) = seen.try_recv() {
        if command == u32::MAX { data.extend(body) } else { commands.push(command) }
    }
    assert_eq!(data, samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>());
    assert_eq!(&commands[..3], &[8, 9, 3]);
    assert!(commands.iter().all(|c| [3, 4, 8, 9, 12, 14, 41, 42].contains(c)), "{commands:?}");
    assert!(sound.ready());
}

#[test]
fn a_full_buffer_takes_no_more() {
    let (sound, _seen) = server(Mood::Good);
    let out = sound.output(48_000, 1, 10).unwrap();
    assert_eq!(out.write(&[0.0; 1000]).unwrap(), 480);
    assert_eq!(out.write(&[0.0; 1000]).unwrap(), 0);
    out.reset().unwrap();
    assert_eq!(out.queued_frames().unwrap(), 0);
    assert!(sound.output(48_000, 6, 100).is_err());
    assert!(sound.output(1, 2, 100).is_err());
}

#[test]
fn a_server_that_stops_consuming_is_given_up() {
    let (sound, _seen) = server(Mood::Stuck);
    let out = sound.output(48_000, 2, 100).unwrap();
    out.write(&[0.0; 4800 * 2]).unwrap();
    out.start().unwrap();
    until(|| out.queued_frames().is_err());
    assert!(out.write(&[0.0; 2]).is_err() && out.start().is_err());
    assert!(sound.output(48_000, 2, 100).is_err());
}

#[test]
fn a_server_that_never_answers_blocks_nobody_and_is_given_up() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let sound = Sound::new(Box::new(move || Ok(ours)), &[]).unwrap();
    let out = sound.output(48_000, 2, 100).unwrap();
    assert_eq!(out.write(&[0.0; 64]).unwrap(), 32);
    out.start().unwrap();
    assert_eq!(out.queued_frames().unwrap(), 32);
    until(|| out.queued_frames().is_err());
    drop(theirs);
}

#[test]
fn garbage_a_cut_and_a_failed_connection_end_the_outputs() {
    let big = [&[0xFF; 4][..], &[0xFF; 4], &[0; 12]].concat();
    for answer in [vec![0xAB; 64], big, packet(u32::MAX, b"Lx"), packet(u32::MAX, &[0; 8])[..25].to_vec()] {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let sound = Sound::new(Box::new(move || Ok(ours)), &[]).unwrap();
        let out = sound.output(44_100, 2, 100).unwrap();
        theirs.write_all(&answer).unwrap();
        drop(theirs);
        until(|| out.queued_frames().is_err());
        assert!(!sound.ready());
    }
    let sound = Sound::new(Box::new(|| Err(lost())), &[]).unwrap();
    until(|| sound.output(48_000, 2, 100).is_err());
}

#[test]
fn dropping_the_last_output_closes_the_connection() {
    let (ours, mut theirs) = UnixStream::pair().unwrap();
    let sound = Sound::new(Box::new(move || Ok(ours)), &[]).unwrap();
    let out = sound.output(48_000, 2, 100).unwrap();
    drop(out);
    drop(sound);
    // Se lee hasta que el otro extremo cierre.
    let mut all = Vec::new();
    theirs.read_to_end(&mut all).unwrap();
}
