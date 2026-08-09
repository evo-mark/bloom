# Installing Bloom

Bloom is a player for Blu-ray and 4K UHD Blu-ray discs on Linux. It plays discs from a drive, copies of discs saved as folders, and disc images (`.iso` files), and it shows the disc's own menus just like a living-room player.

::: info Bloom is early software
Blu-ray playback works well. 4K UHD support is still in progress: HDR films may look washed out, and smooth playback needs a fast computer.
:::

## What you need

- A 64-bit Linux desktop from 2024 or later (for example Ubuntu 24.04, Pop!_OS 24.04 or Fedora 40). Bloom is developed on the COSMIC desktop and also runs on KDE Plasma, GNOME and others.
- **Your own decryption keys.** Most shop-bought discs are copy-protected, and Bloom doesn't include the keys to unlock them. See [Adding your keys](./keys).
- A few system packages, described below.

## Install the system packages

Bloom uses your system's copy-protection libraries, and Java for discs with Java menus. On Ubuntu or Pop!_OS, open a terminal and run:

```sh
sudo apt install libaacs0 libbdplus0 default-jre
```

On Fedora, with the [RPM Fusion](https://rpmfusion.org/Configuration) repositories turned on:

```sh
sudo dnf install libaacs libbdplus java-latest-openjdk
```

Java is only needed for discs with Java (BD-J) menus, but many discs use them, so it's worth installing.

## Download Bloom

1. Go to the [latest release](https://github.com/evo-mark/bloom/releases/latest) and download the file ending in `.AppImage`.
2. Make it runnable. Either right-click the file, open **Properties** and turn on **Allow executing as a program**, or run this in a terminal:

   ```sh
   chmod +x Bloom-*.AppImage
   ```

3. Double-click the file to start Bloom.

An AppImage is a single file that contains Bloom: there's nothing else to install. To update, download the newer file and delete the old one. Your settings, keys and history are kept.

::: tip Adding Bloom to your app launcher
An AppImage doesn't add itself to your desktop's app list. Tools such as **Gear Lever** (on Flathub) can do this for you, and keep track of updates too.
:::

## Next steps

1. [Add your keys](./keys) so Bloom can play protected discs.
2. [Play a disc](./playing).
