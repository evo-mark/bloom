//! Dolby Vision on UHD Blu-ray (profile 7, dual layer).
//!
//! The disc carries HDR10 video (PID 0x1011) plus an enhancement layer
//! (PID 0x1015) whose frames hold the Dolby Vision metadata (the RPU): the
//! scene-by-scene brightness that lets tone mapping follow the film. The
//! enhancement layer's own picture data needs a decoder we don't have, so,
//! as Kodi does, each frame's RPU is converted to profile 8.1 (which
//! describes the HDR10 video alone) and appended to the matching HDR10
//! frame. FFmpeg's decoder then attaches it to the decoded frame, and
//! libplacebo applies it.

use std::collections::VecDeque;

use dolby_vision::rpu::ConversionMode;
use dolby_vision::rpu::dovi_rpu::DoviRpu;
use ffmpeg::packet::{Mut, Ref};
use ffmpeg_next as ffmpeg;

/// The Dolby Vision enhancement layer's PID.
pub(crate) const ENHANCEMENT_LAYER_PID: i32 = 0x1015;

/// Base-layer frames held back waiting for their enhancement-layer frame,
/// at most (more means it isn't coming: they go on without metadata).
const MAX_HELD: usize = 12;
/// Enhancement-layer RPUs kept waiting for their base-layer frame.
const MAX_WAITING: usize = 32;

/// Pairs base-layer packets with enhancement-layer RPUs by PTS.
#[derive(Default)]
pub(crate) struct Merger {
    /// Seen an enhancement layer in this segment: base-layer packets wait
    /// (briefly) for their RPU.
    active: bool,
    held: VecDeque<ffmpeg::Packet>,
    /// (PTS, profile 8.1 RPU NAL unit) not matched yet.
    waiting: VecDeque<(i64, Vec<u8>)>,
    /// What's been logged, so it's logged once per segment.
    logged: bool,
    failed: bool,
}

impl Merger {
    /// A base-layer (HDR10) packet. Ready packets are added to `out`.
    pub(crate) fn base(&mut self, packet: ffmpeg::Packet, out: &mut Vec<ffmpeg::Packet>) {
        if !self.active {
            out.push(packet);
            return;
        }
        let Some(pts) = packet.pts() else {
            out.push(packet);
            return;
        };
        if let Some(i) = self.waiting.iter().position(|(p, _)| *p == pts) {
            let (_, rpu) = self.waiting.remove(i).unwrap_or_default();
            // Older base-layer frames won't get theirs now.
            out.extend(self.held.drain(..));
            out.push(with_rpu(&packet, &rpu));
            return;
        }
        self.held.push_back(packet);
        while self.held.len() > MAX_HELD {
            out.extend(self.held.pop_front());
        }
    }

    /// An enhancement-layer packet: take its RPU.
    pub(crate) fn enhancement(&mut self, packet: &ffmpeg::Packet, out: &mut Vec<ffmpeg::Packet>) {
        let (Some(pts), Some(data)) = (packet.pts(), packet.data()) else {
            return;
        };
        let rpu = match rpu_nal(data).map(to_profile_81) {
            Some(Ok((rpu, info))) => {
                if !self.logged {
                    self.logged = true;
                    tracing::info!(%info, "Dolby Vision: using the enhancement layer's metadata");
                }
                rpu
            }
            Some(Err(e)) => {
                if !self.failed {
                    self.failed = true;
                    tracing::warn!(error = %e, "Dolby Vision metadata unreadable");
                }
                return;
            }
            None => return,
        };
        self.active = true;
        if let Some(i) = self.held.iter().position(|p| p.pts() == Some(pts)) {
            // It and everything before it can go.
            let mut earlier: Vec<_> = self.held.drain(..=i).collect();
            let matched = earlier.pop().expect("drained at least one");
            out.extend(earlier);
            out.push(with_rpu(&matched, &rpu));
            return;
        }
        self.waiting.push_back((pts, rpu));
        while self.waiting.len() > MAX_WAITING {
            self.waiting.pop_front();
        }
    }

    /// The segment ended: whatever's held goes on as it is.
    pub(crate) fn finish(&mut self, out: &mut Vec<ffmpeg::Packet>) {
        out.extend(self.held.drain(..));
        self.waiting.clear();
    }
}

