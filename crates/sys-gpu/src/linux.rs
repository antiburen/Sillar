//! En Linux todavia no hay GPU. Ningun dispositivo se crea, y por eso nada de lo que sale de uno
//! puede tener un valor.

use crate::{AdapterInfo, DemuxerGpu, Driver, HwCodec, Quad, ShaderStage, VideoDecoderGpu, VideoFrameGpu, gl};
use sillar_sys::ipc::SharedMemory;
use sillar_sys::media::{Demuxer, VideoDecoder, VideoFrame};
use sillar_sys::window::Window;
use std::cell::Cell;
use std::io;
use std::marker::PhantomData;

/// Sin valores: lo que lo contiene no existe.
#[derive(Clone)]
pub(crate) enum Never {}

/// Con `Drop`, como lo que sustituye: soltar a mano uno de estos tipos vale en todos los sistemas.
impl Drop for Never {
    fn drop(&mut self) {
        match *self {}
    }
}

pub(crate) fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "sin GPU en Linux")
}

/// Dispositivo de composicion. No se crea ninguno.
pub struct Device {
    pub(crate) never: Never,
    _not_sync: PhantomData<Cell<()>>,
}

/// Textura 2D BGRA de 8 bits.
pub struct Texture {
    never: Never,
}

impl Texture {
    pub fn width(&self) -> u32 {
        match self.never {}
    }

    pub fn height(&self) -> u32 {
        match self.never {}
    }
}

/// Textura creada para compartirse.
pub struct SharedTexture {
    pub texture: Texture,
}

pub fn compile(_source: &str, _entry: &str, _stage: ShaderStage) -> Result<Vec<u8>, String> {
    Err(missing().to_string())
}

impl Device {
    pub fn new(driver: Driver) -> io::Result<Device> {
        Device::create(driver, false)
    }

    pub fn create(_driver: Driver, _video: bool) -> io::Result<Device> {
        Err(missing())
    }

    pub fn feature_level(&self) -> u32 {
        match self.never {}
    }

    pub fn removed_reason(&self) -> Option<io::Error> {
        match self.never {}
    }

    pub fn adapter(&self) -> io::Result<AdapterInfo> {
        match self.never {}
    }

    pub fn create_texture(&self, _width: u32, _height: u32) -> io::Result<Texture> {
        match self.never {}
    }

    pub fn create_shared_texture(&self, _width: u32, _height: u32) -> io::Result<SharedTexture> {
        match self.never {}
    }

    pub fn upload(&self, _tex: &Texture, _pixels: &[u8], _stride: usize) -> io::Result<()> {
        match self.never {}
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upload_rect_shared(
        &self,
        _tex: &Texture,
        _shm: &SharedMemory,
        _offset: usize,
        _stride: usize,
        _x: u32,
        _y: u32,
        _w: u32,
        _h: u32,
    ) -> io::Result<()> {
        match self.never {}
    }

    pub fn copy(&self, _dst: &Texture, _src: &Texture) -> io::Result<()> {
        match self.never {}
    }

    pub fn clear(&self, _tex: &Texture, _rgba: [f32; 4]) -> io::Result<()> {
        match self.never {}
    }

    pub fn flush(&self) {
        match self.never {}
    }

    pub fn read_back(&self, _tex: &Texture) -> io::Result<Vec<u8>> {
        match self.never {}
    }

    pub fn program(&self, _vertex: &[u8], _pixel: &[u8]) -> io::Result<Program> {
        match self.never {}
    }

    pub fn draw(&self, _program: &Program, _src: &Texture, _dst: &Texture) -> io::Result<()> {
        match self.never {}
    }

    pub fn create_video_texture(&self, _width: u32, _height: u32) -> io::Result<VideoTexture> {
        match self.never {}
    }

    pub fn create_video_texture_as(&self, _width: u32, _height: u32, _ten_bit: bool) -> io::Result<VideoTexture> {
        match self.never {}
    }

    pub fn supports_hw_codec(&self, _codec: HwCodec) -> bool {
        match self.never {}
    }

    pub fn hw_codec_max(&self, _codec: HwCodec) -> Option<(u32, u32)> {
        match self.never {}
    }
}

/// Programa de copia escalada.
pub struct Program(Never);

impl Program {
    pub fn blit(device: &Device) -> io::Result<Program> {
        match device.never {}
    }
}

pub struct VideoTexture {
    never: Never,
}

impl VideoTexture {
    pub fn width(&self) -> u32 {
        match self.never {}
    }

    pub fn height(&self) -> u32 {
        match self.never {}
    }

