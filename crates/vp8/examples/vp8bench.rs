//! Decodifica los fotogramas de un IVF `vueltas` veces: `vp8bench <archivo.ivf> [vueltas]`. Los ciclos se miden
//! desde fuera, restando una ejecucion de una vuelta a una de varias.

#![forbid(unsafe_code)]

use sillar_vp8::Decoder;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("vp8bench <archivo.ivf> [vueltas]");
        std::process::exit(2);
    };
    let loops: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    let data = std::fs::read(&path).expect("no se puede leer");
    let mut packets = Vec::new();
    let mut at = 32;
    while let Some(head) = data.get(at..at + 12) {
        let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let Some(packet) = data.get(at + 12..at + 12 + len) else { break };
        packets.push(packet);
        at += 12 + len;
    }
    let (mut frames, mut sum) = (0, 0u64);
    for _ in 0..loops {
        let mut decoder = Decoder::new(1 << 26);
        for packet in &packets {
            if let Ok(Some(p)) = decoder.decode(packet) {
                frames += 1;
                sum += u64::from(p.y()[p.width / 2 + p.height / 2 * p.y_stride()]);
            }
        }
    }
    println!("{frames} fotogramas ({sum})");
}
