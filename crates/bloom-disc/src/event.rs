//! Typed view of libbluray's `BD_EVENT` (see `bd_event_e` in `bluray.h`).

/// Navigation / playback event emitted by libbluray.
///
/// Stream numbers are 1-based as in libbluray; `None` means "no stream".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Fatal error; playback cannot continue.
    Error,
    /// Reading an aligned unit failed; the next read tries the next block.
    ReadError,
    /// Stream is encrypted and could not be decrypted (missing/invalid keys).
    Encrypted,

    Angle(u32),
    /// Current title, 1..N (0 = top menu).
    Title(u32),
    /// Current playlist (`xxxxx.mpls`).
    Playlist(u32),
    PlayItem(u32),
    Chapter(u32),
    PlayMark(u32),
    EndOfTitle,

    AudioStream(Option<u32>),
    IgStream(u32),
    PgTextStStream(Option<u32>),
    PipPgTextStStream(Option<u32>),
    SecondaryAudioStream(Option<u32>),
    SecondaryVideoStream(Option<u32>),
    PgTextStEnabled(bool),
    PipPgTextStEnabled(bool),
    SecondaryAudioEnabled(bool),
    SecondaryVideoEnabled(bool),
    /// `false` = PiP, `true` = fullscreen.
    SecondaryVideoFullscreen(bool),

    /// Playlist playback stopped; decoders should be flushed.
    PlaylistStop,
    /// New timestamp (45 kHz); decoders should reset timing.
    Discontinuity(u32),
    /// New media time (45 kHz); decoders should be flushed.
    Seek(u32),
    /// Still frame on/off: hold the last decoded frame.
    Still(bool),
    /// Still for N seconds (0 = infinite).
    StillTime(u32),
    SoundEffect(u32),
    /// Nothing to output (menu idle, BD-J busy, …): the caller should sleep
    /// briefly and keep polling.
    Idle,
    /// Pop-up menu available.
    PopupAvailable(bool),
    /// Interactive menu visible.
    MenuActive(bool),
    /// `true` = 3D.
    Stereoscopic(bool),
    KeyInterestTable(u32),
    UoMaskChanged(u32),

    /// Event id unknown to this version of Bloom.
    Unknown {
        id: u32,
        param: u32,
    },
}

impl Event {
    pub(crate) fn from_raw(id: u32, param: u32) -> Option<Self> {
        let flag = param != 0;
        let opt8 = |p: u32| (p != 0xff).then_some(p);
        let opt12 = |p: u32| (p != 0xfff).then_some(p);
        Some(match id {
            0 => return None, // BD_EVENT_NONE
            1 => Event::Error,
            2 => Event::ReadError,
            3 => Event::Encrypted,
            4 => Event::Angle(param),
            5 => Event::Title(param),
            6 => Event::Playlist(param),
            7 => Event::PlayItem(param),
            8 => Event::Chapter(param),
            9 => Event::PlayMark(param),
            10 => Event::EndOfTitle,
            11 => Event::AudioStream(opt8(param)),
            12 => Event::IgStream(param),
            13 => Event::PgTextStStream(opt12(param)),
            14 => Event::PipPgTextStStream(opt12(param)),
            15 => Event::SecondaryAudioStream(opt8(param)),
            16 => Event::SecondaryVideoStream(opt8(param)),
            17 => Event::PgTextStEnabled(flag),
            18 => Event::PipPgTextStEnabled(flag),
            19 => Event::SecondaryAudioEnabled(flag),
            20 => Event::SecondaryVideoEnabled(flag),
            21 => Event::SecondaryVideoFullscreen(param == 0xf),
            22 => Event::PlaylistStop,
            23 => Event::Discontinuity(param),
            24 => Event::Seek(param),
            25 => Event::Still(flag),
            26 => Event::StillTime(param),
            27 => Event::SoundEffect(param),
            28 => Event::Idle,
            29 => Event::PopupAvailable(flag),
            30 => Event::MenuActive(flag),
            31 => Event::Stereoscopic(flag),
            32 => Event::KeyInterestTable(param),
            33 => Event::UoMaskChanged(param),
            id => Event::Unknown { id, param },
        })
    }

    /// Events after which queued stream data is stale and the decoder
    /// pipeline must be flushed. (`Discontinuity` is *not* one: data keeps
    /// flowing, only timestamps jump, which the presentation clock handles.)
    pub fn requires_flush(&self) -> bool {
        matches!(self, Event::PlaylistStop | Event::Seek(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_raw_events() {
        assert_eq!(Event::from_raw(0, 0), None);
        assert_eq!(Event::from_raw(5, 0), Some(Event::Title(0)));
        assert_eq!(Event::from_raw(11, 0xff), Some(Event::AudioStream(None)));
        assert_eq!(Event::from_raw(13, 2), Some(Event::PgTextStStream(Some(2))));
        assert_eq!(Event::from_raw(30, 1), Some(Event::MenuActive(true)));
        assert!(matches!(
            Event::from_raw(99, 7),
            Some(Event::Unknown { id: 99, param: 7 })
        ));
    }
}
