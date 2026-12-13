//! GnuDB (gnudb.org, freedb's successor): track names for audio CDs that
//! MusicBrainz doesn't know (or can't be reached for), over the CDDB
//! protocol's HTTP form.
//!
//! A disc is found by its CDDB ID and table of contents. GnuDB only answers
//! clients that say who they are: Bloom gives the project's address, never
//! the user's. Entries are text, but many also name the MusicBrainz
//! release they match and link to its cover, in comments
//! ([`musicbrainz_release`], [`cover_url`]).

use std::collections::BTreeMap;
use std::time::Duration;

use bloom_media::cd::{SECTORS_PER_SEC, Toc};

use crate::audio_cd::{Release, ReleaseTrack};

const URL: &str = "https://gnudb.gnudb.org/~cddb/cddb.cgi";
/// Who's asking, as CDDB's `hello` wants it: the user and host of the
/// project's email address (bloom@evomark.co.uk), then the program.
const HELLO_USER: &str = "bloom";
const HELLO_HOST: &str = "evomark.co.uk";
/// The protocol level whose answers are UTF-8.
const PROTO: &str = "6";
const PREGAP: u32 = 150;

/// `cddb query`'s arguments: the ID, the tracks' starts and the disc's
/// length in seconds.
fn query_command(toc: &Toc) -> String {
    let mut parts = vec![
        "cddb".to_string(),
        "query".to_string(),
        format!("{:08x}", toc.cddb_id()),
        toc.tracks.len().to_string(),
    ];
    parts.extend(toc.tracks.iter().map(|t| (t.start + PREGAP).to_string()));
    parts.push(((toc.lead_out + PREGAP) / SECTORS_PER_SEC).to_string());
    parts.join(" ")
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .new_agent()
}

/// Send a CDDB command; the answer's text.
fn command(cmd: &str) -> Result<String, String> {
    let version = env!("CARGO_PKG_VERSION");
    let hello = format!("{HELLO_USER} {HELLO_HOST} Bloom {version}");
    let mut resp = agent()
        .get(URL)
        .header("User-Agent", format!("Bloom/{version}"))
        .query("cmd", cmd)
        .query("hello", &hello)
        .query("proto", PROTO)
        .call()
        .map_err(|e| e.to_string())?;
    match resp.status().as_u16() {
        200 => resp.body_mut().read_to_string().map_err(|e| e.to_string()),
        s => Err(format!("GnuDB answered HTTP {s}")),
    }
}

/// GnuDB's entry for the disc: its text (as kept), `""` if there's none.
/// Slow: not on the UI thread.
pub fn fetch(toc: &Toc) -> Result<String, String> {
    let found = command(&query_command(toc))?;
    let Some((category, id)) = first_match(&found)? else {
        return Ok(String::new());
    };
    let entry = command(&format!("cddb read {category} {id}"))?;
    match code(&entry) {
        Some(210) => Ok(entry),
        _ => Err(format!(
            "GnuDB: {}",
            entry.lines().next().unwrap_or_default()
        )),
    }
}

/// The answer's status code.
fn code(answer: &str) -> Option<u32> {
    answer.lines().next()?.get(..3)?.parse().ok()
}

/// The category and ID of the best match in a `cddb query` answer (an
/// exact one first), `None` if there's none.
fn first_match(answer: &str) -> Result<Option<(String, String)>, String> {
    let mut lines = answer.lines();
    let first = lines.next().unwrap_or_default();
    let fields = |line: &str| {
        let mut words = line.splitn(3, char::is_whitespace);
        let (category, id) = (words.next()?.to_string(), words.next()?.to_string());
        Some((category, id, words.next().unwrap_or_default().to_string()))
    };
    let found = match code(answer) {
        // One exact match, on this line.
        Some(200) => fields(first.get(4..).unwrap_or_default()),
        // Several (exact, or close), listed until ".".
        Some(210 | 211) => lines.take_while(|l| l.trim() != ".").find_map(fields),
        Some(202) => None,
        _ => return Err(format!("GnuDB: {first}")),
    };
    match found {
        // A refusal dressed as a match: "data … 500 Unknown application /
        // developer email for Bloom …" (the program isn't registered).
        Some((_, _, title)) if title.starts_with("500 ") => Err(format!("GnuDB: {title}")),
        found => Ok(found.map(|(category, id, _)| (category, id))),
    }
}

