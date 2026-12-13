---
description: "Fixes for common problems playing Blu-rays, 4K UHD discs and DVDs in Bloom on Linux: keys, regions, Java menus, sound and picture."
---

# Troubleshooting

## The top bar shows what the disc needs

When a disc is open, labels at the top right of the window show what protection and features it uses:

| Label | Meaning |
|---|---|
| **AACS ✓** | The disc is protected and your keys unlocked it. |
| **AACS ✗** | The disc is protected and Bloom couldn't unlock it. |
| **BD+ ✓** / **BD+ ✗** | The same, for the disc's BD+ protection. |
| **BD-J** | The disc has Java menus, and they're running. |
| **BD-J (no JVM)** | The disc has Java menus, but Bloom couldn't start Java for them. |
| **UHD** | It's a 4K UHD disc. |

## A disc won't play, or the label says AACS ✗

- Check that you've [added your key file](./keys) and that it's up to date. Newer discs need newer keys.
- If you've just added or replaced your keys, open the disc again: keys are only read when a disc is opened.
- 4K UHD discs only play if your key file has a key for that particular disc.
- 4K UHD discs also need the drive in LibreDrive mode, which Bloom switches on with MakeMKV. If Bloom says it can't, see [Your drive needs LibreDrive mode](./keys#your-drive-needs-libredrive-mode).
- If you have MakeMKV, try [Decrypting with MakeMKV](./keys#decrypting-with-makemkv), which doesn't need a key file.

## The disc stops at a region warning, or shows a black screen

Blu-ray discs are made for one of three regions, and a disc for another region may stop at a warning or never get past a dark screen. With **Settings → Media → Playback → Blu-ray region** set to **Automatic**, Bloom notices most region warnings and plays the disc again in another region; it remembers the region for next time. If you've chosen a region yourself, Bloom suggests changing it instead.

Bloom can't spot every region warning. If a disc still stops at one, choose its region yourself and open the disc again. A disc bought in the UK or Europe is usually region **B**; in North America, region **A**.

## The label says BD+ ✗

Add your BD+ `vm0` folder in **Settings → Media → Playback**.

## The menus don't appear, or the label says BD-J (no JVM)

The disc uses Java menus. Bloom comes with the Java they need, so this usually means another Java is being used instead: if you've set `JAVA_HOME` yourself, Bloom uses that Java, and Java menus need Java 17 or older. Unset it and open the disc again.

If you built Bloom yourself, install Java 17 (on Ubuntu, `sudo apt install openjdk-17-jre`).

## "No Blu-ray or DVD found"

Bloom looks for a folder called `BDMV` containing `index.bdmv` (a Blu-ray) or `VIDEO_TS` (a DVD), up to two folders deep inside the folder you chose. Check that you chose the disc's folder and that the copy is complete.

## A DVD won't play

- **"This DVD is encrypted (CSS)…"**: Bloom couldn't find libdvdcss. It comes with Bloom's downloads; if you built Bloom yourself, install it from your distribution (on Ubuntu, the `libdvd-pkg` package) and open the disc again.
- **"Playing DVDs needs libdvdnav…"**: install libdvdnav from your distribution (on Ubuntu, `sudo apt install libdvdnav4`). The AppImage and tarball include it, and the `.deb` installs it with Bloom.

## A DVD skips a few seconds

Where part of a DVD can't be read, Bloom skips past it rather than stopping, as a DVD player does. A scratch or dirt can cause it, so try cleaning the disc. Some discs have a fault from when they were made, often where the disc changes layer partway through the film; those skip at the same moment every time, in every player.

## There's no sound

- Check **Settings → Media → Audio → Device output**. If your usual speakers or headphones show as **(not connected)**, connect them or choose **System default**.
- Check that Bloom isn't muted: look at the speaker button on the control bar.

## The picture looks blurry when things move

Turn off **Smooth motion** in **Settings → Media → Video**.

## 4K discs look dim or washed out

Check that **HDR tone mapping** in **Settings → Media → Video** isn't set to **Off**. If HDR video plays slowly, your graphics card may not support Vulkan: Bloom then converts HDR on the processor, which needs a fast one.

## A CD shows Track 1, Track 2… instead of its names

Bloom couldn't reach MusicBrainz or GnuDB, or neither knows the CD. If you were offline, click **Try again** on the CD's page. A CD neither knows is imported with plain track names: you can [edit the tags](./music#editing-tags) afterwards.

## An imported CD track has a red warning

The track doesn't match other people's rips (AccurateRip). If you imported in **Fast** mode, Bloom has already read it again carefully. Clean the CD and import that track again (right-click it and choose **Import track**), with **Settings → Media → Audio → Import** set to **Secure**. If it still doesn't match, your pressing of the CD may simply be new to AccurateRip.

## My films show up as TV, or episodes as films

Bloom goes by file and folder names. Episodes need a name like `Show S01E02` or a `Season 1` folder; films are best named with their year, like `Heat (1995)`. See [Adding your videos](./videos#adding-your-videos). To fix a film's or show's title, year or poster, right-click it and choose **Edit details…**.

## The picture-in-picture button is missing

Your desktop doesn't support the floating window the mini-player needs. This is the case on GNOME. See [Picture-in-picture](./extras#picture-in-picture).

## Starting again from scratch

To put every setting back to how it was when you installed Bloom, go to **Settings → App → General**, open **Advanced Options** and click **Reset** beside **Reset all settings**. Your keys and history are kept. To forget your history instead, use **Clear history now** in **Settings → App → Privacy**.

## Where Bloom keeps its files

| What | Where |
|---|---|
| Settings | `~/.config/bloom/config.toml` |
| Details you've edited for films and shows | `~/.config/bloom/video-overrides.toml` |
| Your keys | `~/.local/share/bloom/keys/` |
| Your playlists | `~/.local/share/bloom/playlists.json` |
| Saved data for discs with Java menus | `~/.local/share/bloom/bdj/` |
| Your history: recent items, where you stopped, play counts, queues, the regions discs needed, and the music library's index | `~/.local/state/bloom/` |
| Downloaded artwork, film and TV information, CD track names, subtitles and preview pictures | `~/.cache/bloom/` (safe to delete: Bloom fetches them again) |

Deleting Bloom (or its AppImage) doesn't remove these files.
