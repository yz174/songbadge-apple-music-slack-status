<div align="center">

<picture>
<source media="(prefers-color-scheme: dark)" srcset="docs/note-dark.svg">
<img src="docs/note.svg" width="88" alt="">
</picture>

# SongBadge

Your Apple Music or Spotify song as your Slack status, like on Discord.<br>
A free macOS menu bar app with a small player and trackpad gestures.

<a href="https://github.com/yz174/songbadge-apple-music-slack-status/releases/latest/download/SongBadge.dmg"><img src="docs/download.svg" height="48" alt="Download for Mac"></a>

<sub>macOS 14 or later, Apple silicon</sub>

<img src="docs/hero.webp" width="100%" alt="Illustration of the SongBadge player next to Slack. The song that is playing shows up as the Slack status, with a progress bar, and the album cover frames the profile photo.">

</div>

## Install

1. Open the DMG and drag SongBadge into Applications.
2. Open it. macOS stops it the first time, because I don't pay for Apple's $99 a year developer account. Click **Done**.
3. Open System Settings → Privacy & Security, scroll down and click **Open Anyway**.
4. Click **Start**, pick Apple Music or Spotify and click **Allow** when macOS asks.

Or let your AI agent do it. Send it the link to this repo and say **"Set this up for me"**. It finds the steps in [AGENTS.md](AGENTS.md).

## Connect Slack

1. Right-click the music note in your menu bar and choose **Connect Slack…**
2. Click **Create the Slack app…**, pick your workspace and install it.
3. On Slack's page, open **OAuth & Permissions** and copy the **User OAuth Token**.
4. Paste it into SongBadge and click **Connect**. It stays in your Mac's Keychain.

Now play something. SongBadge follows the app you started last and clears your status about a minute after the music stops. If you set a status yourself, it leaves that alone.

## Status styles

Pick one in the player.

<img src="docs/status.png" width="560" alt="Four Slack status styles for one song: Progress with a progress bar, Clean, Record and On loop">

## Gestures

<img src="docs/tour.png" align="right" width="290" alt="SongBadge gesture tour showing two fingers on the left edge of the trackpad to change the volume">

Use two fingers, in any app. For the edges, put one finger right on the rim. A short tour shows you each one. Open it with **Learn the gestures** on the card after the first start, or with **Gesture tour…** in the right-click menu.

| Gesture | What it does |
|---|---|
| Slide on the left edge | Volume |
| Slide on the right edge | Brightness |
| Slide on the top edge | Move through the song |
| Slide on the bottom edge | Next or previous song, or switch tabs |
| Tap a top corner | Play or pause |
| Hold a top corner | Mute your microphone |
| Draw a circle in the middle | Volume knob |

You can turn each one off in the menu.

## More

<details>
<summary><b>Slack icons and progress bar</b></summary>
<br>

Slack shows these as custom emoji. [Download the pictures](https://github.com/yz174/songbadge-apple-music-slack-status/releases/latest/download/Slack-emoji.zip), [add each one](https://slack.com/help/articles/206870177-Add-custom-emoji) and name it like its file, then quit and reopen SongBadge. Without them you get a plain 🎧 or 💿 and no bar.

| For | Add |
|---|---|
| Apple Music icon | `applemusic-dark` |
| Spotify icon | `spotify` |
| Record style | `record` |
| Progress bar, Apple Music | `am1` `am2` `am3` `b4` `b5` |
| Progress bar, Spotify | `sp1` `sp2` `sp3` `b4` `b5` |

</details>

<details>
<summary><b>Album cover as your Slack photo</b></summary>
<br>

Turn on **Album art on my photo** in the player. Your own photo comes back when the music stops, when you quit and when you disconnect.

</details>

<details>
<summary><b>Privacy</b></summary>
<br>

- There's no server of mine and no tracking.
- With your token, SongBadge can read profiles, change yours and list custom emoji. It can't read messages.
- To find a cover, it may send the song and artist to Apple's public search. Spotify covers come from Spotify.
- After an update, macOS may ask for your Mac password so SongBadge can read its token again.

</details>

<details>
<summary><b>Check that your download is real</b></summary>
<br>

Download SongBadge only from this page. To check the app in your Applications folder, run this in Terminal. No output means it's the real one.

```bash
codesign --verify --strict -R='identifier "app.songbadge" and certificate leaf = H"a790622041d3c658591be7a37d4f23418019664e"' /Applications/SongBadge.app
```

</details>

<details>
<summary><b>Known limits</b></summary>
<br>

- It doesn't run on Intel Macs.
- Scrolls that start right on an edge can get ignored, and the circle also scrolls the page a little.
- Two-finger right-click doesn't work in the top corners while the corner gestures are on.
- The microphone gesture mutes only your main microphone.
- Switching tabs needs the Accessibility permission, so it's off until you turn it on in the menu.
- Apple has no official way to read the trackpad like this, so a macOS update could break the gestures.

</details>

<details>
<summary><b>Uninstall</b></summary>
<br>

Choose **Disconnect Slack** in the menu, quit SongBadge and move it to the Trash. Then delete your Slack app at [api.slack.com/apps](https://api.slack.com/apps), which cancels its token.

</details>

<details>
<summary><b>Build it yourself</b></summary>
<br>

You need [Rust](https://rustup.rs) and Xcode's command line tools.

```bash
./bundle.sh             # makes SongBadge.app
./dmg.sh                # packs it into a DMG
cargo test --workspace  # runs the tests
```

</details>

## License

[MIT](LICENSE). The Apple Music and Spotify icons belong to their owners. SongBadge has no connection to Apple, Spotify or Slack.
