//! Lo que necesita WebGL de la GPU (buffers, texturas de varios formatos, 2D, cubo, 3D y matrices
//! de texturas, vistas, estados, sombreadores de modelo 5 y dibujo), sobre el mismo dispositivo
//! que la composicion ([`crate::Device`]). Aqui estan las descripciones de lo que se pide, que no
//! dependen del sistema; los valores numericos son los de Direct3D 11.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

pub use crate::Driver;
pub use os::{
    BlendState, Buffer, DepthState, Device, Dsv, InputLayout, PixelShader, RasterState, Rtv, Sampler, Srv, StreamOutShader, Texture, VertexShader, compile,
};

/// Tamano maximo de una fuente HLSL.
pub const MAX_HLSL: usize = 4 << 20;

/// Etapa del sombreador.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Vertex,
    Pixel,
}

/// Lado maximo de una textura (Direct3D 11, nivel 11_0).
pub const MAX_SIDE: u32 = 16384;
/// Profundidad maxima de una textura 3D y capas de una matriz de texturas.
pub const MAX_DEPTH: u32 = 2048;
pub const MAX_LAYERS: u32 = 2048;
/// Bytes maximos de un buffer.
pub const MAX_BUFFER: u32 = 1 << 30;
/// Ranuras de textura por etapa y de vertices.
pub const MAX_SLOTS: usize = 16;
/// Ranuras de buffers de constantes por etapa (las de Direct3D 11).
pub const MAX_CBUFFERS: usize = 14;

/// Formato de una textura o un renderbuffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Rgba8,
    Srgb8A8,
    Rgba16F,
    Rgba32F,
    R8,
    Rg8,
    R8Snorm,
    Rg8Snorm,
    Rgba8Snorm,
    R16F,
    Rg16F,
    R32F,
    Rg32F,
    R11G11B10F,
    Rgb10A2,
    Rgb10A2U,
    Rgb9E5,
    R8I,
    R8U,
    Rg8I,
    Rg8U,
    Rgba8I,
    Rgba8U,
    R16I,
    R16U,
    Rg16I,
    Rg16U,
    Rgba16I,
    Rgba16U,
    R32I,
    R32U,
    Rg32I,
    Rg32U,
    Rgba32I,
    Rgba32U,
    /// Profundidad de 16 bits.
    D16,
    /// Profundidad de 24 bits y plantilla de 8.
    D24S8,
    D32F,
    D32FS8,
}

impl Format {
    /// (recurso, vista de lectura, vista de destino, bytes por texel) en DXGI.
    fn info(self) -> (u32, u32, u32, u32) {
        use Format::*;
        match self {
            Rgba8 => (28, 28, 28, 4),
            Srgb8A8 => (27, 29, 29, 4),
            Rgba16F => (10, 10, 10, 8),
            Rgba32F => (2, 2, 2, 16),
            R8 => (61, 61, 61, 1),
            Rg8 => (49, 49, 49, 2),
            R8Snorm => (63, 63, 63, 1),
            Rg8Snorm => (51, 51, 51, 2),
            Rgba8Snorm => (31, 31, 31, 4),
            R16F => (54, 54, 54, 2),
            Rg16F => (34, 34, 34, 4),
            R32F => (41, 41, 41, 4),
            Rg32F => (16, 16, 16, 8),
            R11G11B10F => (26, 26, 26, 4),
            Rgb10A2 => (24, 24, 24, 4),
            Rgb10A2U => (25, 25, 25, 4),
            Rgb9E5 => (67, 67, 67, 4),
            R8I => (64, 64, 64, 1),
            R8U => (62, 62, 62, 1),
            Rg8I => (52, 52, 52, 2),
            Rg8U => (50, 50, 50, 2),
            Rgba8I => (32, 32, 32, 4),
            Rgba8U => (30, 30, 30, 4),
            R16I => (59, 59, 59, 2),
            R16U => (57, 57, 57, 2),
            Rg16I => (38, 38, 38, 4),
            Rg16U => (36, 36, 36, 4),
            Rgba16I => (14, 14, 14, 8),
            Rgba16U => (12, 12, 12, 8),
            R32I => (43, 43, 43, 4),
            R32U => (42, 42, 42, 4),
            Rg32I => (18, 18, 18, 8),
            Rg32U => (17, 17, 17, 8),
            Rgba32I => (4, 4, 4, 16),
            Rgba32U => (3, 3, 3, 16),
            D16 => (53, 56, 55, 2),
            D24S8 => (44, 46, 45, 4),
            D32F => (39, 41, 40, 4),
            D32FS8 => (19, 21, 20, 8),
        }
    }
    pub fn bytes(self) -> u32 {
        self.info().3
    }
    pub fn is_depth(self) -> bool {
        matches!(self, Format::D16 | Format::D24S8 | Format::D32F | Format::D32FS8)
    }
    /// Formato de enteros (no se filtra; se lee con `Load`).
    pub fn is_integer(self) -> bool {
        use Format::*;
        matches!(
            self,
            Rgb10A2U
                | R8I
                | R8U
                | Rg8I
                | Rg8U
                | Rgba8I
                | Rgba8U
                | R16I
                | R16U
                | Rg16I
                | Rg16U
                | Rgba16I
                | Rgba16U
                | R32I
                | R32U
                | Rg32I
                | Rg32U
                | Rgba32I
                | Rgba32U
        )
    }
    /// Se puede dibujar en el (los demas solo se muestrean).
    pub fn renderable(self) -> bool {
        !matches!(self, Format::Rgb9E5 | Format::R8Snorm | Format::Rg8Snorm | Format::Rgba8Snorm)
    }
}

