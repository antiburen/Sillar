//! La salida de sonido contra un `pipewire` + `pipewire-pulse` propios, en un directorio temporal y
//! con un sumidero nulo como unica salida: nunca un dispositivo real y nada se graba.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use sillar_mediahost::private_sound_server::{dump, servers_for};
use sillar_mediahost::sound::Sound;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

fn until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(60), "no llego");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn playback_reaches_a_null_sink_and_nothing_records() {
    let Some(servers) = servers_for("sonido") else { return };
    let socket = servers.dir.join("run/pulse/native");
    let sound = Sound::new(Box::new(move || UnixStream::connect(socket)), &[]).unwrap();
    let out = sound.output(48_000, 2, 1000).unwrap();
    until(|| sound.ready());

    // Medio segundo de un tono bajo: suena en tiempo real, ni mas rapido ni parado.
    let tone: Vec<f32> = (0..24_000).flat_map(|i| [(i as f32 * 0.05).sin() * 0.1; 2]).collect();
    assert_eq!(out.write(&tone).unwrap(), 24_000);
    let start = Instant::now();
    out.start().unwrap();
    let mut latency = 0;
    let mut nodes = String::new();
    until(|| {
        latency = latency.max(out.pending_frames());
        if nodes.is_empty() && out.queued_frames().unwrap() < 20_000 {
            nodes = dump(&servers.dir.join("run"));
        }
        out.queued_frames().unwrap() == 0 && out.pending_frames() == 0
    });
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(400), "{took:?}");
    // El sumidero nulo dice que no tarda nada.
    assert!(latency < 48_000, "latencia {latency}");
    assert!(nodes.contains("sumidero-nulo") && nodes.contains("Stream/Output/Audio") && nodes.contains("\"Sillar\""), "{nodes}");
    assert!(!nodes.contains("Stream/Input/Audio") && !nodes.contains("alsa_"), "{nodes}");

    // En pausa no avanza, y lo que se vacia no suena.
    out.stop().unwrap();
    assert_eq!(out.write(&tone).unwrap(), 24_000);
    let queued = out.queued_frames().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(out.queued_frames().unwrap(), queued);
    out.reset().unwrap();
    assert_eq!(out.queued_frames().unwrap(), 0);
    out.start().unwrap();
    assert_eq!(out.write(&tone[..4800]).unwrap(), 2400);
    until(|| out.queued_frames().unwrap() == 0);

    // Si el servidor se va, la salida da error.
    drop(servers);
    until(|| out.queued_frames().is_err());
}
