//! DVD subpictures: the bitmaps of subtitles and of menu buttons, four
//! colours each from a 16-colour palette, and the highlight a menu draws
//! over its selected button.

/// The selected menu button, and the colours to draw it in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Highlight {
    /// Corners on the video, inclusive.
    pub x0: u16,
    pub y0: u16,
    pub x1: u16,
    pub y1: u16,
    /// Palette entry for each pixel value inside the button…
    pub colors: [u8; 4],
    /// …and its opacity (0..=15).
    pub alpha: [u8; 4],
}

/// Four 4-bit values, the first from the lowest bits.
pub fn nibbles(v: u16) -> [u8; 4] {
    [0, 4, 8, 12].map(|shift| ((v >> shift) & 0x0f) as u8)
}

/// A decoded subpicture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subpicture {
    /// Its packet's PTS (90 kHz).
    pub pts: i64,
    /// Shown from `pts + start`…
    pub start: i64,
    /// …until `pts + stop`, or until the next one.
    pub stop: Option<i64>,
    /// Shown even with subtitles off (a forced subtitle, e.g. for a line
    /// in another language).
    pub forced: bool,
    /// Where it goes on the video.
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    /// A pixel value (0..=3) per pixel, row by row.
    pub pixels: Vec<u8>,
    /// Palette entry and opacity for each pixel value.
    pub colors: [u8; 4],
    pub alpha: [u8; 4],
}

/// Collects a subpicture's packet from the PES packets it's split across.
#[derive(Debug, Default)]
pub struct Assembler {
    data: Vec<u8>,
    pts: i64,
}

impl Assembler {
    /// Add a PES packet's payload. Returns the subpicture once its packet
    /// is complete.
    pub fn push(&mut self, pts: Option<i64>, payload: &[u8]) -> Option<Subpicture> {
        // A packet starts with a timestamp; anything left over was cut short.
        if let Some(pts) = pts {
            self.data.clear();
            self.pts = pts;
        } else if self.data.is_empty() {
            return None; // the middle of a packet whose start was missed
        }
        self.data.extend_from_slice(payload);
        let size = usize::from(u16::from_be_bytes([
            *self.data.first()?,
            *self.data.get(1)?,
        ]));
        if self.data.len() < size {
            return None;
        }
        let data = std::mem::take(&mut self.data);
        decode(&data[..size], self.pts)
    }

    pub fn clear(&mut self) {
        self.data.clear();
    }
}

