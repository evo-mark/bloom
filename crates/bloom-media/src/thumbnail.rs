//! Single-frame decoding for seek-bar thumbnails.

use std::io::Cursor;

use ffmpeg::codec::{self, threading};
use ffmpeg::format::Pixel;
use ffmpeg::format::context::StreamIo;
use ffmpeg::software::scaling;
use ffmpeg::{Dictionary, Discard};
use ffmpeg_next as ffmpeg;

use crate::VideoFrame;
use crate::decode::to_90k;
use crate::hdr::{CpuToneMap, ToneMapper, content_peak, hdr_transfer, rgb48_scaler};
use crate::video::use_bt709;

/// Decode the first key frame in `ts` (BDAV transport stream bytes, e.g.
/// read from a seek point) and scale it to `width` pixels wide, keeping
/// the display aspect ratio. `None` if `ts` holds no decodable video frame.
pub fn thumbnail(ts: Vec<u8>, width: u32) -> Option<VideoFrame> {
    match decode(ts, width) {
        Ok(frame) => frame,
        Err(e) => {
            tracing::debug!(error = %e, "thumbnail decode failed");
            None
        }
    }
}

fn decode(ts: Vec<u8>, width: u32) -> Result<Option<VideoFrame>, ffmpeg::Error> {
    let io = StreamIo::from_read_with_capacity(Cursor::new(ts), 6144 * 16)?;
    let mut opts = Dictionary::new();
    opts.set("probesize", "1000000");
    opts.set("analyzeduration", "0");
    let mut input = ffmpeg::format::input_from_stream(io, Some("bluray.m2ts"), Some(opts))?;

    let Some(stream) = crate::decode::primary_video(&input) else {
        return Ok(None);
    };
    let index = stream.index();
    let time_base = stream.time_base();
    let mut ctx = codec::Context::from_parameters(stream.parameters())?;
    // One frame, as soon as possible: no frame threading (it adds a frame
    // of delay per thread), and only key frames (they decode on their own).
    ctx.set_threading(threading::Config {
        kind: threading::Type::Slice,
        count: 0,
    });
    let mut decoder = ctx.decoder();
    decoder.skip_frame(Discard::NonKey);
    let mut decoder = decoder.video()?;

    let mut frame = ffmpeg::frame::Video::empty();
    for (s, packet) in input.packets() {
        if s.index() != index {
            continue;
        }
        if decoder.send_packet(&packet).is_err() {
            continue;
        }
        if decoder.receive_frame(&mut frame).is_ok() {
            return scale(&frame, time_base, width).map(Some);
        }
    }
    decoder.send_eof()?;
    if decoder.receive_frame(&mut frame).is_ok() {
        return scale(&frame, time_base, width).map(Some);
    }
    Ok(None)
}

fn scale(
    src: &ffmpeg::frame::Video,
    time_base: ffmpeg::Rational,
    width: u32,
) -> Result<VideoFrame, ffmpeg::Error> {
    let (w, h) = (src.width(), src.height());
    // Display aspect: frame size times sample aspect (SD discs aren't square).
    let sar = src.aspect_ratio();
    let sar = if sar.numerator() > 0 && sar.denominator() > 0 {
        f64::from(sar.numerator()) / f64::from(sar.denominator())
    } else {
        1.0
    };
    let aspect = f64::from(w) * sar / f64::from(h.max(1));
    let out_w = width.max(2) & !1;
    let out_h = ((f64::from(out_w) / aspect).round() as u32).max(2) & !1;

    let pts = src.timestamp().or(src.pts()).unwrap_or(0);
    let mut out = ffmpeg::frame::Video::empty();
    if let Some(transfer) = hdr_transfer(src) {
        // HDR: scale first, then tone map the small picture on the CPU.
        let mut ctx = rgb48_scaler(src.format(), (w, h), (out_w, out_h), scaling::Flags::AREA)?;
        ctx.run(src, &mut out)?;
        let tables = CpuToneMap::for_stream(None, transfer, content_peak(src), ToneMapper::Auto);
        return Ok(VideoFrame {
            width: out_w,
            height: out_h,
            aspect: out_w as f32 / out_h as f32,
            pts: to_90k(pts, time_base),
            bgra: tables.frame(&out),
        });
    }
    let mut ctx = scaling::Context::get(
        src.format(),
        w,
        h,
        Pixel::BGRA,
        out_w,
        out_h,
        scaling::Flags::AREA,
    )?;
    use_bt709(&mut ctx);
    ctx.run(src, &mut out)?;

    let stride = out.stride(0);
    let data = out.data(0);
    let row = out_w as usize * 4;
    let mut bgra = Vec::with_capacity(row * out_h as usize);
    for y in 0..out_h as usize {
        bgra.extend_from_slice(&data[y * stride..y * stride + row]);
    }
    Ok(VideoFrame {
        width: out_w,
        height: out_h,
        aspect: out_w as f32 / out_h as f32,
        pts: to_90k(pts, time_base),
        bgra,
    })
}
