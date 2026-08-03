//! Menu / subtitle graphics planes.
//!
//! libbluray renders both HDMV IG/PG graphics and BD-J graphics into ARGB
//! bitmaps and hands them to us via `bd_register_argb_overlay_proc`. The
//! [`Compositor`] here keeps one full-size buffer per plane, applies the
//! partial draws, and publishes a complete [`PlaneImage`] on every flush.

use std::sync::{Arc, Mutex};

/// Graphics plane. IG is drawn on top of PG, both on top of video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Plane {
    /// Presentation Graphics (subtitles).
    Pg,
    /// Interactive Graphics (menus, BD-J UI).
    Ig,
}

impl Plane {
    fn from_raw(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Plane::Pg),
            1 => Some(Plane::Ig),
            _ => None,
        }
    }
}

/// A complete, flushed overlay plane.
///
/// Pixels are native-endian `0xAARRGGBB` words, *not* premultiplied, row
/// major with `stride == width`. On little-endian machines the byte order in
/// memory is B, G, R, A, so the buffer can be uploaded as BGRA8 directly.
#[derive(Debug, Clone)]
pub struct PlaneImage {
    pub plane: Plane,
    /// Position of the plane on the video frame.
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    /// Presentation timestamp (90 kHz, video grid) the image becomes valid at.
    pub pts: i64,
    pub pixels: Arc<[u32]>,
}

/// Notification sent to the consumer of overlay graphics.
#[derive(Debug, Clone)]
pub enum OverlayUpdate {
    /// New contents for a plane.
    Frame(PlaneImage),
    /// The plane was closed and should no longer be drawn.
    Closed(Plane),
}

/// Consumer of overlay updates. Called from libbluray's threads (including
/// the BD-J thread), so it must be cheap and must not call back into the
/// [`Disc`](crate::Disc).
pub type OverlaySink = Box<dyn Fn(OverlayUpdate) + Send + Sync + 'static>;

#[derive(Default)]
struct PlaneBuffer {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    pixels: Vec<u32>,
}

/// Accumulates ARGB overlay commands into full plane images.
pub(crate) struct Compositor {
    planes: Mutex<[Option<PlaneBuffer>; 2]>,
    sink: OverlaySink,
}

/// Decoded view of one `BD_ARGB_OVERLAY` command.
pub(crate) enum Command<'a> {
    Init {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
    },
    Close,
    Draw {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        stride: usize,
        argb: Option<&'a [u32]>,
    },
    Flush {
        pts: i64,
    },
}

impl Compositor {
    pub(crate) fn new(sink: OverlaySink) -> Self {
        Self {
            planes: Mutex::new([None, None]),
            sink,
        }
    }

    pub(crate) fn apply(&self, plane_raw: u8, cmd: Command<'_>) {
        let Some(plane) = Plane::from_raw(plane_raw) else {
            return;
        };
        let mut planes = self.planes.lock().unwrap_or_else(|e| e.into_inner());
        let slot = &mut planes[plane as usize];

        match cmd {
            Command::Init { x, y, w, h } => {
                *slot = Some(PlaneBuffer {
                    x,
                    y,
                    width: w,
                    height: h,
                    pixels: vec![0; usize::from(w) * usize::from(h)],
                });
            }
            Command::Close => {
                *slot = None;
                drop(planes);
                (self.sink)(OverlayUpdate::Closed(plane));
            }
            Command::Draw {
                x,
                y,
                w,
                h,
                stride,
                argb,
            } => {
                let Some(buf) = slot.as_mut() else { return };
                blit(buf, x, y, w, h, stride, argb);
            }
            Command::Flush { pts } => {
                let Some(buf) = slot.as_ref() else { return };
                let image = PlaneImage {
                    plane,
                    x: buf.x,
                    y: buf.y,
                    width: buf.width,
                    height: buf.height,
                    pts,
                    pixels: Arc::from(buf.pixels.as_slice()),
                };
                drop(planes);
                (self.sink)(OverlayUpdate::Frame(image));
            }
        }
    }
}

/// Copy (or clear, when `argb` is `None`) a rectangle into the plane,
/// clipping to the plane bounds.
fn blit(
    buf: &mut PlaneBuffer,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    stride: usize,
    argb: Option<&[u32]>,
) {
    let pw = usize::from(buf.width);
    let ph = usize::from(buf.height);
    let (x, y) = (usize::from(x), usize::from(y));
    if x >= pw || y >= ph {
        return;
    }
    let w = usize::from(w).min(pw - x);
    let h = usize::from(h).min(ph - y);

    for row in 0..h {
        let dst = &mut buf.pixels[(y + row) * pw + x..][..w];
        match argb {
            Some(src) => {
                let start = row * stride;
                match src.get(start..start + w) {
                    Some(line) => dst.copy_from_slice(line),
                    None => return,
                }
            }
            None => dst.fill(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    #[test]
    fn draw_and_flush_produces_image() {
        let out: Arc<StdMutex<Vec<OverlayUpdate>>> = Arc::default();
        let out2 = out.clone();
        let c = Compositor::new(Box::new(move |u| out2.lock().unwrap().push(u)));

        c.apply(
            1,
            Command::Init {
                x: 0,
                y: 0,
                w: 4,
                h: 2,
            },
        );
        let src = [0xff00_00ffu32; 4];
        c.apply(
            1,
            Command::Draw {
                x: 1,
                y: 1,
                w: 2,
                h: 2,
                stride: 2,
                argb: Some(&src),
            },
        );
        c.apply(1, Command::Flush { pts: 42 });

        let out = out.lock().unwrap();
        let OverlayUpdate::Frame(img) = &out[0] else {
            panic!("expected frame")
        };
        assert_eq!(img.plane, Plane::Ig);
        assert_eq!(img.pts, 42);
        // Row 1, columns 1 and 2 drawn; row 2 clipped away.
        assert_eq!(
            &img.pixels[..],
            &[0, 0, 0, 0, 0, 0xff00_00ff, 0xff00_00ff, 0]
        );
    }
}