    pub fn ten_bit(&self) -> bool {
        match self.never {}
    }
}

pub struct Compositor {
    never: Never,
}

impl Compositor {
    pub fn new(dev: &Device) -> io::Result<Compositor> {
        match dev.never {}
    }

    pub fn draw(&self, _dev: &Device, _target: &Texture, _clear: Option<[f32; 4]>, _quads: &[Quad<'_>]) -> io::Result<()> {
        match self.never {}
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_video(
        &self,
        _dev: &Device,
        _target: &gl::Rtv,
        _width: u32,
        _height: u32,
        _tex: &VideoTexture,
        _uv: [f32; 4],
        _m: [[f32; 4]; 3],
        _flip: bool,
    ) -> io::Result<()> {
        match self.never {}
    }
}

pub fn gl_layer_usable(dev: &Device, _t: &gl::Texture) -> bool {
    match dev.never {}
}

pub struct Presenter {
    never: Never,
}

impl Presenter {
    pub fn new(device: &Device, _window: &Window, _width: u32, _height: u32) -> io::Result<Presenter> {
        match device.never {}
    }

    pub fn size(&self) -> (u32, u32) {
        match self.never {}
    }

    pub fn back_buffer(&self) -> io::Result<Texture> {
        match self.never {}
    }

    pub fn present(&self, _vsync: bool) -> io::Result<()> {
        match self.never {}
    }

    pub fn presented(&self) -> io::Result<Texture> {
        match self.never {}
    }
}

pub fn composition_device(device: &Device) -> io::Result<()> {
    match device.never {}
}

pub struct SurfaceProducer {
    never: Never,
}

impl SurfaceProducer {
    pub fn new(device: &Device, _width: u32, _height: u32) -> io::Result<SurfaceProducer> {
        match device.never {}
    }

    /// El numero con el que el otro proceso pide la superficie (ver [`surface_view`]).
    pub fn handle_value(&self) -> u64 {
        match self.never {}
    }

    pub fn back_buffer(&self) -> io::Result<Texture> {
        match self.never {}
    }

    pub fn present(&self, _vsync: bool) -> io::Result<()> {
        match self.never {}
    }

    pub fn presented(&self) -> io::Result<Texture> {
        match self.never {}
    }

    pub fn resize(&self, _width: u32, _height: u32) -> io::Result<()> {
        match self.never {}
    }
}

pub struct SurfaceView(Never);

pub fn surface_view<T>(_window: &Window, _owner: &T, _value: u64) -> io::Result<SurfaceView> {
    Err(missing())
}

/// No hay cargador de bibliotecas que vigilar.
pub fn refuse_library_load(_importer: &str, _library: &str) -> io::Result<()> {
    Err(missing())
}

pub struct HwDecoder {
    never: Never,
}

impl HwDecoder {
    pub fn new(dev: &Device, _codec: HwCodec, _width: u32, _height: u32, _surfaces: u32) -> io::Result<HwDecoder> {
        match dev.never {}
    }

    pub fn ten_bit(&self) -> bool {
        match self.never {}
    }

    pub fn decode(&self, _slot: u32, _buffers: &[(u32, &[u8])]) -> io::Result<()> {
        match self.never {}
    }

    pub fn read_surface(&self, _dev: &Device, _slot: u32) -> io::Result<(Vec<u8>, u32, u32)> {
        match self.never {}
    }

    pub fn copy_to(&self, _dev: &Device, _slot: u32, _dst: &VideoTexture) -> io::Result<()> {
        match self.never {}
    }
}

impl DemuxerGpu for Demuxer {
    fn video_decoder_gpu(&self, _index: u32, device: &Device) -> io::Result<VideoDecoder> {
        match device.never {}
    }
}

impl VideoDecoderGpu for VideoDecoder {
    fn h264_gpu(_width: u32, _height: u32, _sequence_header: &[u8], device: &Device, _low_latency: bool) -> io::Result<VideoDecoder> {
        match device.never {}
    }
}

impl VideoFrameGpu for VideoFrame {
    fn copy_to_gpu(&self, device: &Device, _dst: &VideoTexture) -> io::Result<()> {
        match device.never {}
    }

    fn read_back_gpu(&self, device: &Device) -> io::Result<(Vec<u8>, u32, u32)> {
        match device.never {}
    }
}

pub fn library_steps() -> Vec<(&'static str, String)> {
    vec![("GPU", missing().to_string())]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_says_there_is_no_gpu() {
        for driver in [Driver::Hardware, Driver::Warp] {
            assert_eq!(Device::create(driver, false).err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
            assert_eq!(gl::Device::new(driver).err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
        }
        assert!(compile("", "main", ShaderStage::Vertex).is_err());
        assert!(gl::compile("", "main", gl::Stage::Pixel).is_err());
    }
}
