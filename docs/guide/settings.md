---
description: "Every Bloom setting explained: interface, controls, playback, video (HDR tone mapping and SD upscaling), audio, subtitles, library and updates."
---

# Settings

Open Settings from the **⋯** menu at the top left, or press <kbd>Ctrl</kbd>+<kbd>,</kbd>. Settings are grouped into pages down the left, under **App**, **Media** and **System**. Point at the **ⓘ** beside a setting to see what it does.

Changes take effect straight away and are saved automatically. Some settings are under **Advanced Options** at the bottom of a page.

## App

### General

| Setting | What it does |
|---|---|
| **Language** | The language Bloom's menus are shown in: English (British) or English (US). |
| **Theme** | **Dark**, **Light**, or **System** to follow your desktop's light or dark setting. |
| **Check for updates automatically** | Under **Updates**. When Bloom starts, look online for a newer version and tell you if there is one. Nothing is downloaded or installed without asking. Off by default. |
| **Version** | Under **Updates**. Which version of Bloom you have. **Check now** looks for a newer one; when there is one, **Show update** says what's new and installs it. See [Updating Bloom](./getting-started#updating-bloom). Not shown in the Flatpak, which Flatpak updates. |
| **Reset all settings** | Under **Advanced Options**. Puts every setting back to how it was when you first installed Bloom, after asking. Your keys, your history and your OpenSubtitles key are kept. |

### Interface

