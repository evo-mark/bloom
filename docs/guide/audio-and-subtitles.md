---
description: "Choose audio tracks and subtitles in Bloom: a disc's own subtitle tracks, subtitle files and OpenSubtitles search, plus picture and sound details."
---

# Audio and subtitles

The **Audio** (waveform) and **Subtitles** buttons on the control bar open a panel with four tabs: **Playback** (see [Speed, reverse and sleep timer](./playing#speed-reverse-and-sleep-timer)), **Video**, **Audio** and **Subtitles**.

For a quicker choice, right-click the picture. **Audio** has **Mute** and a **Track** submenu listing the soundtracks; **Subtitles** has **Off** and a **Track** submenu listing the subtitle tracks.

While Settings → Privacy → **Save recently played items** is on, Bloom remembers the soundtrack and subtitles you pick for each disc or video. They come back when you carry on watching, and whenever you play the same video file again.

## Video

The Video tab shows details about the picture: its codec, resolution and frame rate.

## Audio

### Choosing a soundtrack

Under **Disc audio**, pick any of the disc's soundtracks, such as another language or the director's commentary. <kbd>L</kbd> moves on to the next one (and round to the first), naming it in the top-right corner.

### Adding a separate audio file

You can play an audio file alongside the film, for example a commentary or a dub you have as a separate file.

1. Under **Secondary audio**, click **Add audio file…** and choose the file.
2. If it's out of step with the picture, adjust **Offset** until it lines up.
3. Use **Volume** to balance it against the disc's own sound.

### Choosing speakers or headphones

To change where the sound plays, go to **Settings → Media → Audio** and choose a **Device output**. **System default** follows your computer's sound settings.

## Subtitles

### Disc subtitles

Pick any of the disc's subtitle tracks from the Subtitles tab, or turn them off. <kbd>S</kbd> moves on to the next one (and round to off), naming it in the top-right corner.

### Subtitle files

Click **Open subtitle file…** to show subtitles from a file on your computer. Bloom reads SubRip (`.srt`), SubStation Alpha (`.ssa`, `.ass`) and MicroDVD (`.sub`) files.

When you play a video file, Bloom also looks in its folder for a subtitle file named after it, such as `Film.srt` or `Film.en.srt`, and adds the best match for your [preferred languages](./settings#subtitles) to the Subtitles tab. Text subtitles are drawn in the font, size, colours and position chosen in [Settings → Subtitles](./settings#subtitles).

### Searching OpenSubtitles

Bloom can search [opensubtitles.com](https://www.opensubtitles.com) and download subtitles for you. Click **Search OpenSubtitles…**, type the film's name and press <kbd>Enter</kbd>, then pick a result. Results are limited to your first [preferred subtitle language](./settings#subtitles) (your system's language unless you've changed it): click the language chip to search every language instead.

This needs a free OpenSubtitles API key:

1. Create an account at [opensubtitles.com](https://www.opensubtitles.com) and create an API consumer to get a key.
2. Open Bloom's settings file, `~/.config/bloom/config.toml`, in a text editor (create it if it doesn't exist) and add:

   ```toml
   [opensubtitles]
   api_key = "your key here"
   ```

3. Save the file and restart Bloom.

Downloads count towards your OpenSubtitles daily allowance.
