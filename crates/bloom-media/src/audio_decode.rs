//! Audio decoder thread: packets → frames → resampled to the device format
//! → audio output queue.

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use ffmpeg::codec::decoder;
use ffmpeg::format::Sample;
use ffmpeg::format::sample::Type as SampleType;
use ffmpeg::software::resampling;
use ffmpeg::{ChannelLayout, Rational};
use ffmpeg_next as ffmpeg;

use crate::audio::{AudioQueue, OutputFormat};
use crate::control::VideoControl;
use crate::decode::{Msg, to_90k};
use crate::input::Generation;
use crate::rate::{self, Rate, Tempo};

/// Decode at most this far ahead of what the device is playing (and, with
/// the sound delayed, that much further: the picture runs ahead of it).
const MAX_BUFFERED: Duration = Duration::from_millis(400);

pub(crate) fn run(
    packets: Receiver<Msg<decoder::Audio>>,
    latest: Arc<Generation>,
    queue: Option<Arc<AudioQueue>>,
    rate: Arc<Rate>,
    control: Arc<VideoControl>,
) {
    let mut current: Option<(u64, decoder::Audio, Rational)> = None;
    // Audio before this (90 kHz) is discarded: see `Msg::Start`.
    let mut from = crate::decode::NO_SKIP;
    let mut resampler = Resampler::default();
    let mut decoded = ffmpeg::frame::Audio::empty();
    let mut tempo = Tempo::default();
    let mut stretched = Vec::new();

    while let Ok(msg) = packets.recv() {
        let Some(queue) = &queue else { continue }; // no device: discard
        match msg {
            Msg::Start {
                generation,
                decoder,
                time_base,
                from: skip,
                ..
            } => {
                from = skip;
                tempo.reset();
                // New stream (segment start or track change): drop audio of
                // the previous one.
                queue.clear(generation);
                current = Some((generation, decoder, time_base));
            }
            Msg::Stop => {
                current = None;
            }
            // Its last few milliseconds of audio aren't worth draining.
            Msg::End { .. } => {}
            // Only video plays backwards.
            Msg::Restart { .. } => {}
            Msg::Packet { generation, packet } => {
                let Some((active, decoder, time_base)) = current.as_mut() else {
                    continue;
                };
                if *active != generation || generation != latest.get() {
                    continue;
                }
                if let Err(e) = decoder.send_packet(&packet) {
                    tracing::trace!(error = %e, "audio send_packet");
                    continue;
                }
                while decoder.receive_frame(&mut decoded).is_ok() {
                    let Some(pts) = decoded.timestamp().or(decoded.pts()) else {
                        continue;
                    };
                    let pts = to_90k(pts, *time_base);
                    if pts < from {
                        continue;
                    }
                    // Faster or slower: stretched first, keeping its pitch.
                    let speed = rate.speed();
                    if rate::is_normal(speed) {
                        tempo.reset();
                        stretched.push((
                            pts,
                            std::mem::replace(&mut decoded, ffmpeg::frame::Audio::empty()),
                        ));
                    } else if let Err(e) = tempo.run(&mut decoded, pts, speed, &mut stretched) {
                        tracing::warn!(error = %e, speed, "audio time-stretch failed");
                        continue;
                    }
                    let speed = if rate::is_normal(speed) { 1.0 } else { speed };
                    for (pts, mut frame) in stretched.drain(..) {
                        let samples = match resampler.run(&mut frame, queue.format()) {
                            Ok(s) => s,
                            Err(e) => {
                                tracing::warn!(error = %e, "audio resample failed");
                                continue;
                            }
                        };
                        // Backpressure against the device, abandoning on flush.
                        let most = MAX_BUFFERED
                            + Duration::from_millis(control.audio_delay_ms().max(0) as u64);
                        while queue.buffered() > most && generation == latest.get() {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        queue.push(generation, pts, samples, speed);
                    }
                }
            }
        }
    }
}

/// Converts decoded frames to interleaved `f32` in the device's channel
/// count and rate. Rebuilt when the source format changes.
#[derive(Default)]
pub(crate) struct Resampler {
    ctx: Option<(
        resampling::Context,
        (Sample, ChannelLayout, u32, OutputFormat),
    )>,
}

impl Resampler {
    pub(crate) fn run(
        &mut self,
        src: &mut ffmpeg::frame::Audio,
        out: OutputFormat,
    ) -> Result<Vec<f32>, ffmpeg::Error> {
        // Channels in no stated order (e.g. a plain WAV's): take them to be
        // in the usual order for their number. swr has to be told that on
        // the frame itself, or it refuses it as not what it was set up for.
        if src.channel_layout().bits() == 0 {
            let channels = i32::from(src.channels()).max(1);
            src.set_channel_layout(ChannelLayout::default(channels));
        }
        let layout = src.channel_layout();
        let key = (src.format(), layout, src.rate(), out);
        let dst_layout = ChannelLayout::default(i32::from(out.channels));
        let dst_format = Sample::F32(SampleType::Packed);
        if self.ctx.as_ref().map(|(_, k)| *k) != Some(key) {
            let ctx =
                resampling::Context::get(key.0, layout, key.2, dst_format, dst_layout, out.rate)?;
            tracing::debug!(
                src_rate = key.2,
                channels = src.channels(),
                ?out,
                "audio resampler"
            );
            self.ctx = Some((ctx, key));
        }
        let (ctx, _) = self.ctx.as_mut().expect("resampler initialised above");

        // Room for rate conversion plus whatever swr has buffered.
        let capacity = src.samples() * out.rate as usize / src.rate().max(1) as usize + 256;
        let mut dst = ffmpeg::frame::Audio::new(dst_format, capacity, dst_layout);
        ctx.run(src, &mut dst)?;

        let n = dst.samples() * usize::from(out.channels);
        let bytes = &dst.data(0)[..n * 4];
        Ok(bytes
            .chunks_exact(4)
            .map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
            .collect())
    }
}
