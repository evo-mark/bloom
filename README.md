<p align="center">
    <a href="https://evomark.co.uk" target="_blank">
        <picture>
          <source media="(prefers-color-scheme: dark)" srcset="https://evomark.co.uk/wp-content/uploads/static/evomark-logo--dark.svg">
          <source media="(prefers-color-scheme: light)" srcset="https://evomark.co.uk/wp-content/uploads/static/evomark-logo--light.svg">
          <img alt="evoMark" src="https://evomark.co.uk/wp-content/uploads/static/evomark-logo--light.svg" width="160">
        </picture>
    </a>
</p>

<br>

<p align="center">
    <img src="logo.svg" alt="The Bloom logo: a teal flower whose petals open around a gear" width="128" height="128">
</p>

<h1 align="center">Bloom</h1>

<h3 align="center"><em>Your media at your fingertips</em></h3>

<p align="center">
    <a href="https://evo-mark.github.io/bloom">User guide</a>
    &nbsp;·&nbsp;
    <a href="https://github.com/evo-mark/bloom/releases/latest">Download</a>
    &nbsp;·&nbsp;
    <a href="#building-from-source">Build from source</a>
</p>

<p align="center">
    <img src="docs/public/screenshots/home.png" alt="Bloom's home page, with buttons to open a disc, folder or file, a Continue watching row of films and a Recently played row of albums" width="800">
</p>

Bloom is a native media player for Linux, written in Rust. It plays Blu-ray and 4K UHD Blu-ray discs with their full menu support, plays and imports audio CDs, and keeps your music and video libraries.

Bloom does **not** include decryption keys. Encrypted discs are opened by `libaacs` and `libbdplus` using keys you provide.

## Screenshots

<table>
    <tr>
        <td><img src="docs/public/screenshots/albums.png" alt="The Albums view of the music library: a grid of album covers sorted A to Z"></td>
        <td><img src="docs/public/screenshots/artists.png" alt="The Artists view of the music library: a grid of round artist pictures with album counts"></td>
    </tr>
    <tr>
        <td><img src="docs/public/screenshots/films.png" alt="The Films view of the video library: a grid of film posters with genre and sort menus"></td>
        <td><img src="docs/public/screenshots/audio-cd.png" alt="An audio CD's page with its cover, track list, Play and Import buttons, and a waveform on the seek bar while a track plays"></td>
    </tr>
</table>

## Documentation

The user guide is at **[evo-mark.github.io/bloom](https://evo-mark.github.io/bloom)**. See this for installation and usage instructions and an exploration of the settings and features available in Bloom.

## Roadmap

The following features are planned, but not yet implemented into Bloom:

- HDR output (currently mapped to SDR on all screens)
- Translations (currently on English and US English are available)

## Download

Each [release](https://github.com/evo-mark/bloom/releases) has, for x86_64 and aarch64:

| File                                     | Runs on                                                                        |
| ---------------------------------------- | ------------------------------------------------------------------------------ |
| `Bloom-<version>-<arch>.AppImage`        | Any distro with glibc 2.39 or newer (Ubuntu 24.04 era)                         |
| `bloom-<version>-<arch>-linux.tar.gz`    | The same; unpack and run `packaging/linux/install.sh` to install for your user |
| `bloom_<version>_ubuntu24.04_<arch>.deb` | Ubuntu 24.04 and derivatives such as Pop!\_OS 24.04                            |
| `bloom_<version>_ubuntu26.04_<arch>.deb` | Ubuntu 26.04 and derivatives                                                   |
| `bloom_<version>_debian13_<arch>.deb`    | Debian 13 (trixie)                                                             |

Bloom should work out-of-the-box (except for the decryption keys).

## Building from source

Bloom needs Rust 1.100 or newer, and Java 17 for BD-J menus (`packaging/linux/fetch-jre.sh` downloads the runtime the packages ship). On Debian and Ubuntu, `packaging/linux/build-deps.sh` installs the build dependencies (libbluray, FFmpeg, libclang, PipeWire, Wayland/X11 and Vulkan headers). Then:

```sh
cargo run --release -- /dev/sr0          # play the disc in a drive
cargo build --release
packaging/linux/install.sh               # install for your user (--uninstall to remove)
```

`packaging/linux/build-deb.sh` and `build-tarball.sh <version>` build packages locally. Pushing to `main` with `#patch`, `#minor` or `#major` in a commit message tags a release and builds it (`.github/workflows/release.yml`).

The workspace is split into `bloom-disc` (a safe libbluray wrapper), `bloom-engine` (the playback thread), `bloom-media` (FFmpeg decoding, audio output and audio CDs) and `bloom` (the gpui application).

## Licence

Copyright © 2026 Evo Mark Ltd.

Bloom is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. It is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See [LICENSE](LICENSE) for details.

`crates/libbluray-sys` is a patched copy of the libbluray-sys crate and keeps its own licence, the LGPL 2.1 or later.

The name "Bloom" and its logo belong to Evo Mark Ltd (evoMark): a modified version needs its own name. See [TRADEMARKS.md](TRADEMARKS.md).
