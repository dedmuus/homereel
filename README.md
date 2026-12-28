![Homereel: your own videos, in your own folders, never online](docs/images/hero.jpg)

# Homereel

Homereel is a Windows desktop app for browsing and playing videos, images, and GIFs
stored on this PC. It shows files only from the folders you choose, as a homepage, a
thumbnail grid, or Cover Flow. It also has a built-in player, playlists, and a trim tool, and it
works entirely offline.

Flip through a folder in Cover Flow:

![Flipping through videos in Cover Flow](docs/images/cover-flow.webp)

![The homepage, with rows for Continue Watching, Recently Added, and a folder](docs/images/home.jpg)

<p>
<img src="docs/images/folders.jpg" width="49%" alt="A folder page, with its subfolders as categories">
<img src="docs/images/player.jpg" width="49%" alt="A video in fullscreen with the control bar">
</p>
<p>
<img src="docs/images/trim.jpg" width="49%" alt="The trim tool, with a start and an end set">
<img src="docs/images/pin.jpg" width="49%" alt="A see-through video pinned on top of a page of notes">
</p>

![Four slides from Wrapped: top five, most played, most active day, and longest streak](docs/images/wrap.jpg)

The videos in these pictures were drawn for this page.

## More Features

*   **Random mode**: The dice in the player turns it on and off, and is orange while it is on.
    The dice on a page, or a folder's right-click menu, plays everything there with it on.
    To keep a folder out of it, right-click the folder and tick "Leave out of random".
*   **Like**: A heart adds the video that is playing to the Favorites playlist.
*   **Wrapped**: Late in December, a few slides show what you watched this year. It is counted
    and kept on this PC.
*   **Add to playlist**: A button in the player adds the current video to any playlist. On a
    playlist's page, the X on a thumbnail takes the video out. The file is not touched.

The full design is in [docs/designs/homereel.md](docs/designs/homereel.md).

## What You Need

| Program | Details |
| :--- | :--- |
| Windows | The app only runs on Windows |
| Rust | MSVC version, with Visual Studio Build Tools. The project was built with Rust 1.100 |
| GStreamer 1.28.10 | MSVC version, full install, in `C:\gstreamer` |
| FFmpeg and FFprobe | In `PATH`, or in a folder chosen in the app's settings. Used for video thumbnails, file details, and trimming. The tests need them in `PATH` |

GStreamer comes from
<https://gstreamer.freedesktop.org/data/pkg/windows/1.28.10/msvc/>. Download
`gstreamer-1.0-msvc-x86_64-1.28.10.exe` and its `.sha256sum` file, and check that the
sum matches. The installer is not digitally signed.

## Setup

The GStreamer installer does not set these variables. Run this in each new PowerShell
window before the commands below:

```powershell
$env:PATH = "C:\gstreamer\bin;$env:PATH"
$env:PKG_CONFIG_PATH = "C:\gstreamer\lib\pkgconfig"
```

Check the setup. The first two must print 1.28.10:

```powershell
gst-inspect-1.0 --version
pkg-config --modversion gstreamer-1.0
ffmpeg -version
ffprobe -version
```

## Build and Run

Run these in the project folder.

```powershell
cargo build --release
cargo run --release
```

The built app is `target\release\homereel.exe`. It loads GStreamer from
`C:\gstreamer\bin`, or from `PATH`.

## Test

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Two test windows check playback and Cover Flow. The file is optional for Cover Flow:

```powershell
cargo run --release --example playback_test -- "C:\path\to\video.mp4"
cargo run --release --example cover_flow_test -- "C:\path\to\video.mp4"
```

## Where Data Is Kept

The app keeps its own files in `%LOCALAPPDATA%\Homereel`. It was called Video Hub at first, and
it renames a `VideoHub` folder from then when it starts. It never changes your original
videos, images, or GIFs. A file only leaves its folder when you choose **Move to Recycle Bin**
in its right-click menu, and you can restore it from there.

