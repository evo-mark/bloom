---
description: "Play audio CDs on Linux with Bloom, and rip them to FLAC or MP3 with MusicBrainz track names, covers and AccurateRip verification."
---

# Audio CDs

Put a music CD in your drive and **Audio CD** appears in the sidebar, and Bloom shows the CD's tracks (unless you're watching something, or the CD was already in when Bloom started: then click **Audio CD** to see them).

![An audio CD's page: its cover, album, artist, year and length, the Play, Import and Eject buttons and the track list, with a track playing and its waveform on the seek bar](/screenshots/audio-cd.png){.screenshot}

## Track names and covers

Bloom looks the CD up on [MusicBrainz](https://musicbrainz.org) for its album, artist and track names, with its cover from the [Cover Art Archive](https://coverartarchive.org). If MusicBrainz doesn't know the CD, Bloom asks [GnuDB](https://gnudb.org) instead, and then looks for a cover on TheAudioDB. Only the CD's table of contents (its track lengths) is sent, never anything about you. Each CD is looked up once: the answer is kept for next time.

If neither can be reached, the tracks show as **Track 1**, **Track 2** and so on, with **Try again** to look them up once you're back online.

## Playing

Click **Play** to play the CD from the start, or click a track to play from there. A CD plays like an album from your library, with the same controller at the bottom of the window.

### Waveforms

A drive can't read a track for its waveform while it's also playing it, so Bloom reads the whole disc once in the background after you put it in, while the drive is idle. A track's waveform shows on the seek bar once it's been read. Until then the bar is plain. Reading takes a few minutes for a whole album, and Bloom remembers the result, so a disc you've put in before has its waveforms straight away. If you play from the disc or import it, Bloom stops reading and carries on from where it left off once the drive is free. Switching off **Show waveform** in Settings → Media → Audio stops it altogether.

## Importing into your music library

Click **Import** to copy the whole CD into your music library. If you have more than one music folder, Bloom asks which one; if you haven't chosen any yet, add one in **Settings → Media → Library** first. The CD is saved in a folder for its artist, with a folder for the album inside, and one file per track, named like `01 Track Title.flac`. The files are tagged with the names Bloom found, the cover and the CD's MusicBrainz ID, so they appear in the [Music tab](./music) straight away.

To import only some tracks, select them and right-click:

- Click a track to select it, <kbd>Ctrl</kbd>+click to add or remove others, and <kbd>Shift</kbd>+click to select a run of tracks.
- Right-click to **Import track** (or **Import** the selected tracks), **Play the selected tracks**, **Play from here**, or **Select all**.

You can carry on using Bloom while it imports, though the CD itself can't be played until it's done. Click **Cancel** to stop.

### Checking the import

Bloom checks every imported track against [AccurateRip](http://www.accuraterip.com), a database of other people's rips of the same CD, and marks each track once it's done. Point at a mark to see what it means.

- A **teal tick** means the track matches other people's rips exactly, so it's a perfect copy. The tooltip says how many rips agree.
- A **red warning** means it doesn't match. It may have been misread, perhaps because of a scratch, or your pressing of the CD may simply be new to AccurateRip.
- A **grey tick** means the track was imported, but there was nothing to check it against: AccurateRip doesn't know this CD.

The first time you import with a drive, Bloom measures its read offset (every drive reads a little early or late), which takes a moment longer. It remembers the result for that model of drive, and every import is corrected for it, so your files match other people's.

### Import settings

In **Settings → Media → Audio**, under **Audio CDs**:

| Setting | What it does |
|---|---|
| **Import** | **Secure** reads the CD with error correction, reading again wherever it's unsure, so scratches don't turn into clicks. It takes around a quarter of an hour for a full CD. **Fast** reads straight through in a few minutes and suits clean discs: any track that doesn't match AccurateRip is read again, securely. |
| **Format** | **FLAC** (the default) keeps every detail of the CD, at about half its size. **MP3, 320 kbit/s** and **MP3, V0** make smaller files that play almost anywhere. V0 sounds just as good as 320 in smaller files. |

## Ejecting

Click **Eject** on the CD's page, or press <kbd>Ctrl</kbd>+<kbd>E</kbd>.
