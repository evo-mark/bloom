//! User operation (UO) masks: what a disc forbids the viewer to do at a
//! given point (skip a warning, seek in a trailer, open the menu...).
//!
//! libbluray enforces only "Menu Call" and "Title Search" itself, and its
//! `BD_EVENT_UO_MASK_CHANGED` reports only those two. The rest of the mask
//! comes from the playlist (`BDMV/PLAYLIST/xxxxx.mpls`): one for the whole
//! playlist (AppInfoPlayList) and one per play item, combined as libbluray
//! does. It's up to the player to honour them.

/// What the disc forbids right now. Empty: everything's allowed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct UoMask(u64);

/// A user operation a disc can forbid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uo {
    /// Top Menu.
    MenuCall,
    /// Playing a title of the viewer's choosing.
    TitleSearch,
    /// Jumping to a chosen chapter.
    ChapterSearch,
    /// Seeking.
    TimeSearch,
    /// Next chapter.
    SkipToNextPoint,
    /// Previous chapter.
    SkipToPrevPoint,
    PauseOn,
    PauseOff,
    /// Switching audio track.
    PrimaryAudioChange,
    AngleChange,
    /// Opening the pop-up menu.
    PopupOn,
    /// Turning subtitles on or off.
    PgEnableDisable,
    /// Switching subtitle track.
    PgChange,
}

impl Uo {
    /// Its bit, in the order the mask is stored on the disc (first bit
    /// read = most significant).
    fn bit(self) -> u32 {
        match self {
            Uo::MenuCall => 0,
            Uo::TitleSearch => 1,
            Uo::ChapterSearch => 2,
            Uo::TimeSearch => 3,
            Uo::SkipToNextPoint => 4,
            Uo::SkipToPrevPoint => 5,
            Uo::PauseOn => 8,
            Uo::PauseOff => 9,
            Uo::PrimaryAudioChange => 21,
            Uo::AngleChange => 23,
            Uo::PopupOn => 24,
            Uo::PgEnableDisable => 26,
            Uo::PgChange => 27,
        }
    }

    fn flag(self) -> u64 {
        1 << (63 - self.bit())
    }
}

impl UoMask {
    pub const NONE: UoMask = UoMask(0);

    /// From the 8 bytes of a `UO_mask_table`.
    pub fn from_bytes(bytes: [u8; 8]) -> Self {
        Self(u64::from_be_bytes(bytes))
    }

    /// From `BD_EVENT_UO_MASK_CHANGED`'s parameter (bit 0: Menu Call, bit
    /// 1: Title Search).
    pub fn from_event(param: u32) -> Self {
        let mut mask = Self::NONE;
        if param & 1 != 0 {
            mask.0 |= Uo::MenuCall.flag();
        }
        if param & 2 != 0 {
            mask.0 |= Uo::TitleSearch.flag();
        }
        mask
    }

    /// Forbidden by either.
    pub fn union(self, other: UoMask) -> UoMask {
        UoMask(self.0 | other.0)
    }

    pub fn blocks(self, uo: Uo) -> bool {
        self.0 & uo.flag() != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// A playlist's masks: its own, and each play item's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaylistUo {
    pub playlist: UoMask,
    pub items: Vec<UoMask>,
}

impl PlaylistUo {
    /// What's forbidden while play item `item` plays.
    pub fn at(&self, item: u32) -> UoMask {
        let item = self.items.get(item as usize).copied().unwrap_or_default();
        self.playlist.union(item)
    }

