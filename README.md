![Homereel: your own videos, in your own folders, never online](docs/images/hero.jpg)

# Homereel

Homereel is a Windows desktop app for browsing and playing videos, images, and GIFs
stored on this PC. It shows files only from the folders you choose, as a homepage, a
thumbnail grid, or Cover Flow. It also has a built-in player, playlists, and a trim tool, and it
works offline. It goes online only to get its own updates, and only if you ask it to.

**The interface design is inspired by [Juxtopposed](https://www.youtube.com/@juxtopposed)** and
the video [I Redesigned VLC After 25 Years](https://www.youtube.com/watch?v=ERFeOgqk324).

[Download the latest version](https://github.com/dedmuus/homereel/releases/latest)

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

*   **Moving homepage**: The rows drift slowly past, and stop under the mouse. A sideways mouse
    wheel moves them too.
*   **Jump to a folder**: Point at the ticks beside a long page to see its folders. Turn them with
    the mouse wheel, or click a folder to go there. Under "Experimental" in settings, you can
    change this wheel to an A to Z bar.
*   **Search**: Finds folders as well as files.
*   **Random mode**: The dice in the player turns it on and off, and is orange while it is on.
    The dice on a page, or a folder's right-click menu, plays everything there with it on.
    To keep a folder out of it, right-click the folder and tick "Leave out of random".
*   **Queue**: Right-click a video to add it, or drag files from Windows onto the open queue. What
    you add plays next, and stays until you press "Clear" at the top, even when you play
    something else or close Homereel. "Your queue" in the sidebar goes on where you stopped.
*   **Pop out**: Right-click the video and choose "Pop out" to give it its own window. You can make
    it fullscreen on another screen while you look through the library and add to its queue.
*   **Play on other monitors**: Right-click the video and choose a monitor, or "All monitors". Each
    copy fills its monitor, stays in sync with the player, and has its own opacity.
*   **Vertical videos**: A blurred copy fills the space beside them. Right-click the video for the
    other choices: black sides, the same video several times side by side, always in sync, or zoomed
    in to fill the window. Each one applies on every monitor.
*   **Open videos from Windows**: Press "Set up…" under "Opening videos" in settings, then make
    Homereel the default. After that, double-clicking a video plays it in Homereel.
*   **Like**: A heart adds the video that is playing to the Favorites playlist.
*   **Wrapped**: Late in December, a few slides show what you watched this year. It is counted
    and kept on this PC.
*   **Add to playlist**: A button in the player adds the current video to any playlist. On a
    playlist's page, the X on a thumbnail takes the video out. The file is not touched.

## Install

1.  Download `Homereel-Setup.exe` from the
    [latest release](https://github.com/dedmuus/homereel/releases/latest), and open it. It is not
    digitally signed, so Windows may warn you: press **More info**, then **Run anyway**.
2.  Press **Next** until it is done. It needs no administrator, unless Windows is missing
    Microsoft's Visual C++ runtime.

The installer also downloads the two programs that Homereel uses, up to 650 MB in all:
[GStreamer](https://gstreamer.freedesktop.org) plays the videos, and [FFmpeg](https://ffmpeg.org)
makes the thumbnails and trims. Both come from their own download pages, are checked, and are kept
in Homereel's folder, so copies you already have are not touched. Everything takes about 600 MB.

To uninstall, open Windows' **Settings**, then **Apps**. GStreamer and FFmpeg go with it. Your
videos stay, and so does your library, in `%LOCALAPPDATA%\Homereel`.

**If you used the zip before**, run the installer once and delete the old folder. Your library is
kept.

The rest of this page is for building the app yourself.

## Updates

Open **Settings** and press **Check for updates**. If there is a new version, the button changes to
**Update and restart**, which downloads it from this page, checks it, and opens it. What is new
is listed below the button. Your library stays as it is. To have Homereel look by itself, tick **Check for updates when Homereel opens**.
It is off at first. Only GitHub is contacted, and nothing about your library is sent.

Version 0.1.0 cannot do this yet, so run the installer of a newer version once.

## What You Need to Build It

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
its own folder, then `C:\gstreamer\bin`, then `PATH`.

## Make the Installer

Install [Inno Setup 6.7](https://jrsoftware.org/isinfo.php), build the app, then run:

```powershell
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer\homereel.iss
```

If Inno Setup was installed for all users, it is in `C:\Program Files (x86)\Inno Setup 6`. The
installer is `target\installer\Homereel-Setup.exe`.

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

**Keyboard shortcuts** in the menu shows them on a keyboard. Point at a key, or press it, to see
everything it does.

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

## License

Homereel is free software under the [GNU General Public License, version 3](LICENSE). You can use,
share, and change it. If you share a changed version, you must share its code under the same
license. It comes with no warranty.

The parts under Credits have their own licenses.

## Credits

*   **Interface design**: Inspired by [Juxtopposed](https://www.youtube.com/@juxtopposed) and the
    video [I Redesigned VLC After 25 Years](https://www.youtube.com/watch?v=ERFeOgqk324). It is
    based on the design file from it,
    ["VLC Redesign"](https://www.figma.com/community/file/1691465999134370980/vlc-redesign),
    licensed [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Changes: the design was
    rebuilt in Slint for this app, and pages that are not in the original were added.
    Juxtopposed and VideoLAN are not connected to Homereel.
*   **Code**: Written with [Claude](https://claude.com/claude-code), by Anthropic.
*   **Font**: Roboto Slab, Copyright 2018 The Roboto Slab Project Authors
    (<https://github.com/googlefonts/robotoslab>), Apache License 2.0. The license text is in
    [assets/fonts/LICENSE.txt](assets/fonts/LICENSE.txt).
*   **Interface toolkit**: [Slint](https://slint.dev), used under GPL 3.0.

    [![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)
*   **Playback**: [GStreamer](https://gstreamer.freedesktop.org). The license texts for it
    and its plugins are in `share\licenses` in its folder.
*   **Thumbnails, file details, and trimming**: [FFmpeg](https://ffmpeg.org), run as a separate
    program. Its license depends on the build. `ffmpeg -L` shows it.
