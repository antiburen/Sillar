//! En Linux todavia no hay GPU: sin dispositivo no existe ningun recurso.

use super::{BlendDesc, BufferKind, DepthDesc, Draw, InputElement, RasterDesc, SamplerDesc, SoEntry, Stage, TextureDesc};
use crate::Driver;
use crate::linux::{Never, missing};
use std::cell::Cell;
use std::io;
use std::marker::PhantomData;

pub fn compile(_source: &str, _entry: &str, _stage: Stage) -> Result<Vec<u8>, String> {
    Err(missing().to_string())
}

pub struct Buffer {
    never: Never,
}

impl Buffer {
    pub fn size(&self) -> u32 {
        match self.never {}
    }
}

pub struct Texture {
    never: Never,
}

impl Texture {
    pub fn desc(&self) -> &TextureDesc {
        match self.never {}
    }
}

/// Vista para muestrear.
pub struct Srv(Never);
/// Vista de destino de color.
#[derive(Clone)]
pub struct Rtv(Never);
/// Vista de profundidad y plantilla.
#[derive(Clone)]
pub struct Dsv(Never);
pub struct VertexShader(Never);
pub struct PixelShader(Never);
pub struct StreamOutShader(Never);
pub struct InputLayout(Never);
pub struct BlendState(Never);
pub struct DepthState(Never);
pub struct RasterState(Never);
pub struct Sampler(Never);

/// Dispositivo para WebGL. No se crea ninguno.
#[derive(Clone)]
pub struct Device {
    never: Never,
    _not_sync: PhantomData<Cell<()>>,
}

impl Device {
    pub fn new(_driver: Driver) -> io::Result<Device> {
        Err(missing())
    }

    pub fn share(d: &crate::Device) -> io::Result<Device> {
        match d.never {}
    }

    pub fn lost(&self) -> bool {
        match self.never {}
    }

    pub fn buffer(&self, _size: u32, _kind: BufferKind) -> io::Result<Buffer> {
        match self.never {}
    }

    pub fn buffer_with(&self, _data: &[u8], _kind: BufferKind) -> io::Result<Buffer> {
        match self.never {}
    }

    pub fn write_buffer(&self, _b: &Buffer, _offset: u32, _data: &[u8]) -> io::Result<()> {
        match self.never {}
    }

    pub fn copy_buffer(&self, _dst: &Buffer, _src: &Buffer, _offset: u32, _size: u32) -> io::Result<()> {
        match self.never {}
    }

    pub fn texture(&self, _d: TextureDesc) -> io::Result<Texture> {
        match self.never {}
    }

    pub fn write_texture(&self, _t: &Texture, _level: u32, _layer: u32, _rect: [u32; 4], _data: &[u8], _pitch: u32) -> io::Result<()> {
        match self.never {}
    }

    pub fn generate_mips(&self, _t: &Texture, _srv: &Srv) -> io::Result<()> {
        match self.never {}
    }

    #[allow(clippy::too_many_arguments)]
    pub fn copy_region(
        &self,
        _dst: &Texture,
        _dst_level: u32,
        _dst_layer: u32,
        _dx: u32,
        _dy: u32,
        _src: &Texture,
        _src_level: u32,
        _src_layer: u32,
        _rect: [u32; 4],
    ) -> io::Result<()> {
        match self.never {}
    }

    pub fn resolve(&self, _dst: &Texture, _src: &Texture) -> io::Result<()> {
        match self.never {}
    }

    pub fn read_texture(&self, _t: &Texture, _level: u32, _layer: u32, _rect: [u32; 4]) -> io::Result<Vec<u8>> {
        match self.never {}
    }

    pub fn read_buffer(&self, _b: &Buffer, _offset: u32, _size: u32) -> io::Result<Vec<u8>> {
        match self.never {}
    }

    pub fn srv(&self, _t: &Texture) -> io::Result<Srv> {
        match self.never {}
    }

    pub fn rtv(&self, _t: &Texture, _level: u32, _layer: u32) -> io::Result<Rtv> {
        match self.never {}
    }

    pub fn dsv(&self, _t: &Texture, _level: u32, _layer: u32) -> io::Result<Dsv> {
        match self.never {}
    }

    pub fn clear(&self, _v: &Rtv, _rgba: [f32; 4]) {
        match self.never {}
    }

    pub fn clear_depth(&self, _v: &Dsv, _depth: Option<f32>, _stencil: Option<u8>) {
        match self.never {}
    }

    pub fn vertex_shader(&self, _code: &[u8]) -> io::Result<VertexShader> {
        match self.never {}
    }

    pub fn stream_output(&self, _vs: &VertexShader, _entries: &[SoEntry], _strides: &[u32], _rasterize: bool) -> io::Result<StreamOutShader> {
        match self.never {}
    }

    pub fn pixel_shader(&self, _code: &[u8]) -> io::Result<PixelShader> {
        match self.never {}
    }

    pub fn input_layout(&self, _vs: &VertexShader, _elems: &[InputElement]) -> io::Result<InputLayout> {
        match self.never {}
    }

    pub fn blend_state(&self, _rts: &[BlendDesc]) -> io::Result<BlendState> {
        match self.never {}
    }

    pub fn depth_state(&self, _d: &DepthDesc) -> io::Result<DepthState> {
        match self.never {}
    }

    pub fn raster_state(&self, _r: &RasterDesc) -> io::Result<RasterState> {
        match self.never {}
    }

    pub fn sampler(&self, _d: &SamplerDesc) -> io::Result<Sampler> {
        match self.never {}
    }

    pub fn draw(&self, _d: &Draw<'_>) -> io::Result<()> {
        match self.never {}
    }

    pub fn flush(&self) {
        match self.never {}
    }
}
