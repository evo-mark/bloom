//! Reading and writing a song's tags (Edit tags, on a song's right-click
//! menu), with lofty: Vorbis comments in FLAC, Ogg and Opus, ID3v2 in MP3,
//! WAV and AIFF, MP4 atoms, APE and so on.
//!
//! Only the fields that were changed are written, so anything else in the
//! tag (a full release date, a comment, pictures) is kept as it was.

use std::path::Path;

use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::tag::items::Timestamp;
use lofty::tag::{ItemKey, Tag};

/// The fields Bloom shows and edits, as text (empty: not set).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub track: String,
    pub disc: String,
    pub year: String,
}

/// One of [`Tags`]'s fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Artist,
    AlbumArtist,
    Album,
    Track,
    Disc,
    Year,
}

impl Field {
    pub const ALL: [Field; 7] = [
        Field::Title,
        Field::Artist,
        Field::AlbumArtist,
        Field::Album,
        Field::Track,
        Field::Disc,
        Field::Year,
    ];

    /// Takes a whole number (only digits can be typed).
    pub fn numeric(self) -> bool {
        matches!(self, Field::Track | Field::Disc | Field::Year)
    }
}

impl Tags {
    pub fn get(&self, field: Field) -> &str {
        match field {
            Field::Title => &self.title,
            Field::Artist => &self.artist,
            Field::AlbumArtist => &self.album_artist,
            Field::Album => &self.album,
            Field::Track => &self.track,
            Field::Disc => &self.disc,
            Field::Year => &self.year,
        }
    }

    pub fn get_mut(&mut self, field: Field) -> &mut String {
        match field {
            Field::Title => &mut self.title,
            Field::Artist => &mut self.artist,
            Field::AlbumArtist => &mut self.album_artist,
            Field::Album => &mut self.album,
            Field::Track => &mut self.track,
            Field::Disc => &mut self.disc,
            Field::Year => &mut self.year,
        }
    }

    fn from_tag(tag: &Tag) -> Self {
        let text = |s: Option<std::borrow::Cow<'_, str>>| {
            s.map(|s| s.trim().to_string()).unwrap_or_default()
        };
        let number = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_default();
        Self {
            title: text(tag.title()),
            artist: text(tag.artist()),
            album_artist: tag
                .get_string(ItemKey::AlbumArtist)
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            album: text(tag.album()),
            track: number(tag.track()),
            disc: number(tag.disk()),
            year: number(tag.date().map(|d| u32::from(d.year)).filter(|y| *y > 0)),
        }
    }
}

/// Why tags couldn't be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagError {
    /// A number field holds something that isn't one.
    NotANumber(Field),
    /// Reading or writing the file failed.
    File(String),
}

/// `path`'s tags (all empty if it has none).
pub fn read(path: &Path) -> Result<Tags, String> {
    let file = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    Ok(file
        .primary_tag()
        .or_else(|| file.first_tag())
        .map(Tags::from_tag)
        .unwrap_or_default())
}

/// Write the fields that differ between `before` (as read) and `after`
/// to `path`'s main tag (making one if it has none).
pub fn write(path: &Path, before: &Tags, after: &Tags) -> Result<(), TagError> {
    // Numbers first, so nothing's written if one's wrong.
    for field in Field::ALL.into_iter().filter(|f| f.numeric()) {
        let value = after.get(field).trim();
        let fits = match field {
            Field::Year => value.parse::<u16>().is_ok(),
            _ => value.parse::<u32>().is_ok(),
        };
        if !value.is_empty() && !fits {
            return Err(TagError::NotANumber(field));
        }
    }
    let file = lofty::read_from_path(path).map_err(|e| TagError::File(e.to_string()))?;
    let tag_type = file.primary_tag_type();
    let (mut tag, before) = match file.primary_tag() {
        Some(tag) => (tag.clone(), before.clone()),
        // A new tag: everything shown goes in it, changed or not.
        None => (Tag::new(tag_type), Tags::default()),
    };
    for field in Field::ALL {
        let value = after.get(field).trim();
        if value == before.get(field).trim() {
            continue;
        }
        set(&mut tag, field, value);
    }
    tag.save_to_path(path, WriteOptions::default())
        .map_err(|e| TagError::File(e.to_string()))
}

