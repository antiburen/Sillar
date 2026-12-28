//! Abre una ventana con barra de titulo propia, pinta y escribe los sucesos. Se cierra con su boton, con
//! Escape o, con `--segundos N`, sola. Con `--medir` cambia a 1920 x 1080 y mide la memoria de la ventana y
//! lo que cuesta repintarla entera o solo un trozo.

#![forbid(unsafe_code)]

use sillar_sys::window::{Event, EventLoop, HitArea, HitTestConfig, Rect, Window, WindowAttributes, WindowEvent, vk};
use std::time::{Duration, Instant};

const TITLE: i32 = 32;
const BUTTON: i32 = 46;
/// Fotogramas que se miden de cada clase.
const SAMPLES: usize = 200;

struct Picture {
    pointer: (i32, i32),
    typed: usize,
}

fn fill(pixels: &mut [u8], width: u32, height: u32, area: Rect, color: u32) {
    let Some(area) = area.intersect(&Rect::new(0, 0, width as i32, height as i32)) else { return };
    for y in area.y..area.y + area.height {
        let row = (y as usize * width as usize + area.x as usize) * 4;
        pixels[row..row + area.width as usize * 4].as_chunks_mut::<4>().0.iter_mut().for_each(|p| *p = color.to_le_bytes());
    }
}

fn buttons(width: i32) -> [(Rect, HitArea, u32); 3] {
    let at = |n: i32| Rect::new(width - n * BUTTON, 0, BUTTON, TITLE);
    [(at(3), HitArea::Minimize, 0x00E5_C07B), (at(2), HitArea::Maximize, 0x0098_C379), (at(1), HitArea::Close, 0x00E0_6C75)]
}

impl Picture {
    fn paint(&self, window: &Window, changed: Option<&[Rect]>) -> std::io::Result<()> {
        let (width, height) = window.inner_size();
        let whole = [Rect::new(0, 0, width as i32, height as i32)];
        let changed = changed.filter(|_| window.has_surface(width, height)).unwrap_or(&whole);
        window.draw(width, height, changed, |pixels| {
            for &area in changed {
                // Solo se repinta lo que cambia: cada capa, recortada a la zona.
                let mut layer = |rect: Rect, color| {
                    if let Some(part) = rect.intersect(&area) {
                        fill(pixels, width, height, part, color);
                    }
                };
                layer(whole[0], 0x0028_2C34);
                layer(Rect::new(0, 0, width as i32, TITLE), 0x0021_252B);
                for (rect, _, color) in buttons(width as i32) {
                    layer(Rect::new(rect.x + 15, 8, 16, 16), color);
                }
                for i in 0..self.typed.min(200) {
                    layer(Rect::new(20 + (i as i32 % 40) * 18, TITLE + 20 + (i as i32 / 40) * 24, 12, 18), 0x0061_AFEF);
                }
                layer(Rect::new(self.pointer.0 - 4, self.pointer.1 - 4, 9, 9), 0x00FF_FFFF);
            }
        })
    }
}

/// Memoria residente del proceso, en KiB.
fn resident() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status.lines().find_map(|l| l.strip_prefix("VmRSS:")?.split_whitespace().next()?.parse().ok()).unwrap_or(0)
}

fn summary(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    println!("{name}: mediana {:?}, p95 {:?}, maximo {:?}", times[times.len() / 2], times[times.len() * 95 / 100], times[times.len() - 1]);
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let measure = args.iter().any(|a| a == "--medir");
    let seconds: Option<u64> = args.iter().position(|a| a == "--segundos").and_then(|i| args.get(i + 1)?.parse().ok());

    let before = resident();
    let el = EventLoop::new()?;
    let attrs = WindowAttributes {
        title: "Sillar: ventana de prueba".into(),
        size: (800, 600),
        min_size: (320, 200),
        background: 0x0028_2C34,
        ..WindowAttributes::default()
    };
    let window = Window::new(&el, &attrs)?;
    let hit = |width: i32| HitTestConfig {
        caption_height: TITLE,
        regions: buttons(width).iter().map(|&(rect, area, _)| (rect, area)).chain([(Rect::new(0, TITLE, width, i32::MAX - TITLE), HitArea::Client)]).collect(),
        ..Default::default()
    };
    window.set_hit_test(hit(window.inner_size().0 as i32));
    let limit = match seconds {
        Some(s) => Some(el.set_timer(Duration::from_secs(s.max(1)))?),
        None => None,
    };
    println!("creada: {:?} de {:?} Hz, monitor {:?}", window.inner_size(), window.refresh_rate(), window.monitor_rect());
    if measure {
        window.set_outer_rect(Rect::new(0, 0, 1920, 1080));
    }

    let mut picture = Picture { pointer: (-10, -10), typed: 0 };
    let (mut full, mut partial) = (Vec::new(), Vec::new());
    el.run(|event| {
        let id = match event {
            Event::Window { id, event } if id == window.id() => (id, event),
            Event::Timer(t) if Some(t) == limit => return el.exit(),
            other => return println!("{other:?}"),
        };
        match id.1 {
            WindowEvent::RedrawRequested if measure && window.inner_size() == (1920, 1080) && partial.len() < SAMPLES => {
                // Primero enteros; luego un cuadrado de 64 x 64. Uno por fotograma del compositor.
                let square = [Rect::new(200 + (partial.len() as i32 % 100) * 4, 300, 64, 64)];
                let start = Instant::now();
                let done = if full.len() < SAMPLES { picture.paint(&window, None) } else { picture.paint(&window, Some(&square)) };
                if done.is_ok() {
                    if full.len() < SAMPLES { full.push(start.elapsed()) } else { partial.push(start.elapsed()) }
                }
                if partial.len() < SAMPLES {
                    window.request_redraw();
                } else {
                    summary("repintado entero 1920x1080", std::mem::take(&mut full));
                    summary("repintado parcial 64x64", partial.clone());
                    let rss = resident();
                    println!("memoria de la ventana: {} bytes (sombra y bufers); residente {before} KiB antes, {rss} KiB ahora", window.surface_bytes());
                    el.exit();
                }
            }
            WindowEvent::RedrawRequested => {
                println!("RedrawRequested");
                if let Err(e) = picture.paint(&window, None) {
                    println!("no se puede pintar: {e}");
                }
            }
            WindowEvent::Resized { width, height, state } => {
                println!("Resized {width}x{height} {state:?}");
                window.set_hit_test(hit(width as i32));
            }
            WindowEvent::MouseMove { x, y, area, .. } => {
                println!("MouseMove {x},{y} {area:?}");
                let square = |(x, y): (i32, i32)| Rect::new(x - 4, y - 4, 9, 9);
                let damage = [square(picture.pointer), square((x, y))];
                picture.pointer = (x, y);
                let _ = picture.paint(&window, Some(&damage));
            }
            WindowEvent::Text(text) => {
                println!("Text {text:?}");
                picture.typed += text.chars().count();
                let _ = picture.paint(&window, None);
            }
            WindowEvent::Key(key) => {
                println!(
                    "Key vk={:#04x} scan={:#04x}{} {} rep={} mods={:?}",
                    key.key,
                    key.scancode,
                    if key.extended { "e" } else { "" },
                    if key.pressed { "abajo" } else { "arriba" },
                    key.repeat,
                    key.mods
                );
                if key.pressed && key.key == vk::ESCAPE {
                    el.exit();
                }
            }
            WindowEvent::CloseRequested => {
                println!("CloseRequested");
                el.exit();
            }
            other => println!("{other:?}"),
        }
    })?;
    println!("fin; superficie {} bytes", window.surface_bytes());
    Ok(())
}
