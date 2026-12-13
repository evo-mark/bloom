//! Just enough of an MPEG-2 program stream pack to find a DVD's
//! subpicture packets (the rest is FFmpeg's) and see whether its data is
//! still scrambled (CSS).

/// What's in a pack.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pack<'a> {
    /// Subpicture data: `(stream 0..=31, PTS if the PES has one, payload)`.
    pub subpictures: Vec<(u8, Option<i64>, &'a [u8])>,
    /// A PES packet in it is scrambled: the disc's CSS encryption wasn't
    /// removed.
    pub scrambled: bool,
}

/// Private stream 1: AC-3, DTS, LPCM and subpictures, by substream.
const PRIVATE_STREAM_1: u8 = 0xbd;

/// The PES packets of one pack.
pub fn parse(pack: &[u8]) -> Pack<'_> {
    let mut out = Pack::default();
    if pack.len() < 14 || pack[..4] != [0, 0, 1, 0xba] {
        return out;
    }
    // MPEG-2 pack header: 14 bytes and stuffing; MPEG-1: 12.
    let mut i = if pack[4] >> 6 == 1 {
        14 + usize::from(pack[13] & 7)
    } else {
        12
    };
    while i + 6 <= pack.len() && pack[i..i + 3] == [0, 0, 1] {
        let id = pack[i + 3];
        let len = usize::from(u16::from_be_bytes([pack[i + 4], pack[i + 5]]));
        let end = (i + 6 + len).min(pack.len());
        let body = &pack[i + 6..end];
        let pes = matches!(id, PRIVATE_STREAM_1 | 0xc0..=0xef);
        // MPEG-2 PES header: flags, header length, then optional fields.
        if pes && body.len() >= 3 && body[0] >> 6 == 2 {
            out.scrambled |= body[0] & 0x30 != 0;
            let header = 3 + usize::from(body[2]);
            let pts = (body[1] & 0x80 != 0 && body.len() >= 8).then(|| timestamp(&body[3..8]));
            if id == PRIVATE_STREAM_1
                && let Some(&[substream, ref payload @ ..]) = body.get(header..)
                && (0x20..0x40).contains(&substream)
            {
                out.subpictures.push((substream - 0x20, pts, payload));
            }
        }
        i = end;
    }
    out
}

/// A PES timestamp (33 bits in 5 bytes, with marker bits).
fn timestamp(b: &[u8]) -> i64 {
    (i64::from(b[0] >> 1 & 7) << 30)
        | (i64::from(b[1]) << 22)
        | (i64::from(b[2] >> 1) << 15)
        | (i64::from(b[3]) << 7)
        | i64::from(b[4] >> 1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A pack holding one private-stream-1 PES of `substream`.
    pub(crate) fn pack(substream: u8, pts: Option<i64>, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0, 0, 1, 0xba, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xc3, 0xf8];
        let mut header = vec![0x81, 0, 0];
        if let Some(t) = pts {
            header[1] = 0x80;
            header[2] = 5;
            header.extend([
                0x21 | ((t >> 29) & 0x0e) as u8,
                (t >> 22) as u8,
                0x01 | ((t >> 14) & 0xfe) as u8,
                (t >> 7) as u8,
                0x01 | ((t << 1) & 0xfe) as u8,
            ]);
        }
        let len = header.len() + 1 + payload.len();
        p.extend([0, 0, 1, PRIVATE_STREAM_1, (len >> 8) as u8, len as u8]);
        p.extend(header);
        p.push(substream);
        p.extend(payload);
        p
    }

    #[test]
    fn finds_subpictures_and_their_time() {
        let p = pack(0x21, Some(123_456_789), b"spu");
        let parsed = parse(&p);
        assert_eq!(parsed.subpictures, [(1, Some(123_456_789), &b"spu"[..])]);
        assert!(!parsed.scrambled);
    }

    #[test]
    fn ignores_audio_substreams() {
        assert!(parse(&pack(0x80, Some(0), b"ac3")).subpictures.is_empty());
    }

    #[test]
    fn notices_scrambling() {
        let mut p = pack(0x80, None, b"ac3");
        p[20] |= 0x10;
        assert!(parse(&p).scrambled);
    }
}
