//! Video decoder thread: packets → frames → BGRA → presenter queue.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender};

use ffmpeg::Rational;
use ffmpeg::codec::decoder;
use ffmpeg::format::Pixel;
use ffmpeg::software::scaling;
use ffmpeg_next as ffmpeg;

use crate::VideoFrame;
use crate::decode::{Msg, to_90k};
use crate::hdr::{
    CpuToneMap, HdrProcessing, PlaceboGraph, ToneMappingControl, Transfer, VulkanDevice,
    content_peak, hdr_transfer, rgb48_scaler,
};
use crate::input::Generation;

pub(crate) type FrameTx = SyncSender<(u64, VideoFrame)>;

pub(crate) fn run(
    packets: Receiver<Msg<decoder::Video>>,
    latest: Arc<Generation>,
    frames: FrameTx,
    tone_mapping: Arc<ToneMappingControl>,
) {
    let mut current: Option<(u64, decoder::Video, Rational)> = None;
    let mut converter = Converter::new(tone_mapping);
    let mut decoded = ffmpeg::frame::Video::empty();
    let mut ready = Vec::new();

    while let Ok(msg) = packets.recv() {
        match msg {
            Msg::Start {
                generation,
                decoder,
                time_base,
            } => {
                current = Some((generation, decoder, time_base));
            }
            Msg::Stop => current = None,
            Msg::Packet { generation, packet } => {
                let Some((active, decoder, time_base)) = current.as_mut() else {
                    continue;
                };
                if *active != generation || generation != latest.get() {
                    continue; // stale
                }
                if let Err(e) = decoder.send_packet(&packet) {
                    tracing::trace!(error = %e, "video send_packet");
                    continue;
                }
                while decoder.receive_frame(&mut decoded).is_ok() {
                    let Some(pts) = decoded.timestamp().or(decoded.pts()) else {
                        continue;
                    };
                    let pts = to_90k(pts, *time_base);
                    let rate = decoder.frame_rate().filter(|r| r.numerator() > 0);
                    if let Err(e) =
                        converter.convert(&mut decoded, pts, rate, generation, &mut ready)
                    {
                        tracing::warn!(error = %e, "frame conversion failed");
                        continue;
                    }
                    for frame in ready.drain(..) {
                        if frames.send((generation, frame)).is_err() {
                            return; // presenter gone: shutting down
                        }
                    }
                }
            }
        }
    }
}

/// Decoded frame → BGRA: swscale for SDR video; for HDR, tone mapped on
/// the GPU (libplacebo) or the CPU. Rebuilt when the input format or the
/// HDR settings change.
struct Converter {
    tone_mapping: Arc<ToneMappingControl>,
    key: Option<ConvertKey>,
    path: Option<ConvertPath>,
    /// Made on first HDR frame; `Err` once it failed (don't retry).
    vulkan: Option<Result<VulkanDevice, ()>>,
    /// CPU tone-mapping tables, kept while the stream's peak doesn't change.
    cpu_tables: Option<CpuToneMap>,
    /// The content's peak brightness, from the last frame that said.
    peak: Option<f32>,
    out: ffmpeg::frame::Video,
}

#[derive(Clone, Copy, PartialEq)]
struct ConvertKey {
    format: Pixel,
    size: (u32, u32),
    hdr: Option<Transfer>,
    settings_version: u64,
    generation: u64,
}

enum ConvertPath {
    Sdr(scaling::Context),
    Gpu(PlaceboGraph),
    /// `None`: 10-bit 4:2:0, converted directly.
    Cpu(Option<scaling::Context>),
}

impl Converter {
    fn new(tone_mapping: Arc<ToneMappingControl>) -> Self {
        Self {
            tone_mapping,
            key: None,
            path: None,
            vulkan: None,
            cpu_tables: None,
            peak: None,
            out: ffmpeg::frame::Video::empty(),
        }
    }

