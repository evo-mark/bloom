---
description: "How to add your own AACS keys, BD+ files and keys for single discs, so Bloom can play copy-protected Blu-ray and 4K UHD discs on Linux."
---

# Adding your keys

Almost every Blu-ray you can buy is copy-protected with **AACS**, and some also use a second layer called **BD+**. To play them, Bloom needs keys that you provide. Bloom doesn't include any keys, and doesn't download them for you.

You add keys once, and Bloom keeps its own private copy, readable only by you. After that you can move or delete the original files.

::: tip DVDs don't need keys
DVDs use an older protection, CSS, which Bloom unlocks by itself with libdvdcss (included with Bloom). There's nothing to add for them.
:::

## AACS key file

The AACS keys come in a file called `KEYDB.cfg`.

1. Open **Settings** from the **⋯** menu at the top left, or press <kbd>Ctrl</kbd>+<kbd>,</kbd>.
2. Go to **Media → Playback**.
3. Under **AACS key file**, click **Add key file…** and choose your `KEYDB.cfg`.

Bloom checks that the file looks like a key database and tells you how many discs it has keys for. To use a newer file later, click **Replace key file…**.

::: tip Already set up for other players?
If you keep a `KEYDB.cfg` in `~/.config/aacs/` for other software, such as VLC, Bloom finds it there too. You don't need to add it again.
:::

## A key for one disc

If your key file has no key for a disc, **Open Disc** (<kbd>Ctrl</kbd>+<kbd>D</kbd>) says so and shows the disc's **Disc ID**, with **Copy** to copy it, so you can look up the disc's key, and **Add Key…** to add it.

Paste the disc's key (its VUK: 32 hexadecimal digits), its unit keys, or its whole line from a `KEYDB.cfg` file. Bloom checks it and adds it to its own key file, and it keeps working when you replace your key file later. Keys you've added this way are listed under **Keys added in Bloom** in **Settings → Media → Playback**, each with **Remove**.

## BD+ files

A few discs also need BD+ files. These come as a folder called `vm0`, containing files named `memory.map`, `aes_keys.bin` and `ecdsa_keys.txt`.

1. In **Settings → Media → Playback**, under **BD+ files**, click **Add folder…**.
2. Choose the `vm0` folder.

## Decrypting with MakeMKV

If you have [MakeMKV](https://www.makemkv.com) installed, Bloom can use it to decrypt discs instead of your key files: switch on **Decrypt with MakeMKV** in **Settings → Media → Playback**, then restart Bloom. MakeMKV uses its own keys, so it plays discs your key file doesn't list, and it avoids the key exchange that some USB drives hang on. Bloom uses your MakeMKV installation and includes nothing of it.

## When keys take effect

New or replaced keys are used **the next time you open a disc**. If a disc is already open, open it again.

## 4K UHD discs

4K UHD discs use a newer version of AACS. Bloom can only play them if your `KEYDB.cfg` contains a key for that particular disc. If a UHD disc won't open, check that your key file includes it.

### Your drive needs LibreDrive mode

4K discs also encrypt the data on its way from the drive to your computer, and no Linux software can undo that. Instead, drives that support **LibreDrive** mode can be switched into it, and then send the data without it. [MakeMKV](https://www.makemkv.com) switches it on when it opens a disc, and it lasts until the disc comes out or the drive is reset.

So you don't have to, Bloom runs MakeMKV for you when a 4K disc can't be read: you'll see **Unlocking the drive…** for up to a minute, then the disc carries on where it was. This needs MakeMKV installed (Bloom uses its `makemkvcon` command). To be asked first, or to turn this off, change **Unlock drive for 4K discs** in **Settings → Media → Playback**.

MakeMKV may go online when it opens a disc, for example to look up keys or to send information about discs it can't read. You can turn that off in MakeMKV's own preferences.
