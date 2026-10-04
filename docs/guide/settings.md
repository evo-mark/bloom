# Settings

Open Settings from the **⋯** menu at the top left, or press <kbd>Ctrl</kbd>+<kbd>,</kbd>. Settings are grouped into pages down the left. Point at the **ⓘ** beside a setting to see what it does.

Changes take effect straight away and are saved automatically.

## App

### General

| Setting | What it does |
|---|---|
| **Language** | The language Bloom's menus are shown in: English (British) or English (US). |
| **Theme** | **Dark**, **Light**, or **System** to follow your desktop's light or dark setting. |

Under **Advanced Options** at the bottom of the page, **Reset all settings** puts every setting back to how it was when you first installed Bloom. Your keys, your history and your OpenSubtitles key are kept.

### Interface

| Setting | What it does |
|---|---|
| **Auto-hide controls** | When the playback controls hide by themselves after the pointer stops moving: **Always**, **In Fullscreen Only** or **Never**. |
| **Hide after** | How many seconds the pointer must stay still before the controls hide. At 0 seconds they hide as soon as it stops. |
| **Minimise to tray on close** | Off by default. When it's on, closing the window leaves Bloom running as an icon in the panel's tray. Music carries on playing, and a film pauses (unless the mini-player is showing it). Hover over the icon to see what's playing, click it to bring the window back, or right-click it to play, pause, skip, stop or quit. If the panel has no tray, closing the window quits as usual. |
| **Pause video when minimised** | Under **Advanced Options**. Pauses the film while Bloom's window is minimised and carries on when you bring it back. It does nothing while the mini-player is open, so the film you're watching there keeps playing. |

::: info Coming soon
The **Window** settings (keep on top, filename in title, remember size and position, resize to fit video), **Start in compact mode** and **Check for updates automatically** can already be set, but don't do anything yet.
:::

## Media

### Playback

| Setting | What it does |
|---|---|
| **Restart playback** | Whether Bloom carries on with the last disc when it opens: **Always**, **Ask** (you choose each time) or **Never**. Unless it's **Never**, your queues are kept too: the song you were listening to comes back paused where you left it, with the songs queued after it, and a restored film brings back the discs and folders queued after it. |
| **When something is playing** | What choosing another song while one plays, or another disc or folder while a film plays, does: **Play immediately**, **Add to queue** (the default: it plays next, after anything already queued), **Ask** (you choose each time) or **Ignore**. Songs and videos have separate queues. |
| **Queue entire album** | When you play a song from an album, queue the rest of the album after it, so the album plays on from there. Songs you've queued yourself play after the album. On by default. |
| **Blu-ray region** | The region Bloom tells Blu-ray discs it's in. **Automatic** (the default) starts with your country's region; if a disc stops at a region warning, Bloom plays it again in the next region and remembers which one the disc needs. Or choose **A** (the Americas, East Asia), **B** (Europe, Africa, Oceania) or **C** (Central and South Asia, China, Russia). 4K discs have no region. Takes effect the next time you open a disc. |
| **Unlock drive for 4K discs** | When a 4K disc can't be read because the drive isn't in LibreDrive mode, switch it on with MakeMKV and carry on: **Always**, **Ask** (you choose each time) or **Never**. Needs MakeMKV installed. See [Your drive needs LibreDrive mode](./keys#your-drive-needs-libredrive-mode). |
| **AACS key file** and **BD+ files** | Your decryption keys. See [Adding your keys](./keys). |

### Video

| Setting | What it does |
|---|---|
| **Smooth motion** | Makes movement look smoother, especially when the camera pans across a scene. Turn it off if the picture looks blurry to you. |
| **HDR tone mapping** | 4K Ultra HD discs are made for screens far brighter than most. This fits their brightness and colour to your display, so they don't look washed out. **Automatic** suits most films; **Filmic** and **Bright** are softer and brighter alternatives. |

Under **Advanced Options**:

| Setting | What it does |
|---|---|
| **Adapt to each scene** | Measures how bright each scene really is, so dark scenes aren't dimmed for highlights they don't have. |
| **Use Dolby Vision** | On discs with Dolby Vision, follows the brightness information it gives for every scene, so each is fitted to your display as the film-makers intended. Turn it off to fit the picture the same way as discs without it. |
| **Highlight contrast** | Brings back fine detail in bright highlights. Higher is crisper, but can look sharpened. |
| **Colour fitting** | How very saturated HDR colours are brought within what your display shows. |
| **HDR processing** | Whether HDR video is converted on the graphics card (faster, better) or the processor. Bloom uses the processor automatically if the graphics card can't, but then only the basic curve is available, and **Adapt to each scene**, **Use Dolby Vision** and **Highlight contrast** have no effect. |

### Audio

| Setting | What it does |
|---|---|
| **Audio folders** | Folders where you keep your music, shown in the [Music tab](./music). Click **Add Folders…** and choose one or more. Bloom also looks in their subfolders. |
| **Show audio types** | Which types of audio file found in those folders to show, such as FLAC or WAV, with how many of each there are. Every type is shown until you untick it. |
| **Download missing artwork** | When an album has no cover in its folder or files, or an artist has no picture, look for one on [TheAudioDB](https://www.theaudiodb.com). Only album and artist names are sent. On by default. |
| **Show waveform** | While music plays, draw the track's waveform on the seek bar, turning teal as it plays. On by default. |
| **Device output** | The speakers or headphones Bloom plays through. **System default** follows your computer's sound settings. |
| **Normalise volume** | Play every song at the same loudness, so quiet and loud recordings sound alike. Off by default. Switching it while a song plays takes effect straight away. Films aren't affected. |

## System

### Performance

| Setting | What it does |
|---|---|
| **Hardware video decoding** | Decodes video on your graphics card, which uses far less of the processor, especially for 4K discs. Bloom falls back to the processor by itself for video the card can't decode. Turn it off if the picture shows glitches. A change takes effect from the next seek or title. |

### Recording

| Setting | What it does |
|---|---|
| **Screenshot folder** | Where screenshots are saved. Click **Use Default** to go back to the Bloom folder in your Pictures. |

## The settings file

Bloom saves your settings in `~/.config/bloom/config.toml`. You don't normally need to edit it, but a few things can only be set there, such as your [OpenSubtitles API key](./audio-and-subtitles#searching-opensubtitles) and your preferred disc languages:

```toml
[player]
region = "auto"           # Blu-ray region: auto, A, B or C
audio_language = "eng"    # preferred soundtrack language
subtitle_language = "eng" # preferred subtitle language
menu_language = "eng"     # preferred menu language
```

Languages use three-letter codes, such as `eng` (English), `fra` (French), `deu` (German) or `spa` (Spanish). Restart Bloom after editing the file.
