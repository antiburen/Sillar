//! Lo que cuesta cada dibujo en el proceso de GPU, con la forma de un mapa: cientos de dibujos pequenos
//! por fotograma, cada uno con su trozo de un bloque de uniformes, y buferes grandes que se renuevan.
//!
//! Uso: `cargo run --release -p sillar-webgl-gpu --example dibujos -- [--warp] [fotogramas]`.
//! Con la tarjeta por omision. Imprime la mediana por fotograma y por dibujo.
#![forbid(unsafe_code)]

use sillar_sys_gpu::gl::Driver;
use sillar_webgl::gl::consts::*;
use sillar_webgl::gl::consts2::*;
use sillar_webgl::gl::{Attrs, Cmd, Cmd2};
use sillar_webgl_gpu::Executor;
use std::time::Instant;

const DRAWS: u32 = 600;
const BLOCK: u32 = 256;
/// Cuadrados de cada bufer de vertices (3 MB).
const VERTICES: u32 = 32768;

const VS: &str = "#version 300 es
layout(location = 0) in vec2 p; layout(location = 1) in vec4 c; layout(location = 2) in vec3 n;
layout(std140) uniform V { mat4 m; vec4 k; };
out vec4 v;
void main() { v = c * k * n.x; gl_Position = m * vec4(p, 0.0, 1.0); }";
const FS: &str = "#version 300 es
precision mediump float; in vec4 v; out vec4 o; uniform sampler2D t;
layout(std140) uniform F { vec4 tint; };
void main() { o = v * tint + texture(t, v.xy); }";

fn program(id: u32) -> Vec<Cmd> {
    vec![
        Cmd::CreateShader(id, VERTEX_SHADER),
        Cmd::ShaderSource(id, VS.into()),
        Cmd::CompileShader(id),
        Cmd::CreateShader(id + 1, FRAGMENT_SHADER),
        Cmd::ShaderSource(id + 1, FS.into()),
        Cmd::CompileShader(id + 1),
        Cmd::CreateProgram(id + 2),
        Cmd::AttachShader(id + 2, id),
        Cmd::AttachShader(id + 2, id + 1),
        Cmd::LinkProgram(id + 2),
        Cmd::V2(Cmd2::UniformBlockBinding { program: id + 2, block: 0, binding: 0 }),
        Cmd::V2(Cmd2::UniformBlockBinding { program: id + 2, block: 1, binding: 1 }),
    ]
}

