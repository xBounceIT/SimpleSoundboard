# SimpleSoundboard

A desktop audio console for routing clips and voice into a virtual microphone, built in Rust with **Rune** ([anomalyco/rune](https://github.com/anomalyco/rune), the GPU UI engine behind OpenCode Desktop) and **rune-kit** components.

![SimpleSoundboard with its sound bank and headphone monitor active](docs/soundboard.png)

## What it does

- Imports **MP3, WAV, OGG and FLAC** files from the native picker, by dropping them onto the window, or with `Ctrl+O`.
- After import it opens the trim editor automatically, so you can keep only a portion of the clip. **Audition** plays the selection with a playhead showing the current position.
- Every clip becomes a pad in the bank. Importing the same file again creates another pad, so one audio file can keep different trims, volumes and speeds. **Grab the grid handle** to change the order; right-click for Rename, Trim or Delete. Rename turns the pad title itself into an editable field.
- **Click a point on a pad's waveform** to jump straight to it: the clip on air seeks there, and any other pad starts from that point. Clicks elsewhere on the pad still play or stop it. Hovering a waveform previews the jump first — the band grows, the bars light up to the pointer and the pad shows the time under the cursor.
- **Search by title** and page through the bank with the arrows at the sides of the pad grid. The **Per page** selector in the toolbar (next to **Add sounds**) sets how many pads appear per page — **Auto** fills the window with whole rows — or pick **Infinite** to show every pad in one scrolling grid. The search filters as you type, resetting to the first page. The pad bank, the routing pane, the settings page and the player are floating cards over the dark canvas toned like the title bar; the page arrows sit on round discs toward the grid side of their rails.
- Assign each pad a **keyboard shortcut**: right-click the pad, choose Set shortcut, then press a Ctrl/Alt combination or an F-key. Shortcuts are checked for conflicts and saved with the bank.
- Plays one clip at a time: a new trigger stops the previous clip, and when the track ends the transport returns to ready. Click a pad that is on air to stop it; click it again to restart.
- Choose the audio output that receives the mix: a virtual cable, an audio interface or a mixer.
- Choose the physical microphone and, with **Mix my voice**, blend the voice into the clips.
- **Headphone monitor**: hear the same mix in headphones even when the main output goes to Discord.
- **Headphones only**: keep the clips on the headphones and leave the virtual microphone to your voice, so nothing from the bank reaches the call.
- **Settings page**: check for updates, install them and read the release notes in a dedicated panel, all without leaving the app.
- **Overlapping sounds** (off by default): let pads stack on top of each other instead of interrupting the previous clip.
- **Playback speed per pad** from 0.25× to 2×: click the clock in a pad's bottom row and drag the raised slider. The rate applies live to that sound only, snaps to 0.25× steps, and is saved with the bank.
- Shows a two-needle analog VU meter for the output and a signal indicator for the microphone.
- Controls: previous, play/pause, stop, next, loop, seek, master volume, **independent volume per pad** (up to 200% for a boost) and **independent playback speed per pad**.
- Remembers the bank, names, trims, volumes, per-pad speeds, devices, monitor, headphones-only route and page size in `%APPDATA%\SimpleSoundboard\state.json`. Development builds use a separate profile in `%APPDATA%\SimpleSoundboard-Dev\state.json`.
- Checks for updates on every launch and, when a newer version exists, shows a bottom-right notification with **Update now** and **See changes**; the second opens the settings page on the release notes.

## Routing to Discord

On Windows an application cannot write directly into the stream of a physical microphone. SimpleSoundboard uses the standard software-console approach: it sends the mix to a **virtual output device**, and the target app reads the opposite side of the same cable as its microphone.

1. Install a virtual audio cable, such as [VB-Audio Virtual Cable](https://vb-audio.com/Cable/), or use an existing virtual device (SteelSeries Sonar, VoiceMeeter and similar).
2. In SimpleSoundboard open **SOUND OUTPUT** and choose the cable's input side, for example `CABLE Input`.
3. In **HEADPHONE MONITOR** choose your headphones. When the output is virtual, the monitor is enabled automatically on a physical device, preferring headphones; select `None` to turn it off.
4. Enable **Mix my voice** if you want the microphone and the clips on the same channel.
5. Enable **Headphones only** to rehearse a clip without sending it: the bank goes to the headphones and the microphone keeps only your voice. It needs a headphone monitor and turns itself off when the monitor is removed.
6. In the target app — Discord, OBS, Teams, a browser — choose the cable's output side as the microphone, for example `CABLE Output`.

The signal stays on the computer: no file is uploaded to a cloud service.

> Tip: use headphones when the mix includes the microphone to avoid acoustic feedback. The master volume controls both the main output and the monitor.

## Trimming and renaming

When you import a file, the trim editor opens as soon as decoding is ready. The waveform becomes a single interactive surface: the selected portion is highlighted in blue, the rest is dimmed. Drag the two handles to set the start and end, or drag the center of the selection to move it. Press **Audition** to hear the selection: a colored playhead moves across the waveform from the chosen start to the chosen end. Press **Apply** to keep only that portion or **Cancel** to leave the clip intact.

Clips longer than a minute open the editor zoomed in: onto the valid portion when the pad already has a trim, or onto the first minute of an untouched clip. That keeps the cursor and handles precise instead of compressing minutes into a few pixels. Click anywhere on the waveform to place the cursor there, drag the handles or the selection to edit the trim, and middle-drag or scroll to pan. Use `Ctrl+scroll` or the zoom buttons to zoom, and the fit buttons to show the whole clip or return to the valid portion.

To manage an existing clip, right-click its pad: the context menu offers **Rename**, **Trim** and **Delete**. **Rename** turns the pad title directly into an editable field: **Enter** or the check mark saves, **Esc** or the X cancels. Trimming is applied to the playing sound, its duration and the displayed waveform. Names, order and trims are saved in local state.

To reorder the bank, grab the grid handle in the upper corner of a pad and drag it onto another: the cursor becomes a hand, the ghost follows the pointer, the target pad dims, and the order is saved on release.

To assign a keyboard shortcut, right-click a pad and choose **Set shortcut…**. The pad enters capture mode: press a combination such as `Ctrl+Alt+1` or `F5`. Shortcuts without Ctrl/Alt (except F-keys) and combinations reserved by the app are rejected. Use **Clear shortcut** in the same menu to remove it; the assigned keys appear next to the pad title.

Every pad always shows its volume slider in the bottom row, with the percentage next to it. Drag it to adjust that sound from 0% to 200%: values above 100% boost quiet clips and turn the slider amber. The change is heard immediately, even while the clip is playing, and is saved. The pad volume is multiplied by the overall **MASTER** volume.

The **clock** button in a pad's bottom row opens that pad's playback-speed slider in a raised panel above the pad. Choose 0.25×, 0.5×, 0.75×, 1×, 1.25×, 1.5×, 1.75× or 2×; the new rate is applied while the clip keeps playing and only affects that sound. The clock turns amber whenever the pad's rate is not 1×, and the choice is saved with the bank.

![Trim editor with the selected portion, start and end handles and the Audition command](docs/trim.png)

## Updates

On every launch the app queries the latest release published on GitHub. The check runs in the background and never delays or blocks the window: if the network does not respond, the app starts normally.

When a newer version is available, a notification appears in the bottom-right corner with the version number and two actions:

- **Update now**: downloads the Windows setup, verifies that it is a valid executable and launches it silently. The app closes, the setup replaces the files and then reopens the new version.
- **See changes**: opens the GitHub release page in the browser.

The local profile, sounds and settings in `%APPDATA%\SimpleSoundboard` are not touched by the update.

## Installation

Download the latest `SimpleSoundboard-Setup-X.Y.Z.exe` from the repository's **Releases** page.

The installer is per-user and does not require administrator privileges: it installs to `%LOCALAPPDATA%\Programs\SimpleSoundboard`, creates a Start menu entry and, if you choose it, a desktop shortcut. Uninstalling leaves the data in `%APPDATA%\SimpleSoundboard` in place.

> The setup is not code-signed: on first launch Windows SmartScreen may ask for confirmation. Code signing can be added to the workflow when a certificate is available.

## Running

Prerequisites: Windows 10/11, Rust **1.99.1** (pinned in `rust-toolchain.toml` — Rune's dev builds require it) and an audio device. Rune is consumed as a git dependency pinned to a fixed revision of `anomalyco/rune`, together with the same-revision `[patch.crates-io]` entries for its vendored `wgpu`/`wgpu-hal`/`naga`; keep every rev identical when bumping.

```powershell
# Development build: uses the isolated SimpleSoundboard-Dev profile
cargo run

# Official build: uses the SimpleSoundboard profile of the installation
cargo run --release
```

To create an executable:

```powershell
cargo build --release
# target\release\simple-soundboard.exe
```

The app uses these crates:

- `rune` (git pin of `anomalyco/rune`) — GPU-rendered UI: windows, layout, text, vector shape canvas for the waveforms/VU/EQ graph, native file dialog, file drops and headless `--snap`/`--tree`/`--script` tooling.
- `rune-kit` + `rune-theme-opencode` (same git pin) - themable kit components recolored to the console palette: Button/IconButton, Slider, Select, Switch, TextInput, SegmentedControl (settings tabs, speed presets), Badge, Divider, Callout, Card, Progress, Spinner, Toast, Dialog, Popover (the per-pad EQ editor) and the context Menu, plus the OpenCode icon catalog. Only the bespoke canvas surfaces (waveforms, trim editor, EQ graph, VU meter) are drawn by hand.
- `cpal` 0.18 — WASAPI output and input streams, including the separate monitor output.
- `symphonia` 0.6 — MP3/WAV/OGG/FLAC decoding.
- `ureq` — GitHub release check and setup download.
- `serde`/`serde_json` — local state and GitHub response parsing.

## Settings

The **hamburger menu** at the top left of the title bar switches between the soundboard and the settings page (the Settings entry badges when an update is available). The settings page has its own category list on the left and the selected category on the right, with **Esc** or **Back to the board** to leave it.

- **PREFERENCES** holds the behaviour switches. **Overlapping sounds** lets a new pad start without stopping the one on air: every pad keeps its own voice, the pad that was triggered again restarts, and the transport follows the newest voice — when it ends, the bar moves to whichever pad is still playing. Leaving it off keeps the classic exclusive cue.
- **ABOUT** is the app's identity and update centre: the running version, the latest published release and two actions — **Check for updates** asks GitHub again, **Install update** downloads the setup, verifies it is a Windows executable, runs it silently and closes the app while it replaces the files — followed by the release notes in a scrollable panel (headings, bullet points, full-changelog link, **Open on GitHub** for the full page) and the `state.json` the bank is saved to.

A check failure (no network, GitHub down) is reported inside the category instead of interrupting the soundboard: the bank and the transport keep working while the page is open.

## Commands

| Command | Shortcut |
| --- | --- |
| Play / pause the selected sound | `Ctrl+P` |
| Stop everything | `Esc` |
| Open the file picker | `Ctrl+O` |
| Focus the search field | `Ctrl+F` |
| Loop the current clip | `Ctrl+L` |

Transport commands are available from the buttons with mouse and keyboard. The window's minimize, maximize and close buttons sit at the top right of the title bar (drawn by Rune, like the OpenCode app's); dragging the window uses the empty top bar.

## Audio details

- The mixer works internally in 32-bit float and resamples linearly to the output sample rate.
- The headphone monitor is a second output stream that inherits the ready mix: no double playback and no double track advance.
- The monitor buffer is about 40 ms; the microphone is buffered for about 30 ms.
- The VU meter is drawn with Rune's vector shape canvas.
- Output and monitor are selected by name. If a device is no longer available, the app falls back to the default or disables the monitor.
- A new clip stops all previous voices unless **Overlapping sounds** is on in the settings, in which case each pad keeps its own voice and the transport follows the newest one.
- The end of a clip always resets the transport, even when the last block comes from a WAV with a different sample rate than the output.

## Development

```powershell
cargo fmt
cargo test
cargo clippy --all-targets
```

The 84 tests cover WAV and MP3 decoding, mixing, pause, loop, end of voice (including WAV files at a different sample rate), trigger exclusivity and polyphonic stacking, independent per-pad playback speeds, audio trimming, duplicate imports, trim-view zooming and panning, the decode cache, the monitor buffer, headphones-only routing, the library layout, release-note parsing, device preferences, virtual device detection, version comparison, setup asset selection and keyboard shortcut validation — plus headless Rune Runtime tests that tap pads, drag volume/reorder/trim handles, type into the search and rename fields, capture shortcuts, open the context menu and drive the global keys.

Main structure:

```
src/main.rs        Rune bootstrap (AppSpec, custom titlebar, key capture)
src/theme.rs       palette, rune-kit token seed and icon set
src/model.rs       bank model, trims and formatting (framework-free)
src/audio.rs       cpal, symphonia, mixer and headphone monitor (framework-free)
src/app.rs         app state, persistence, actions, telemetry poll, keyboard routing
src/app/view.rs    layout, hamburger navigation, custom title bar, pad wall, trim editor, EQ popup, routing, transport, settings page and overlays
src/update.rs      GitHub release, release notes, setup download and launch (framework-free)
build.rs           derives the app version from the git tag / release env var at build time
rust-toolchain.toml  pins Rust 1.99.1 (required by Rune dev)
installer/         Inno Setup script for the Windows setup
.github/workflows/release.yml  build and publish the release on vX.Y.Z tags
```

The binary also carries Rune's headless tooling for visual checks without opening a window, e.g. `simple-soundboard --snap out.png --scene trim` (scenes: `default`, `settings`, `about`, `trim`, `eq`, `speed`), `--tree` element dumps and `--script` input replays.

## Release

Releases are automated: [`.github/workflows/release.yml`](.github/workflows/release.yml) runs when a tag in the `vX.Y.Z` format is pushed. It builds the app, creates the Inno setup and publishes the GitHub release with generated notes and the `SimpleSoundboard-Setup-X.Y.Z.exe` asset.

The tag is the only source of truth for the version — there is no manual version bump. `build.rs` derives the version compiled into the app (and shown in About / used by the update check) from, in order: the `SIMPLE_SOUNDBOARD_VERSION` env var the workflow sets from the pushed tag, else the nearest reachable `vX.Y.Z` git tag, else the placeholder `version` in `Cargo.toml` (`0.0.0`, only a fallback for builds outside a git checkout).

```powershell
git add .
git commit -m "Whatever changed"
git push origin main
git tag v1.4.0          # <- this is the version bump
git push origin v1.4.0
```

To build the setup locally, install [Inno Setup 6](https://jrsoftware.org/isinfo.php). The app picks its version up from the nearest tag automatically; pass the same version to Inno Setup:

```powershell
$version = (git describe --tags --abbrev=0).TrimStart('v')
cargo build --release
& 'C:\Program Files (x86)\Inno Setup 6\ISCC.exe' installer\simple-soundboard.iss "/DAppVersion=$version"
# dist\SimpleSoundboard-Setup-$version.exe
```

## Limitations

- Routing to an external app requires a virtual audio device installed on the system.
- The headphone monitor requires a second available physical audio output.
- The project is designed and verified on Windows. Rune is cross-platform, but the file picker and routing instructions are optimized for Windows.
- There is no auto-advance: a clip ends and the transport returns to ready; the next track starts with the next command.
- Files are read from their original path and are not copied into the app folder.

## License

MIT — see [LICENSE](LICENSE).