    /// Convert `src` (decoded in `generation`), adding finished frames to
    /// `frames`: usually one, but the GPU path may hold one back.
    fn convert(
        &mut self,
        src: &mut ffmpeg::frame::Video,
        pts: i64,
        rate: Option<Rational>,
        generation: u64,
        frames: &mut Vec<VideoFrame>,
    ) -> Result<(), ffmpeg::Error> {
        let hdr = hdr_transfer(src);
        if hdr.is_some()
            && let Some(peak) = content_peak(src)
        {
            self.peak = Some(peak);
        }
        let key = ConvertKey {
            format: src.format(),
            size: (src.width(), src.height()),
            hdr,
            settings_version: self.tone_mapping.version(),
            // A new segment (seek): the GPU path's queued frames are stale.
            generation,
        };
        if self.key != Some(key) {
            self.path = Some(self.open(key, rate)?);
            self.key = Some(key);
        }
        let path = self.path.as_mut().expect("path opened above");
        match path {
            ConvertPath::Sdr(scaler) => {
                scaler.run(src, &mut self.out)?;
                frames.push(packed(&self.out, pts));
            }
            ConvertPath::Cpu(scaler) => {
                let settings = self.tone_mapping.get();
                let tables = CpuToneMap::for_stream(
                    self.cpu_tables.take(),
                    hdr.unwrap_or(Transfer::Pq),
                    self.peak,
                    settings.mapper,
                );
                let bgra = match scaler {
                    Some(scaler) => {
                        scaler.run(src, &mut self.out)?;
                        tables.frame(&self.out)
                    }
                    None => tables.yuv420p10(src),
                };
                frames.push(VideoFrame {
                    width: src.width(),
                    height: src.height(),
                    pts,
                    bgra,
                });
                self.cpu_tables = Some(tables);
            }
            ConvertPath::Gpu(graph) => {
                let mut out = Vec::new();
                if let Err(e) = graph.run(src, pts, &mut out) {
                    // A GPU fault mid-stream: carry on, on the CPU.
                    tracing::warn!(error = %e, "GPU tone mapping failed; using the CPU");
                    self.vulkan = Some(Err(()));
                    self.key = None;
                    return self.convert(src, pts, rate, generation, frames);
                }
                frames.extend(out.iter().map(|(pts, f)| packed(f, *pts)));
            }
        }
        Ok(())
    }

    fn open(
        &mut self,
        key: ConvertKey,
        rate: Option<Rational>,
    ) -> Result<ConvertPath, ffmpeg::Error> {
        let (w, h) = key.size;
        let Some(transfer) = key.hdr else {
            let mut ctx = scaling::Context::get(
                key.format,
                w,
                h,
                Pixel::BGRA,
                w,
                h,
                scaling::Flags::BILINEAR,
            )?;
            use_bt709(&mut ctx);
            return Ok(ConvertPath::Sdr(ctx));
        };
        let settings = self.tone_mapping.get();
        if settings.processing == HdrProcessing::Gpu {
            if self.vulkan.is_none() {
                self.vulkan = Some(VulkanDevice::new().ok_or(()));
            }
            if let Some(Ok(device)) = &self.vulkan {
                match PlaceboGraph::new(key.format, key.size, rate, &settings, device) {
                    Ok(graph) => {
                        tracing::info!(?transfer, ?settings, "HDR tone mapping on the GPU");
                        return Ok(ConvertPath::Gpu(graph));
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "libplacebo unavailable; tone mapping on the CPU");
                        self.vulkan = Some(Err(()));
                    }
                }
            }
        }
        tracing::info!(?transfer, peak = ?self.peak, "HDR tone mapping on the CPU");
        if key.format == Pixel::YUV420P10LE && w % 2 == 0 {
            return Ok(ConvertPath::Cpu(None));
        }
        Ok(ConvertPath::Cpu(Some(rgb48_scaler(
            key.format,
            (w, h),
            (w, h),
            scaling::Flags::BILINEAR,
        )?)))
    }
}

/// A BGRA frame's pixels, without row padding.
fn packed(frame: &ffmpeg::frame::Video, pts: i64) -> VideoFrame {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    let stride = frame.stride(0);
    let data = frame.data(0);
    let mut bgra = Vec::with_capacity(w * h * 4);
    for row in 0..h {
        bgra.extend_from_slice(&data[row * stride..row * stride + w * 4]);
    }
    VideoFrame {
        width: w as u32,
        height: h as u32,
        pts,
        bgra,
    }
}

/// Blu-ray HD video is BT.709 limited range; swscale defaults to BT.601.
pub(crate) fn use_bt709(ctx: &mut scaling::Context) {
    use ffmpeg::ffi;
    // SAFETY: valid SwsContext owned by `ctx`; coefficient tables are static.
    unsafe {
        let coeffs = ffi::sws_getCoefficients(ffi::SWS_CS_ITU709);
        ffi::sws_setColorspaceDetails(ctx.as_mut_ptr(), coeffs, 0, coeffs, 1, 0, 1 << 16, 1 << 16);
    }
}
