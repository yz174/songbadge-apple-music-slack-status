# SongBadge

SongBadge is a free macOS menu bar app that shows the Apple Music or Spotify song you're playing as your Slack status, like Discord does. It also has a small player and seven trackpad gestures.

<p align="center">
  <img src="docs/status.png" width="640" alt="Four Slack status styles for one song: Progress with a progress bar, Clean, Record and On loop">
</p>
<p align="center">
  <img src="docs/panel.png" height="520" alt="SongBadge player with album cover, song position, playback buttons and Slack status styles">
  <img src="docs/tour.png" height="520" alt="SongBadge gesture tour showing two fingers on the left edge of the trackpad to change the volume">
</p>

**[Download SongBadge](https://github.com/yz174/songbadge-apple-music-slack-status/releases/latest/download/SongBadge.dmg)** for Macs with Apple silicon, macOS 14 or later.

## How do I install it?

1. Open the DMG and drag SongBadge into Applications.
2. Open SongBadge. macOS blocks it the first time, because I don't pay for Apple's $99 a year developer account.
3. Open System Settings, go to Privacy & Security, scroll down and click **Open Anyway**. Apple explains this step [here](https://support.apple.com/en-us/102445).
4. Allow SongBadge to control Music when macOS asks. The player buttons need it.

A short tour opens and lets you practise each gesture. After that, look for the music note in your menu bar. Click it for the player, right-click it for the menu.

## How do I show Apple Music on my Slack status?

1. Right-click the music note and choose **Connect Slack…**
2. Click **Create the Slack app…** and pick your workspace. Click Create and Install, then Allow. This Slack app is your own. Some workspaces ask an admin to approve it first.
3. In the app's settings on Slack, open **OAuth & Permissions** and copy the **User OAuth Token**.
4. Paste it into SongBadge and click **Connect**.

Play a song and your status changes with it. It clears about a minute after the music stops. If you set a status yourself, SongBadge leaves it alone until you clear it.

## How do I show Spotify on my Slack status?

The same way. Pick Spotify in the player. I built the Spotify part without testing it on a real account, so please [open an issue](https://github.com/yz174/songbadge-apple-music-slack-status/issues) if something is off.

## How do I get the icons and the progress bar?

Slack shows them as custom emoji, so your workspace needs the pictures from the **Slack emoji** folder in the DMG. They're also in [`emoji`](emoji).

1. In Slack, click your workspace name and open the page for customizing the workspace. Slack explains it [here](https://slack.com/help/articles/206870177-Add-custom-emoji).
2. Add each picture and give it the same name as its file, for example `applemusic-dark`.

| For | Add |
|---|---|
| Apple Music icon | `applemusic-dark` |
| Spotify icon | `spotify` |
| Record style | `record` |
| Progress bar, Apple Music | `am1` `am2` `am3` `b4` `b5` |
| Progress bar, Spotify | `sp1` `sp2` `sp3` `b4` `b5` |

Without them you get a plain 🎧 or 💿 and no bar.

## Which trackpad gestures are there?

All of them use two fingers and work in every app. For the edges, put one finger right on the rim.

| Gesture | What it does |
|---|---|
| Slide on the left edge | Volume |
| Slide on the right edge | Screen brightness |
| Slide on the top edge | Move through the song |
| Slide on the bottom edge | Next or previous song, or switch tabs |
| Tap a top corner | Play or pause |
| Hold a top corner | Mute or unmute your microphone |
| Draw a circle in the middle | Volume knob |

You can turn each one off under **Trackpad gestures** in the menu. Switching tabs needs the Accessibility permission, so it's off until you ask for it there.

## Can the album cover be my Slack photo?

Yes. Turn on **Album art on my photo** in the player. SongBadge saves your own photo first and puts it back when the music stops, when you quit and when you disconnect.

## Is it safe?

- Your Slack token stays in your Mac's Keychain. With it, SongBadge can read profiles, change yours and see the list of custom emoji. It can't read messages.
- SongBadge sends your status to Slack. To find a cover, it sends the song and artist to Apple's public search, or the track link to Spotify. There's no server of mine and no tracking.
- After an update, macOS may ask for your Mac password so that SongBadge can read its token again.

## What doesn't work yet?

- Intel Macs.
- Scrolls that start right on an edge can get ignored, and the circle gesture also scrolls the page a little.
- A two-finger right-click doesn't work in the top corners while the corner gestures are on.
- The microphone gesture mutes only your main microphone.
- Apple has no official way to read the trackpad like this, so a macOS update could break the gestures. SongBadge switches them off if the data looks wrong.

## How do I remove it?

Choose **Disconnect Slack** in the menu, quit SongBadge and move it to the Trash. You can delete your Slack app at [api.slack.com/apps](https://api.slack.com/apps).

## How do I build it myself?

You need [Rust](https://rustup.rs) and Xcode's command line tools.

```bash
./bundle.sh
```

This makes `SongBadge.app`. `./dmg.sh` packs it into a DMG, and `cargo test --workspace` runs the tests.

## License

The code is [MIT](LICENSE). The Apple Music and Spotify icons belong to their owners. SongBadge has no connection to Apple, Spotify or Slack.