    /// Parse an `.mpls` file's masks (as libbluray's `mpls_parse.c` does).
    pub fn parse(mpls: &[u8]) -> Option<Self> {
        let u32_at = |at: usize| -> Option<u32> {
            Some(u32::from_be_bytes(mpls.get(at..at + 4)?.try_into().ok()?))
        };
        let u16_at = |at: usize| -> Option<u16> {
            Some(u16::from_be_bytes(mpls.get(at..at + 2)?.try_into().ok()?))
        };
        let mask_at = |at: usize| -> Option<UoMask> {
            Some(UoMask::from_bytes(mpls.get(at..at + 8)?.try_into().ok()?))
        };
        if mpls.get(0..4)? != b"MPLS" {
            return None;
        }
        // Header: type and version (8 bytes), three offsets, 20 reserved
        // bytes; then AppInfoPlayList: length (4), reserved (1), playback
        // type (1), playback count or reserved (2), the mask.
        let list_pos = u32_at(8)? as usize;
        let playlist = mask_at(40 + 8)?;
        // PlayList: length (4), reserved (2), item count (2), sub-path
        // count (2), then the items.
        let count = u16_at(list_pos + 6)?;
        let mut items = Vec::with_capacity(count.into());
        let mut at = list_pos + 10;
        for _ in 0..count {
            let len = u16_at(at)? as usize;
            if len < 18 {
                return None;
            }
            // Clip name (5), codec (4), flags (2), STC id (1), in and out
            // times (4 each), then the mask.
            items.push(mask_at(at + 2 + 20)?);
            at += 2 + len;
        }
        Some(Self { playlist, items })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `.mpls` with `playlist`'s mask and items with these masks.
    fn mpls(playlist: u64, items: &[u64]) -> Vec<u8> {
        let mut b = b"MPLS0300".to_vec();
        let list_pos: u32 = 40 + 4 + 14;
        b.extend(list_pos.to_be_bytes());
        b.extend([0; 8]); // mark and extension positions
        b.extend([0; 20]);
        // AppInfoPlayList, 14 bytes long.
        b.extend(14u32.to_be_bytes());
        b.extend([0, 1, 0, 0]);
        b.extend(playlist.to_be_bytes());
        b.extend([0; 2]);
        assert_eq!(b.len(), list_pos as usize);
        b.extend(0u32.to_be_bytes()); // length (unchecked)
        b.extend([0; 2]);
        b.extend((items.len() as u16).to_be_bytes());
        b.extend(0u16.to_be_bytes());
        for &mask in items {
            // A 34-byte item: 20 bytes, the mask, 6 more.
            b.extend(34u16.to_be_bytes());
            b.extend(b"00001M2TS");
            b.extend([0; 11]);
            b.extend(mask.to_be_bytes());
            b.extend([0; 6]);
        }
        b
    }

    const TIME_SEARCH: u64 = 1 << (63 - 3);
    const PAUSE_ON: u64 = 1 << (63 - 8);

    #[test]
    fn reads_the_playlists_and_items_masks() {
        let uo = PlaylistUo::parse(&mpls(PAUSE_ON, &[TIME_SEARCH, 0])).unwrap();
        let first = uo.at(0);
        assert!(first.blocks(Uo::TimeSearch));
        assert!(first.blocks(Uo::PauseOn));
        assert!(!first.blocks(Uo::SkipToNextPoint));
        let second = uo.at(1);
        assert!(!second.blocks(Uo::TimeSearch), "only the first item's");
        assert!(second.blocks(Uo::PauseOn), "the playlist's, throughout");
        assert_eq!(uo.at(7), uo.at(1), "unknown items get the playlist's");
    }

    #[test]
    fn rejects_other_files() {
        assert_eq!(PlaylistUo::parse(b"HDMV0200"), None);
        let mut short = mpls(0, &[0, 0]);
        short.truncate(short.len() - 20);
        assert_eq!(PlaylistUo::parse(&short), None);
    }

    #[test]
    fn the_events_two_bits() {
        let mask = UoMask::from_event(1);
        assert!(mask.blocks(Uo::MenuCall));
        assert!(!mask.blocks(Uo::TitleSearch));
        assert!(UoMask::from_event(2).blocks(Uo::TitleSearch));
        assert!(UoMask::from_event(0).is_empty());
    }
}