/// The MusicBrainz release an entry names (its `# Artid:` comment), if it
/// names one.
pub fn musicbrainz_release(entry: &str) -> Option<String> {
    comment(entry, "Artid").filter(|id| is_mbid(id))
}

/// The picture of the disc's cover an entry links to (its `# Cover:`
/// comment), if it has one: https only.
pub fn cover_url(entry: &str) -> Option<String> {
    comment(entry, "Cover")
        .filter(|url| url.starts_with("https://") && !url.contains(char::is_whitespace))
}

/// The value of a `# Key: value` comment in an entry's header.
fn comment(entry: &str, key: &str) -> Option<String> {
    entry.lines().find_map(|line| {
        let rest = line.strip_prefix('#')?.trim_start();
        let value = rest.strip_prefix(key)?.strip_prefix(':')?.trim();
        (!value.is_empty()).then(|| value.to_owned())
    })
}

/// A MusicBrainz ID: a UUID (`121c53ab-e4c8-3f5f-b972-0863e0fed894`).
fn is_mbid(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// An entry (from [`fetch`]) as a release, for a disc of `track_count`
/// tracks. `None` if it's empty.
pub fn release(entry: &str, track_count: usize) -> Option<Release> {
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    for line in entry.lines().skip(1) {
        if line.trim() == "." {
            break;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        // Long values carry on in lines of the same key.
        fields.entry(key.to_string()).or_default().push_str(value);
    }
    let title = fields.get("DTITLE")?.trim();
    // "Artist / Album"; just one name: both.
    let (artist, album) = match title.split_once(" / ") {
        Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
        None => (title.to_string(), title.to_string()),
    };
    let various = ["various", "various artists"].contains(&artist.to_lowercase().as_str());
    let tracks = (0..track_count)
        .map(|i| {
            let text = fields
                .get(&format!("TTITLE{i}"))
                .map(|t| t.trim().to_string())
                .unwrap_or_default();
            // A compilation's tracks name their own artists: "Artist / Title".
            let (artist, title) = match text.split_once(" / ").filter(|_| various) {
                Some((a, t)) => (a.trim().to_string(), t.trim().to_string()),
                None => (artist.clone(), text),
            };
            ReleaseTrack {
                title,
                artist,
                artist_id: None,
                recording_id: None,
                track_id: None,
            }
        })
        .collect();
    let year = fields
        .get("DYEAR")
        .map(|y| y.trim().to_string())
        .filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()));
    Some(Release {
        id: None,
        title: album,
        artist,
        artist_id: None,
        date: year,
        release_group: None,
        disc: 1,
        discs: 1,
        tracks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bloom_media::cd::TocEntry;

    fn toc() -> Toc {
        // The Geneva CD's (Further, 1997).
        let starts = [
            0, 14490, 29822, 43710, 62117, 78007, 99972, 116142, 137760, 152215, 168045, 183075,
        ];
        Toc {
            tracks: starts
                .iter()
                .enumerate()
                .map(|(i, &start)| TocEntry {
                    number: i as u8 + 1,
                    start,
                    audio: true,
                })
                .collect(),
            lead_out: 206997,
        }
    }

    #[test]
    fn makes_cddb_ids() {
        // 12 tracks, 2759 s from the first (at 2 s) to the lead-out.
        let id = toc().cddb_id();
        assert_eq!(id & 0xff, 12);
        assert_eq!((id >> 8) & 0xffff, 2759);
        let query = query_command(&toc());
        assert!(query.starts_with(&format!("cddb query {id:08x} 12 150 14640 ")));
        assert!(query.ends_with(" 183225 2761"));
    }

    #[test]
    fn reads_query_answers() {
        assert_eq!(
            first_match("200 rock 9a0acc0c Geneva / Further\n").unwrap(),
            Some(("rock".into(), "9a0acc0c".into()))
        );
        let several = "210 Found exact matches, list follows (until terminating `.')\n\
                       misc 9a0acc0c Geneva / Further\nrock 9a0acc0c Geneva / Further\n.\n";
        assert_eq!(
            first_match(several).unwrap(),
            Some(("misc".into(), "9a0acc0c".into()))
        );
        assert_eq!(first_match("202 No match found\n").unwrap(), None);
        // What it says to a program it doesn't know.
        let refused = "210 Found exact matches, list follows (until terminating `.')\n\
                       data 900ac211 500 Unknown application / developer email for Bloom 0.1.0\n.\n";
        assert!(first_match(refused).is_err());
        assert!(first_match("403 Database entry is corrupt\n").is_err());
    }

    #[test]
    fn reads_entries() {
        let entry = "210 rock 9a0acc0c CD database entry follows (until terminating `.')\n\
                     # xmcd\nDISCID=9a0acc0c\nDTITLE=Geneva / Further\nDYEAR=1997\n\
                     TTITLE0=Temporary Wings\nTTITLE1=Into the Blue, and a very long\n\
                     TTITLE1= title\nEXTD=\n.\n";
        let release = release(entry, 2).unwrap();
        assert_eq!(release.artist, "Geneva");
        assert_eq!(release.title, "Further");
        assert_eq!(release.date.as_deref(), Some("1997"));
        assert_eq!(
            release.tracks[1].title,
            "Into the Blue, and a very long title"
        );
        assert!(super::release("", 2).is_none());
    }

    #[test]
    fn splits_compilation_tracks() {
        let entry = "210 misc 1 x\nDTITLE=Various / Hits\nTTITLE0=Artist A / Song\n.\n";
        let release = release(entry, 1).unwrap();
        assert_eq!(release.tracks[0].artist, "Artist A");
        assert_eq!(release.tracks[0].title, "Song");
    }

    /// Asks GnuDB about the CD in /dev/sr0 (nothing's kept): `cargo test -p
    /// bloom gnudb_live -- --ignored --nocapture`.
    #[test]
    fn reads_musicbrainz_comments() {
        let entry = "210 data 900ac788 CD database entry follows (until terminating `.')\n\
                     # xmcd\n#\n# Disc length: 2761 seconds\n\
                     # Cover: https://coverartarchive.org/release/121c53ab-e4c8-3f5f-b972-0863e0fed894/20939412397-500.jpg\n\
                     # Artid: 121c53ab-e4c8-3f5f-b972-0863e0fed894\n#\nDISCID=900ac70c\n.\n";
        assert_eq!(
            musicbrainz_release(entry).as_deref(),
            Some("121c53ab-e4c8-3f5f-b972-0863e0fed894")
        );
        assert!(cover_url(entry).unwrap().ends_with("20939412397-500.jpg"));
        // Not every entry has them, and only proper ones count.
        assert_eq!(musicbrainz_release("# xmcd\nDTITLE=A / B\n"), None);
        assert_eq!(musicbrainz_release("# Artid: ../../etc\n"), None);
        assert_eq!(cover_url("# Cover: http://example.com/a.jpg\n"), None);
    }

    /// GnuDB itself, for the disc in [`toc`] (no drive needed): checks
    /// it answers Bloom (it refuses programs it hasn't approved) and that
    /// the entry reads. `cargo test -p bloom gnudb_live_known_disc --
    /// --ignored --nocapture`.
    #[test]
    #[ignore]
    fn gnudb_live_known_disc() {
        let entry = fetch(&toc()).expect("GnuDB answers");
        let release = release(&entry, 12).expect("an entry for the disc");
        println!("{release:#?}");
        assert_eq!(release.title, "Further");
        assert_eq!(release.artist, "Geneva");
        assert_eq!(release.tracks.len(), 12);
        assert_eq!(release.tracks[0].title, "Temporary Wings");
    }

    #[test]
    #[ignore]
    fn gnudb_live() {
        let toc = bloom_media::cd::read_toc(std::path::Path::new("/dev/sr0")).unwrap();
        println!("{:08x} {}", toc.cddb_id(), query_command(&toc));
        let entry = fetch(&toc).unwrap();
        println!("{entry}");
        println!("{:#?}", release(&entry, toc.audio_tracks().len()));
    }
}
