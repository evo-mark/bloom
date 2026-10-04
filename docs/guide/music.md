# Music

The **Music** tab in the sidebar shows the albums and artists in your music folders.

## Adding your music

Go to **Settings → Media → Audio**, click **Add Folders…** and choose the folders your music is in. Bloom looks through them and their subfolders in the background, so you can carry on using it while it does. While it's working, a small progress bar and a spinning icon appear at the top of the Music tab.

Bloom keeps watching the folders: music you add, change or delete shows up in the Music tab by itself, without restarting.

Bloom groups music by the tags in each file (album, artist and album artist), so tidy tags give the best results. To leave out some types of file, such as WAV, untick them under **Show audio types**.

## Browsing

- **Artists** and **Albums** at the top left switch between the two views.
- The **search field** beside them filters the view as you type: artists by name, albums by title. Capitals, accents, spaces and punctuation don't matter, so "acdc" finds AC/DC and "bjork" finds Björk. **Esc** or the **×** clears it.
- The **sort menu** at the top right orders albums A–Z, Z–A, by artist, by date added or newest first, and artists A–Z, Z–A, by date added or by number of albums.
- The **grid** and **list** buttons beside it switch between large artwork and a compact list.

Alphabetical order works like a record shop: a leading "The", "A" or "An" is skipped, so The Strokes sort under S. A name that's only an article followed by itself, such as The The, sorts under T. Capitals, accents and leading punctuation are ignored too.

Bloom remembers your choices for next time.

Click an artist to open their page: their picture moves up to the top, with a section below for each of their albums (oldest first) listing its tracks. Opposite their picture, a box shows how often you've played them: their total plays, where that puts them among your most played artists, their most played album (for artists with more than one) and song (click the song to play it), and when you first and last played them. To go back, click **Artists** at the top of the window, press <kbd>Esc</kbd>, or use your mouse's back button.

## Playing music

Click a track on an artist's page to play it. The track playing is highlighted, and the controller stays at the bottom of the window for as long as it plays, wherever you go in Bloom:

- **Play/Pause** in the middle, or press <kbd>Space</kbd>.
- **Previous** goes back to the start of the track. **Next** skips to the next song in the queue, or stops if there's none.
- **Stop** (beside **Next**) stops the music and empties the queue.
- Click the **cover** to go to the song's album on its artist's page, or the **artist's name** to go to the top of their page.
- Click the **bar** to jump to any point. It shows the track's waveform, turning teal as it plays (to show a plain bar instead, switch off **Show waveform** in Settings → Media → Audio). Click the length on the right to see the time left instead.
- **Volume** works as it does for films, and Settings → Media → Audio → **Device output** chooses the speakers. Switch on **Normalise volume** there to play every song at the same loudness.

Playing a song queues the rest of its album after it, so the album plays on from there (switch off **Queue entire album** in Settings → Media → Playback to play just the one song). Clicking another song while one plays adds it to the queue: queued songs play in turn, each when the one before ends. Click the **queue** button at the bottom right (teal while anything's queued) to see what's playing and what's next: play a queued song straight away, move it up or down, remove it, or **Clear** the queue. To play songs straight away instead, or to be asked each time, change Settings → Media → Playback → **When something is playing**. Stopping the music, or starting a film, empties the queue. Quit while music's playing and it's all there next time: the song comes back paused where you left it, with its queue (unless Settings → General → **Restart playback** is **Never**, or Settings → Privacy → **Save recently played items** is off). Songs play on into each other without a break (gapless), so live albums and albums whose tracks run together sound as they should.

Media keys and your desktop's media controls work too. <kbd>Esc</kbd> stops the track (after closing an artist's page). Starting a film stops the music.

Bloom keeps count of how often you've played each song, and when you last did. A play counts once you've listened to half the song or four minutes of it, whichever comes first. Skipping ahead doesn't count as listening, and songs of 30 seconds or less are never counted. Counts belong to the song (its artist, album and title), not the file, so they're kept if you move, rename or re-encode your music. Nothing is counted while Settings → Privacy → **Save recently played items** is off, and **Clear history now** resets the counts.

## Artwork

For each album, Bloom uses the first cover it finds:

1. An image in the album's folder named `cover`, `folder`, `front`, `album` or `albumart` (JPEG, PNG or WebP).
2. A picture stored inside the music files.
3. A cover downloaded from [TheAudioDB](https://www.theaudiodb.com), a free, community-made music database.

An artist's picture comes from TheAudioDB, or from one of their album covers if there's none.

Covers already on your computer are found first, all at once, so they appear within seconds. Downloads come after, one at a time, as TheAudioDB asks: the Music tab shows **Downloading artwork** while they're under way. TheAudioDB is credited in **About Bloom**.

Downloading sends only the album and artist names. To turn it off, go to **Settings → Media → Audio** and switch off **Download missing artwork**. Bloom keeps downloaded artwork in `~/.cache/bloom/album-art`, so each piece is downloaded only once. If an album isn't found, Bloom waits 30 days before looking again.
