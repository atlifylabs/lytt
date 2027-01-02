# Listening on two devices

Use matching Lytt preview builds on a phone and a computer. Pair them once under **Settings → Devices** on the computer. Both apps still work independently.

## Which device will I hear?

| When | What happens |
| --- | --- |
| Neither player has an active track | Start a song on the device you want to hear. |
| The computer is playing or paused and you pick another song on the connected phone | The computer loads the new song. The phone keeps its normal transport controls. |
| The phone is playing and you press Space on the computer | The phone pauses. Press Space again to resume it. |
| You choose **Play here** on the phone or click the phone status under the title on desktop | The receiving player requests the current position. Once the old player releases its output and confirms, the new player starts from that point. |
| You open a song again later | Music starts at zero. Podcasts and audiobooks use the last saved position. |
| The connection goes away | The remote controls disappear. Each player can use its own files or an accessible Heim backup. |
| Two independent sessions reconnect | Playing wins over paused. If they match, the computer wins the tie. Both must recognize the current track in the shared catalog. |

A paused session still has an output. On the phone, open **Now Playing** to see which device is playing. In the desktop player, look below the title. File location answers a different question. A track marked **From computer** can be streaming to the phone while you listen on its speaker.

## What travels between players?

- The queue holds your explicit choices first. **Next from** shows the rest of the album, playlist or list you started. Drag rows in the desktop queue or edit the queue on the phone. **Clear** keeps the current track and the list that follows.
- The pair shares the actual shuffled order, repeat mode and likes. Find liked music under **Music → Liked**. Files need a shared audio ID before edits can travel. The desktop and phone each keep their own playlist files, volume, downloads and storage permissions.
- Discover and manage feeds on the computer. While connected, the phone can browse up to 1,000 recent podcast listings awaiting download, including items without a publication date. **Download on computer** requests the episode by its catalog ID. Once the file is ready and indexed, you can stream it from the computer or save it for offline listening.
- Choose **Set category** on desktop. An individual track choice takes priority over an artist rule, then Lytt falls back to the source category. Artist rules stay on the computer. When paired, the phone caches the resulting choices by audio ID, including for offline copies. Reset a rule on desktop and reconnect to pick up the change. A backup preserves the source category.
- The player reports its source and cached audio ranges for the current track over the live connection. The solid section of the seek bar shows position. Shading on desktop or diagonal lines on E-Ink mark buffered audio. A seek can leave a gap. The display estimates time from file offsets.
- Direct pairing carries live controls. Heim can preserve backed-up audio and spoken-audio progress when a player sleeps. A sleeping player cannot receive a playback command.

## Reconnecting safely

The player that produces sound owns the clock. Playback requests name a live session on the paired device. The receiver checks the current session when it accepts a request and again on the player thread. The request times out if the player cannot handle it. Late or disconnected requests are discarded. A failed transfer may require pressing Play again if the destination cannot open the source.

Queue and like edits survive restarts. The most recent queue edit wins as a whole, with a device ID breaking ties. Each track’s like or unlike merges separately. Editing both queues while disconnected can replace one sequence when the devices meet. The pair exchanges content IDs and display metadata. Podcast requests use identifiers from the computer’s own feed catalog.

## Design references

[Spotify Connect](https://support.spotify.com/us/article/spotify-connect/) and [Now Playing](https://support.spotify.com/us/article/now-playing/) informed the single active output and familiar transport controls. [Spotify’s player API design](https://engineering.atspotify.com/2022/4/spotifys-player-api) and [transfer playback](https://developer.spotify.com/documentation/web-api/reference/transfer-a-users-playback) distinguish controlling the current output from choosing a new one. Lytt makes that choice explicit with **Play here**.

[Play Queue](https://support.spotify.com/us/article/play-queue/) informed the drag handles and contextual menus. [Shuffle](https://support.spotify.com/us/article/shuffle-play/) and [Spotify Engineering’s discussion of shuffle order](https://engineering.atspotify.com/2025/11/shuffle-making-random-feel-more-human) helped frame a key expectation. Both screens should agree on what comes next. Lytt generates one order and shares it. [Your Library](https://support.spotify.com/us/article/your-library/) informed the single **Like** action and the **Liked** filter.
