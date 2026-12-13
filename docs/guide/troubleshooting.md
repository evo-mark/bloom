# Troubleshooting

## The top bar shows what the disc needs

When a disc is open, labels at the top right of the window show what protection and features it uses:

| Label | Meaning |
|---|---|
| **AACS ✓** | The disc is protected and your keys unlocked it. |
| **AACS ✗** | The disc is protected and Bloom couldn't unlock it. |
| **BD+ ✓** / **BD+ ✗** | The same, for the disc's BD+ protection. |
| **BD-J** | The disc has Java menus, and they're running. |
| **BD-J (no JVM)** | The disc has Java menus, but Java isn't installed. |
| **UHD** | It's a 4K UHD disc. |

## A disc won't play, or the label says AACS ✗

- Check that you've [added your key file](./keys) and that it's up to date. Newer discs need newer keys.
- If you've just added or replaced your keys, open the disc again: keys are only read when a disc is opened.
- 4K UHD discs only play if your key file has a key for that particular disc.
- 4K UHD discs also need the drive in LibreDrive mode, which Bloom switches on with MakeMKV. If Bloom says it can't, see [Your drive needs LibreDrive mode](./keys#your-drive-needs-libredrive-mode).
- Check that `libaacs` is installed (see [Installing Bloom](./getting-started#install-the-system-packages)).

## The disc stops at a region warning, or shows a black screen

Blu-ray discs are made for one of three regions, and a disc for another region may stop at a warning or never get past a dark screen. With **Settings → Media → Playback → Blu-ray region** set to **Automatic**, Bloom notices most region warnings and plays the disc again in another region; it remembers the region for next time. If you've chosen a region yourself, Bloom suggests changing it instead.

Bloom can't spot every region warning. If a disc still stops at one, choose its region yourself and open the disc again. A disc bought in the UK or Europe is usually region **B**; in North America, region **A**.

## The label says BD+ ✗

Add your BD+ `vm0` folder in **Settings → Media → Playback**.

## The menus don't appear, or the label says BD-J (no JVM)

The disc uses Java menus. Bloom comes with the Java they need, so this usually means another Java is being used instead: if you've set `JAVA_HOME` yourself, Bloom uses that Java, and Java menus need Java 17 or older. Unset it and open the disc again.

If you built Bloom yourself, install Java 17 (on Ubuntu, `sudo apt install openjdk-17-jre`).

## "No Blu-ray found"

Bloom looks for a folder called `BDMV` containing `index.bdmv`, up to two folders deep inside the folder you chose. Check that you chose the disc's folder and that the copy is complete.

## There's no sound

- Check **Settings → Media → Audio → Device output**. If your usual speakers or headphones show as **(not connected)**, connect them or choose **System default**.
- Check that Bloom isn't muted: look at the speaker button on the control bar.

## The picture looks blurry when things move

Turn off **Smooth motion** in **Settings → Media → Video**.

## 4K discs look dim or washed out

Check that **HDR tone mapping** in **Settings → Media → Video** isn't set to **Off**. If HDR video plays slowly, your graphics card may not support Vulkan: Bloom then converts HDR on the processor, which needs a fast one.

## The picture-in-picture button is missing

Your desktop doesn't support the floating window the mini-player needs. This is the case on GNOME. See [Picture-in-picture](./extras#picture-in-picture).

## Starting again from scratch

To put every setting back to how it was when you installed Bloom, go to **Settings → App → General**, open **Advanced Options** and click **Reset**. Your keys and history are kept.

## Where Bloom keeps its files

| What | Where |
|---|---|
| Settings | `~/.config/bloom/config.toml` |
| Your keys | `~/.local/share/bloom/keys/` |
| Saved data for discs with Java menus | `~/.local/share/bloom/bdj/` |
| Your recent discs and where you stopped | `~/.local/state/bloom/` |

Deleting Bloom's AppImage doesn't remove these files.