/// Set `field` to `value` (checked already), or remove it if empty.
fn set(tag: &mut Tag, field: Field, value: &str) {
    let number = value.parse::<u32>().ok();
    let owned = value.to_string();
    match (field, value.is_empty()) {
        (Field::Title, true) => tag.remove_title(),
        (Field::Title, false) => tag.set_title(owned),
        (Field::Artist, true) => tag.remove_artist(),
        (Field::Artist, false) => tag.set_artist(owned),
        (Field::AlbumArtist, true) => tag.remove_key(ItemKey::AlbumArtist),
        (Field::AlbumArtist, false) => {
            tag.insert_text(ItemKey::AlbumArtist, owned);
        }
        (Field::Album, true) => tag.remove_album(),
        (Field::Album, false) => tag.set_album(owned),
        (Field::Track, true) => tag.remove_track(),
        (Field::Track, false) => tag.set_track(number.unwrap_or_default()),
        (Field::Disc, true) => tag.remove_disk(),
        (Field::Disc, false) => tag.set_disk(number.unwrap_or_default()),
        (Field::Year, true) => tag.remove_date(),
        (Field::Year, false) => tag.set_date(Timestamp {
            year: value.parse().unwrap_or_default(),
            ..Timestamp::default()
        }),
    }
}

/// Write the tags of a track imported from a CD (a new file, with no
/// tags yet), and its cover.
pub fn write_cd_tags(
    path: &Path,
    tags: &crate::audio_cd::Tags,
    cover: Option<Vec<u8>>,
) -> Result<(), String> {
    use lofty::picture::{Picture, PictureType};
    use lofty::tag::TagType;
    let mut tag = Tag::new(TagType::VorbisComments);
    tag.set_title(tags.title.clone());
    tag.set_artist(tags.artist.clone());
    tag.set_album(tags.album.clone());
    tag.insert_text(ItemKey::AlbumArtist, tags.album_artist.clone());
    tag.set_track(tags.track);
    tag.set_track_total(tags.tracks);
    tag.set_disk(tags.disc);
    tag.set_disk_total(tags.discs);
    if let Some(date) = &tags.date {
        tag.insert_text(ItemKey::RecordingDate, date.clone());
    }
    let ids = [
        (ItemKey::MusicBrainzReleaseId, &tags.release_id),
        (ItemKey::MusicBrainzReleaseGroupId, &tags.release_group_id),
        (ItemKey::MusicBrainzArtistId, &tags.artist_id),
        (ItemKey::MusicBrainzReleaseArtistId, &tags.album_artist_id),
        (ItemKey::MusicBrainzRecordingId, &tags.recording_id),
        (ItemKey::MusicBrainzTrackId, &tags.track_id),
    ];
    for (key, id) in ids {
        if let Some(id) = id {
            tag.insert_text(key, id.clone());
        }
    }
    if let Some(bytes) = cover {
        match Picture::from_reader(&mut bytes.as_slice()) {
            Ok(mut picture) => {
                picture.set_pic_type(PictureType::CoverFront);
                tag.push_picture(picture);
            }
            Err(e) => tracing::warn!(error = %e, "can't add the cover to an imported track"),
        }
    }
    let is_mp3 = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
    if is_mp3 {
        use lofty::id3::v2::{ExtendedTextFrame, Frame, Id3v2Tag};
        let mut id3 = Id3v2Tag::from(tag);
        // The disc's ID, as MusicBrainz Picard writes it.
        id3.insert(Frame::UserText(ExtendedTextFrame::new(
            lofty::TextEncoding::UTF8,
            "MusicBrainz Disc Id",
            tags.disc_id.clone(),
        )));
        return id3
            .save_to_path(path, WriteOptions::default())
            .map_err(|e| e.to_string());
    }
    // Vorbis comments take any field: the disc's ID too.
    let mut comments = lofty::ogg::VorbisComments::from(tag);
    comments.push("MUSICBRAINZ_DISCID".into(), tags.disc_id.clone());
    comments
        .save_to_path(path, WriteOptions::default())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A FLAC file with no audio: just its stream info.
    fn flac(dir: &Path) -> std::path::PathBuf {
        let mut bytes = b"fLaC".to_vec();
        // Last block, STREAMINFO, 34 bytes long.
        bytes.extend([0x80, 0, 0, 34]);
        let mut info = [0u8; 34];
        // Block sizes 4096.
        info[0..4].copy_from_slice(&[0x10, 0x00, 0x10, 0x00]);
        // 44100 Hz, 2 channels, 16 bits, no samples.
        info[10..14].copy_from_slice(&[0x0A, 0xC4, 0x42, 0xF0]);
        bytes.extend(info);
        let path = dir.join("song.flac");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bloom-tags-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_a_cd_tracks_tags() {
        use lofty::file::AudioFile;
        use lofty::ogg::OggPictureStorage;
        let dir = scratch().join("cd");
        std::fs::create_dir_all(&dir).unwrap();
        let path = flac(&dir);
        let mut cover = Vec::new();
        image::RgbImage::new(2, 2)
            .write_to(
                &mut std::io::Cursor::new(&mut cover),
                image::ImageFormat::Png,
            )
            .unwrap();
        let tags = crate::audio_cd::Tags {
            title: "One".into(),
            artist: "A".into(),
            album: "Album".into(),
            album_artist: "A".into(),
            track: 3,
            tracks: 12,
            disc: 1,
            discs: 1,
            date: Some("1999-05-01".into()),
            disc_id: "DISC-".into(),
            release_id: Some("rel".into()),
            ..Default::default()
        };
        write_cd_tags(&path, &tags, Some(cover)).unwrap();
        let read_back = read(&path).unwrap();
        assert_eq!(read_back.title, "One");
        assert_eq!(read_back.track, "3");
        assert_eq!(read_back.album_artist, "A");
        let file = lofty::flac::FlacFile::read_from(
            &mut std::fs::File::open(&path).unwrap(),
            lofty::config::ParseOptions::new(),
        )
        .unwrap();
        let comments = file.vorbis_comments().unwrap();
        assert_eq!(comments.get("MUSICBRAINZ_DISCID"), Some("DISC-"));
        assert_eq!(comments.get("MUSICBRAINZ_ALBUMID"), Some("rel"));
        assert_eq!(file.pictures().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_an_mp3_cd_tracks_tags() {
        use lofty::file::TaggedFileExt;
        let dir = scratch().join("cd-mp3");
        std::fs::create_dir_all(&dir).unwrap();
        // A few silent MPEG-1 Layer III frames (128 kbit/s, 44.1 kHz:
        // 417 bytes each).
        let path = dir.join("01 One.mp3");
        let mut frame = vec![0xFF, 0xFB, 0x90, 0x64];
        frame.resize(417, 0);
        std::fs::write(&path, frame.repeat(8)).unwrap();
        let tags = crate::audio_cd::Tags {
            title: "One".into(),
            artist: "A".into(),
            album: "Album".into(),
            album_artist: "A".into(),
            track: 3,
            tracks: 12,
            disc: 1,
            discs: 1,
            disc_id: "DISC-".into(),
            ..Default::default()
        };
        write_cd_tags(&path, &tags, None).unwrap();
        let read_back = read(&path).unwrap();
        assert_eq!(read_back.title, "One");
        assert_eq!(read_back.track, "3");
        assert_eq!(read_back.album, "Album");
        let file = lofty::read_from_path(&path).unwrap();
        let id3 = file.primary_tag().unwrap();
        assert_eq!(id3.tag_type(), lofty::tag::TagType::Id3v2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_only_what_changed() {
        let dir = scratch();
        let path = flac(&dir);
        assert_eq!(read(&path).unwrap(), Tags::default());

        let first = Tags {
            title: "Main Offender".into(),
            artist: "The Hives".into(),
            album_artist: "The Hives".into(),
            album: "Veni Vidi Vicious".into(),
            track: "3".into(),
            disc: "1".into(),
            year: "2000".into(),
        };
        write(&path, &Tags::default(), &first).unwrap();
        assert_eq!(read(&path).unwrap(), first);

        // A full date, set elsewhere, is kept while the title changes.
        let mut file = lofty::read_from_path(&path).unwrap();
        let tag = file.primary_tag_mut().unwrap();
        tag.insert_text(ItemKey::RecordingDate, "2000-04-10".into());
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        let mut second = first.clone();
        second.title = "Hate to Say I Told You So".into();
        second.disc.clear();
        write(&path, &first, &second).unwrap();
        assert_eq!(read(&path).unwrap(), second);
        let file = lofty::read_from_path(&path).unwrap();
        let tag = file.primary_tag().unwrap();
        assert_eq!(tag.get_string(ItemKey::RecordingDate), Some("2000-04-10"));
        assert_eq!(tag.disk(), None, "emptied fields are removed");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn numbers_must_be_numbers() {
        let dir = scratch().join("numbers");
        std::fs::create_dir_all(&dir).unwrap();
        let path = flac(&dir);
        let before = std::fs::read(&path).unwrap();
        let after = Tags {
            title: "Walk Idiot Walk".into(),
            track: "two".into(),
            ..Tags::default()
        };
        assert_eq!(
            write(&path, &Tags::default(), &after),
            Err(TagError::NotANumber(Field::Track))
        );
        let year = Tags {
            year: "99999".into(),
            ..Tags::default()
        };
        assert_eq!(
            write(&path, &Tags::default(), &year),
            Err(TagError::NotANumber(Field::Year))
        );
        assert_eq!(std::fs::read(&path).unwrap(), before, "nothing written");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
