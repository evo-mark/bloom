//! Video decoder thread: packets → frames → BGRA → presenter queue.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender};

use ffmpeg::Rational;
use ffmpeg::codec::decoder;
use ffmpeg::format::Pixel;
use ffmpeg::software::scaling;
use ffmpeg_next as ffmpeg;

use crate::VideoFrame;
use crate::control::VideoControl;
use crate::decode::{Msg, to_90k};
use crate::deint::Deinterlacer;
use crate::frame::display_aspect;
use crate::hdr::{
    CpuToneMap, HdrProcessing, PlaceboGraph, ToneMapper, Transfer, content_peak, hdr_transfer,
    rgb48_scaler,
};
use crate::hw;
use crate::input::Generation;

pub(crate) type FrameTx = SyncSender<(u64, VideoFrame)>;

pub(crate) fn run(
    packets: Receiver<Msg<decoder::Video>>,
    latest: Arc<Generation>,
    frames: FrameTx,
    control: Arc<VideoControl>,
) {
    let mut current: Option<(u64, decoder::Video, Rational)> = None;
    // Frames before this (90 kHz) are discarded: see `Msg::Start`.
    let mut from = crate::decode::NO_SKIP;
    let mut converter = Converter::new(control);
    let mut decoded = ffmpeg::frame::Video::empty();
    let mut ready = Vec::new();
    // Whether the current decoder's frames have been looked at (to log
    // where decoding happens, once per decoder).
    let mut reported = false;
    let mut deint = Deint::default();
    let mut fields = Vec::new();
    // The shape of the stream's frames (see [`display_aspect`]).
    let mut aspect = 16.0 / 9.0;

    while let Ok(msg) = packets.recv() {
        let (generation, packet) = match msg {
            Msg::Start {
                generation,
                decoder,
                time_base,
                from: skip,
            } => {
                from = skip;
                current = Some((generation, decoder, time_base));
                reported = false;
                deint = Deint::default();
                continue;
            }
            Msg::Stop => {
                current = None;
                deint = Deint::default();
                continue;
            }
            Msg::Packet { generation, packet } => (generation, Some(packet)),
            // The segment ended (e.g. a menu clip ran into a still): the
            // decoder gives up the frames it's still holding.
            Msg::End { generation } => (generation, None),
        };
        let Some((active, decoder, time_base)) = current.as_mut() else {
            continue;
        };
        if *active != generation || generation != latest.get() {
            continue; // stale
        }
        let sent = match &packet {
            Some(packet) => decoder.send_packet(packet),
            None => decoder.send_eof(),
        };
        if let Err(e) = sent {
            tracing::trace!(error = %e, "video send_packet");
            continue;
        }
        while decoder.receive_frame(&mut decoded).is_ok() {
            let Some(pts) = decoded.timestamp().or(decoded.pts()) else {
                continue;
            };
            let pts = to_90k(pts, *time_base);
            if pts < from {
                continue; // before where a seek was asked to go
            }
            let rate = decoder.frame_rate().filter(|r| r.numerator() > 0);
            let on_gpu = hw::is_hw_frame(&decoded);
            if !reported {
                reported = true;
                tracing::info!(
                    codec = ?decoder.id(),
                    gpu = on_gpu,
                    "video decoding on the {}",
                    if on_gpu { "GPU (VA-API)" } else { "CPU" }
                );
            }
            aspect = display_aspect(&decoded);
            let result = if deint.wants(&decoded, generation) {
                deint.run(&mut decoded, pts, &mut fields).and_then(|()| {
                    fields.drain(..).try_for_each(|(pts, mut field)| {
                        converter.convert(&mut field, pts, rate, generation, &mut ready)
                    })
                })
            } else {
                converter.convert(&mut decoded, pts, rate, generation, &mut ready)
            };
            if let Err(e) = result {
                fields.clear();
                tracing::warn!(error = %e, "frame conversion failed");
                continue;
            }
            for mut frame in ready.drain(..) {
                frame.aspect = aspect;
                if frames.send((generation, frame)).is_err() {
                    return; // presenter gone: shutting down
                }
            }
        }
        if packet.is_none() {
            // The segment's end: the deinterlacer's last frames too.
            let rate = decoder.frame_rate().filter(|r| r.numerator() > 0);
            if deint.flush(&mut fields).is_ok() {
                for (pts, mut field) in fields.drain(..) {
                    if converter
                        .convert(&mut field, pts, rate, generation, &mut ready)
                        .is_err()
                    {
                        break;
                    }
                }
            }
            fields.clear();
            for mut frame in ready.drain(..) {
                frame.aspect = aspect;
                if frames.send((generation, frame)).is_err() {
                    return;
                }
            }
        }
    }
}

