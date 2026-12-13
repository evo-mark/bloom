---
description: "Install Bloom, the Blu-ray, 4K UHD and DVD player for Linux: download the AppImage or .deb, what you need, and what comes included."
---

# Installing Bloom

Bloom is a Linux-native media player built in Rust which plays and manages your media whether on disc or on your filesystem.

- **Blu-ray and 4K UHD Blu-ray**: from a drive, from copies of discs saved as folders, or from disc images (`.iso` files), with the disc's own menus, just like a living-room player. 4K films are fitted to your screen, including Dolby Vision.
- **DVDs**: from a drive, a `VIDEO_TS` folder or a disc image, with their menus. Encrypted DVDs play without any keys, from any region, and the picture is sharpened to fill today's screens.
- **Audio CDs**: play them from the drive, or import them into your music library.
- **Your music and videos**: albums, artists, songs and playlists, and films and TV shows with posters and episode names.

::: info Bloom is beta software
Discs, CDs and the libraries all work, but expect rough edges. 4K films are converted for ordinary (SDR) screens: Bloom doesn't currently support HDR output.
:::

## What you need

- A 64-bit Linux desktop from 2024 or later (for example Ubuntu 24.04, Pop!\_OS 24.04 or Fedora 40). Bloom is developed on the COSMIC desktop and also runs on KDE Plasma, GNOME and others.
- **Your own decryption keys**, to play Blu-ray discs. Most shop-bought Blu-rays are copy-protected, and Bloom doesn't include the keys to unlock them. See [Adding your keys](./keys). DVDs, audio CDs, music and video files don't need keys.

## Everything else is included

Bloom comes with everything it needs to play discs: the copy-protection libraries, libdvdcss for encrypted DVDs, and Java for discs with Java (BD-J) menus. There's nothing else to install. Only the Blu-ray keys come from you.

## Download Bloom

1. Go to the [latest release](https://github.com/evo-mark/bloom/releases/latest) and download the file ending in `.AppImage`.
2. Make it runnable. Either right-click the file, open **Properties** and turn on **Allow executing as a program**, or run this in a terminal:

   ```sh
   chmod +x Bloom-*.AppImage
   ```

3. Double-click the file to start Bloom.

An AppImage is a single file that contains Bloom and everything it uses. Your settings, keys and history are kept separately, so they stay when you update.

## Updating Bloom

Bloom can update itself. Go to **Settings → App → General** and click **Check now** under **Updates**, or switch on **Check for updates automatically** to be told when Bloom starts. When there's a newer version, Bloom shows what's new in it; click **Update** and it's downloaded, checked and put in place, ready for the next time Bloom starts (or click **Restart now**). The `.deb` is installed through your package manager, which asks for your password.

If you use the Flatpak, Flatpak updates it instead, through your software centre.

::: tip Adding Bloom to your app launcher
An AppImage doesn't add itself to your desktop's app list. Tools such as **Gear Lever** (on Flathub) can do this for you, and keep track of updates too.
:::

::: tip On Ubuntu, Pop!_OS or Debian
Each release also has a `.deb` package for Ubuntu 24.04, Ubuntu 26.04 and Debian 13. Install it with `sudo apt install ./bloom_\*.deb`: apt adds Bloom to your app launcher and installs the copy-protection libraries with it.
:::

## Next steps

1. [Add your keys](./keys) so Bloom can play protected discs.
2. [Play a disc](./playing).
3. Choose your music and video folders: the home page's **Choose Folders…** button takes you to **Settings → Media → Library**. See [Music](./music) and [Films and TV](./videos).
