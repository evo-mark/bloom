/// A decoded, display-ready video frame.
#[derive(Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    /// The shape to show it at (width ÷ height): not `width / height`
    /// when its pixels aren't square (720×480 SD video is shown 16:9 or
    /// 4:3).
    pub aspect: f32,
    /// Presentation timestamp, 90 kHz.
    pub pts: i64,
    /// Tightly packed BGRA8 (`width * height * 4` bytes).
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoFrame")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("aspect", &self.aspect)
            .field("pts", &self.pts)
            .finish_non_exhaustive()
    }
}

/// The shape `frame` is meant to be shown at (width ÷ height), from its
/// size and sample aspect ratio.
pub(crate) fn display_aspect(frame: &ffmpeg_next::frame::Video) -> f32 {
    let (w, h) = (frame.width() as f32, frame.height() as f32);
    let sar = frame.aspect_ratio();
    let pixel = if sar.numerator() > 0 && sar.denominator() > 0 {
        sar.numerator() as f32 / sar.denominator() as f32
    } else {
        1.0
    };
    if h > 0.0 { w * pixel / h } else { 16.0 / 9.0 }
}
