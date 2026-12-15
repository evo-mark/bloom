---
description: "Play Blu-rays, 4K UHD discs and DVDs on Linux with Bloom: from a drive, a folder or a disc image, with disc menus, titles, angles and resume."
---

# Playing a disc

Bloom plays Blu-rays, 4K UHD discs and DVDs, from a drive, from copies saved as folders, or from disc images.

## Opening a disc

To play a disc in your drive, click **Open Disc** on the [home page](./playlists#the-home-page) (<kbd>Ctrl</kbd>+<kbd>D</kbd>), then **Play** beside it. Each drive shows what's in it: the disc's name and length, whether it's a 4K UHD disc or a DVD, whether it has menus (and Java menus), and whether Bloom found the keys to unlock it (or, for a DVD, whether it's encrypted). If it didn't, you can copy the disc's ID or add a key for it there (see [Adding your keys](./keys)). A disc you've played before shows **Resume at** the time you stopped.

To have discs start by themselves, set **Play disc on insert** in **Settings → Media → Playback** to **Always**, or **Ask** to be asked each time you put one in.

To open a folder instead, click **Open Folder** on the home page, or choose **Open Folder** from the **⋯** menu at the top left (<kbd>Ctrl</kbd>+<kbd>F</kbd>). What you choose depends on what you're playing:

| To play… | Choose… |
|---|---|
| A disc in your drive | The disc's folder once your desktop has mounted it (usually under `/media/` with your user name) |
| A copy of a Blu-ray saved on your computer | The folder that contains the `BDMV` folder, or the `BDMV` folder itself |
| A copy of a DVD saved on your computer | The folder that contains the `VIDEO_TS` folder, or the `VIDEO_TS` folder itself |
| A disc image (`.iso`) | Open the `.iso` with your file manager first (most mount it when you double-click), then choose the mounted folder |
| A box set saved as several discs | The folder that holds them. Bloom lists the discs it finds so you can pick one |

Bloom looks up to two folders deep for a disc, so you don't need to point at the exact folder.

To play video or audio files, choose **Open File(s)** from the **⋯** menu (<kbd>Ctrl</kbd>+<kbd>O</kbd>). Films and TV in your video folders are on the [Videos page](./videos).

### Dragging files onto Bloom

You can drag a disc image, a Blu-ray folder, video or audio files, or a folder of them onto Bloom's window. Bloom says what it found and offers **Play Now** or **Add to Queue**. If they aren't in your library yet, tick **Add to my Videos library** or **Add to my Music library** to add them.

### Opening from a terminal

You can also give Bloom a drive, a disc image or a folder when you start it:

```sh
./Bloom-*.AppImage /dev/sr0              # the disc in your drive
./Bloom-*.AppImage ~/Films/Heat.iso      # a disc image
./Bloom-*.AppImage ~/Films/Heat          # a folder
```

## Disc menus

Discs start the way they would in a living-room player: usually with trailers or logos, then the main menu.

- **Mouse:** point at a menu button to select it and click to press it. Some discs, often 4K ones, only respond to the keyboard: their menus ignore the mouse.
- **Keyboard:** use the arrow keys to move and <kbd>Enter</kbd> to press.
- **Main menu:** press <kbd>M</kbd> at any time to go to the disc's main (top) menu.
- **Pop-up menu:** press <kbd>P</kbd> during the film to open the disc's pop-up menu, if it has one. On a DVD, <kbd>P</kbd> opens the disc's menu for the film playing (its root menu), where it has one.
- **Coloured buttons:** some discs ask you to press red, green, yellow or blue. Use <kbd>F1</kbd>, <kbd>F2</kbd>, <kbd>F3</kbd> and <kbd>F4</kbd>.

To skip the menus and go straight to the main film, switch on **Skip menus on Blu-ray**, **Skip menus on 4K UHD** or **Skip menus on DVD** in **Settings → Media → Playback**. Press <kbd>M</kbd> to get the menus back.

### DVDs

DVDs play with their menus, the same as Blu-rays, and from any region. Encrypted DVDs are unlocked by libdvdcss, which comes with Bloom, so they need no keys.

A DVD's picture is much smaller than today's screens, so Bloom enlarges it on your graphics card with a sharper filter than usual, and smooths out banding in skies and shadows. To compare, set **SD upscaling** in **Settings → Media → Video** to **Standard**.

If part of a DVD can't be read, because of a scratch or a fault in how the disc was made, Bloom skips past it the way a DVD player does, rather than stopping.

## The playback controls

Move the mouse over the video to show the control bar along the bottom of the window. From left to right:

- **Previous chapter, Play/Pause, Next chapter.**
- **Elapsed time.**
- **Seek bar.** Click anywhere on it to jump there. The gaps in the bar mark the disc's chapters. Point at the bar to see a preview picture of that moment.
- **Length.** Click it to switch between the film's length and the time remaining.
- **Volume.** Click the speaker to mute, or drag the slider.
- **Audio and Subtitles.** See [Audio and subtitles](./audio-and-subtitles).
- **Playback.** Speed, playing backwards and a sleep timer: see [Speed, reverse and sleep timer](#speed-reverse-and-sleep-timer) below. The button lights up while any of them is in use.
- **Compact controls** (the down arrow). Swaps the bar for the compact controls (below).

### Compact controls

The compact controls are a small bar floating over the bottom of the picture, so they cover less of it: **Previous chapter**, **Play/Pause**, **Next chapter**, the times and the seek bar. The audio, subtitle and playback choices are under **⋯**, and the up arrow brings back the full bar. Press <kbd>C</kbd> to switch between the two at any time. To start with the compact controls, switch on **Start in compact mode** in [Settings](./settings#interface). Music always has the full bar.

You can also **click the picture itself to pause or play**, except when a disc menu is showing, where clicks go to the menu. What clicking, double-clicking and scrolling over the picture do can be changed in **Settings → App → Controls**: for example, double-click for fullscreen, or scroll for the volume.

To jump back or forward, use <kbd>Shift</kbd>, <kbd>Alt</kbd>, <kbd>Ctrl</kbd> or <kbd>Ctrl</kbd>+<kbd>Alt</kbd> with <kbd>←</kbd> or <kbd>→</kbd>: 3 seconds, 10 seconds, a minute or five minutes. The amounts can be changed in **Settings → App → Controls**.

The controls hide when you stop moving the mouse, and the pointer hides with them. You can change when and how quickly this happens in [Settings](./settings#interface).

**Right-click the picture** for a menu with the same actions, plus Stop, Take Screenshot, Top Menu and Fullscreen.

### Speed, reverse and sleep timer

The **Playback** button on the control bar opens a panel whose first tab, **Playback**, has three settings:

- **Reverse** plays the picture backwards from where you are, without sound. It works for video files, not discs, because a disc is read forwards through its menus. Turn it off to carry on forwards from there. When it reaches the start of the video, it stops there, paused.
- **Sleep Timer** stops playback after 15 minutes to 2 hours. The sound fades out over the last 30 seconds. While a timer is running, the panel shows how long is left. Set it back to **Off** to cancel it.
- **Speed** plays anything from a quarter of normal speed (0.25×) to twice as fast (2×). Voices keep their usual pitch. Click **Normal** to go back to 1×. The speed carries on into the next video until you change it. A secondary audio file is muted while the speed isn't normal.

### Chapters

The right-click menu's **Chapters** lists the chapters of what's playing, with the one playing ticked. Choose one to play from it.

To mark a chapter of your own, such as the start of each song in a concert, choose **Add New Chapter** at that moment. Bloom asks for a name, such as the song's title. Leave it empty and the chapter is numbered instead. The chapter starts from the moment you chose **Add New Chapter**, not from when you finish typing.

Chapters you add are marked **Added**. They show on the seek bar, and the chapter buttons and keys step through them with the video's own. Click the **✎** beside one to rename it, or the **×** to remove it.

Added chapters are kept in Bloom's own data (`~/.local/share/bloom/chapters.toml`), not written into the video, so the file itself isn't changed. A file's chapters are matched to its contents rather than its name, so they stay with it if you move or rename it. Clearing your history leaves them.

### Titles and camera angles

On a disc, the right-click menu also has **Titles**, which lists the disc's titles with their lengths: the main feature is marked, and the one playing is ticked. Choose one to play it straight away, without the disc's menus (press <kbd>M</kbd> to get the menus back). Titles shorter than a minute, such as logos and menu backgrounds, aren't listed.

When what's playing was filmed from more than one camera angle, **Angle** lists them, with the one showing ticked. Some discs only allow changing the angle at certain moments, and it's greyed out where the disc doesn't allow it at all.

### The shape of the picture

The right-click menu's **Video** submenu changes how the picture fits the window. **Aspect Ratio** shows it at another shape, for a video that looks squashed or stretched. **Crop** shows only part of it: **Auto** finds the black bars above and below a film and fits the picture between them, so on a wider screen it fills more of it without losing anything.

The top of the window shows where you are, such as **Home › the disc's name**. Click **Home** there to stop the film and go back to the home page. Bloom remembers where you were, so you can carry on later.

## Fullscreen

Click the fullscreen button at the top right, or press <kbd>F11</kbd>. In fullscreen, move the pointer to the top of the screen to bring back the top bar.

While a film plays, Bloom keeps your screen from dimming or locking. Pause it, or go back to the disc's menu, and your screen goes back to its usual timings.

## Queueing the next film

Open another disc or folder while a film plays (with **Open Disc**, **Open Folder** or a recent item) and it's added to the video queue, to play once the film's over: when the film reaches its end credits and the disc moves on to its menu, Bloom opens the next one. Click the **queue** button at the bottom right of the controls to see the queue, play something from it straight away, change its order or remove things. Stopping the film empties the queue. If you quit while a film's playing, the queue comes back with the film the next time Bloom carries on with it (Settings → General → **Restart playback**). To open discs straight away instead, or be asked each time, change Settings → Media → Playback → **When something is playing**.

## Stopping

Press <kbd>Esc</kbd> to stop playback. If a menu or dialog is open, <kbd>Esc</kbd> closes that first, and in fullscreen it leaves fullscreen first.

## Ejecting

Press <kbd>Ctrl</kbd>+<kbd>E</kbd>, or choose **Eject Disc** from the **⋯** menu, to stop playback and open the drive's tray. With nothing playing, it ejects the first drive with a disc in it. Each drive in **Open Disc** (<kbd>Ctrl</kbd>+<kbd>D</kbd>) also has its own **Eject** button.

If the disc comes out while it's playing (for example, you press the button on the drive), Bloom stops and remembers the place. With **Play disc on insert** set to **Always** or **Ask**, putting the same disc back in the same drive carries on from there.

## Carrying on where you left off

Bloom remembers where you stopped each disc.

- **Open Recent** in the **⋯** menu lists your last few discs with the time you stopped at. Choosing one carries on from that point.
- To have Bloom offer to carry on as soon as it opens, set **Restart playback** to **Always** or **Ask** in **Settings → Media → Playback**.

When Bloom carries on from where you stopped, it goes straight to the film and skips the disc's menus, because many discs don't allow jumping into the middle otherwise. Press <kbd>M</kbd> if you want the menus.
