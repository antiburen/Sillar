//! GPU tras una API segura (uno de los crates con unsafe). En Windows, Direct3D 11, DXGI y
//! DirectComposition con declaraciones FFI propias. En Linux todavia no hay GPU: crear un
//! dispositivo, compilar un sombreador o presentar contesta «no disponible».
//!
//! Prototipo de la fase 1 de la aceleracion por GPU (ver `docs/GPU.md`): crear un dispositivo,
//! compilar sombreadores con el compilador del sistema, dibujar y leer texturas, compartirlas
//! entre dispositivos y procesos y presentarlas en una ventana propia con una cadena de
//! intercambio de composicion. Nada de esto lo usa aun el navegador: la pagina se sigue
//! presentando sin GPU.

pub mod gl;

#[cfg(windows)]
mod compose;
#[cfg(windows)]
mod d3d;
#[cfg(windows)]
mod present;
#[cfg(windows)]
mod refuse;
#[cfg(windows)]
mod vdec;
#[cfg(windows)]
mod video;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::owned_or_null;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

use sillar_sys::media::VideoDecoder;
use std::io;

/// Lado maximo de una textura que se crea aqui (el de Direct3D 11 para nivel 11_0).
pub const MAX_TEXTURE_SIDE: u32 = 16_384;
/// Tamano maximo del codigo fuente de un sombreador.
pub const MAX_SHADER_SOURCE: usize = 1 << 20;
/// Superficies como mucho.
pub const MAX_SURFACES: u32 = 32;

/// Tipo de dispositivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    /// La GPU real, con el controlador del fabricante.
    Hardware,
    /// WARP: el rasterizador por software de Microsoft (genera codigo en tiempo de ejecucion).
    Warp,
}

/// Datos del adaptador de un dispositivo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    pub description: String,
    /// 0x10DE NVIDIA, 0x1002 AMD, 0x8086 Intel, 0x1414 Microsoft (WARP).
    pub vendor_id: u32,
    pub device_id: u32,
    pub dedicated_video_memory: u64,
    pub software: bool,
    /// Version del controlador de modo usuario (cuatro numeros de 16 bits, como
    /// 32.0.16.2147), o 0 si el sistema no la da.
    pub driver_version: u64,
}

/// Etapa de un sombreador.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Pixel,
}

/// Programa de copia escalada: lo minimo de un compositor.
pub const BLIT_HLSL: &str = r"
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
V vs(uint id : SV_VertexID) {
    V o;
    o.uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(o.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}
Texture2D t : register(t0);
SamplerState s : register(s0);
float4 ps(V i) : SV_Target { return t.Sample(s, i.uv); }
";

/// Origen de un rectangulo.
pub enum Source<'a> {
    /// BGRA con alfa premultiplicado.
    Rgba(&'a Texture),
    /// NV12 con la matriz que pasa de (Y, U, V, 1) a RGB, por filas.
    Nv12(&'a VideoTexture, [[f32; 4]; 3]),
    /// Lienzo WebGL (RGBA8 de un nivel, de este dispositivo) con su forma de alfa.
    Gl(&'a gl::Texture, GlAlpha),
    /// Un color liso, RGBA con alfa premultiplicado en 0..1.
    Color([f32; 4]),
}

/// Como lleva el alfa un lienzo WebGL (sus atributos `alpha` y `premultipliedAlpha`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlAlpha {
    /// Sin alfa: se toma su color con alfa 1.
    Opaque,
    /// Alfa premultiplicado (lo normal).
    Premultiplied,
    /// Alfa sin premultiplicar: se premultiplica al componer.
    Straight,
}

/// Rectangulo que se dibuja. Coordenadas en pixeles del destino; `uv` en 0..1 del origen.
pub struct Quad<'a> {
    pub source: Source<'a>,
    pub uv: [f32; 4],
    pub dst: [f32; 4],
    /// Recorte (x, y, ancho, alto) en pixeles del destino.
    pub clip: Option<[i32; 4]>,
    /// Mezcla con alfa premultiplicado; si no, sustituye.
    pub blend: bool,
}

/// Matriz de color de un video (BT.601, BT.709 o BT.2020; rango limitado o completo).
pub fn yuv_matrix(matrix: u8, full_range: bool) -> [[f32; 4]; 3] {
    let (kr, kb) = match matrix {
        1 => (0.2126, 0.0722),
        2 => (0.2627, 0.0593),
        _ => (0.299, 0.114),
    };
    let kg = 1.0 - kr - kb;
    let (ys, yo, cs) = if full_range { (1.0, 0.0, 1.0) } else { (255.0 / 219.0, -16.0 / 255.0, 255.0 / 224.0) };
    // R = Y' + 2(1-kr) V; B = Y' + 2(1-kb) U; G = Y' - (2kb(1-kb)/kg) U - (2kr(1-kr)/kg) V.
    let (rv, bu) = (2.0 * (1.0 - kr) * cs, 2.0 * (1.0 - kb) * cs);
    let (gu, gv) = (-2.0 * kb * (1.0 - kb) / kg * cs, -2.0 * kr * (1.0 - kr) / kg * cs);
    let c = 128.0 / 255.0;
    let off = |a: f32, b: f32| yo * ys - c * (a + b);
    [[ys, 0.0, rv, off(0.0, rv)], [ys, gu, gv, off(gu, gv)], [ys, bu, 0.0, off(bu, 0.0)]]
}

/// Tipos de bufer de DXVA (`D3D11_VIDEO_DECODER_BUFFER_TYPE`).
pub mod hw_buffer {
    pub const PICTURE_PARAMETERS: u32 = 0;
    pub const INVERSE_QUANTIZATION_MATRIX: u32 = 4;
    pub const SLICE_CONTROL: u32 = 5;
    pub const BITSTREAM: u32 = 6;
}

/// Codecs por esta via.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwCodec {
    HevcMain,
    HevcMain10,
    /// VP9 perfil 0 (8 bits, 4:2:0).
    Vp9Profile0,
    /// VP9 perfil 2 (10 bits, 4:2:0).
    Vp9Profile2,
}

pub trait DemuxerGpu {
    /// Decodificador de video en la GPU de `device` (DXVA). Los fotogramas quedan en texturas
    /// NV12 de ese dispositivo; `with_data` los copia a memoria (lento: solo para comprobar).
    fn video_decoder_gpu(&self, index: u32, device: &Device) -> io::Result<VideoDecoder>;
}

pub trait VideoDecoderGpu: Sized {
    /// Como [`VideoDecoder::h264`], decodificando en la GPU de `device` (DXVA).
    fn h264_gpu(width: u32, height: u32, sequence_header: &[u8], device: &Device, low_latency: bool) -> io::Result<Self>;
}

pub trait VideoFrameGpu {
    /// Copia un fotograma que esta en la GPU a una textura propia del mismo dispositivo, sin
    /// pasar por la CPU, y deja libre la superficie del decodificador al soltar el fotograma.
    fn copy_to_gpu(&self, device: &Device, dst: &VideoTexture) -> io::Result<()>;

    /// Copia a memoria un fotograma que esta en la GPU (NV12, `width` bytes por fila, con el
    /// tamano de la textura). `device` es el del decodificador. Lento: para comprobar.
    fn read_back_gpu(&self, device: &Device) -> io::Result<(Vec<u8>, u32, u32)>;
}
