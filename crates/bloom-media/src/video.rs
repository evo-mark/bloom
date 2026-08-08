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
use crate::input::Generation;

pub(crate) type FrameTx = SyncSender<(u64, VideoFrame)>;

pub(crate) fn run(
    packets: Receiver<Msg<decoder::Video>>,
    latest: Arc<Generation>,
    frames: FrameTx,
) {
    let mut current: Option<(u64, decoder::Video, Rational)> = None;
    let mut converter = Converter::default();
    let mut decoded = ffmpeg::frame::Video::empty();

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
                    let frame = match converter.convert(&decoded, to_90k(pts, *time_base)) {
                        Ok(f) => f,
                        Err(e) => {
                            tracing::warn!(error = %e, "frame conversion failed");
                            continue;
                        }
                    };
                    if frames.send((generation, frame)).is_err() {
                        return; // presenter gone: shutting down
                    }
                }
            }
        }
    }
}

/// YUV → BGRA conversion, recreated whenever the input format changes.
#[derive(Default)]
struct Converter {
    scaler: Option<(scaling::Context, (Pixel, u32, u32))>,
    out: Option<ffmpeg::frame::Video>,
}

impl Converter {
    fn convert(
        &mut self,
        src: &ffmpeg::frame::Video,
        pts: i64,
    ) -> Result<VideoFrame, ffmpeg::Error> {
        let key = (src.format(), src.width(), src.height());
        if self.scaler.as_ref().map(|(_, k)| *k) != Some(key) {
            let mut ctx = scaling::Context::get(
                key.0,
                key.1,
                key.2,
                Pixel::BGRA,
                key.1,
                key.2,
                scaling::Flags::BILINEAR,
            )?;
            use_bt709(&mut ctx);
            self.scaler = Some((ctx, key));
            self.out = Some(ffmpeg::frame::Video::empty());
        }
        let (scaler, _) = self.scaler.as_mut().expect("scaler initialised above");
        let out = self.out.as_mut().expect("output frame initialised above");
        scaler.run(src, out)?;

        let (w, h) = (out.width() as usize, out.height() as usize);
        let stride = out.stride(0);
        let data = out.data(0);
        let mut bgra = Vec::with_capacity(w * h * 4);
        for row in 0..h {
            bgra.extend_from_slice(&data[row * stride..row * stride + w * 4]);
        }
        Ok(VideoFrame {
            width: w as u32,
            height: h as u32,
            pts,
            bgra,
        })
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