| Setting | What it does |
|---|---|
| **Keep window on top** | Keep Bloom above your other windows. This works on X11 only: Wayland desktops don't let apps put themselves on top, so there the setting is greyed out. Use the window's own menu instead (on COSMIC, right-click the window's title bar and choose **Always on top**). |
| **Show filename in title** | Show what's playing (the disc's name, the file's, or the song and its artist) in the window's title, which your desktop shows in its window list and task switcher. When it's off, the title is just "Bloom". |
| **Remember window size and position** | Open Bloom at the size it was when you last closed it, maximised if it was. On X11 it also opens in the same place. Wayland desktops decide where windows open, so there only the size is kept. |
| **Resize window to fit video** | **Always** resizes the window to the video's size when it starts playing: a 1080p film fills the window at its full sharpness. A video bigger than your screen is scaled down to fit, keeping its shape. Nothing changes while the window is maximised or fullscreen, and some tiling desktops don't allow it. **Never** (the default) keeps the size you've chosen. |
| **Start in compact mode** | Start with the [compact controls](./playing#compact-controls) instead of the full control bar. <kbd>C</kbd> switches between them at any time. |
| **Minimise to tray on close** | Off by default. When it's on, closing the window leaves Bloom running as an icon in the panel's tray. Music carries on playing, and a film pauses (unless the mini-player is showing it). Hover over the icon to see what's playing, click it to bring the window back, or right-click it to play, pause, skip, stop or quit. If the panel has no tray, closing the window quits as usual. |
| **Monochrome tray icon** | Show the tray icon in one colour, to match the panel's other icons. |
| **Song notifications in the tray** | While Bloom is in the tray, show a notification with the cover, title, artist and album as each song starts. |
| **Auto-hide controls** | When the playback controls hide by themselves after the pointer stops moving: **Always**, **In Fullscreen Only** or **Never**. |
| **Hide after** | How many seconds the pointer must stay still before the controls hide. At 0 seconds they hide as soon as it stops. |
| **Pause video when minimised** | Under **Advanced Options**. Pauses the film while Bloom's window is minimised and carries on when you bring it back. It does nothing while the mini-player is open, so the film you're watching there keeps playing. |

### Privacy

| Setting | What it does |
|---|---|
| **Save recently played items** | Keep a list of the discs, videos and songs you've played (on the [Recent page](./playlists#recent) and under **Open Recent**), with the subtitles and audio you chose for each, and count how often you play each song. When it's off, nothing new is added or counted and the lists are hidden. |
| **Remember playback position** | Remember where you stopped watching, so you can carry on from there. When it's off, discs and videos start from the beginning. |
| **Never remember items matching** | Anything whose location or disc name matches one of these is never kept in your history. **Text** matches anywhere, ignoring capitals; **Regex** is a regular expression. Adding one also forgets anything it matches already. |
| **Clear history now** | Forget everything Bloom remembers about what you've played: recent items, playback positions, the disc to carry on with, the regions discs needed, song play counts and downloaded subtitles. Your settings and keys are kept. |

### Integrations

Bloom can [scrobble](./music#scrobbling) what you play to ListenBrainz and Libre.fm.

**ListenBrainz**

| Setting | What it does |
|---|---|
| **Enable scrobbling** | Send what you play to your [ListenBrainz](https://listenbrainz.org) profile, so it shows in your listening history and statistics. |
| **User token** | Your private ListenBrainz key. **How to get your user token** explains where to find it. Keep it secret: anyone with it can add listens as you. It's stored in Bloom's settings file, readable only by you. |

**Libre.fm**

| Setting | What it does |
|---|---|
| **Account** | **Connect** opens Libre.fm's site so you can sign in and allow Bloom. Bloom never sees your password. Once you're connected it shows your user name. **Disconnect** forgets the account. If Libre.fm stops accepting Bloom's connection (for example, you took its access away), **Connect again** fixes it. |
| **Enable scrobbling** | Send what you play to your [Libre.fm](https://libre.fm) profile. Shown once you're connected, and switched on when you connect. |

### Controls

| Setting | What it does |
|---|---|
| **Edit Keyboard Shortcuts** | Change any [keyboard shortcut](./shortcuts) (also <kbd>Ctrl</kbd>+<kbd>/</kbd>). **Reset all shortcuts** puts them back. |
| **Skip amounts** | How far the skip keys jump: **Micro skip** (<kbd>Shift</kbd>+<kbd>←</kbd>/<kbd>→</kbd>, 3 seconds), **Short skip** (<kbd>Alt</kbd>, 10 seconds), **Medium skip** (<kbd>Ctrl</kbd>, 1 minute) and **Long skip** (<kbd>Ctrl</kbd>+<kbd>Alt</kbd>, 5 minutes). |
| **Single click on video** | **Play/Pause** (the default) or **Nothing**. Clicks on a disc's menus always press its buttons. |
| **Double-click on video** | **Toggle Fullscreen** or **Nothing** (the default). |
| **Scroll wheel** | What scrolling up and down over the video does: **Volume** or **Nothing** (the default). |
| **Horizontal scroll** | What scrolling sideways over the video does (tilting the wheel, or swiping on a touchpad): **Seek** by the micro skip amount, or **Nothing** (the default). |
| **Natural (reverse) scrolling** | Reverse both kinds of scrolling, as on a phone. |
| **Inertial scrolling** | Touchpad scrolling in the libraries carries on after you lift your fingers, slowing to a stop. |

## Media

### Playback

| Setting | What it does |
|---|---|
| **Restart playback** | Whether Bloom carries on with what you were playing when it opens: **Always**, **Ask** (you choose each time) or **Never**. Unless it's **Never**, your queues are kept too: the song you were listening to comes back paused where you left it, with the songs queued after it, and a restored film brings back the discs and folders queued after it. |
| **Play disc on insert** | Start playing a Blu-ray or DVD when you put it in the drive: **Always**, **Ask** or **Never**. |
| **When something is playing** | What choosing another song while one plays, or another disc or video while a film plays, does: **Play immediately**, **Add to queue** (the default: it plays next, after anything already queued), **Ask** (you choose each time) or **Ignore**. Songs and videos have separate queues. |
| **Queue entire album** | When you play a song from an album, queue the rest of the album after it, so the album plays on from there. Songs you've queued yourself play after the album. On by default. |
| **Blu-ray region** | The region Bloom tells Blu-ray discs it's in. **Automatic** (the default) starts with your country's region; if a disc stops at a region warning, Bloom plays it again in the next region and remembers which one the disc needs. Or choose **A** (the Americas, East Asia), **B** (Europe, Africa, Oceania) or **C** (Central and South Asia, China, Russia). 4K discs have no region. Takes effect the next time you open a disc. |
| **Skip menus on Blu-ray**, **Skip menus on 4K UHD** and **Skip menus on DVD** | Start the main film straight away when you open a disc (on a DVD, its longest title). Press <kbd>M</kbd> to get the disc's menus back. |
| **AACS key file** and **BD+ files** | Your decryption keys. See [Adding your keys](./keys). |
| **Decrypt with MakeMKV** | Decrypt discs with your MakeMKV installation instead of your key files. See [Decrypting with MakeMKV](./keys#decrypting-with-makemkv). |
| **Unlock drive for 4K discs** | When a 4K disc can't be read because the drive isn't in LibreDrive mode, switch it on with MakeMKV and carry on: **Always**, **Ask** (you choose each time) or **Never**. Needs MakeMKV installed. See [Your drive needs LibreDrive mode](./keys#your-drive-needs-libredrive-mode). |

### Video

| Setting | What it does |
|---|---|
| **Smooth motion** | Makes movement look smoother, especially when the camera pans across a scene. Turn it off if the picture looks blurry to you. |
| **SD upscaling** | How DVDs and other standard-definition video are enlarged to fill the screen. **High quality** (the default) enlarges them on your graphics card with a sharper filter and smooths out banding; **Standard** leaves your screen to stretch them. |
| **HDR tone mapping** | 4K Ultra HD discs are made for screens far brighter than most. This fits their brightness and colour to your display, so they don't look washed out. **Automatic** suits most films; **Filmic** and **Bright (BT.2446a)** are softer and brighter alternatives, and there are others for the curious. **Off (clip)** cuts off anything brighter than your screen. |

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
| **Show waveform** | While music plays, draw the track's waveform on the seek bar, turning teal as it plays. On by default. For audio CDs, Bloom reads the disc once in the background to measure them (see [Waveforms](./audio-cds#waveforms)). |
| **Device output** | The speakers or headphones Bloom plays through. **System default** follows your computer's sound settings. |
| **Equaliser** | Shape the sound of everything Bloom plays: music, videos and discs. Off by default. Choose a preset (**Bass boost**, **Treble boost**, **Rock**, **Pop**, **Jazz**, **Classical**, **Electronic**, **Acoustic**, **Vocal** or **Loudness**), or **Custom** for your own. While it's on, ten sliders show the curve, from 31 Hz (deep bass) to 16 kHz (the highest treble), each raising or lowering its part of the sound by up to 12 dB. Moving a slider changes the sound straight away and saves your curve as **Custom**, starting from the preset you had. **Reset to flat** sets every slider back to 0. Where a curve raises some frequencies, Bloom turns everything down a little first, so loud passages don't distort. |
| **Normalise volume** | Play every song at the same loudness, so quiet and loud recordings sound alike. Off by default. Switching it while a song plays takes effect straight away. Films aren't affected. |
| **Pause for other players** | While Bloom is in the mini-player or the tray, fade out and pause the music when another app starts playing, such as a video in your browser. |
| **Import** and **Format** | How audio CDs are imported: **Secure** or **Fast**, as **FLAC** or **MP3**. See [Audio CDs](./audio-cds#import-settings). |

### Library

| Setting | What it does |
|---|---|
| **Video folders** | Folders where you keep your films and TV, shown on the [Videos page](./videos). Click **Add Folders…** and choose one or more. Bloom also looks in their subfolders. |
| **Show video types** | Which types of video file found in those folders to show, such as MKV or MP4, with how many of each there are. Every type is shown until you untick it. |
| **Download film and TV information** | Look up posters, titles and episode names on [TheTVDB](https://thetvdb.com). Only the names of films and shows, and their years, are sent. |
| **Audio folders** | Folders where you keep your music, shown in the [Music tab](./music). |
| **Show audio types** | The same as **Show video types**, for audio files such as FLAC or WAV. |
| **Download missing artwork** | When an album has no cover in its folder or files, or an artist has no picture, look for one on [TheAudioDB](https://www.theaudiodb.com). Only album and artist names are sent. On by default. |
| **Manually added** | Files and folders you dragged onto Bloom with **Add to library** ticked, from outside the folders above. Remove one to take it out of the library; the file itself stays where it is. |

### Subtitles

| Setting | What it does |
|---|---|
| **Preferred languages** | The languages you'd like subtitles in, most wanted first. Until you add one, it's your system's language. **Add language** adds another below the others; **Move up** and **Remove** change the order. Discs are told the first one, for the subtitles they pick themselves. |
| **Show subtitles by default** | Turn subtitles on in your most preferred language that a video file has when it starts, or a disc when its menus are skipped. Discs played with their menus choose their own. Off by default. |

Under **Style**, for text subtitles: subtitle files, and text subtitles inside video files. Disc subtitles (and picture subtitles in video files, such as PGS or VobSub) are pictures, and keep the look they were made with. A preview shows your choices as you make them.

| Setting | What it does |
|---|---|
| **Font** | The typeface subtitles are written in, from the fonts installed on your computer: click the field and type part of a font's name to find it, then pick it with the mouse or the arrow keys and <kbd>Enter</kbd>. **Default** uses Bloom's own. |
| **Size** | How big subtitles are, from 50% to 200% of the usual size. They grow and shrink with the picture. |
| **Text colour** | White (the default), yellow, cyan, green, magenta, red, blue, grey or black. |
| **Outline** | A line around each letter so subtitles stand out against bright pictures: **None**, **Thin**, **Normal** (the default) or **Thick**. |
| **Outline colour** | The colour of the outline and shadow. Black by default. |
| **Shadow** | A soft shadow below and to the right of the text. |
| **Background** | Draw a box behind subtitles. |
| **Position** | How far above the bottom of the picture subtitles sit, as a share of its height. They still rise above the playback controls while those show. |

Under **Advanced Options**:

| Setting | What it does |
|---|---|
| **Show forced subtitles** | When subtitles are off, still show a video file's forced subtitles in the language being heard: signs, and lines spoken in other languages. On by default. Blu-ray discs show theirs anyway. |
| **Find subtitle files** | Look for subtitle files named after a video file in its folder, such as `Film.srt`, `Film.en.srt` or `Film.French.srt`, and add the best match to the Subtitles tab. It's shown straight away when **Show subtitles by default** is on and it's in a preferred language (or doesn't say). On by default. |
| **Character encoding** | What subtitle files are written in. **Automatic** works it out; choose one if accented or non-Latin letters come out garbled. |
| **Bold text** | Write subtitles in bold. |
| **Alignment** | Which side subtitle lines line up on: **Left**, **Centre** or **Right**. |
| **Background colour** and **Background opacity** | The colour of the box behind subtitles, and how solid it is. |

## System

### Performance

| Setting | What it does |
|---|---|
| **Hardware video decoding** | Decodes video on your graphics card, which uses far less of the processor, especially for 4K discs. Bloom falls back to the processor by itself for video the card can't decode. Turn it off if the picture shows glitches. A change takes effect from the next seek or title. |

### Recording

| Setting | What it does |
|---|---|
| **Screenshot folder** | Where screenshots are saved. Click **Use Default** to go back to the Bloom folder in your Pictures. |

The **Network** page has no settings yet.

## The settings file

Bloom saves your settings in `~/.config/bloom/config.toml`. You don't normally need to edit it, but a few things can only be set there, such as your [OpenSubtitles API key](./audio-and-subtitles#searching-opensubtitles) and your preferred disc audio and menu languages (subtitle languages are under [Subtitles](#subtitles)):

```toml
[player]
region = "auto"           # Blu-ray region: auto, A, B or C
audio_language = "eng"    # preferred soundtrack language
menu_language = "eng"     # preferred menu language
```

Languages use three-letter codes, such as `eng` (English), `fra` (French), `deu` (German) or `spa` (Spanish). Restart Bloom after editing the file.
