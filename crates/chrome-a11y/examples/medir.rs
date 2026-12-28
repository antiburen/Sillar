//! Lo que cuesta el arbol de la interfaz cuando alguien escucha (sin nadie no se llama).
//! `cargo run --release -p sillar-chrome-a11y --example medir`
#![forbid(unsafe_code)]

use std::time::Instant;

use sillar_chrome_a11y::{Look, Reader, Role, Seen};

/// Una ventana con `zones` zonas y un texto en cada una; `turn` cambia el texto de la primera.
fn window(zones: u32, turn: u32) -> Vec<Seen<u32>> {
    let mut out = vec![Seen::Open { look: Look::new(Role::Toolbar, "bar"), target: None }];
    for i in 0..zones {
        let rect = [0.0, i as f32 * 20.0, 100.0, 20.0];
        let name = if i == 0 { format!("button {turn}") } else { format!("button {i}") };
        out.push(Seen::Zone { rect, target: Some(i), look: Some(Look::new(Role::Button, name).id(u64::from(i) + 1)) });
        out.push(Seen::Text { rect, text: format!("text {i}") });
    }
    out.push(Seen::Close);
    out
}

fn best(mut f: impl FnMut()) -> f64 {
    (0..200)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed().as_secs_f64() * 1e6
        })
        .fold(f64::MAX, f64::min)
}

fn main() {
    for zones in [40, 200, 2000] {
        let mut reader: Reader<u32> = Reader::detached();
        reader.force();
        reader.show(Look::new(Role::Document, "Sillar"), window(zones, 0), None, 1.0, 0);
        let made = best(|| drop(std::hint::black_box(window(zones, 0))));
        let same = best(|| reader.show(Look::new(Role::Document, "Sillar"), window(zones, 0), None, 1.0, 0));
        let mut turn = 0;
        let changed = best(|| {
            turn += 1;
            reader.show(Look::new(Role::Document, "Sillar"), window(zones, turn), None, 1.0, 0);
        });
        println!("{zones} zonas: igual {:.1} us, con un cambio {:.1} us", same - made, changed - made);
    }
}
