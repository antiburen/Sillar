//! Video de Media Foundation en la GPU: decodificar (DXVA) sobre un [`Device`] y usar los fotogramas que quedan en sus
//! texturas. Los decodificadores son de `sillar-sys`; a ellos solo les llega el dispositivo como objeto COM.

use crate::{Device, VideoTexture};
use sillar_sys::media::{Demuxer, VideoDecoder, VideoFrame};
use std::io;

pub trait DemuxerGpu {
    /// Decodificador de video en la GPU de `device` (DXVA). Los fotogramas quedan en texturas
    /// NV12 de ese dispositivo; `with_data` los copia a memoria (lento: solo para comprobar).
    fn video_decoder_gpu(&self, index: u32, device: &Device) -> io::Result<VideoDecoder>;
}

impl DemuxerGpu for Demuxer {
    fn video_decoder_gpu(&self, index: u32, device: &Device) -> io::Result<VideoDecoder> {
        self.video_decoder_dxva(index, device.raw())
    }
}

pub trait VideoDecoderGpu: Sized {
    /// Como [`VideoDecoder::h264`], decodificando en la GPU de `device` (DXVA).
    fn h264_gpu(width: u32, height: u32, sequence_header: &[u8], device: &Device, low_latency: bool) -> io::Result<Self>;
}

impl VideoDecoderGpu for VideoDecoder {
    fn h264_gpu(width: u32, height: u32, sequence_header: &[u8], device: &Device, low_latency: bool) -> io::Result<VideoDecoder> {
        VideoDecoder::h264_dxva(width, height, sequence_header, device.raw(), low_latency)
    }
}

pub trait VideoFrameGpu {
    /// Copia un fotograma que esta en la GPU a una textura propia del mismo dispositivo, sin
    /// pasar por la CPU, y deja libre la superficie del decodificador al soltar el fotograma.
    fn copy_to_gpu(&self, device: &Device, dst: &VideoTexture) -> io::Result<()>;

    /// Copia a memoria un fotograma que esta en la GPU (NV12, `width` bytes por fila, con el
    /// tamano de la textura). `device` es el del decodificador. Lento: para comprobar.
    fn read_back_gpu(&self, device: &Device) -> io::Result<(Vec<u8>, u32, u32)>;
}

impl VideoFrameGpu for VideoFrame {
    fn copy_to_gpu(&self, device: &Device, dst: &VideoTexture) -> io::Result<()> {
        let (tex, sub) = self.gpu_texture()?;
        device.copy_nv12(dst, &tex, sub)
    }

    fn read_back_gpu(&self, device: &Device) -> io::Result<(Vec<u8>, u32, u32)> {
        let (tex, sub) = self.gpu_texture()?;
        device.read_back_nv12(&tex, sub)
    }
}