| Name | What it holds |
| :--- | :--- |
| `library.db` | Folders, playlists, watch positions, and settings |
| `backups\` | The last three backups of `library.db` |
| `thumbs\` | Thumbnails |
| `custom\` | Thumbnails you chose yourself |
| `subtitles\` | Subtitle files changed into a type the player reads |
| `homereel.log` | Log |

To use a different folder, set `HOMEREEL_DATA` before starting the app:

```powershell
$env:HOMEREEL_DATA = "D:\HomereelData"
cargo run --release
```

## Keyboard Shortcuts

| Keys | Action |
| :--- | :--- |
| Space | Play or pause |
| N, P | Next, previous |
| F, Esc | Fullscreen, leave fullscreen |
| Shift, Alt, Ctrl, or Ctrl+Alt with Left or Right | Jump 3 seconds, 10 seconds, 1 minute, or 5 minutes |
| Mouse wheel over the video | Volume. Sideways moves through the video |
| Double-click, F11 | Fullscreen |
| Mouse side buttons | Back, forward |
| Up, Down | Volume up, volume down, in the player |
| Ctrl+Up, Ctrl+Down, M | Volume up, volume down, mute, on any page |
| +, -, = | Faster, slower, normal speed |
| [, ] | A little slower, a little faster |
| E, S, T | Next frame, stop, show the time |
| B, V, Alt+V | Next audio track, next and previous subtitle track |
| Shift+V, Shift+A | Subtitles on or off, next speaker |
| J, K | Sound earlier, later |
| G, H | Subtitles earlier, later |
| A, C | Fit or fill the window |
| R, X | Random mode on or off (in the library, X plays the page in random order) |
| L | Repeat this video, the queue, or nothing |
| Ctrl+O, Ctrl+L, Ctrl+P, Ctrl+I, Ctrl+Q | Open file, queue, settings, file details, exit |
| Y | Like (Homereel's own) |
| Ctrl+Alt+P | Unpin the player, from any app |

Text boxes get typed keys first. Outside the player page, the arrow keys and Enter
control the current view.

## Restoring a Backup by Hand

If the library cannot be opened, the app offers to restore the latest backup. Follow these
steps to restore an older one.

Backups are named `library-YYYY-MM-DD.db`. One made before a change to the database's
structure is named `library-YYYY-MM-DD-before-v<number>.db`.

1.  Close Homereel.
2.  List the backups, newest first:

    ```powershell
    $data = if ($env:HOMEREEL_DATA) { $env:HOMEREEL_DATA } else { "$env:LOCALAPPDATA\Homereel" }
    Get-ChildItem "$data\backups\*.db" | Sort-Object LastWriteTime -Descending
    ```

3.  In the same window, put the name of the backup you want in the first line, then run
    this. It keeps the current library under a new name. The `-wal` and `-shm` files belong
    to the current library, so they must not stay beside the restored one.

    ```powershell
    $backup = "library-2026-12-27.db"
    if (Test-Path "$data\backups\$backup") {
        $old = "$data\library-old-$(Get-Date -Format yyyyMMdd-HHmmss).db"
        foreach ($end in "", "-wal", "-shm") {
            if (Test-Path "$data\library.db$end") {
                Move-Item "$data\library.db$end" "$old$end" -ErrorAction Stop
            }
        }
        Copy-Item "$data\backups\$backup" "$data\library.db"
    } else { "There is no backup with that name." }
    ```

4.  Start Homereel. Changes made after the backup are not in the restored library.

## Credits

*   **Look**: Based on ["VLC Redesign"](https://www.figma.com/community/file/1691465999134370980/vlc-redesign)
    by Juxtopposed, licensed [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
    Changes: the design was rebuilt in Slint for this app, and pages that are not in the
    original were added.
*   **Font**: Roboto Slab, Copyright 2018 The Roboto Slab Project Authors
    (<https://github.com/googlefonts/robotoslab>), Apache License 2.0. The license text is in
    [assets/fonts/LICENSE.txt](assets/fonts/LICENSE.txt).
*   **Interface**: [Slint](https://slint.dev). The `slint` package offers a choice of
    GPL 3.0, the Slint Royalty-free License 2.0, or the Slint Software License 3.0.
*   **Playback**: [GStreamer](https://gstreamer.freedesktop.org). The license texts for it
    and its plugins are in `C:\gstreamer\share\licenses`.
*   **Thumbnails, file details, and trimming**: [FFmpeg](https://ffmpeg.org), run as a separate
    program. Its license depends on the build. `ffmpeg -L` shows it.

Review these licenses before giving the app to anyone else.
