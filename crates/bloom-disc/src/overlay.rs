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
    /// The size of `pixels`…
    pub width: u16,
    pub height: u16,
    /// …and the size it's drawn at on the frame (scaled, for a DVD's
    /// pictures).
    pub shown_width: u16,
    pub shown_height: u16,
    /// Presentation timestamp (90 kHz, video grid) the image becomes valid at.
    pub pts: i64,
    pub pixels: Arc<[u32]>,
}

/// Notification sent to the consumer of overlay graphics.
#[derive(Debug, Clone)]
pub enum OverlayUpdate {
    /// New contents for a plane.
    Frame(PlaneImage),
    /// The plane is empty / closed and should no longer be drawn, from
    /// `pts` on (90 kHz; negative if unknown). Like frames, this is decoded
    /// ahead of presentation, so it must be applied at its time, not on
    /// arrival (otherwise a subtitle is removed the moment it appears).
    Closed { plane: Plane, pts: i64 },
}

/// Consumer of overlay updates. Called from libbluray's threads (including
/// the BD-J thread), so it must be cheap and must not call back into the
/// [`Disc`](crate::Disc).
pub type OverlaySink = Box<dyn Fn(OverlayUpdate) + Send + Sync + 'static>;

struct PlaneBuffer {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    /// Composited ARGB output.
    pixels: Vec<u32>,
    /// Palette indices, for HDMV (indexed) graphics, so palette-only
    /// updates (button animations) can be re-rendered.
    indices: Vec<u8>,
    palette: Box<[u32; 256]>,
}

impl PlaneBuffer {
    fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        let n = usize::from(w) * usize::from(h);
        Self {
            x,
            y,
            width: w,
            height: h,
            pixels: vec![0; n],
            indices: vec![0; n],
            palette: Box::new([0; 256]),
        }
    }

    /// Clip a rectangle to the plane; returns (x, y, w, h) as usize.
    fn clip(&self, x: u16, y: u16, w: u16, h: u16) -> Option<(usize, usize, usize, usize)> {
        let (pw, ph) = (usize::from(self.width), usize::from(self.height));
        let (x, y) = (usize::from(x), usize::from(y));
        (x < pw && y < ph).then(|| (x, y, usize::from(w).min(pw - x), usize::from(h).min(ph - y)))
    }

    fn fill_rect(&mut self, x: u16, y: u16, w: u16, h: u16) {
        let Some((x, y, w, h)) = self.clip(x, y, w, h) else {
            return;
        };
        let pw = usize::from(self.width);
        for row in y..y + h {
            self.pixels[row * pw + x..][..w].fill(0);
            self.indices[row * pw + x..][..w].fill(0);
        }
    }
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
    Close {
        pts: i64,
    },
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
    /// Clear the whole plane.
    Clear,
    /// Clear a rectangle.
    Wipe {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
    },
    /// Plane is empty and can be hidden.
    Hide {
        pts: i64,
    },
    /// Indexed-colour (HDMV) draw. `indices` is `w * h` palette indices,
    /// or `None` for a palette-only update of the rectangle.
    DrawIndexed {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        indices: Option<&'a [u8]>,
        palette: Option<&'a [u32; 256]>,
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
                *slot = Some(PlaneBuffer::new(x, y, w, h));
            }
            Command::Clear => {
                if let Some(buf) = slot.as_mut() {
                    buf.pixels.fill(0);
                    buf.indices.fill(0);
                }
            }
            Command::Wipe { x, y, w, h } => {
                if let Some(buf) = slot.as_mut() {
                    buf.fill_rect(x, y, w, h);
                }
            }
            // libbluray sends an untimed HIDE (pts 0) right after decoding
            // each subtitle composition, seconds before it is presented. The
            // timed empty composition that follows clears the line at the
            // right moment, so acting on this HIDE would remove every
            // subtitle as soon as it appears. (Turning subtitles off sends
            // CLOSE, which is still honoured.)
            Command::Hide { pts } if plane == Plane::Pg && pts <= 0 => {}
            Command::Hide { pts } => {
                drop(planes);
                (self.sink)(OverlayUpdate::Closed { plane, pts });
            }
            Command::DrawIndexed {
                x,
                y,
                w,
                h,
                indices,
                palette,
            } => {
                let Some(buf) = slot.as_mut() else { return };
                draw_indexed(buf, x, y, w, h, indices, palette);
            }
            Command::Close { pts } => {
                *slot = None;
                drop(planes);
                (self.sink)(OverlayUpdate::Closed { plane, pts });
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
                    shown_width: buf.width,
                    shown_height: buf.height,
                    pts,
                    pixels: Arc::from(buf.pixels.as_slice()),
                };
                drop(planes);
                (self.sink)(OverlayUpdate::Frame(image));
            }
        }
    }
}

fn draw_indexed(
    buf: &mut PlaneBuffer,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    indices: Option<&[u8]>,
    palette: Option<&[u32; 256]>,
) {
    if let Some(p) = palette {
        *buf.palette = *p;
    }
    let src_w = usize::from(w);
    let Some((x, y, w, h)) = buf.clip(x, y, w, h) else {
        return;
    };
    let pw = usize::from(buf.width);
    for row in 0..h {
        let start = (y + row) * pw + x;
        if let Some(src) = indices.and_then(|i| i.get(row * src_w..row * src_w + w)) {
            buf.indices[start..start + w].copy_from_slice(src);
        }
        for i in start..start + w {
            buf.pixels[i] = buf.palette[usize::from(buf.indices[i])];
        }
    }
}