/// One subpicture stream's packet decoded.
pub fn decode(data: &[u8], pts: i64) -> Option<Subpicture> {
    let u16_at = |i: usize| Some(u16::from_be_bytes([*data.get(i)?, *data.get(i + 1)?]));
    let mut sp = Subpicture {
        pts,
        start: 0,
        stop: None,
        forced: false,
        x: 0,
        y: 0,
        width: 0,
        height: 0,
        pixels: Vec::new(),
        colors: [0, 1, 2, 3],
        alpha: [0, 15, 15, 15],
    };
    let mut fields = None;
    let mut area = None;
    // Control sequences: a delay, the next one's offset, then commands.
    let mut at = usize::from(u16_at(2)?);
    for _ in 0..64 {
        // Delays count 1024 ticks of the 90 kHz clock.
        let delay = i64::from(u16_at(at)?) * 1024;
        let next = usize::from(u16_at(at + 2)?);
        let mut i = at + 4;
        while let Some(&command) = data.get(i) {
            i += 1;
            match command {
                0x00 => {
                    sp.forced = true;
                    sp.start = delay;
                }
                0x01 => sp.start = delay,
                0x02 => sp.stop = Some(delay),
                0x03 => {
                    sp.colors = nibbles(u16_at(i)?);
                    i += 2;
                }
                0x04 => {
                    sp.alpha = nibbles(u16_at(i)?);
                    i += 2;
                }
                0x05 => {
                    let b = data.get(i..i + 6)?;
                    let x0 = u16::from(b[0]) << 4 | u16::from(b[1] >> 4);
                    let x1 = u16::from(b[1] & 0x0f) << 8 | u16::from(b[2]);
                    let y0 = u16::from(b[3]) << 4 | u16::from(b[4] >> 4);
                    let y1 = u16::from(b[4] & 0x0f) << 8 | u16::from(b[5]);
                    area = Some((x0, y0, x1, y1));
                    i += 6;
                }
                0x06 => {
                    fields = Some((usize::from(u16_at(i)?), usize::from(u16_at(i + 2)?)));
                    i += 4;
                }
                // Colour and contrast changes within the picture: skipped.
                0x07 => i += usize::from(u16_at(i)?),
                _ => break, // 0xff: the end
            }
        }
        if next == at || next >= data.len() {
            break;
        }
        at = next;
    }
    let ((x0, y0, x1, y1), (top, bottom)) = (area?, fields?);
    if x1 < x0 || y1 < y0 {
        return None;
    }
    sp.x = x0;
    sp.y = y0;
    sp.width = x1 - x0 + 1;
    sp.height = y1 - y0 + 1;
    sp.pixels = vec![0; usize::from(sp.width) * usize::from(sp.height)];
    // Interlaced: even lines from one field, odd from the other.
    let (w, h) = (usize::from(sp.width), usize::from(sp.height));
    for (offset, first) in [(top, 0), (bottom, 1)] {
        let mut bits = Nibbles {
            data,
            at: offset * 2,
        };
        for y in (first..h).step_by(2) {
            let line = &mut sp.pixels[y * w..(y + 1) * w];
            if !bits.line(line) {
                break;
            }
        }
    }
    Some(sp)
}

/// Reads the run-length code a nibble at a time.
struct Nibbles<'a> {
    data: &'a [u8],
    /// In nibbles.
    at: usize,
}

impl Nibbles<'_> {
    fn next(&mut self) -> Option<u16> {
        let byte = *self.data.get(self.at / 2)?;
        let n = if self.at % 2 == 0 {
            byte >> 4
        } else {
            byte & 0x0f
        };
        self.at += 1;
        Some(u16::from(n))
    }

    /// Decode a line; `false` if the data ran out.
    fn line(&mut self, line: &mut [u8]) -> bool {
        let mut x = 0;
        while x < line.len() {
            // A code is 1 to 4 nibbles: the more leading zeros, the longer.
            let Some(mut v) = self.next() else {
                return false;
            };
            for limit in [0x4, 0x10, 0x40] {
                if v >= limit {
                    break;
                }
                let Some(n) = self.next() else { return false };
                v = v << 4 | n;
            }
            let run = usize::from(v >> 2);
            let end = if run == 0 {
                line.len() // to the end of the line
            } else {
                (x + run).min(line.len())
            };
            line[x..end].fill((v & 3) as u8);
            x = end;
        }
        // Lines start on a byte.
        self.at += self.at % 2;
        true
    }
}

impl Subpicture {
    /// The picture as `0xAARRGGBB` pixels, in `palette`'s colours
    /// (`0x00YYCrCb`), with the menu's selected button drawn in its own.
    pub fn render(&self, palette: &[u32; 16], highlight: Option<&Highlight>) -> Vec<u32> {
        let argb = |colors: &[u8; 4], alpha: &[u8; 4]| -> [u32; 4] {
            std::array::from_fn(|v| {
                let a = u32::from(alpha[v]) * 17;
                if a == 0 {
                    return 0;
                }
                a << 24 | rgb(palette[usize::from(colors[v] & 0x0f)])
            })
        };
        let normal = argb(&self.colors, &self.alpha);
        let selected = highlight.map(|h| (h, argb(&h.colors, &h.alpha)));
        let w = usize::from(self.width);
        self.pixels
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let (x, y) = (self.x + (i % w) as u16, self.y + (i / w) as u16);
                match selected {
                    Some((h, colors))
                        if (h.x0..=h.x1).contains(&x) && (h.y0..=h.y1).contains(&y) =>
                    {
                        colors[usize::from(v)]
                    }
                    _ => normal[usize::from(v)],
                }
            })
            .collect()
    }
}