/// Formato de un atributo de vertices que Direct3D lee tal cual.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VertexFormat {
    /// 1 a 4 reales de 32 bits.
    F32(u8),
    /// 1, 2 o 4 reales de 16 bits.
    F16(u8),
    /// Bytes normalizados sin signo (1, 2 o 4).
    U8N(u8),
    I8N(u8),
    U16N(u8),
    I16N(u8),
    /// Enteros de 32 bits (atributos enteros de WebGL 2).
    I32(u8),
    U32(u8),
    I8(u8),
    U8(u8),
    I16(u8),
    U16(u8),
}

impl VertexFormat {
    fn dxgi(self) -> Option<u32> {
        use VertexFormat::*;
        Some(match self {
            F32(1) => 41,
            F32(2) => 16,
            F32(3) => 6,
            F32(4) => 2,
            F16(1) => 54,
            F16(2) => 34,
            F16(4) => 10,
            U8N(1) => 61,
            U8N(2) => 49,
            U8N(4) => 28,
            I8N(1) => 63,
            I8N(2) => 51,
            I8N(4) => 31,
            U16N(1) => 56,
            U16N(2) => 35,
            U16N(4) => 11,
            I16N(1) => 58,
            I16N(2) => 37,
            I16N(4) => 13,
            I32(1) => 43,
            I32(2) => 18,
            I32(3) => 8,
            I32(4) => 4,
            U32(1) => 42,
            U32(2) => 17,
            U32(3) => 7,
            U32(4) => 3,
            I8(1) => 64,
            I8(2) => 52,
            I8(4) => 32,
            U8(1) => 62,
            U8(2) => 50,
            U8(4) => 30,
            I16(1) => 59,
            I16(2) => 38,
            I16(4) => 14,
            U16(1) => 57,
            U16(2) => 36,
            U16(4) => 12,
            _ => return None,
        })
    }
    /// Direct3D lo admite como formato de vertices.
    pub fn supported(self) -> bool {
        self.dxgi().is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferKind {
    Vertex,
    Index,
    Constant,
    /// Destino de la salida de flujo (retroalimentacion de transformaciones).
    StreamOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDesc {
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    /// Capas: 1, 6 para un cubo o las de una matriz de texturas.
    pub layers: u32,
    pub cube: bool,
    /// Matriz de texturas 2D (`TEXTURE_2D_ARRAY`).
    pub array: bool,
    /// Profundidad de una textura 3D (1 en las demas; 3D siempre que `three_d`).
    pub depth: u32,
    pub three_d: bool,
    pub format: Format,
    /// Se puede dibujar en ella (destino de color o de profundidad).
    pub render: bool,
    /// Se puede muestrear.
    pub sampled: bool,
    pub samples: u32,
}

impl TextureDesc {
    /// Textura 2D de un nivel (casos comunes).
    pub fn plain(width: u32, height: u32, format: Format) -> TextureDesc {
        TextureDesc {
            width,
            height,
            levels: 1,
            layers: 1,
            cube: false,
            array: false,
            depth: 1,
            three_d: false,
            format,
            render: true,
            sampled: true,
            samples: 1,
        }
    }
    /// Lado de un nivel.
    pub fn level_size(&self, level: u32) -> (u32, u32, u32) {
        let d = if self.three_d { (self.depth >> level).max(1) } else { 1 };
        ((self.width >> level).max(1), (self.height >> level).max(1), d)
    }
}

/// Trozo capturado: `TEXCOORD<index>`, primera componente, cuantas y buffer de destino.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoEntry {
    pub index: u32,
    pub start: u8,
    pub count: u8,
    pub slot: u8,
}

/// Un elemento de la disposicion de entrada (semantica `ATTR<location>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputElement {
    pub location: u32,
    pub format: VertexFormat,
    pub slot: u32,
    pub offset: u32,
    /// 0: por vertice; n: por instancia, cambia cada n instancias.
    pub divisor: u32,
}

/// Factores de mezcla (valores de Direct3D 11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum BlendFactor {
    Zero = 1,
    One = 2,
    SrcColor = 3,
    InvSrcColor = 4,
    SrcAlpha = 5,
    InvSrcAlpha = 6,
    DestAlpha = 7,
    InvDestAlpha = 8,
    DestColor = 9,
    InvDestColor = 10,
    SrcAlphaSat = 11,
    Constant = 14,
    InvConstant = 15,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum BlendOp {
    Add = 1,
    Subtract = 2,
    RevSubtract = 3,
    Min = 4,
    Max = 5,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Compare {
    Never = 1,
    Less = 2,
    Equal = 3,
    LessEqual = 4,
    Greater = 5,
    NotEqual = 6,
    GreaterEqual = 7,
    Always = 8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum StencilOp {
    Keep = 1,
    Zero = 2,
    Replace = 3,
    IncrSat = 4,
    DecrSat = 5,
    Invert = 6,
    Incr = 7,
    Decr = 8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlendDesc {
    pub enable: bool,
    pub src: BlendFactor,
    pub dst: BlendFactor,
    pub op: BlendOp,
    pub src_a: BlendFactor,
    pub dst_a: BlendFactor,
    pub op_a: BlendOp,
    /// Bits R, G, B, A (1, 2, 4, 8).
    pub mask: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StencilFace {
    pub fail: StencilOp,
    pub depth_fail: StencilOp,
    pub pass: StencilOp,
    pub func: Compare,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DepthDesc {
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_func: Compare,
    pub stencil: bool,
    pub read_mask: u8,
    pub write_mask: u8,
    pub front: StencilFace,
    pub back: StencilFace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cull {
    None,
    Front,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterDesc {
    pub cull: Cull,
    /// El frente en Direct3D es antihorario.
    pub front_ccw: bool,
    pub depth_bias: i32,
    pub slope_bias: f32,
    pub scissor: bool,
    pub multisample: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Address {
    Wrap,
    Mirror,
    Clamp,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplerDesc {
    pub min_linear: bool,
    pub mag_linear: bool,
    /// `None`: sin mipmaps (solo el nivel base).
    pub mip_linear: Option<bool>,
    pub address: [Address; 3],
    pub anisotropy: u32,
    pub min_lod: f32,
    pub max_lod: f32,
    pub compare: Option<Compare>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    Points,
    Lines,
    LineStrip,
    Triangles,
    TriangleStrip,
}

/// Llamada de dibujo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Draw { count: u32, first: u32, instances: u32 },
    Indexed { count: u32, first: u32, instances: u32 },
}

/// Indices: buffer, 32 bits o 16, desplazamiento en bytes.
pub struct IndexBinding<'a> {
    pub buffer: &'a Buffer,
    pub wide: bool,
    pub offset: u32,
}

/// Todo lo que fija una llamada de dibujo. Lo que no se da queda desligado.
pub struct Draw<'a> {
    pub rtvs: &'a [Option<&'a Rtv>],
    pub dsv: Option<&'a Dsv>,
    /// x, y, ancho, alto, profundidad minima y maxima.
    pub viewport: [f32; 6],
    /// x, y, ancho, alto.
    pub scissor: [i32; 4],
    pub blend: &'a BlendState,
    pub blend_factor: [f32; 4],
    pub depth: &'a DepthState,
    pub stencil_ref: u32,
    pub raster: &'a RasterState,
    pub vs: &'a VertexShader,
    pub ps: &'a PixelShader,
    pub layout: Option<&'a InputLayout>,
    /// Buffers de constantes del sombreador de vertices y del de pixeles (`b0` en adelante).
    pub cbuffers: &'a [Option<&'a Buffer>],
    pub ps_cbuffers: &'a [Option<&'a Buffer>],
    pub vs_textures: &'a [(Option<&'a Srv>, Option<&'a Sampler>)],
    pub ps_textures: &'a [(Option<&'a Srv>, Option<&'a Sampler>)],
    /// (buffer, paso, desplazamiento).
    pub vertex_buffers: &'a [Option<(&'a Buffer, u32, u32)>],
    /// Salida de flujo: sombreador y buffers (desde el byte 0).
    pub stream_out: Option<(&'a StreamOutShader, &'a [&'a Buffer])>,
    pub index: Option<IndexBinding<'a>>,
    pub topology: Topology,
    pub call: Call,
}