/// Convert a Blu-ray palette entry (BT.709 limited-range Y'CbCr + alpha)
/// to `0xAARRGGBB`.
pub(crate) fn ycbcr_to_argb(y: u8, cb: u8, cr: u8, alpha: u8) -> u32 {
    let y = 1.164 * (f32::from(y) - 16.0);
    let cb = f32::from(cb) - 128.0;
    let cr = f32::from(cr) - 128.0;
    let clamp = |v: f32| v.round().clamp(0.0, 255.0) as u32;
    let r = clamp(y + 1.793 * cr);
    let g = clamp(y - 0.213 * cb - 0.533 * cr);
    let b = clamp(y + 2.112 * cb);
    (u32::from(alpha) << 24) | (r << 16) | (g << 8) | b
}

/// Expand libbluray's run-length image (`(len, color)` runs, `len == 0`
/// marks end of line) into `w * h` palette indices.
pub(crate) fn decode_rle(runs: impl Iterator<Item = (u16, u16)>, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let (mut x, mut y) = (0usize, 0usize);
    // Set when a row was completed by pixel count, so a following
    // end-of-line marker doesn't skip an extra row.
    let mut wrapped = false;
    if w == 0 || h == 0 {
        return out;
    }
    // Checked after every run (never before pulling the next one) so the
    // iterator is not advanced past the end of the image.
    for (len, color) in runs {
        if len == 0 {
            if !wrapped {
                x = 0;
                y += 1;
            }
            wrapped = false;
            if y >= h {
                break;
            }
            continue;
        }
        wrapped = false;
        let len = usize::from(len);
        let n = len.min(w.saturating_sub(x));
        out[y * w + x..][..n].fill(color as u8);
        x += len;
        if x >= w {
            x = 0;
            y += 1;
            wrapped = true;
            if y >= h {
                break;
            }
        }
    }
    out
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
    fn rle_with_and_without_eol_markers() {
        // 3x2 image: row 0 = [1,1,2], row 1 = [3,3,3]
        let with_eol = [(2, 1), (1, 2), (0, 0), (3, 3), (0, 0)];
        let without = [(2, 1), (1, 2), (3, 3)];
        let expected = vec![1, 1, 2, 3, 3, 3];
        assert_eq!(decode_rle(with_eol.into_iter(), 3, 2), expected);
        assert_eq!(decode_rle(without.into_iter(), 3, 2), expected);
        // Short row padded by EOL.
        assert_eq!(
            decode_rle([(1, 5), (0, 0), (3, 6)].into_iter(), 3, 2),
            vec![5, 0, 0, 6, 6, 6]
        );
    }

    #[test]
    fn rle_never_reads_past_image() {
        // A trailing EOL after the final row must not be pulled.
        let runs = [(2u16, 1u16), (0, 0), (2, 2), (0, 0)];
        let mut pulled = 0;
        let iter = runs
            .iter()
            .copied()
            .inspect(|_| pulled += 1)
            .chain(std::iter::from_fn(|| {
                panic!("decoder read past the end of the RLE image")
            }));
        assert_eq!(decode_rle(iter, 2, 2), vec![1, 1, 2, 2]);
        assert!(pulled <= 3, "pulled {pulled} runs");
    }

    #[test]
    fn ycbcr_white_black() {
        assert_eq!(ycbcr_to_argb(235, 128, 128, 255), 0xffff_ffff);
        assert_eq!(ycbcr_to_argb(16, 128, 128, 0x80), 0x8000_0000);
    }

    #[test]
    fn palette_update_rerenders() {
        let out: Arc<StdMutex<Vec<OverlayUpdate>>> = Arc::default();
        let out2 = out.clone();
        let c = Compositor::new(Box::new(move |u| out2.lock().unwrap().push(u)));
        let mut pal = [0u32; 256];
        pal[1] = 0xff11_1111;
        c.apply(
            1,
            Command::Init {
                x: 0,
                y: 0,
                w: 2,
                h: 1,
            },
        );
        c.apply(
            1,
            Command::DrawIndexed {
                x: 0,
                y: 0,
                w: 2,
                h: 1,
                indices: Some(&[1, 0]),
                palette: Some(&pal),
            },
        );
        pal[1] = 0xff22_2222;
        c.apply(
            1,
            Command::DrawIndexed {
                x: 0,
                y: 0,
                w: 2,
                h: 1,
                indices: None,
                palette: Some(&pal),
            },
        );
        c.apply(1, Command::Flush { pts: 0 });
        let out = out.lock().unwrap();
        let OverlayUpdate::Frame(img) = &out[0] else {
            panic!()
        };
        assert_eq!(&img.pixels[..], &[0xff22_2222, 0]);
    }

    #[test]
    fn untimed_subtitle_hide_is_ignored() {
        let out: Arc<StdMutex<Vec<OverlayUpdate>>> = Arc::default();
        let out2 = out.clone();
        let c = Compositor::new(Box::new(move |u| out2.lock().unwrap().push(u)));
        c.apply(
            0,
            Command::Init {
                x: 0,
                y: 0,
                w: 1,
                h: 1,
            },
        );
        c.apply(0, Command::Hide { pts: 0 }); // PG: per-composition, untimed
        assert!(out.lock().unwrap().is_empty());
        c.apply(1, Command::Hide { pts: 0 }); // menus: still forwarded
        c.apply(0, Command::Close { pts: -1 }); // subtitles turned off
        let out = out.lock().unwrap();
        assert!(matches!(
            out[0],
            OverlayUpdate::Closed {
                plane: Plane::Ig,
                ..
            }
        ));
        assert!(matches!(
            out[1],
            OverlayUpdate::Closed {
                plane: Plane::Pg,
                ..
            }
        ));
    }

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
