//! Video de Media Foundation en la GPU: decodificar (DXVA) sobre un [`Device`] y usar los fotogramas que quedan en sus
//! texturas. Los decodificadores son de `sillar-sys`; a ellos solo les llega el dispositivo como objeto COM.

use crate::{DemuxerGpu, Device, VideoDecoderGpu, VideoFrameGpu, VideoTexture};
use sillar_sys::media::{Demuxer, VideoDecoder, VideoFrame};
use std::io;

impl DemuxerGpu for Demuxer {
    fn video_decoder_gpu(&self, index: u32, device: &Device) -> io::Result<VideoDecoder> {
        self.video_decoder_dxva(index, device.raw())
    }
}

impl VideoDecoderGpu for VideoDecoder {
    fn h264_gpu(width: u32, height: u32, sequence_header: &[u8], device: &Device, low_latency: bool) -> io::Result<VideoDecoder> {
        VideoDecoder::h264_dxva(width, height, sequence_header, device.raw(), low_latency)
    }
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