/// Deinterlacing for the current stream: off until a frame says it's
/// interlaced (see [`crate::deint`]).
struct Deint {
    filter: Option<Deinterlacer>,
    /// The generation it's deinterlacing.
    generation: u64,
    /// bwdif couldn't be set up: show frames as they are.
    failed: bool,
    /// GPU frames copied to memory for it.
    downloaded: ffmpeg::frame::Video,
}

impl Default for Deint {
    fn default() -> Self {
        Self {
            filter: None,
            generation: 0,
            failed: false,
            downloaded: ffmpeg::frame::Video::empty(),
        }
    }
}

impl Deint {
    /// `frame` (decoded in `generation`) goes through the deinterlacer.
    fn wants(&mut self, frame: &ffmpeg::frame::Video, generation: u64) -> bool {
        if self.filter.is_some() && self.generation != generation {
            self.filter = None; // a seek: what it holds is stale
        }
        if self.failed {
            return false;
        }
        // HDR (UHD) is never interlaced: those frames stay on their path.
        self.filter.is_some()
            || (frame.is_interlaced() && hdr_transfer(frame).is_none()) && {
                self.generation = generation;
                true
            }
    }

    fn run(
        &mut self,
        src: &mut ffmpeg::frame::Video,
        pts: i64,
        out: &mut Vec<(i64, ffmpeg::frame::Video)>,
    ) -> Result<(), ffmpeg::Error> {
        let frame = if hw::is_hw_frame(src) {
            hw::download(src, &mut self.downloaded)?;
            &mut self.downloaded
        } else {
            src
        };
        if !self.filter.as_ref().is_some_and(|f| f.fits(frame)) {
            if let Some(mut old) = self.filter.take() {
                let _ = old.flush(out);
            }
            match Deinterlacer::new(frame) {
                Ok(filter) => self.filter = Some(filter),
                Err(e) => {
                    tracing::warn!(error = %e, "can't deinterlace; showing frames as they are");
                    self.failed = true;
                    out.push((pts, frame.clone()));
                    return Ok(());
                }
            }
        }
        self.filter
            .as_mut()
            .expect("made above")
            .run(frame, pts, out)
    }

    fn flush(&mut self, out: &mut Vec<(i64, ffmpeg::frame::Video)>) -> Result<(), ffmpeg::Error> {
        match self.filter.take() {
            Some(mut filter) => filter.flush(out),
            None => Ok(()),
        }
    }
}

/// The size to show a `size` frame at within `target` (device pixels):
/// scaled down to fit, keeping its shape, unless that would save little.
fn fit(size: (u32, u32), target: Option<(u32, u32)>) -> (u32, u32) {
    let Some((tw, th)) = target else { return size };
    let (w, h) = size;
    let scale = (f64::from(tw) / f64::from(w)).min(f64::from(th) / f64::from(h));
    if scale >= 0.9 {
        return size;
    }
    let even = |v: f64| ((v.round() as u32) & !1).max(2);
    (even(f64::from(w) * scale), even(f64::from(h) * scale))
}

/// Decoded frame → BGRA at the size it's shown: swscale for SDR video;
/// for HDR, tone mapped on the GPU (libplacebo) or the CPU. Rebuilt when
/// the input format, the HDR settings or the output size change.
struct Converter {
    control: Arc<VideoControl>,
    key: Option<ConvertKey>,
    path: Option<ConvertPath>,
    /// libplacebo failed: tone map on the CPU from now on.
    gpu_failed: bool,
    /// libplacebo couldn't read GPU frames in place: download them first.
    direct_failed: bool,
    /// GPU frames copied to memory, for the paths that need them there.
    downloaded: ffmpeg::frame::Video,
    /// CPU tone-mapping tables, kept while the stream's peak doesn't change.
    cpu_tables: Option<CpuToneMap>,
    /// The content's peak brightness, from the last frame that said.
    peak: Option<f32>,
    /// Logged that frames carry Dolby Vision metadata.
    dovi_seen: bool,
    out: ffmpeg::frame::Video,
}

#[derive(Clone, Copy, PartialEq)]
struct ConvertKey {
    format: Pixel,
    size: (u32, u32),
    /// The size frames are produced at.
    out: (u32, u32),
    hdr: Option<Transfer>,
    settings_version: u64,
    generation: u64,
}

enum ConvertPath {
    Sdr(scaling::Context),
    Gpu(PlaceboGraph),
    /// `None`: 10-bit 4:2:0 at full size, converted directly.
    Cpu(Option<scaling::Context>),
}

