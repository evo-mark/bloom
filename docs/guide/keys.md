# Adding your keys

Almost every Blu-ray you can buy is copy-protected with **AACS**, and some also use a second layer called **BD+**. To play them, Bloom needs keys that you provide. Bloom doesn't include any keys, and doesn't download them for you.

You add keys once, and Bloom keeps its own private copy, readable only by you. After that you can move or delete the original files.

## AACS key file

The AACS keys come in a file called `KEYDB.cfg`.

1. Open **Settings** from the **⋯** menu at the top left, or press <kbd>Ctrl</kbd>+<kbd>,</kbd>.
2. Go to **Media → Playback**.
3. Under **AACS key file**, click **Add key file…** and choose your `KEYDB.cfg`.

Bloom checks that the file looks like a key database and tells you how many discs it has keys for. To use a newer file later, click **Replace key file…**.

::: tip Already set up for other players?
If you keep a `KEYDB.cfg` in `~/.config/aacs/` for other software, such as VLC, Bloom finds it there too. You don't need to add it again.
:::

## BD+ files

A few discs also need BD+ files. These come as a folder called `vm0`, containing files named `memory.map`, `aes_keys.bin` and `ecdsa_keys.txt`.

1. In **Settings → Media → Playback**, under **BD+ files**, click **Add folder…**.
2. Choose the `vm0` folder.

## When keys take effect

New or replaced keys are used **the next time you open a disc**. If a disc is already open, open it again.

## 4K UHD discs

4K UHD discs use a newer version of AACS. Bloom can only play them if your `KEYDB.cfg` contains a key for that particular disc. If a UHD disc won't open, check that your key file includes it.
