//! Deinterlacing: interlaced video (1080i and 480i/576i extras, DVDs)
//! carries two half-pictures (fields) taken a moment apart in each frame;
//! shown as they are, anything moving is doubled and combed. `bwdif` (as
//! VLC and mpv use) rebuilds a whole picture from each field, so 1080i at
//! 25 frames a second plays as 50.
//!
//! It starts at a stream's first frame marked interlaced, and from then on
//! every frame of the stream goes through it (`bwdif` passes progressive
//! frames on untouched), so the frames come out in order.

use ffmpeg::Rescale;
use ffmpeg::format::Pixel;
use ffmpeg_next as ffmpeg;

const TIME_BASE: ffmpeg::Rational = ffmpeg::Rational(1, 90_000);

pub(crate) struct Deinterlacer {
    graph: ffmpeg::filter::Graph,
    /// The frames it was made for.
    format: Pixel,
    size: (u32, u32),
    time_base: ffmpeg::Rational,
}

impl Deinterlacer {
    /// For frames like `frame` (in memory, not on the GPU).
    pub(crate) fn new(frame: &ffmpeg::frame::Video) -> Result<Self, ffmpeg::Error> {
        let format = frame.format();
        let size = (frame.width(), frame.height());
        let aspect = frame.aspect_ratio();
        let aspect = if aspect.numerator() > 0 && aspect.denominator() > 0 {
            aspect
        } else {
            ffmpeg::Rational(1, 1)
        };
        let mut graph = ffmpeg::filter::Graph::new();
        let buffer = ffmpeg::filter::find("buffer").ok_or(ffmpeg::Error::FilterNotFound)?;
        let sink = ffmpeg::filter::find("buffersink").ok_or(ffmpeg::Error::FilterNotFound)?;
        graph.add(
            &buffer,
            "in",
            &format!(
                "video_size={}x{}:pix_fmt={}:time_base=1/90000:pixel_aspect={}/{}",
                size.0,
                size.1,
                ffmpeg::ffi::AVPixelFormat::from(format) as i32,
                aspect.numerator(),
                aspect.denominator(),
            ),
        )?;
        graph.add(&sink, "out", "")?;
        graph
            .output("in", 0)?
            .input("out", 0)?
            .parse("bwdif=mode=send_field:parity=auto:deint=interlaced")?;
        // Adds a format conversion if bwdif can't take the decoder's (e.g.
        // NV12 from the GPU).
        graph.validate()?;
        let sink = graph.get("out").ok_or(ffmpeg::Error::Bug)?;
        // SAFETY: a configured buffersink in a validated graph.
        let time_base = unsafe { ffmpeg::ffi::av_buffersink_get_time_base(sink.as_ptr()) }.into();
        tracing::info!(?format, ?size, "deinterlacing");
        Ok(Self {
            graph,
            format,
            size,
            time_base,
        })
    }

    /// It takes frames like `frame`.
    pub(crate) fn fits(&self, frame: &ffmpeg::frame::Video) -> bool {
        frame.format() == self.format && (frame.width(), frame.height()) == self.size
    }

    /// Feed `frame` (`pts` in 90 kHz) and collect what comes out, with
    /// their 90 kHz times: two frames for each interlaced one, after the
    /// first (it needs the next frame to finish one).
    pub(crate) fn run(
        &mut self,
        frame: &mut ffmpeg::frame::Video,
        pts: i64,
        out: &mut Vec<(i64, ffmpeg::frame::Video)>,
    ) -> Result<(), ffmpeg::Error> {
        frame.set_pts(Some(pts));
        self.graph
            .get("in")
            .ok_or(ffmpeg::Error::Bug)?
            .source()
            .add(frame)?;
        self.drain(out)
    }

    /// The end of the stream: give up the frames held back.
    pub(crate) fn flush(
        &mut self,
        out: &mut Vec<(i64, ffmpeg::frame::Video)>,
    ) -> Result<(), ffmpeg::Error> {
        self.graph
            .get("in")
            .ok_or(ffmpeg::Error::Bug)?
            .source()
            .flush()?;
        self.drain(out)
    }

    fn drain(&mut self, out: &mut Vec<(i64, ffmpeg::frame::Video)>) -> Result<(), ffmpeg::Error> {
        let mut sink = self.graph.get("out").ok_or(ffmpeg::Error::Bug)?;
        loop {
            let mut frame = ffmpeg::frame::Video::empty();
            match sink.sink().frame(&mut frame) {
                Ok(()) => {
                    let Some(pts) = frame.pts() else { continue };
                    out.push((pts.rescale(self.time_base, TIME_BASE), frame));
                }
                Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::util::error::EAGAIN => {
                    return Ok(());
                }
                Err(ffmpeg::Error::Eof) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(interlaced: bool) -> ffmpeg::frame::Video {
        let mut f = ffmpeg::frame::Video::new(Pixel::YUV420P, 64, 48);
        for i in 0..3 {
            f.data_mut(i).fill(128);
        }
        // SAFETY: a valid frame of our own.
        unsafe {
            (*f.as_mut_ptr()).interlaced_frame = i32::from(interlaced);
            (*f.as_mut_ptr()).top_field_first = 1;
        }
        f
    }

    #[test]
    fn a_frame_per_field_in_order() {
        ffmpeg::init().unwrap();
        let mut d = Deinterlacer::new(&frame(true)).unwrap();
        let mut out = Vec::new();
        // 25 frames a second: 3600 apart at 90 kHz.
        for n in 0..10 {
            d.run(&mut frame(true), n * 3600, &mut out).unwrap();
        }
        d.flush(&mut out).unwrap();
        assert_eq!(out.len(), 20, "two per frame");
        let times: Vec<_> = out.iter().map(|(pts, _)| *pts).collect();
        assert_eq!(times[0], 0);
        assert!(times.windows(2).all(|w| w[1] - w[0] == 1800), "{times:?}");
    }

    #[test]
    fn progressive_frames_pass_through() {
        ffmpeg::init().unwrap();
        let mut d = Deinterlacer::new(&frame(false)).unwrap();
        let mut out = Vec::new();
        for n in 0..5 {
            d.run(&mut frame(false), n * 3600, &mut out).unwrap();
        }
        d.flush(&mut out).unwrap();
        assert_eq!(out.len(), 5);
    }
}