impl Converter {
    fn new(control: Arc<VideoControl>) -> Self {
        Self {
            control,
            key: None,
            path: None,
            gpu_failed: false,
            direct_failed: false,
            downloaded: ffmpeg::frame::Video::empty(),
            cpu_tables: None,
            peak: None,
            dovi_seen: false,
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
        if !self.dovi_seen && has_dovi_metadata(src) {
            self.dovi_seen = true;
            tracing::info!("frames carry Dolby Vision metadata");
        }
        let on_gpu = hw::is_hw_frame(src);
        // GPU tone mapping reads GPU frames where they are; every other
        // path needs them in memory.
        if on_gpu && !(hdr_transfer(src).is_some() && self.tone_maps_in_place()) {
            let mut copy = std::mem::replace(&mut self.downloaded, ffmpeg::frame::Video::empty());
            let result = hw::download(src, &mut copy)
                .and_then(|()| self.convert_frame(&mut copy, pts, rate, generation, frames));
            self.downloaded = copy;
            return result;
        }
        let in_place_before = !self.direct_failed;
        match self.convert_frame(src, pts, rate, generation, frames) {
            // libplacebo couldn't take the GPU frames: download this one.
            Err(_) if on_gpu && in_place_before && self.direct_failed => {
                self.key = None;
                self.convert(src, pts, rate, generation, frames)
            }
            result => result,
        }
    }

    /// [`Self::convert`], for a frame in a form the conversion takes.
    fn convert_frame(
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
        let settings_version = self.control.version();
        let size = (src.width(), src.height());
        let key = ConvertKey {
            format: src.format(),
            size,
            out: fit(size, self.control.output_size()),
            hdr,
            settings_version,
            // A new segment (seek): the GPU path's queued frames are stale.
            generation,
        };
        if self.key != Some(key) {
            if key.out == size {
                self.control.forget(); // shown full size: screenshots use it
            }
            self.path = None;
            self.key = None;
            // The scaler fills `out` at the size it was made for, and refuses
            // one already allocated at another ("Output changed"): a new
            // stream or window size needs a fresh one.
            self.out = ffmpeg::frame::Video::empty();
            // SAFETY: valid frame; the pointer is only used while `src` lives.
            let hw_frames = hw::is_hw_frame(src).then(|| unsafe { (*src.as_ptr()).hw_frames_ctx });
            self.path = Some(self.open(key, hw_frames, rate)?);
            self.key = Some(key);
        }
        if key.out != size {
            // Shown smaller: keep the full frame for a screenshot.
            self.control.remember(pts, src, self.peak);
        }
        let path = self.path.as_mut().expect("path opened above");
        match path {
            ConvertPath::Sdr(scaler) => {
                scaler.run(src, &mut self.out)?;
                frames.push(packed(&self.out, pts));
            }
            ConvertPath::Cpu(scaler) => {
                let mapper = self.control.tone_mapping().mapper;
                let tables = CpuToneMap::for_stream(
                    self.cpu_tables.take(),
                    hdr.unwrap_or(Transfer::Pq),
                    self.peak,
                    mapper,
                );
                let bgra = match scaler {
                    Some(scaler) => {
                        scaler.run(src, &mut self.out)?;
                        tables.frame(&self.out)
                    }
                    None => tables.yuv420_10bit(src),
                };
                frames.push(VideoFrame {
                    width: key.out.0,
                    height: key.out.1,
                    aspect: key.out.0 as f32 / key.out.1 as f32,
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
                    self.gpu_failed = true;
                    self.key = None;
                    return self.convert(src, pts, rate, generation, frames);
                }
                frames.extend(out.iter().map(|(pts, f)| packed(f, *pts)));
            }
        }
        Ok(())
    }

    /// HDR frames from the GPU decoder go to libplacebo as they are.
    fn tone_maps_in_place(&self) -> bool {
        !self.direct_failed
            && !self.gpu_failed
            && self.control.tone_mapping().processing == HdrProcessing::Gpu
    }

    /// `hw_frames`: the frames context of GPU frames (`None`: in memory).
    fn open(
        &mut self,
        key: ConvertKey,
        hw_frames: Option<*mut ffmpeg::ffi::AVBufferRef>,
        rate: Option<Rational>,
    ) -> Result<ConvertPath, ffmpeg::Error> {
        let (w, h) = key.size;
        let (out_w, out_h) = key.out;
        let Some(transfer) = key.hdr else {
            let flags = if key.out == key.size {
                scaling::Flags::BILINEAR
            } else {
                scaling::Flags::BICUBIC
            };
            let mut ctx =
                scaling::Context::get(key.format, w, h, Pixel::BGRA, out_w, out_h, flags)?;
            use_bt709(&mut ctx);
            return Ok(ConvertPath::Sdr(ctx));
        };
        let settings = self.control.tone_mapping();
        if settings.processing == HdrProcessing::Gpu
            && !self.gpu_failed
            && let Some(device) = self.control.vulkan()
        {
            let in_place = hw_frames.is_some();
            match PlaceboGraph::new(
                key.format, hw_frames, key.size, key.out, rate, &settings, device,
            ) {
                Ok(graph) => {
                    tracing::info!(?transfer, ?settings, out = ?key.out, in_place, "HDR tone mapping on the GPU");
                    return Ok(ConvertPath::Gpu(graph));
                }
                Err(e) if in_place => {
                    // Try again with the frames downloaded first.
                    tracing::info!(error = %e, "libplacebo can't read decoded frames in place");
                    self.direct_failed = true;
                    return Err(e);
                }
                Err(e) => {
                    tracing::warn!(error = %e, "libplacebo unavailable; tone mapping on the CPU");
                    self.gpu_failed = true;
                }
            }
        }
        tracing::info!(?transfer, peak = ?self.peak, out = ?key.out, "HDR tone mapping on the CPU");
        if key.out == key.size && CpuToneMap::converts_directly(key.format, w) {
            return Ok(ConvertPath::Cpu(None));
        }
        let flags = if key.out == key.size {
            scaling::Flags::BILINEAR
        } else {
            scaling::Flags::BICUBIC
        };
        Ok(ConvertPath::Cpu(Some(rgb48_scaler(
            key.format,
            (w, h),
            key.out,
            flags,
        )?)))
    }
}

/// `frame` (PTS `pts`) as BGRA at full size, converted on the CPU: for
/// screenshots while frames are shown scaled down.
pub(crate) fn full_size(
    frame: &ffmpeg::frame::Video,
    pts: i64,
    peak: Option<f32>,
    mapper: ToneMapper,
) -> Result<VideoFrame, ffmpeg::Error> {
    let mut copy = ffmpeg::frame::Video::empty();
    let frame = if hw::is_hw_frame(frame) {
        hw::download(frame, &mut copy)?;
        &copy
    } else {
        frame
    };
    let (w, h) = (frame.width(), frame.height());
    let Some(transfer) = hdr_transfer(frame) else {
        let mut ctx = scaling::Context::get(
            frame.format(),
            w,
            h,
            Pixel::BGRA,
            w,
            h,
            scaling::Flags::BICUBIC,
        )?;
        use_bt709(&mut ctx);
        let mut out = ffmpeg::frame::Video::empty();
        ctx.run(frame, &mut out)?;
        return Ok(packed(&out, pts));
    };
    let tables = CpuToneMap::for_stream(None, transfer, peak, mapper);
    let bgra = if CpuToneMap::converts_directly(frame.format(), w) {
        tables.yuv420_10bit(frame)
    } else {
        let mut ctx = rgb48_scaler(frame.format(), (w, h), (w, h), scaling::Flags::BICUBIC)?;
        let mut out = ffmpeg::frame::Video::empty();
        ctx.run(frame, &mut out)?;
        tables.frame(&out)
    };
    Ok(VideoFrame {
        width: w,
        height: h,
        aspect: crate::frame::display_aspect(frame),
        pts,
        bgra,
    })
}

/// A BGRA frame's pixels, without row padding.
/// Whether the decoder attached Dolby Vision metadata (libplacebo applies
/// it; the CPU path doesn't).
fn has_dovi_metadata(frame: &ffmpeg::frame::Video) -> bool {
    // SAFETY: valid frame; only looks the side data up.
    unsafe {
        !ffmpeg::ffi::av_frame_get_side_data(
            frame.as_ptr(),
            ffmpeg::ffi::AVFrameSideDataType::AV_FRAME_DATA_DOVI_METADATA,
        )
        .is_null()
    }
}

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
        aspect: w as f32 / h as f32,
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

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn fits_to_window() {
        // No limit, or nearly full size: unchanged.
        assert_eq!(fit((3840, 2160), None), (3840, 2160));
        assert_eq!(fit((3840, 2160), Some((3600, 2100))), (3840, 2160));
        // Half size.
        assert_eq!(fit((3840, 2160), Some((1920, 1080))), (1920, 1080));
        // Limited by height; even sizes.
        assert_eq!(fit((3840, 2160), Some((3000, 1000))), (1778, 1000));
        // Never larger.
        assert_eq!(fit((1920, 1080), Some((3840, 2160))), (1920, 1080));
    }
}
