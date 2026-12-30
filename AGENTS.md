# SongBadge, for AI agents

SongBadge is a macOS menu bar app. It shows the song playing in Apple Music or Spotify as the user's Slack status.

- The user wants to use it: follow **Set it up** below.
- The user wants to change the code: go to **Work on the code**.

## Set it up

What the user needs:

- A Mac with Apple silicon and macOS 14 or later.
- Apple Music or Spotify, the Mac app.
- A Slack workspace. In some of them an admin has to approve the app.

Nothing else. No Apple developer account, no server and no payment.

The Slack part is a small private Slack app that each person makes for themselves. It isn't a bot. Slack gives them a **User OAuth Token** for it, and that token is the only secret in this setup.

**The token goes from Slack's page straight into SongBadge's window, by the user's own hands.** Anyone who has it can change their Slack profile. Say this before step 3. If they paste it into the chat anyway, have them delete the app at [api.slack.com/apps](https://api.slack.com/apps), which cancels the token, and do step 3 again.

Do the steps you can do yourself. For the rest, give the user one step at a time and wait until they say it worked. If you can't run commands on their Mac, send them the [download link](https://github.com/yz174/songbadge-apple-music-slack-status/releases/latest/download/SongBadge.dmg) for step 1 and guide them from there.

### 1. Install the app

Check the Mac first. `uname -m` must print `arm64`, and `sw_vers -productVersion` must be 14 or higher.

If `pgrep -x songbadge` prints a number, this is an update. The user right-clicks the music note and chooses **Quit** before you install. After the install, macOS may ask for their Mac password so that SongBadge can read its token again. They type it into the macOS window and click **Always Allow**.

Tell the user that you'll download SongBadge from GitHub and put it in Applications. Tell them too that Apple hasn't checked the app, because the author doesn't pay for a developer account, and that macOS may not show its usual warning when you download it for them. When they agree, run:

```bash
(
  set -e
  dir="$(mktemp -d)" && mkdir "$dir/dmg"
  curl -fsSL -o "$dir/SongBadge.dmg" https://github.com/yz174/songbadge-apple-music-slack-status/releases/latest/download/SongBadge.dmg
  trap 'hdiutil detach -quiet "$dir/dmg"' EXIT
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$dir/dmg" "$dir/SongBadge.dmg"
  codesign --verify --strict -R='identifier "app.songbadge" and certificate leaf = H"a790622041d3c658591be7a37d4f23418019664e"' "$dir/dmg/SongBadge.app"
  ditto "$dir/dmg/SongBadge.app" /Applications/SongBadge.app
  open /Applications/SongBadge.app
)
```

The `codesign` line proves that the app comes from this project. If it fails, nothing gets installed. Stop there and tell the user that the download is not the real app.

If macOS blocks the app, the user opens System Settings → Privacy & Security and clicks **Open Anyway**. That click is theirs to make.

On the first start a welcome covers the screen. The user clicks **Start**, picks a player and clicks **Allow** if macOS asks, and then SongBadge's player opens under the music note. Escape skips the welcome, and later starts don't show it. You can't click through it for the user. Tell the user that trackpad gestures are on, that holding a top corner of the trackpad mutes the microphone, and that they can turn each gesture off under **Trackpad gestures** in the right-click menu.

Done when `pgrep -x songbadge` prints a number and the user sees a music note in the menu bar. If the note is missing, the menu bar may be full, and quitting another menu bar app makes room.

### 2. Let it see the music

In the welcome, the user picks Apple Music or Spotify. SongBadge opens that app if it's closed, and macOS asks whether SongBadge may control it. They click **Allow**, then play a song. If they clicked **Don't Allow**, they can turn it on in System Settings → Privacy & Security → Automation.

Done when a click on the music note shows the song in the player.

### 3. Connect Slack

Skip this step if the first line of the right-click menu already says **Slack: connected as**.

1. The user right-clicks the music note, chooses **Connect Slack…** and clicks **Create the Slack app…** Slack opens in the browser with everything filled in. If they're signed out there, they sign in first.
2. They pick their workspace, click **Create and Install** and then **Allow**. If Slack only offers **Create**, they click that and then **Install to Workspace** on the page that opens.
3. On the settings page of the new app, they open **OAuth & Permissions** and copy the **User OAuth Token**. It starts with `xoxp-`.
4. They paste it into SongBadge's window and click **Connect**. SongBadge keeps it in the Mac's Keychain.

The Slack app may read profiles, change the user's own profile and list custom emoji. It can't read messages.

If Slack says that an admin has to approve the app, the user sends the request it offers. Once an admin says yes, they open their app at [api.slack.com/apps](https://api.slack.com/apps), install it there and go on with copying the token. They don't create a second app.

Done when the first line of the right-click menu says **Slack: connected as** and their name, and the song shows up on their Slack profile.

### 4. Offer the extras

Setup is complete. Mention these once, and help with the ones they want:

- **Start at login** is in the right-click menu.
- **Album art on my photo** is a switch in the player. It puts the cover on their Slack photo while music plays.
- **Icons and the progress bar** need custom emoji in Slack. The table in [README.md](README.md) says which ones. Download those files from `https://raw.githubusercontent.com/yz174/songbadge-apple-music-slack-status/main/emoji/` into a folder in the user's Downloads. The user [adds each one in Slack](https://slack.com/help/articles/206870177-Add-custom-emoji), named like its file without the ending. Some workspaces let only admins add emoji. Then they quit and reopen SongBadge, and pick **Progress** in the player for the bar.

### When something is wrong

The first line of the right-click menu tells you what's going on.

| It says | Do this |
|---|---|
| Slack: not connected | Do step 3. If it worked before, the user quits and reopens SongBadge and clicks **Always Allow** when macOS asks for the Mac password. |
| Slack: the token was refused, connect again | Copy the token again from [their Slack app](https://api.slack.com/apps) and paste it as in step 3. |
| Slack: the new token did not work, so the old one stays | The same. |
| Slack: your own status is showing | They set a status themselves, and SongBadge leaves it alone. Clear it in Slack. |
| Slack: you changed your photo, so album art is off | Turn **Album art on my photo** on again if they want it. |
| Slack: your saved photo is gone, please set it again | They upload their own photo in Slack. |
| Slack: your photo is not back yet, try again when online | Check the internet connection, then choose **Disconnect Slack** again. |
| Slack: something went wrong, trying again | Check the internet connection and wait a minute. |

## Work on the code

- `logic` holds the rules and never calls macOS. `app` is the macOS part. New rules and their tests go into `logic`.
- Before you finish, run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all -- --check`.
- Tests talk to the fake Slack in `app/src/slack/fake.rs`. They never reach the real Slack or the Keychain, so keep it that way. Every token in a test is made up.
- The token never goes into a log, an error text or a file.