/// The RPU NAL unit (type 62, `7C 01 …`) in an Annex B access unit,
/// without its start code or trailing zero bytes.
fn rpu_nal(au: &[u8]) -> Option<&[u8]> {
    let starts = start_codes(au);
    starts.iter().enumerate().find_map(|(i, &start)| {
        let end = starts.get(i + 1).map_or(au.len(), |&next| next - 3);
        let nal = &au[start..end];
        let nal = &nal[..nal.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1)];
        (nal.len() > 2 && nal[0] == 0x7C && nal[1] == 0x01).then_some(nal)
    })
}

/// Offsets just after each `00 00 01` start code.
fn start_codes(data: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            found.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    found
}

/// The RPU as profile 8.1 (an HEVC NAL unit, `7C 01 …`), and what it was.
fn to_profile_81(nal: &[u8]) -> Result<(Vec<u8>, String), String> {
    let mut rpu = DoviRpu::parse_unspec62_nalu(nal).map_err(|e| e.to_string())?;
    let info = format!(
        "profile {}{}",
        rpu.dovi_profile,
        rpu.el_type
            .as_ref()
            .map_or(String::new(), |t| format!(" ({t:?})"))
    );
    rpu.convert_with_mode(ConversionMode::To81)
        .map_err(|e| e.to_string())?;
    let nal = rpu.write_hevc_unspec62_nalu().map_err(|e| e.to_string())?;
    Ok((nal, info))
}

/// `packet` with `rpu` appended as the access unit's last NAL unit (where
/// decoders look for it), keeping timestamps and flags.
fn with_rpu(packet: &ffmpeg::Packet, rpu: &[u8]) -> ffmpeg::Packet {
    let data = packet.data().unwrap_or_default();
    let mut bytes = Vec::with_capacity(data.len() + 4 + rpu.len());
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&[0, 0, 0, 1]);
    bytes.extend_from_slice(rpu);
    let mut out = ffmpeg::Packet::copy(&bytes);
    // SAFETY: both packets are valid; this copies timestamps, flags, stream
    // index and side data, not the payload.
    unsafe { ffmpeg::ffi::av_packet_copy_props(out.as_mut_ptr(), packet.as_ptr()) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(pts: i64, data: &[u8]) -> ffmpeg::Packet {
        let mut p = ffmpeg::Packet::copy(data);
        p.set_pts(Some(pts));
        p
    }

    #[test]
    fn finds_the_rpu_nal() {
        // Slice NAL, then the RPU, then trailing zeros.
        let au = [
            0, 0, 0, 1, 0x02, 0x01, 0xAA, 0, 0, 1, 0x7C, 0x01, 0x19, 0x08, 0x09, 0, 0,
        ];
        assert_eq!(rpu_nal(&au), Some(&[0x7C, 0x01, 0x19, 0x08, 0x09][..]));
        assert_eq!(rpu_nal(&[0, 0, 1, 0x02, 0x01, 0xAA]), None);
    }

    #[test]
    fn without_an_enhancement_layer_packets_pass_straight_through() {
        let mut m = Merger::default();
        let mut out = Vec::new();
        m.base(packet(1, &[1]), &mut out);
        m.base(packet(2, &[2]), &mut out);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn pairs_by_pts_whichever_comes_first() {
        let mut m = Merger {
            active: true,
            ..Merger::default()
        };
        let mut out = Vec::new();
        // Base first: held until its RPU arrives.
        m.base(packet(10, &[0, 0, 1, 0x26]), &mut out);
        assert!(out.is_empty());
        m.waiting.push_back((20, vec![0x7C, 0x01, 0xEE]));
        // RPU first: the base frame takes it at once, and the held one
        // (whose RPU never came) goes on before it.
        m.base(packet(20, &[0, 0, 1, 0x26]), &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].pts(), Some(10));
        assert_eq!(out[1].pts(), Some(20));
        assert!(
            out[1]
                .data()
                .unwrap()
                .ends_with(&[0, 0, 0, 1, 0x7C, 0x01, 0xEE])
        );
    }

    #[test]
    fn stops_waiting_after_a_while() {
        let mut m = Merger {
            active: true,
            ..Merger::default()
        };
        let mut out = Vec::new();
        for pts in 0..(MAX_HELD as i64 + 3) {
            m.base(packet(pts, &[0]), &mut out);
        }
        assert_eq!(out.len(), 3);
        m.finish(&mut out);
        assert_eq!(out.len(), MAX_HELD + 3);
    }
}