/// A palette entry (`0x00YYCrCb`, studio range BT.601) as `0x00RRGGBB`.
fn rgb(entry: u32) -> u32 {
    let y = ((entry >> 16) & 0xff) as f32 - 16.0;
    let cr = ((entry >> 8) & 0xff) as f32 - 128.0;
    let cb = (entry & 0xff) as f32 - 128.0;
    let c = |v: f32| v.round().clamp(0.0, 255.0) as u32;
    let r = c(1.164 * y + 1.596 * cr);
    let g = c(1.164 * y - 0.813 * cr - 0.391 * cb);
    let b = c(1.164 * y + 2.018 * cb);
    r << 16 | g << 8 | b
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4×2 subpicture: a line of value 1, then a line of 2, 2, 3, 3.
    fn packet() -> Vec<u8> {
        // RLE: top field "4 pixels of 1" = 0b0001_0001 (run 4, value 1),
        // bottom field "2 of 2, then the rest 3": 0b1010, 0b0000_0000_0011
        // (run 0: to the end, value 3), padded to a byte.
        let top = [0x11];
        let bottom = [0xa0, 0x00, 0x30];
        let mut p = vec![0, 0, 0, 0];
        let top_at = p.len();
        p.extend(top);
        let bottom_at = p.len();
        p.extend(bottom);
        let control = p.len();
        p.extend([0, 0]); // delay
        p.extend((control as u16).to_be_bytes()); // last sequence
        p.extend([0x01]); // start
        p.extend([0x03, 0x32, 0x10]); // colours 0..3 = palette 0, 1, 2, 3
        p.extend([0x04, 0xff, 0xf0]); // background clear
        p.extend([0x05, 0x00, 0xa0, 0x0d, 0x01, 0x40, 0x15]); // x 10..=13, y 20..=21
        p.extend([0x06]);
        p.extend((top_at as u16).to_be_bytes());
        p.extend((bottom_at as u16).to_be_bytes());
        p.push(0xff);
        let size = p.len() as u16;
        p[..2].copy_from_slice(&size.to_be_bytes());
        p[2..4].copy_from_slice(&(control as u16).to_be_bytes());
        p
    }

    #[test]
    fn decodes_a_subpicture() {
        let sp = decode(&packet(), 9000).unwrap();
        assert_eq!((sp.x, sp.y, sp.width, sp.height), (10, 20, 4, 2));
        assert_eq!(sp.pixels, [1, 1, 1, 1, 2, 2, 3, 3]);
        assert_eq!(sp.colors, [0, 1, 2, 3]);
        assert_eq!(sp.alpha, [0, 15, 15, 15]);
        assert_eq!((sp.start, sp.stop, sp.forced), (0, None, false));
    }

    #[test]
    fn assembles_split_packets() {
        let p = packet();
        let mut a = Assembler::default();
        assert_eq!(a.push(None, &p[..3]), None, "no start seen yet");
        assert_eq!(a.push(Some(5), &p[..3]), None);
        let sp = a.push(None, &p[3..]).unwrap();
        assert_eq!(sp.pts, 5);
    }

    #[test]
    fn highlights_the_selected_button() {
        let sp = decode(&packet(), 0).unwrap();
        let mut palette = [0u32; 16];
        palette[1] = 0x00eb8080; // white
        palette[5] = 0x00108080; // black
        let plain = sp.render(&palette, None);
        assert_eq!(plain[0], 0xffff_ffff);
        let h = Highlight {
            x0: 10,
            y0: 20,
            x1: 11,
            y1: 20,
            colors: [0, 5, 5, 5],
            alpha: [0, 15, 15, 15],
        };
        let lit = sp.render(&palette, Some(&h));
        assert_eq!(lit[0], 0xff00_0000, "inside the button");
        assert_eq!(lit[2], 0xffff_ffff, "beside it");
    }
}