fn floats(v: impl IntoIterator<Item = f32>) -> Vec<u8> {
    v.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn data(target: u32, bytes: Vec<u8>) -> Cmd {
    Cmd::BufferData { target, size: bytes.len() as u32, data: Some(bytes), usage: STATIC_DRAW }
}

/// `n` cuadrados pequenos: posicion y color.
fn quads(n: u32) -> Vec<u8> {
    floats((0..n).flat_map(|i| {
        let (x, y) = ((i % 40) as f32 / 20.0 - 1.0, (i / 40 % 40) as f32 / 20.0 - 1.0);
        [(x, y), (x + 0.04, y), (x, y + 0.04), (x + 0.04, y + 0.04)].into_iter().flat_map(|(x, y)| [x, y, 0.5, 0.2, 0.7, 1.0])
    }))
}

fn main() {
    let mut frames = 40usize;
    let mut driver = Driver::Hardware;
    for a in std::env::args().skip(1) {
        if a == "--warp" {
            driver = Driver::Warp;
        } else if let Ok(n) = a.parse::<usize>() {
            frames = n.max(1);
        }
    }
    let mut e = Executor::new(driver).expect("dispositivo");
    let attrs = Attrs { alpha: true, depth: true, stencil: true, antialias: true, webgl2: true, ..Attrs::default() };
    let mut start = vec![Cmd::Init { attrs, width: 1280, height: 712 }];
    start.extend(program(10));
    start.extend(program(20));
    start.extend([
        Cmd::CreateTexture(1),
        Cmd::BindTexture(TEXTURE_2D, 1),
        Cmd::TexImage2D { target: TEXTURE_2D, level: 0, internal: RGBA, width: 1, height: 1, format: RGBA, ty: UNSIGNED_BYTE, data: Some(vec![9; 4]) },
    ]);
    // Buferes: 1 y 3 vertices, 2 y 4 indices, 5 uniformes.
    let index: Vec<u8> = (0..DRAWS).flat_map(|i| [0, 1, 2, 2, 1, 3].map(|k| (i * 4 + k) as u16)).flat_map(u16::to_le_bytes).collect();
    for i in 1..=5 {
        start.push(Cmd::CreateBuffer(i));
    }
    for (vao, vb, ib) in [(1, 1, 2), (2, 3, 4)] {
        start.extend([
            Cmd::CreateVertexArray(vao),
            Cmd::BindVertexArray(vao),
            Cmd::BindBuffer(ARRAY_BUFFER, vb),
            data(ARRAY_BUFFER, quads(VERTICES)),
            Cmd::BindBuffer(ELEMENT_ARRAY_BUFFER, ib),
            data(ELEMENT_ARRAY_BUFFER, index.clone()),
            Cmd::VertexAttribPointer { index: 0, size: 2, ty: FLOAT, normalized: false, stride: 24, offset: 0 },
            Cmd::EnableVertexAttribArray(0),
            Cmd::VertexAttribPointer { index: 1, size: 4, ty: FLOAT, normalized: false, stride: 24, offset: 8 },
            Cmd::EnableVertexAttribArray(1),
            // Tres bytes: Direct3D no los lee tal cual.
            Cmd::VertexAttribPointer { index: 2, size: 3, ty: UNSIGNED_BYTE, normalized: true, stride: 24, offset: 20 },
            Cmd::EnableVertexAttribArray(2),
        ]);
    }
    start.extend([Cmd::BindBuffer(UNIFORM_BUFFER, 5), data(UNIFORM_BUFFER, vec![0; (DRAWS * 2 * BLOCK) as usize])]);
    e.run_cmds(&start).expect("preparar");
    assert!(e.errors.is_empty(), "{:?}", e.errors);

    for (name, upload) in [("dibujos", false), ("dibujos y 3 MB nuevos", true)] {
        let mut times = Vec::new();
        for f in 0..frames {
            let k = 0.5 + (f % 10) as f32 / 20.0;
            let mut block = Vec::new();
            for i in 0..DRAWS {
                let s = 1.0 - (i % 7) as f32 / 50.0;
                block.extend(floats([s, 0., 0., 0., 0., s, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., k, k, k, 1.]));
                block.resize(((i * 2 + 1) * BLOCK) as usize, 0);
                block.extend(floats([k, 1.0, k, 1.0]));
                block.resize(((i * 2 + 2) * BLOCK) as usize, 0);
            }
            let mut c = vec![Cmd::Viewport([0, 0, 1280, 712]), Cmd::Clear(COLOR_BUFFER_BIT | DEPTH_BUFFER_BIT), Cmd::BindBuffer(UNIFORM_BUFFER, 5)];
            c.push(Cmd::BufferSubData { target: UNIFORM_BUFFER, offset: 0, data: block });
            if upload {
                c.extend([Cmd::BindVertexArray(0), Cmd::BindBuffer(ARRAY_BUFFER, 3), data(ARRAY_BUFFER, quads(VERTICES))]);
            }
            for i in 0..DRAWS {
                // Cambia de programa y de geometria cada 20 dibujos.
                if i % 20 == 0 {
                    c.push(Cmd::UseProgram(if i / 20 % 2 == 0 { 12 } else { 22 }));
                    c.push(Cmd::BindVertexArray(1 + i / 20 % 2));
                }
                for b in 0..2 {
                    c.push(Cmd::V2(Cmd2::BindBufferRange {
                        target: UNIFORM_BUFFER,
                        index: b,
                        buffer: 5,
                        offset: ((i * 2 + b) * BLOCK) as i64,
                        size: BLOCK as i64,
                    }));
                }
                c.push(Cmd::DrawElements { mode: TRIANGLES, count: 6, ty: UNSIGNED_SHORT, offset: (i * 12) as i64, instances: 1 });
            }
            let t = Instant::now();
            e.run_cmds(&c).expect("fotograma");
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            assert!(e.snapshot(), "presentar");
        }
        times.sort_by(f64::total_cmp);
        let med = times[times.len() / 2];
        println!(
            "{name:24} {med:7.2} ms por fotograma, {:6.1} us por dibujo  (min {:.2}, max {:.2})",
            med * 1000.0 / DRAWS as f64,
            times[0],
            times[times.len() - 1]
        );
    }
    let px = e.shown_rows(100, 1).expect("lectura");
    let sum: u64 = px.data.iter().enumerate().map(|(i, b)| (i as u64 % 97 + 1) * *b as u64).sum();
    println!("fila 100: {sum}");
}
