mod view;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Weak,
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

use rune::{Key, KeyEvent, PointerPress, TextEdit, Tx, WakeKey, Waker, WindowEvent};
use rune_kit::SelectState;
use serde::{Deserialize, Serialize};

use crate::{
    audio::{self, AudioEngine, DeviceChoice, TransportSnapshot},
    model::{
        EQ_MAX_Q, EQ_MIN_Q, EqBand, EqBands, KeyShortcut, KeyStroke, MAX_PLAYBACK_SPEED,
        MAX_SOUND_VOLUME, MIN_PLAYBACK_SPEED, Sound, SoundId, SoundStatus, default_eq_bands,
        format_percent, is_supported_audio, normalize_eq_bands, normalize_peak,
        normalize_playback_speed, peak_to_db, sound_id,
    },
    update::{self, AvailableUpdate},
};

pub use view::view;

type SceneFn = fn(&mut SoundboardApp);

/// Named states for headless snapshots (`--scene`).
pub(crate) const SCENES: &[(&str, SceneFn)] = &[
    ("default", |_| {}),
    ("navmenu", |s: &mut SoundboardApp| s.nav_menu_open = true),
    ("settings", |s: &mut SoundboardApp| s.settings_open = true),
    ("about", |s: &mut SoundboardApp| {
        s.settings_open = true;
        s.settings_section = SettingsSection::About;
    }),
    ("trim", |s: &mut SoundboardApp| {
        if let Some(id) = s.selected_id {
            // Field-level setup so the scene renders even while the
            // decode is still running.
            s.trim_target = Some(id);
            s.trim_start_pct = 15.0;
            s.trim_end_pct = 70.0;
            s.trim_view_start_pct = 0.0;
            s.trim_view_end_pct = 100.0;
            s.trim_cursor_pct = 15.0;
        }
    }),
    ("eq", |s: &mut SoundboardApp| {
        if let Some(id) = s.selected_id {
            s.eq_panel = Some(id);
        }
    }),
    ("speed", |s: &mut SoundboardApp| {
        if let Some(id) = s.selected_id {
            s.speed_panel = Some(id);
        }
    }),
    ("infinite", |s: &mut SoundboardApp| {
        s.page_size = PageSize::Infinite;
    }),
    ("drag", |s: &mut SoundboardApp| {
        if let Some(id) = s.selected_id {
            s.tile_drag = Some(TileDragState {
                dragged: id,
                target: Some(id),
                local: (430.0, 300.0),
                start_local: (430.0, 300.0),
                window: (430.0, 300.0),
                start_window: (430.0, 300.0),
            });
        }
    }),
];

const STATE_VERSION: u32 = 2;

/// Clips longer than this open the trim editor zoomed in, so the cursor can
/// land on a precise point instead of spanning minutes in a few pixels.
const TRIM_AUTO_ZOOM_SECONDS: f32 = 60.0;

/// Narrowest slice of the clip the trim waveform can show, in percent.
const MIN_TRIM_VIEW_SPAN_PCT: f32 = 0.1;

/// A zoom-out that lands within this distance of the whole clip snaps to
/// it, so the minimum zoom always shows the full sound.
const FULL_TRIM_VIEW_TOLERANCE_PCT: f32 = 0.25;

/// Extra context kept around the valid portion when zooming onto it, as a
/// fraction of the selection: enough room to grab and extend both handles.
const TRIM_VIEW_PADDING_RATIO: f32 = 0.2;

/// Fixed page-size choices offered in the toolbar, in sounds per page.
pub(crate) const PAGE_SIZE_OPTIONS: [usize; 7] = [3, 6, 9, 12, 18, 24, 48];

/// Ceiling for [`PageSize::Auto`] on very tall windows.
const MAX_AUTO_PAGE_SIZE: usize = 60;

/// Narrowest a pad may get, in rem. Wider windows add columns instead of
/// stretching the same three pads across the whole library.
const MIN_TILE_WIDTH_REM: f32 = 16.0;

/// Ceiling on the Auto column count, so 4K windows still get readable pads.
const MAX_AUTO_COLUMNS: usize = 10;

/// Resting height of a pad, in rem (`h_48` in the grid).
const TILE_HEIGHT_REM: f32 = 12.0;

/// Points per rem in the layout metrics. Rune sizes in points directly; the
/// metrics were tuned in rem at the GPUI default of 16px, so the conversion
/// is pinned here and the chrome heights in the view match the constants the
/// Auto page-size formula assumes.
pub(crate) const REM: f32 = 16.0;

/// Width of the routing console on the right, in rem.
pub(crate) const ROUTING_PANEL_WIDTH_REM: f32 = 20.0;

/// Width of one side page rail beside the pad grid, in rem (48pt in the view:
/// a 38pt round button flush against the rail's inner edge). Both rails
/// together narrow the grid in paged modes; the Infinite mode has no rails
/// and gets the full width back.
pub(crate) const PAGE_RAIL_WIDTH_REM: f32 = 3.0;

/// Ceiling on PCM retained across the whole bank, in bytes of unique decoded
/// audio. A pad keeps its PCM in RAM so a press plays instantly, and f32
/// stereo costs ~10MiB per minute: an unbounded bank of long files exhausts
/// RAM many times over. A trimmed pad only ever holds the region it plays (see
/// `decode_window`), so this ceiling mostly bounds a bank of long, untrimmed
/// files; past it the least-recently-touched idle pads unload their PCM
/// (keeping durations and peak waveforms for the UI) and reload on demand when
/// played or trimmed. The pad on air, the selected pad and the pad being
/// trimmed are never unloaded, and a single pad may exceed the budget on its
/// own.
const PCM_BUDGET_BYTES: usize = 512 * 1024 * 1024;

/// How many files decode at once. Each decode transiently holds the region it
/// keeps, so importing a folder of long files must not spawn a decoder per
/// file all at once.
const MAX_CONCURRENT_DECODES: usize = 4;

/// How long a toast stays on screen.
const TOAST_DURATION: Duration = Duration::from_millis(3500);

/// Keyed wake for live audio telemetry (transport, VU meters, mic meter).
const TELEMETRY_WAKE: WakeKey = WakeKey::new(1);

/// Keyed wake for expiring a transient toast without polling at frame rate.
const TOAST_WAKE: WakeKey = WakeKey::new(2);

/// How long live UI telemetry stays paused after the last `WindowEvent::Moved`,
/// keeping Windows' modal move loop free of competing GPU presents.
const WINDOW_MOVE_QUIET: Duration = Duration::from_millis(160);

/// Linear peak threshold matching `normalize_peak`'s -48 dB bar floor
/// (`10^(-48/20) ≈ 0.003981`): signals below this draw an empty meter.
const MIC_METER_FLOOR: f32 = 0.004;

/// Linear peak threshold matching `peak_to_db`'s `-∞` cutoff (`0.0001`).
const OUTPUT_METER_FLOOR: f32 = 0.0001;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedState {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    sounds: Vec<PersistedSound>,
    #[serde(default)]
    selected_path: Option<String>,
    /// Identity of the selected pad. Added when a bank started allowing the
    /// same file on more than one pad; older states only carry the path.
    #[serde(default)]
    selected_id: Option<SoundId>,
    #[serde(default)]
    master_volume: Option<f32>,
    #[serde(default)]
    mic_monitor: Option<bool>,
    #[serde(default)]
    mic_gain: Option<f32>,
    #[serde(default)]
    looping: Option<bool>,
    #[serde(default)]
    output_device: Option<String>,
    #[serde(default)]
    input_device: Option<String>,
    #[serde(default)]
    monitor_device: Option<String>,
    #[serde(default)]
    monitor_enabled: Option<bool>,
    /// Sounds per page; `None` is Auto, `Some(0)` is Infinite (the sentinel
    /// 0 was never a valid fixed size, so old files read unchanged).
    #[serde(default)]
    per_page: Option<usize>,
    /// Sounds play on the headphones only and never reach the microphone.
    #[serde(default)]
    headphones_only: Option<bool>,
    /// Let pads play on top of each other instead of interrupting.
    #[serde(default)]
    polyphonic: Option<bool>,
    /// Interface refresh-rate cap in frames per second; `None` follows the
    /// monitor's own refresh rate (the default).
    #[serde(default)]
    fps_limit: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedSound {
    path: String,
    /// Stable pad identity. Missing in states written before duplicate files
    /// were allowed; those fall back to the path-derived identity.
    #[serde(default)]
    id: Option<SoundId>,
    #[serde(default = "default_volume")]
    volume: f32,
    /// Playback rate for this pad, from `0.25` to `2.0`.
    #[serde(default = "default_playback_speed")]
    playback_speed: f32,
    /// The five EQ bells of the pad, missing in older states.
    #[serde(default)]
    eq: Option<EqBands>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    trim_start: Option<f32>,
    #[serde(default)]
    trim_end: Option<f32>,
    #[serde(default)]
    shortcut: Option<KeyShortcut>,
}

fn default_volume() -> f32 {
    1.0
}

fn default_playback_speed() -> f32 {
    1.0
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum TrimDrag {
    Start,
    End,
    /// Dragging the amber playback cursor.
    Cursor,
    Window {
        grab: f32,
        /// Set while the press can still turn out to be a plain click. A click
        /// inside the selection moves the cursor; dragging moves the window.
        click_pct: Option<f32>,
        /// Movement, in percent, needed before the press becomes a drag.
        click_slop_pct: f32,
    },
}

/// Identity of a decode for the cache. Metadata changes make a cached decode
/// miss, so an edited file is always read again; the trim window is part of the
/// key because two pads can play different regions of the same file, and each
/// decode keeps only its own region.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct DecodeCacheKey {
    path: PathBuf,
    length: u64,
    modified_secs: u64,
    modified_nanos: u64,
    /// Trim window in milliseconds, `None` for the whole file.
    window: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug)]
struct DecodeWaiter {
    sound_id: SoundId,
    trim_after_load: bool,
}

/// Middle-button pan in progress on the trim waveform. The press position and
/// the visible slice at that moment keep the drag anchored under the pointer.
#[derive(Clone, Copy, Debug)]
struct TrimPan {
    origin_x: f32,
    view_start_pct: f32,
    span_pct: f32,
}

/// The point of a pad waveform under the pointer, previewed before a click
/// commits it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WaveformHover {
    sound_id: SoundId,
    /// Position inside the clip, from 0 to 1.
    ratio: f32,
}

/// An EQ node drag in progress: which pad, which bell.
#[derive(Clone, Copy, Debug, PartialEq)]
struct EqDrag {
    sound_id: SoundId,
    band: usize,
}

/// The pad context menu: its pad and the window-space press it opened at
/// (the kit context menu anchors and flips from this point itself).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PadMenu {
    pub(crate) sound_id: SoundId,
    pub(crate) point: PointerPress,
}

/// A pad reorder drag in progress. `local` is the pointer position inside the
/// dragged pad, anchoring the travel math; `window`/`start_window` are the
/// same points in window coordinates, used to draw the ghost that follows the
/// pointer in the overlay layer (above every pad, not just its own).
#[derive(Clone, Copy, Debug)]
pub(crate) struct TileDragState {
    pub(crate) dragged: SoundId,
    pub(crate) target: Option<SoundId>,
    pub(crate) local: (f32, f32),
    pub(crate) start_local: (f32, f32),
    pub(crate) window: (f32, f32),
    pub(crate) start_window: (f32, f32),
}

/// Work finished off the UI thread, delivered back through the event channel
/// and applied by `poll`.
enum AppEvent {
    DecodeDone {
        key: DecodeCacheKey,
        result: Result<Arc<audio::DecodedSound>, String>,
    },
    UpdateChecked(Result<Option<update::Release>, String>),
    InstallDone(Result<(), String>),
    PlaybackFallback {
        generation: u64,
    },
}

/// Categories of the settings page, shown one per row on the left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsSection {
    #[default]
    Preferences,
    /// Version, updates, release notes and where the bank is saved.
    About,
}

impl SettingsSection {
    pub(crate) const ALL: [Self; 2] = [Self::Preferences, Self::About];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Preferences => "PREFERENCES",
            Self::About => "ABOUT",
        }
    }
}

/// How many sounds the library shows on one page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PageSize {
    /// Fit as many pads as the window has room for.
    #[default]
    Auto,
    /// A size picked from [`PAGE_SIZE_OPTIONS`].
    Fixed(usize),
    /// Every sound on a single page; the pad grid scrolls.
    Infinite,
}

impl PageSize {
    fn from_saved(value: Option<usize>) -> Self {
        match value {
            Some(0) => Self::Infinite,
            Some(size) if PAGE_SIZE_OPTIONS.contains(&size) => Self::Fixed(size),
            _ => Self::Auto,
        }
    }

    fn saved(self) -> Option<usize> {
        match self {
            Self::Auto => None,
            Self::Fixed(size) => Some(size),
            Self::Infinite => Some(0),
        }
    }

    fn label(self) -> String {
        match self {
            Self::Auto => "Auto".into(),
            Self::Fixed(size) => size.to_string(),
            Self::Infinite => "Infinite".into(),
        }
    }

    fn from_label(label: &str) -> Option<Self> {
        if label.eq_ignore_ascii_case("auto") {
            return Some(Self::Auto);
        }
        if label.eq_ignore_ascii_case("infinite") {
            return Some(Self::Infinite);
        }
        let size = label.parse::<usize>().ok()?;
        PAGE_SIZE_OPTIONS
            .contains(&size)
            .then_some(Self::Fixed(size))
    }

    /// Whether the bank is paged (side page rails shown) rather than one
    /// scrolling page.
    pub(crate) fn is_infinite(self) -> bool {
        matches!(self, Self::Infinite)
    }
}

fn page_size_labels() -> Vec<String> {
    std::iter::once(PageSize::Auto.label())
        .chain(PAGE_SIZE_OPTIONS.iter().map(|size| size.to_string()))
        .chain(std::iter::once(PageSize::Infinite.label()))
        .collect()
}

/// Fixed frame-rate caps offered in Preferences, in frames per second.
pub(crate) const FPS_LIMIT_OPTIONS: [u32; 5] = [30, 60, 120, 144, 240];

/// Label of the "follow the monitor" fps choice, shown with the detected
/// refresh rate so the default is self-explanatory on any display.
pub(crate) fn fps_monitor_label(monitor_hz: u32) -> String {
    format!("Monitor · {monitor_hz} Hz")
}

/// Labels for the fps-limit select: the monitor entry first, then the fixed
/// caps. Rebuilt in the view like the other selects, so the monitor entry
/// always shows the rate detected for the display in use.
pub(crate) fn fps_limit_labels(monitor_hz: u32) -> Vec<String> {
    std::iter::once(fps_monitor_label(monitor_hz))
        .chain(FPS_LIMIT_OPTIONS.iter().map(|fps| fps.to_string()))
        .collect()
}

/// Inverse of [`fps_limit_labels`]: the monitor entry maps back to `None`
/// (follow the display) and a numeric entry to that cap. `None` overall
/// means the label matched nothing offered.
pub(crate) fn fps_from_label(label: &str, monitor_hz: u32) -> Option<Option<u32>> {
    if label == fps_monitor_label(monitor_hz) {
        return Some(None);
    }
    let fps: u32 = label.parse().ok()?;
    FPS_LIMIT_OPTIONS.contains(&fps).then_some(Some(fps))
}

/// Refresh rate of the primary display in hertz, detected once per process
/// (the display a window lives on has no public Rune accessor, and the app
/// is single-window). Falls back to 60 where detection is unavailable.
pub(crate) fn monitor_refresh_hz() -> u32 {
    static CACHE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *CACHE.get_or_init(detect_monitor_refresh_hz)
}

#[cfg(windows)]
fn detect_monitor_refresh_hz() -> u32 {
    // `DEVMODEW` field offsets we touch: dmSize at 68 and dmDisplayFrequency
    // at 184 (dmDisplayOrientation/dmDisplayFixedOutput are DWORDs).
    // `EnumDisplaySettingsW` with ENUM_CURRENT_SETTINGS (-1) fills the
    // *current* mode of the primary display; no new dependency needed.
    unsafe extern "system" {
        fn EnumDisplaySettingsW(
            device_name: *const u16,
            mode_num: u32,
            dev_mode: *mut core::ffi::c_void,
        ) -> i32;
    }
    // SAFETY: the buffer is zeroed, 8-byte aligned and larger than DEVMODEW;
    // `dmSize` is set to the struct size the API expects before the call.
    unsafe {
        let mut buf = [0u64; 32];
        let bytes =
            std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), size_of_val(&buf));
        bytes[68..70].copy_from_slice(&220u16.to_le_bytes());
        let ok = EnumDisplaySettingsW(
            std::ptr::null(),
            u32::MAX,
            buf.as_mut_ptr().cast::<core::ffi::c_void>(),
        );
        if ok != 0 {
            let hz = u32::from_le_bytes(bytes[184..188].try_into().unwrap_or([0; 4]));
            if hz > 0 {
                return hz;
            }
        }
        60
    }
}

#[cfg(not(windows))]
fn detect_monitor_refresh_hz() -> u32 {
    60
}

/// Pad geometry for the current window, shared by the page-size calculation
/// and by the grid that renders the pads, so the two can never disagree.
pub(crate) struct LibraryMetrics {
    /// Width of a single pad, in points.
    pub(crate) tile_width: f32,
    /// Sounds that fill the window with whole rows.
    per_page: usize,
    /// Standard pad height.
    base_tile_height: f32,
    /// Columns the Auto layout fits across the library.
    pub(crate) columns: usize,
}

/// Size of the pads on one library page.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TileSize {
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl LibraryMetrics {
    /// The geometry that fills the library with whole rows of pads.
    ///
    /// The measurements mirror the layout in `view.rs`:
    ///
    /// * a 4rem title bar and a 6rem floating-player footprint sit above and
    ///   below the library, plus the floating pane's 0.5rem top and bottom
    ///   margins (1rem in all);
    /// * the 20rem routing pane shares the row with the library;
    /// * in paged modes the two side page rails take
    ///   [`PAGE_RAIL_WIDTH_REM`] each beside the grid (none when Infinite);
    /// * the library toolbar adds 3.75rem (20pt top padding + the 2rem search
    ///   field + 8pt bottom);
    /// * pads are 12rem tall, at least [`MIN_TILE_WIDTH_REM`] wide, separated
    ///   by a 0.75rem gap, inside 1rem of vertical padding (the grid's 8pt
    ///   top/bottom) and 4.5rem of horizontal offset (the floating pane's
    ///   1.5rem of side margins + the grid's 24pt padding on each side).
    ///
    /// Columns are derived from a *minimum* pad width, so a wider window gains
    /// columns (and pads) instead of just widening the ones it already shows.
    ///
    /// The trim editor temporarily shrinks the listing, but Auto deliberately
    /// follows only the window so the page size stays put while trimming.
    ///
    /// Keep those values in sync if the layout around the library changes.
    fn for_viewport(width: f32, height: f32, rem: f32, paged: bool) -> Self {
        let rem = rem.max(1.0);
        let rails_width = if paged {
            2.0 * PAGE_RAIL_WIDTH_REM * rem
        } else {
            0.0
        };
        let chrome_width = ROUTING_PANEL_WIDTH_REM * rem + rails_width;
        let library_width = (width - chrome_width).max(1.0);
        // Floating-pane side margins (1.5rem) + grid px(24) per side (3rem).
        let content_width = (library_width - 4.5 * rem).max(1.0);
        let gap = 0.75 * rem;
        let min_tile_width = MIN_TILE_WIDTH_REM * rem;
        let columns = (((content_width + gap) / (min_tile_width + gap)).floor() as usize)
            .clamp(1, MAX_AUTO_COLUMNS);
        // Leave a little slack on the right of every row so fractional pixel
        // widths can never overflow and wrap a pad onto the next row.
        let usable_width = content_width * 0.99;
        let tile_width = ((usable_width - gap * (columns - 1) as f32) / columns as f32).max(1.0);

        // Title bar (4rem) + player footprint (6rem) + toolbar (3.75rem) +
        // floating-pane vertical margins (1rem); the grid then pads its
        // rows by 8pt top and bottom (1rem in all).
        let grid_height = (height - 14.75 * rem).max(0.0);
        let content_height = (grid_height - 1.0 * rem).max(0.0);
        let rows =
            (((content_height + gap) / (TILE_HEIGHT_REM * rem + gap)).floor() as usize).max(1);

        Self {
            tile_width,
            per_page: (columns * rows).clamp(1, MAX_AUTO_PAGE_SIZE),
            base_tile_height: TILE_HEIGHT_REM * rem,
            columns,
        }
    }

    /// Pad size for a page that actually shows `visible` sounds.
    ///
    /// Pads always keep the size Auto computes for the whole bank: a short
    /// page simply leaves empty space instead of stretching one pad across
    /// the library.
    pub(crate) fn tile_size_for_page(&self, _visible: usize, _per_page: usize) -> TileSize {
        TileSize {
            width: self.tile_width,
            height: self.base_tile_height,
        }
    }
}

/// Position of a pointer inside a pad waveform, as a fraction of the clip.
/// `None` keeps pad clicks toggling playback everywhere except on the
/// waveform row, where a click jumps to the matching point of the clip.
fn waveform_ratio(x: f32, width: f32) -> Option<f32> {
    if width <= 0.0 || !x.is_finite() {
        return None;
    }
    Some((x / width).clamp(0.0, 1.0))
}

/// Extra tolerance below the bars while the waveform is still growing.
///
/// The hovered row expands under the pointer; without a small margin the
/// pointer would fall outside the last painted bounds mid-animation and the
/// preview would flicker on and off.
const WAVEFORM_HOVER_SLOP: f32 = 4.0;

/// Position under the pointer inside the waveform seek zone.
///
/// This is [`waveform_ratio`] with a little room under the resting row so the
/// preview stays stable while the row grows toward the pointer. Hover and
/// click share it, so whatever shows a preview also seeks when clicked.
fn waveform_seek_ratio(x: f32, y: f32, width: f32, height: f32) -> Option<f32> {
    if y < 0.0 || y > height + WAVEFORM_HOVER_SLOP {
        return None;
    }
    waveform_ratio(x, width)
}

/// Whether the bar at `index` of `count` sits left of `ratio`.
///
/// Bars are compared by their centre so a fill covers the bar the pointer is
/// actually over instead of snapping to the bar's left edge.
fn waveform_bar_filled(index: usize, count: usize, ratio: f32) -> bool {
    if count == 0 {
        return false;
    }
    ((index as f32 + 0.5) / count as f32) <= ratio
}

/// Visible slice for a valid portion, plus a little room around both handles.
fn padded_trim_view(start_pct: f32, end_pct: f32) -> (f32, f32) {
    let start_pct = start_pct.clamp(0.0, 100.0);
    let end_pct = end_pct.clamp(start_pct, 100.0);
    let padding = (end_pct - start_pct) * TRIM_VIEW_PADDING_RATIO;
    let mut start = start_pct - padding;
    let mut end = end_pct + padding;
    let mut span = (end - start).min(100.0);
    if span < MIN_TRIM_VIEW_SPAN_PCT {
        // Tiny selections on very long clips still need a slice wide enough
        // to separate the two handles.
        let center = (start + end) * 0.5;
        span = MIN_TRIM_VIEW_SPAN_PCT;
        start = center - span * 0.5;
        end = center + span * 0.5;
    }
    if start < 0.0 {
        start = 0.0;
        end = span;
    }
    if end > 100.0 {
        end = 100.0;
        start = 100.0 - span;
    }
    (start.max(0.0), end.min(100.0))
}

/// Where the trim waveform starts when a clip opens.
///
/// Short clips always fit whole. A long clip opens on its valid portion when
/// it already has one; a long untouched clip opens on its first minute, which
/// is enough precision to place the cursor and can be panned from there.
fn initial_trim_view(duration: f32, start_pct: f32, end_pct: f32) -> (f32, f32) {
    if !duration.is_finite() || duration <= TRIM_AUTO_ZOOM_SECONDS {
        return (0.0, 100.0);
    }
    let selection = (end_pct - start_pct).clamp(0.0, 100.0);
    if selection < 100.0 - MIN_TRIM_VIEW_SPAN_PCT {
        return padded_trim_view(start_pct, end_pct);
    }
    let window = (TRIM_AUTO_ZOOM_SECONDS / duration * 100.0).clamp(MIN_TRIM_VIEW_SPAN_PCT, 100.0);
    (0.0, window)
}

/// Position of an absolute percentage inside the visible trim slice.
fn trim_pct_to_fraction(pct: f32, view_start_pct: f32, view_end_pct: f32) -> f32 {
    let span = (view_end_pct - view_start_pct).max(MIN_TRIM_VIEW_SPAN_PCT);
    ((pct - view_start_pct) / span).clamp(0.0, 1.0)
}

/// Absolute percentage of the clip under a position inside the visible slice.
fn trim_fraction_to_pct(fraction: f32, view_start_pct: f32, view_end_pct: f32) -> f32 {
    let span = (view_end_pct - view_start_pct).max(MIN_TRIM_VIEW_SPAN_PCT);
    (view_start_pct + fraction.clamp(0.0, 1.0) * span).clamp(0.0, 100.0)
}

/// New span after zooming, snapping to the whole clip from a sliver away.
fn snapped_zoom_span(span_pct: f32, factor: f32) -> f32 {
    let new_span = (span_pct * factor).clamp(MIN_TRIM_VIEW_SPAN_PCT, 100.0);
    if factor > 1.0 && new_span >= 100.0 - FULL_TRIM_VIEW_TOLERANCE_PCT {
        100.0
    } else {
        new_span
    }
}

/// New view start after a middle-button drag of `drag_pct` (positive is to the
/// right), keeping the slice inside the clip.
fn trim_view_start_after_pan(press_start_pct: f32, span_pct: f32, drag_pct: f32) -> f32 {
    let span = span_pct.clamp(MIN_TRIM_VIEW_SPAN_PCT, 100.0);
    (press_start_pct - drag_pct).clamp(0.0, (100.0 - span).max(0.0))
}

pub struct SoundboardApp {
    sounds: Vec<Sound>,
    selected_id: Option<SoundId>,
    hovered_sound: Option<SoundId>,
    waveform_hover: Option<WaveformHover>,
    master_volume: f32,
    muted: bool,
    mic_monitor: bool,
    mic_gain: f32,
    looping: bool,
    /// Sounds are routed to the headphones instead of the virtual microphone.
    headphones_only: bool,
    /// Pads stack instead of interrupting the previous one.
    polyphonic: bool,

    paused: bool,
    transport: Option<TransportSnapshot>,
    playback_elapsed: f32,
    playback_generation: u64,
    last_telemetry: Instant,
    seek_dragging: bool,
    seek_preview: f32,

    output_level_l: f32,
    output_level_r: f32,
    mic_level: f32,
    /// Sounds with a voice on air, from the last telemetry tick.
    live_sounds: Vec<SoundId>,

    output_devices: Vec<DeviceChoice>,
    input_devices: Vec<DeviceChoice>,
    monitor_devices: Vec<DeviceChoice>,
    output_device: Option<String>,
    input_device: Option<String>,
    monitor_device: Option<String>,
    audio_error: Option<String>,

    /// Open/closed state for the five kit selects (output, input, monitor,
    /// page size, fps limit); the option lists are rebuilt from the device
    /// lists in the view, so they can never go stale.
    output_picker: SelectState,
    input_picker: SelectState,
    monitor_picker: SelectState,
    page_size_picker: SelectState,
    fps_picker: SelectState,
    /// Interface refresh-rate cap; `None` follows the monitor's refresh rate.
    fps_limit: Option<u32>,

    /// Identical files decode once and share the result across pads.
    decode_inflight: HashMap<DecodeCacheKey, Vec<DecodeWaiter>>,
    decode_cache: HashMap<DecodeCacheKey, Weak<audio::DecodedSound>>,
    /// Keys whose decode threads are currently running (bounded by
    /// `MAX_CONCURRENT_DECODES`); further keys wait in `decode_queue`.
    decode_running: HashSet<DecodeCacheKey>,
    decode_queue: VecDeque<(DecodeCacheKey, PathBuf)>,
    /// Pads asked to play as soon as their (re)decode lands, with the start
    /// ratio to play from. Registered when playback is requested on a pad
    /// whose PCM was unloaded under memory pressure.
    pending_plays: HashMap<SoundId, f32>,
    /// Monotone tick stamped onto pads as they are touched, for LRU PCM
    /// eviction. See `Sound::pcm_touch`.
    pcm_clock: u64,

    /// The pad whose percent text is being typed, if any.
    volume_target: Option<SoundId>,
    volume_edit: TextEdit,

    /// The EQ node being dragged, if any.
    eq_drag: Option<EqDrag>,
    /// The EQ node under the pointer, highlighted in the panel.
    eq_hover: Option<usize>,

    rename_target: Option<SoundId>,
    rename_edit: TextEdit,
    trim_target: Option<SoundId>,
    trim_start_pct: f32,
    trim_end_pct: f32,
    /// Absolute portion of the clip visible in the trim waveform, 0..100.
    /// Long clips zoom onto the valid portion so the cursor stays precise.
    trim_view_start_pct: f32,
    trim_view_end_pct: f32,
    trim_drag: Option<TrimDrag>,
    trim_pan: Option<TrimPan>,
    /// Absolute playback cursor position in the trim view, 0..100 of the
    /// full clip. Draggable on the waveform; audio can be started from it.
    trim_cursor_pct: f32,
    /// Video-editor style magnetism: when locked, dragging a trim handle
    /// near the cursor snaps it onto the cursor position.
    trim_cursor_lock: bool,
    /// Absolute seconds into the full clip where the current trim preview started.
    trim_preview_offset: f32,
    /// Where the cursor was when the current preview was launched. Stopping
    /// the playback returns the cursor to this point.
    trim_preview_origin: f32,
    trim_preview_active: bool,
    pending_trims: VecDeque<SoundId>,
    search_edit: TextEdit,
    search_query: String,
    page: usize,
    page_size: PageSize,
    shortcut_target: Option<SoundId>,
    shortcut_error: Option<String>,

    available_update: Option<AvailableUpdate>,
    update_downloading: bool,
    update_error: Option<String>,
    update_dismissed: bool,

    /// The settings page and the release it is showing.
    settings_open: bool,
    settings_section: SettingsSection,
    latest_release: Option<update::Release>,
    checking_updates: bool,
    update_check_error: Option<String>,

    audio: AudioEngine,

    /// Off-thread completions land here; `poll` drains them every frame.
    events_tx: Sender<AppEvent>,
    events_rx: Receiver<AppEvent>,
    /// Set by `setup` so worker threads can wake the window when they post.
    waker: Option<Waker>,
    /// Transient toast (the old GPUI notification), with its expiry.
    toast: Option<(String, Instant)>,
    /// The open pad context menu, if any.
    menu: Option<PadMenu>,
    /// Whether the titlebar hamburger (navigation) menu is open.
    nav_menu_open: bool,
    /// The pad whose raised speed panel is open, if any.
    speed_panel: Option<SoundId>,
    /// The pad whose EQ panel is open, if any.
    eq_panel: Option<SoundId>,
    /// A pad reorder drag in progress, if any.
    tile_drag: Option<TileDragState>,
    /// Last pointer position in window points seen over a pad drag handle;
    /// seeds the ghost's window position when a reorder drag starts (the
    /// drag event itself only reports handle-local points).
    last_pointer_window: (f32, f32),
    /// Raised once the update installer launched successfully; `poll` quits
    /// the app so the setup can replace the executable.
    quit_requested: bool,
    /// Deadline until which live UI telemetry redraws pause after a window
    /// move (`WindowEvent::Moved`), so Windows' modal move loop never fights
    /// competing GPU presents.
    window_moving_until: Option<Instant>,
    /// Last window size the view saw, for handlers that need the Auto page
    /// size outside a view build.
    viewport: Cell<(f32, f32)>,
    /// Last laid-out widths of the trim and EQ canvases, reported by their
    /// paint closures for wheel handlers (which receive no element size).
    trim_width: Rc<Cell<f32>>,
    eq_width: Rc<Cell<f32>>,
}

impl SoundboardApp {
    pub fn new() -> Self {
        Self::new_inner(load_state(), true)
    }

    /// Test constructor: same state build, optionally without enumerating or
    /// opening real audio devices.
    #[cfg(test)]
    fn for_test() -> Self {
        Self::new_inner(PersistedState::default(), false)
    }

    fn new_inner(persisted: PersistedState, init_devices: bool) -> Self {
        let output_devices = if init_devices {
            audio::list_output_devices()
        } else {
            Vec::new()
        };
        let input_devices = if init_devices {
            audio::list_input_devices()
        } else {
            Vec::new()
        };

        let mut audio = AudioEngine::new();
        let master_volume = persisted.master_volume.unwrap_or(0.8).clamp(0.0, 1.0);
        let mic_gain = persisted.mic_gain.unwrap_or(1.0).clamp(0.0, 2.0);
        let looping = persisted.looping.unwrap_or(false);
        let mic_monitor = persisted.mic_monitor.unwrap_or(false);
        audio.set_master_volume(master_volume);
        audio.set_mic_gain(mic_gain);

        let output_preference = persisted
            .output_device
            .as_deref()
            .filter(|name| output_devices.iter().any(|choice| choice.name == *name))
            .map(str::to_owned)
            .or_else(|| {
                output_devices
                    .iter()
                    .find(|choice| choice.is_default)
                    .or_else(|| output_devices.first())
                    .map(|choice| choice.name.clone())
            });
        let input_preference = persisted
            .input_device
            .as_deref()
            .filter(|name| input_devices.iter().any(|choice| choice.name == *name))
            .map(str::to_owned)
            .or_else(|| {
                input_devices
                    .iter()
                    .find(|choice| choice.is_default)
                    .or_else(|| input_devices.first())
                    .map(|choice| choice.name.clone())
            });

        let mut audio_error = None;
        let mut output_device = None;
        if let Some(name) = &output_preference {
            match audio.set_output_device(name) {
                Ok(_) => {
                    output_device = Some(name.clone());
                }
                Err(error) => {
                    audio_error = Some(error.to_string());
                }
            }
        } else {
            audio_error = Some("No audio output available".into());
        }

        let mut input_device = None;
        if let Some(name) = &input_preference {
            match audio.set_input_device(name) {
                Ok(_) => {
                    input_device = Some(name.clone());
                }
                Err(error) => {
                    if audio_error.is_none() {
                        audio_error = Some(error.to_string());
                    }
                }
            }
        }

        if mic_monitor && input_device.is_none() {
            audio.set_mic_monitor(false);
        }

        let monitor_devices = build_monitor_devices(&output_devices, output_device.as_deref());
        let main_output_is_virtual = output_device
            .as_ref()
            .and_then(|name| output_devices.iter().find(|choice| &choice.name == name))
            .is_some_and(|choice| choice.is_virtual);
        let monitor_preference =
            if output_device.is_none() || persisted.monitor_enabled == Some(false) {
                None
            } else if persisted.monitor_enabled == Some(true) {
                persisted
                    .monitor_device
                    .clone()
                    .filter(|name| monitor_devices.iter().any(|choice| &choice.name == name))
            } else if main_output_is_virtual {
                auto_monitor_device(&monitor_devices)
            } else {
                None
            };
        let mut monitor_device = None;
        if let Some(name) = monitor_preference {
            monitor_device = audio.set_monitor_device(&name).ok();
        }

        // Routing the bank into the headphones needs headphones to route into.
        let headphones_only =
            persisted.headphones_only.unwrap_or(false) && monitor_device.is_some();
        audio.set_headphones_only(headphones_only);

        let polyphonic = persisted.polyphonic.unwrap_or(false);
        audio.set_polyphonic(polyphonic);

        let mut sounds = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for saved in &persisted.sounds {
            let path = PathBuf::from(&saved.path);
            if !path.is_file() || !is_supported_audio(&path) {
                continue;
            }
            let path = normalize_path(&path);
            let id = match saved.id.filter(|id| *id != 0) {
                Some(id) if !seen.contains(&id) => id,
                _ => fresh_sound_id(&path, |id| seen.contains(&id)),
            };
            seen.insert(id);
            let mut sound = Sound::with_id(id, path, saved.volume);
            sound.playback_speed = normalize_playback_speed(saved.playback_speed);
            if let Some(title) = saved
                .title
                .as_ref()
                .filter(|title| !title.trim().is_empty())
            {
                sound.title = title.clone();
            }
            sound.trim_start = saved.trim_start.unwrap_or(0.0).max(0.0);
            sound.trim_end = saved.trim_end.unwrap_or(0.0).max(0.0);
            sound.eq = normalize_eq_bands(saved.eq.as_ref());
            sound.shortcut = saved.shortcut.clone();
            sound.status = SoundStatus::Loading;
            sounds.push(sound);
        }

        let selected_id = persisted
            .selected_id
            .filter(|id| sounds.iter().any(|sound| sound.id == *id))
            .or_else(|| {
                persisted
                    .selected_path
                    .as_deref()
                    .map(PathBuf::from)
                    .map(|path| normalize_path(&path))
                    .map(|path| sound_id(&path))
                    .and_then(|id| {
                        sounds
                            .iter()
                            .find(|sound| sound.id == id)
                            .map(|sound| sound.id)
                    })
            })
            .or_else(|| sounds.first().map(|sound| sound.id));
        let page_size = PageSize::from_saved(persisted.per_page);
        // Start on the first page instead of the page holding the restored
        // selection: that can be a sparse last page (one pad alone), while
        // every other page shows a full row layout.
        let initial_page = 0;

        let (events_tx, events_rx) = channel();

        let mut app = Self {
            sounds,
            selected_id,
            hovered_sound: None,
            waveform_hover: None,
            master_volume,
            muted: false,
            mic_monitor: mic_monitor && input_device.is_some(),
            mic_gain,
            looping,
            headphones_only,
            polyphonic,
            paused: false,
            transport: None,
            playback_elapsed: 0.0,
            playback_generation: 0,
            last_telemetry: Instant::now(),
            seek_dragging: false,
            seek_preview: 0.0,
            output_level_l: 0.0,
            output_level_r: 0.0,
            mic_level: 0.0,
            live_sounds: Vec::new(),
            output_devices,
            input_devices,
            monitor_devices,
            output_device,
            input_device,
            monitor_device,
            audio_error,
            output_picker: SelectState::default(),
            input_picker: SelectState::default(),
            monitor_picker: SelectState::default(),
            page_size_picker: SelectState::default(),
            fps_picker: SelectState::default(),
            fps_limit: persisted.fps_limit.filter(|fps| *fps > 0),
            decode_inflight: HashMap::new(),
            decode_cache: HashMap::new(),
            decode_running: HashSet::new(),
            decode_queue: VecDeque::new(),
            pending_plays: HashMap::new(),
            pcm_clock: 0,
            volume_target: None,
            volume_edit: TextEdit::new(""),
            eq_drag: None,
            eq_hover: None,
            rename_target: None,
            rename_edit: TextEdit::new(""),
            trim_target: None,
            trim_start_pct: 0.0,
            trim_end_pct: 100.0,
            trim_view_start_pct: 0.0,
            trim_view_end_pct: 100.0,
            trim_drag: None,
            trim_pan: None,
            trim_cursor_pct: 0.0,
            trim_cursor_lock: true,
            trim_preview_offset: 0.0,
            trim_preview_origin: 0.0,
            trim_preview_active: false,
            pending_trims: VecDeque::new(),
            search_edit: TextEdit::new(""),
            search_query: String::new(),
            page: initial_page,
            page_size,
            shortcut_target: None,
            shortcut_error: None,
            available_update: None,
            update_downloading: false,
            update_error: None,
            update_dismissed: false,
            settings_open: false,
            settings_section: SettingsSection::default(),
            latest_release: None,
            checking_updates: false,
            update_check_error: None,
            audio,
            events_tx,
            events_rx,
            waker: None,
            toast: None,
            menu: None,
            nav_menu_open: false,
            speed_panel: None,
            eq_panel: None,
            tile_drag: None,
            last_pointer_window: (0.0, 0.0),
            quit_requested: false,
            window_moving_until: None,
            viewport: Cell::new((1280.0, 860.0)),
            trim_width: Rc::new(Cell::new(0.0)),
            eq_width: Rc::new(Cell::new(0.0)),
        };

        app.audio.set_mic_monitor(app.mic_monitor);
        app.audio_error = match (&app.output_device, app.audio_error.take()) {
            (Some(_), _) => None,
            (None, Some(error)) => Some(error),
            (None, None) => None,
        };

        let initial_eqs: Vec<(SoundId, EqBands)> = app
            .sounds
            .iter()
            .map(|sound| (sound.id, sound.eq))
            .collect();
        for (id, bands) in initial_eqs {
            app.audio.set_sound_eq(id, bands);
        }

        if !app.sounds.is_empty() {
            let paths: Vec<(SoundId, PathBuf)> = app
                .sounds
                .iter()
                .map(|sound| (sound.id, sound.path.clone()))
                .collect();
            for (id, path) in paths {
                app.load_sound(id, path, false);
            }
        }

        app
    }

    /// Show a transient toast (the old GPUI notification strip).
    pub(crate) fn toast(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now()));
    }

    /// Decode the PCM a pad needs. `trim_after_load` loads the whole file and
    /// opens the trim editor once it lands; otherwise only the region the pad
    /// plays is decoded, which is all playback ever touches.
    fn load_sound(&mut self, id: SoundId, path: PathBuf, trim_after_load: bool) {
        let window = self.decode_window(id, trim_after_load);
        let key = decode_cache_key(&path, window);

        // A pad re-created on top of a previously decoded file can attach it
        // without spending another pass through the decoder.
        if let Some(decoded) = self.decode_cache.get(&key).and_then(Weak::upgrade) {
            let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id) else {
                return;
            };
            if key.window.is_some() {
                sound.set_clip(decoded);
            } else {
                sound.set_source(decoded);
            }
            if trim_after_load {
                self.pending_trims.push_back(id);
            }
            if self.selected_id.is_none() {
                self.selected_id = Some(id);
            }
            self.touch_pcm(id);
            self.maybe_open_next_trim();
            self.play_pending(id);
            self.enforce_pcm_budget();
            return;
        }

        // Duplicate imports wait on the decode that is already running
        // instead of decoding the same file once per pad.
        if let Some(waiters) = self.decode_inflight.get_mut(&key) {
            waiters.push(DecodeWaiter {
                sound_id: id,
                trim_after_load,
            });
            return;
        }

        self.decode_inflight.insert(
            key.clone(),
            vec![DecodeWaiter {
                sound_id: id,
                trim_after_load,
            }],
        );
        if self.decode_running.len() >= MAX_CONCURRENT_DECODES {
            self.decode_queue.push_back((key, path));
            return;
        }
        self.spawn_decode(key, path);
    }

    /// The region of the file a decode should keep: the pad's trim window,
    /// unless the trim editor is what asked for the decode and needs the whole
    /// file to move the handles over.
    fn decode_window(&self, id: SoundId, trim_after_load: bool) -> Option<(f32, f32)> {
        if trim_after_load {
            return None;
        }
        self.sounds
            .iter()
            .find(|sound| sound.id == id)
            .and_then(Sound::trim_window)
    }

    /// Start one decode thread for a key whose waiters are already recorded.
    /// Callers bound concurrency via `decode_running`/`decode_queue`.
    fn spawn_decode(&mut self, key: DecodeCacheKey, path: PathBuf) {
        self.decode_running.insert(key.clone());
        let sender = self.events_tx.clone();
        let waker = self.waker.clone();
        let window = key
            .window
            .map(|(start, end)| (start as f32 / 1000.0, end as f32 / 1000.0));
        std::thread::spawn(move || {
            let result = audio::decode_audio(&path, window)
                .map(Arc::new)
                .map_err(|error| error.to_string());
            let _ = sender.send(AppEvent::DecodeDone { key, result });
            if let Some(wake) = waker {
                wake();
            }
        });
    }

    /// Start queued decodes while slots are free. Called when a decode
    /// finishes so a large import drains a few files at a time instead of
    /// holding every file's PCM in memory at once.
    fn spawn_next_decodes(&mut self) {
        while self.decode_running.len() < MAX_CONCURRENT_DECODES
            && let Some((key, path)) = self.decode_queue.pop_front()
        {
            self.spawn_decode(key, path);
        }
    }

    /// Stamp a pad as most-recently-used for PCM eviction.
    fn touch_pcm(&mut self, id: SoundId) {
        self.pcm_clock = self.pcm_clock.wrapping_add(1);
        let tick = self.pcm_clock;
        if let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id) {
            sound.pcm_touch = tick;
        }
    }

    /// Play a pad whose playback was requested while its PCM was unloaded,
    /// now that the (re)decode has landed.
    fn play_pending(&mut self, id: SoundId) {
        if let Some(ratio) = self.pending_plays.remove(&id) {
            self.play_sound_from(id, ratio);
        }
    }

    /// Make a pad's PCM available again after it was unloaded under memory
    /// pressure. `play_ratio` registers a deferred play (consumed by
    /// `play_pending` once the decode lands) and `trim_after_load` queues
    /// the trim editor to open. Already-loaded pads just run the deferred
    /// action immediately.
    ///
    /// Only what the caller needs is decoded: playback wants the region the pad
    /// plays, the trim editor wants the whole file.
    fn ensure_pcm(&mut self, id: SoundId, play_ratio: Option<f32>, trim_after_load: bool) {
        let Some((path, available)) =
            self.sounds
                .iter()
                .find(|sound| sound.id == id)
                .map(|sound| {
                    (
                        sound.path.clone(),
                        if trim_after_load {
                            sound.full_pcm_loaded()
                        } else {
                            sound.pcm_loaded()
                        },
                    )
                })
        else {
            return;
        };
        if available {
            if let Some(ratio) = play_ratio {
                self.pending_plays.insert(id, ratio);
                self.play_pending(id);
            }
            if trim_after_load {
                self.pending_trims.push_back(id);
                self.maybe_open_next_trim();
            }
            return;
        }
        if let Some(ratio) = play_ratio {
            self.pending_plays.insert(id, ratio);
        }
        self.touch_pcm(id);
        // Show the loading state while the reload runs; the retained
        // metadata keeps duration/waveform rendering sensible meanwhile.
        if let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id)
            && matches!(sound.status, SoundStatus::Ready)
        {
            sound.status = SoundStatus::Loading;
        }
        self.load_sound(id, path, trim_after_load);
    }

    /// Unload idle pads' PCM (least-recently-touched first) until the bank's
    /// retained audio fits the budget. The selected pad, the pad on air and
    /// the pad being trimmed are never unloaded; if only protected pads
    /// remain over budget, they stay (a single huge file must still play).
    fn enforce_pcm_budget(&mut self) {
        self.enforce_pcm_budget_within(PCM_BUDGET_BYTES);
    }

    fn enforce_pcm_budget_within(&mut self, budget_bytes: usize) {
        loop {
            if retained_pcm_bytes(&self.sounds) <= budget_bytes {
                return;
            }
            let mut protected: HashSet<SoundId> = HashSet::new();
            if let Some(selected) = self.selected_id {
                protected.insert(selected);
            }
            if let Some(trim_target) = self.trim_target {
                protected.insert(trim_target);
            }
            if let Some(transport) = &self.transport {
                protected.insert(transport.sound_id);
            }
            let Some(id) = eviction_candidate(&self.sounds, &protected) else {
                return;
            };
            if let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id) {
                sound.unload_pcm();
            } else {
                return;
            }
        }
    }

    /// Apply one decode completion: every waiter on the file receives the
    /// same decoded audio (or the same failure).
    fn finish_load(
        &mut self,
        key: DecodeCacheKey,
        result: Result<Arc<audio::DecodedSound>, String>,
    ) {
        let waiters = self.decode_inflight.remove(&key).unwrap_or_default();
        self.decode_running.remove(&key);
        match result {
            Ok(decoded) => {
                self.decode_cache
                    .insert(key.clone(), Arc::downgrade(&decoded));
                if self.decode_cache.len() > 128 {
                    self.decode_cache.retain(|_, weak| weak.upgrade().is_some());
                    if self.decode_cache.len() > 128 {
                        let excess = self.decode_cache.len() - 128;
                        let stale: Vec<DecodeCacheKey> =
                            self.decode_cache.keys().take(excess).cloned().collect();
                        for stale_key in stale {
                            self.decode_cache.remove(&stale_key);
                        }
                    }
                }
                for waiter in &waiters {
                    if let Some(sound) = self
                        .sounds
                        .iter_mut()
                        .find(|sound| sound.id == waiter.sound_id)
                    {
                        if key.window.is_some() {
                            sound.set_clip(decoded.clone());
                        } else {
                            sound.set_source(decoded.clone());
                        }
                    }
                    if waiter.trim_after_load {
                        self.pending_trims.push_back(waiter.sound_id);
                    }
                }
                for waiter in &waiters {
                    self.touch_pcm(waiter.sound_id);
                    self.play_pending(waiter.sound_id);
                }
            }
            Err(error) => {
                for waiter in &waiters {
                    if let Some(sound) = self
                        .sounds
                        .iter_mut()
                        .find(|sound| sound.id == waiter.sound_id)
                    {
                        sound.set_failed(error.clone());
                    }
                    self.pending_plays.remove(&waiter.sound_id);
                }
            }
        }
        if self.selected_id.is_none() {
            self.selected_id = waiters
                .iter()
                .find(|waiter| self.sounds.iter().any(|sound| sound.id == waiter.sound_id))
                .map(|waiter| waiter.sound_id);
        }
        self.maybe_open_next_trim();
        self.enforce_pcm_budget();
        self.spawn_next_decodes();
    }

    fn apply_event(&mut self, event: AppEvent) -> bool {
        match event {
            AppEvent::DecodeDone { key, result } => {
                self.finish_load(key, result);
                true
            }
            AppEvent::UpdateChecked(result) => {
                self.checking_updates = false;
                match result {
                    Ok(Some(release)) => {
                        self.available_update = release.update();
                        self.latest_release = Some(release);
                    }
                    Ok(None) => {
                        self.available_update = None;
                        self.latest_release = None;
                    }
                    Err(error) => {
                        self.update_check_error = Some(error);
                    }
                }
                true
            }
            AppEvent::InstallDone(result) => {
                self.update_downloading = false;
                match result {
                    Ok(()) => {
                        self.quit_requested = true;
                    }
                    Err(error) => {
                        self.update_error = Some(error);
                    }
                }
                true
            }
            AppEvent::PlaybackFallback { generation } => {
                if generation != self.playback_generation {
                    return false;
                }
                let Some(current) = &self.transport else {
                    return false;
                };
                if self.paused || (self.looping && !self.trim_preview_active) {
                    return false;
                }
                if current.position > 0.01 {
                    return false;
                }
                eprintln!("Transport fallback: the UI did not update playback; resetting state.");
                self.stop_playback();
                true
            }
        }
    }

    fn spawn_update_check(&self, manual: bool) {
        let sender = self.events_tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = manual;
            let result = update::fetch_latest();
            let _ = sender.send(AppEvent::UpdateChecked(result));
            if let Some(wake) = waker {
                wake();
            }
        });
    }

    fn spawn_install(&self, available: AvailableUpdate) {
        let sender = self.events_tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result =
                update::download(&available).and_then(|setup| update::run_installer(&setup));
            let _ = sender.send(AppEvent::InstallDone(result));
            if let Some(wake) = waker {
                wake();
            }
        });
    }

    fn schedule_playback_fallback(&self, duration: f32, generation: u64) {
        if duration <= 0.0 {
            return;
        }
        let sender = self.events_tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f32(duration + 0.3));
            let _ = sender.send(AppEvent::PlaybackFallback { generation });
            if let Some(wake) = waker {
                wake();
            }
        });
    }
}

/// Startup hook: hand the app its waker for worker-thread completions and
/// kick off the launch update check. Telemetry pacing lives in `poll`
/// (`Tx::wake_after`): an unconditional wake thread would keep the window
/// non-idle forever, and during a Windows title-bar drag (the modal
/// `WM_ENTERSIZEMOVE..WM_EXITSIZEMOVE` loop) that turns into continuous
/// frame presentation competing with `WM_MOVING` — the window stutters
/// behind the pointer.
pub(crate) fn setup(s: &mut SoundboardApp, waker: Waker) {
    s.waker = Some(waker);
    if std::env::var_os("SIMPLE_SOUNDBOARD_SKIP_UPDATE_CHECK").is_none() {
        s.spawn_update_check(false);
    }
}

pub(crate) fn on_window_event(s: &mut SoundboardApp, ev: &WindowEvent, tx: &mut Tx) -> bool {
    match ev {
        WindowEvent::Moved { .. } => {
            s.window_moving_until = Some(Instant::now() + WINDOW_MOVE_QUIET);
        }
        WindowEvent::PointerMoved { .. }
        | WindowEvent::PointerButton { .. }
        | WindowEvent::Key(_)
        | WindowEvent::Wheel { .. } => {
            if s.window_moving_until.take().is_some() && s.has_live_telemetry() {
                tx.wake_after_key(TELEMETRY_WAKE, Duration::ZERO);
            }
        }
        _ => {}
    }
    false
}

pub(crate) fn poll(s: &mut SoundboardApp, _t: f64, tx: &mut Tx) -> bool {
    if let Some(until) = s.window_moving_until {
        let now = Instant::now();
        if now < until {
            // Defer telemetry, toast expiry, and background completions until
            // the window stops moving so Windows' modal drag loop never
            // competes with GPU frame presentation or occlusion walks.
            tx.wake_after_key(
                TELEMETRY_WAKE,
                until
                    .saturating_duration_since(now)
                    .max(Duration::from_millis(16)),
            );
            if s.quit_requested {
                tx.quit();
            }
            return false;
        }
        s.window_moving_until = None;
    }

    let mut changed = false;
    while let Ok(event) = s.events_rx.try_recv() {
        changed |= s.apply_event(event);
    }
    if let Some((_, shown_at)) = &s.toast {
        if shown_at.elapsed() >= TOAST_DURATION {
            s.toast = None;
            changed = true;
        } else {
            let remaining = TOAST_DURATION
                .saturating_sub(shown_at.elapsed())
                .max(Duration::from_millis(1));
            tx.wake_after_key(TOAST_WAKE, remaining);
        }
    }
    // Telemetry cadence follows the fps limit (the monitor's refresh rate by
    // default): one tick per frame interval, however the user capped it.
    let frame_interval = Duration::from_secs_f64(1.0 / f64::from(s.effective_fps()));
    let due = s.last_telemetry.elapsed() >= frame_interval;
    if due {
        changed |= s.refresh_telemetry();
    }
    // Deadline-based telemetry pacing: arm the next tick only while something
    // visible can actually change — a rolling transport or live meters
    // (playing, mic-monitored, or decaying to silence). An idle window arms
    // nothing and Rune tallies no timers or frames, so even a title-bar move
    // drag stays the OS's quiet translate. The arming wait shrinks by the time
    // already spent since the last tick, so extra poll rounds (events, spinner
    // frames) cannot postpone telemetry.
    if s.has_live_telemetry() {
        let wait = frame_interval
            .saturating_sub(s.last_telemetry.elapsed())
            .max(Duration::from_millis(1));
        tx.wake_after_key(TELEMETRY_WAKE, wait);
    }
    if s.quit_requested {
        tx.quit();
    }
    changed
}

pub(crate) fn on_close(s: &mut SoundboardApp, _tx: &mut Tx) {
    s.save_state();
}

pub(crate) fn on_quit(s: &mut SoundboardApp, _tx: &mut Tx) {
    s.save_state();
}

impl Default for SoundboardApp {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SoundboardApp {
    fn drop(&mut self) {
        self.save_state();
    }
}

impl SoundboardApp {
    pub(crate) fn viewport(&self) -> (f32, f32) {
        self.viewport.get()
    }

    fn metrics(&self) -> LibraryMetrics {
        let (w, h) = self.viewport();
        LibraryMetrics::for_viewport(w, h, REM, !self.page_size.is_infinite())
    }

    pub(crate) fn per_page(&self) -> usize {
        match self.page_size {
            PageSize::Auto => self.metrics().per_page.max(1),
            PageSize::Fixed(size) => size.max(1),
            PageSize::Infinite => self.filtered_sound_indices().len().max(1),
        }
    }

    fn page_count(&self, per_page: usize) -> usize {
        self.filtered_sound_indices()
            .len()
            .div_ceil(per_page.max(1))
            .max(1)
    }

    fn previous_page(&mut self) {
        if self.page > 0 {
            self.page -= 1;
        }
    }

    fn next_page(&mut self) {
        let per_page = self.per_page();
        if self.page + 1 < self.page_count(per_page) {
            self.page += 1;
        }
    }

    fn clamp_page(&mut self) {
        let per_page = self.per_page();
        self.page = self.page.min(self.page_count(per_page) - 1);
    }

    fn reveal_sound(&mut self, id: SoundId) {
        let per_page = self.per_page().max(1);
        if let Some(position) = self
            .filtered_sound_indices()
            .iter()
            .position(|index| self.sounds.get(*index).is_some_and(|sound| sound.id == id))
        {
            self.page = position / per_page;
        }
    }

    fn change_page_size(&mut self, size: PageSize) {
        if size == self.page_size {
            return;
        }
        let first_visible = self.page * self.per_page();
        self.page_size = size;
        self.page = first_visible / self.per_page().max(1);
        self.save_state();
    }

    /// Frames per second the interface refreshes at: the saved cap, or the
    /// monitor's own refresh rate when no cap was picked (the default).
    /// Clamped so a stray persisted value can never stall or spin the loop.
    pub(crate) fn effective_fps(&self) -> u32 {
        self.fps_limit
            .filter(|fps| *fps > 0)
            .unwrap_or_else(monitor_refresh_hz)
            .clamp(10, 1000)
    }

    pub(crate) fn set_fps_limit(&mut self, fps_limit: Option<u32>) {
        let fps_limit = fps_limit.filter(|fps| *fps > 0);
        if fps_limit == self.fps_limit {
            return;
        }
        self.fps_limit = fps_limit;
        self.save_state();
    }

    pub(crate) fn filtered_sound_indices(&self) -> Vec<usize> {
        let query = self.search_query.trim().to_lowercase();
        if query.is_empty() {
            return (0..self.sounds.len()).collect();
        }
        self.sounds
            .iter()
            .enumerate()
            .filter(|(_, sound)| sound.title.to_lowercase().contains(&query))
            .map(|(index, _)| index)
            .collect()
    }

    pub(crate) fn clear_search(&mut self) {
        self.search_edit.clear();
        self.search_query.clear();
        self.page = 0;
    }

    fn selected_sound(&self) -> Option<&Sound> {
        self.sounds
            .iter()
            .find(|sound| Some(sound.id) == self.selected_id)
    }

    fn selected_index(&self) -> Option<usize> {
        self.sounds
            .iter()
            .position(|sound| Some(sound.id) == self.selected_id)
    }

    fn has_live_telemetry(&self) -> bool {
        (self.transport.is_some() && !self.paused)
            || self.mic_monitor
            || self.output_level_l > OUTPUT_METER_FLOOR
            || self.output_level_r > OUTPUT_METER_FLOOR
            || self.mic_level > MIC_METER_FLOOR
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.transport.is_some() && !self.paused
    }

    pub(crate) fn is_sound_playing(&self, id: SoundId) -> bool {
        !self.paused && self.live_sounds.contains(&id)
    }

    fn play_sound(&mut self, id: SoundId) {
        self.play_sound_from(id, 0.0);
    }

    fn play_sound_from(&mut self, id: SoundId, start_ratio: f32) {
        if self.output_device.is_none() {
            self.toast("Choose an audio output before going on air.");
            return;
        }
        let Some((decoded, status, volume, speed)) = self
            .sounds
            .iter()
            .find(|sound| sound.id == id)
            .map(|sound| {
                (
                    sound.decoded.clone(),
                    sound.status.clone(),
                    sound.volume,
                    sound.playback_speed,
                )
            })
        else {
            return;
        };
        let Some(decoded) = decoded else {
            match status {
                SoundStatus::Loading => self.toast("The file is still loading."),
                SoundStatus::Failed(error) => self.toast(error),
                // Ready but unloaded under memory pressure: reload the PCM
                // and play as soon as it lands.
                SoundStatus::Ready => self.ensure_pcm(id, Some(start_ratio), false),
            }
            return;
        };
        self.touch_pcm(id);
        let start_ratio = start_ratio.clamp(0.0, 1.0);
        let duration = decoded.duration;
        self.selected_id = Some(id);
        self.end_trim_preview();
        self.audio
            .trigger(id, decoded, volume, self.looping, start_ratio, speed);
        self.paused = false;
        self.playback_elapsed = 0.0;
        self.playback_generation = self.playback_generation.wrapping_add(1);
        let generation = self.playback_generation;
        self.last_telemetry = Instant::now();
        self.seek_dragging = false;
        self.seek_preview = 0.0;
        self.transport = self.audio.snapshot().current;
        self.schedule_playback_fallback(duration, generation);
        self.save_state();
    }

    pub(crate) fn seek_from_waveform(&mut self, id: SoundId, ratio: f32) {
        let ready = self
            .sounds
            .iter()
            .any(|sound| sound.id == id && sound.is_ready() && sound.duration() > 0.0);
        if !ready {
            return;
        }
        let ratio = ratio.clamp(0.0, 1.0);
        let on_air = self
            .transport
            .as_ref()
            .is_some_and(|current| current.sound_id == id);
        if !on_air {
            self.play_sound_from(id, ratio);
            return;
        }
        let selection_changed = self.selected_id != Some(id);
        self.selected_id = Some(id);
        self.touch_pcm(id);
        self.audio.seek_ratio(ratio);
        self.paused = false;
        self.audio.set_paused(false);
        self.playback_elapsed = 0.0;
        self.last_telemetry = Instant::now();
        self.seek_dragging = false;
        self.transport = self.audio.snapshot().current;
        if selection_changed {
            self.save_state();
        }
    }

    pub(crate) fn preview_waveform_hover(&mut self, id: SoundId, ratio: Option<f32>) {
        let changed = match (self.waveform_hover, ratio) {
            (Some(current), Some(next)) => {
                current.sound_id != id || (current.ratio - next).abs() > 0.002
            }
            (Some(current), None) => current.sound_id == id,
            (None, Some(_)) => true,
            (None, None) => false,
        };
        if !changed {
            return;
        }
        self.waveform_hover = ratio.map(|ratio| WaveformHover {
            sound_id: id,
            ratio,
        });
    }

    pub(crate) fn clear_waveform_hover(&mut self) {
        if self.waveform_hover.take().is_some() {
            // The repaint is driven by the handler that called this.
        }
    }

    pub(crate) fn toggle_polyphonic(&mut self, enabled: bool) {
        self.polyphonic = enabled;
        self.audio.set_polyphonic(enabled);
        self.save_state();
    }

    pub(crate) fn activate_sound(&mut self, id: SoundId) {
        let on_air = self
            .transport
            .as_ref()
            .is_some_and(|current| current.sound_id == id);
        if on_air {
            if self.paused {
                self.paused = false;
                self.audio.set_paused(false);
                self.last_telemetry = Instant::now();
            } else if self.polyphonic {
                self.audio.stop_sound(id);
            } else {
                self.stop_playback();
            }
            return;
        }
        self.play_sound(id);
    }

    pub(crate) fn toggle_playback(&mut self) {
        if self.transport.is_some() {
            self.paused = !self.paused;
            self.audio.set_paused(self.paused);
            return;
        }
        let target = self.selected_id.or_else(|| {
            self.sounds
                .iter()
                .find(|sound| sound.is_ready())
                .map(|sound| sound.id)
        });
        if let Some(id) = target {
            self.play_sound(id);
        }
    }

    pub(crate) fn stop_playback(&mut self) {
        self.pending_plays.clear();
        self.audio.stop_all();
        self.playback_generation = self.playback_generation.wrapping_add(1);
        self.end_trim_preview();
        self.paused = false;
        self.transport = None;
        self.playback_elapsed = 0.0;
        self.last_telemetry = Instant::now();
        self.seek_dragging = false;
        self.seek_preview = 0.0;
    }

    pub(crate) fn skip(&mut self, delta: isize) {
        if self.sounds.is_empty() {
            return;
        }
        let current = self.selected_index().unwrap_or(0);
        let len = self.sounds.len() as isize;
        let next = ((current as isize + delta).rem_euclid(len)) as usize;
        let was_playing = self.is_playing();
        let id = self.sounds[next].id;
        self.selected_id = Some(id);
        self.reveal_sound(id);
        if was_playing {
            self.play_sound(id);
        } else {
            self.audio.stop_all();
            self.end_trim_preview();
            self.transport = None;
            self.paused = false;
            self.seek_dragging = false;
            self.seek_preview = 0.0;
            self.save_state();
        }
    }

    pub(crate) fn previous(&mut self) {
        if self
            .transport
            .as_ref()
            .is_some_and(|current| current.position > 3.0)
        {
            self.audio.seek_ratio(0.0);
            return;
        }
        self.skip(-1);
    }

    pub(crate) fn toggle_loop(&mut self) {
        self.looping = !self.looping;
        self.audio.set_current_looping(self.looping);
        self.save_state();
    }

    pub(crate) fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.audio
            .set_master_volume(if self.muted { 0.0 } else { self.master_volume });
    }

    pub(crate) fn apply_master_volume(&mut self, volume: f32) {
        self.master_volume = volume.clamp(0.0, 1.0);
        if self.master_volume > 0.0 {
            self.muted = false;
        }
        self.audio
            .set_master_volume(if self.muted { 0.0 } else { self.master_volume });
    }

    pub(crate) fn toggle_mic_monitor(&mut self, enabled: bool) {
        if enabled && self.input_device.is_none() {
            return;
        }
        self.mic_monitor = enabled;
        self.audio.set_mic_monitor(enabled);
        self.save_state();
    }

    pub(crate) fn toggle_headphones_only(&mut self, enabled: bool) {
        if enabled && self.monitor_device.is_none() {
            self.toast("Pick a headphone monitor before routing the bank to the headphones.");
            return;
        }
        self.headphones_only = enabled;
        self.audio.set_headphones_only(enabled);
        self.save_state();
    }

    fn drop_headphones_only(&mut self) {
        if self.headphones_only {
            self.headphones_only = false;
            self.audio.set_headphones_only(false);
        }
    }

    /// One telemetry tick (the old 33ms timer body). Returns true when
    /// visible state changed and the view must rebuild.
    fn refresh_telemetry(&mut self) -> bool {
        let snapshot = self.audio.snapshot();
        let prev_level_l = self.output_level_l;
        let prev_level_r = self.output_level_r;
        let prev_mic = self.mic_level;
        let prev_transport = self.transport.clone();
        let prev_paused = self.paused;

        let now = Instant::now();
        let delta = now
            .duration_since(self.last_telemetry)
            .as_secs_f32()
            .clamp(0.0, 0.5);
        self.last_telemetry = now;

        self.output_level_l = if snapshot.output_level_l > OUTPUT_METER_FLOOR {
            snapshot.output_level_l
        } else {
            0.0
        };
        self.output_level_r = if snapshot.output_level_r > OUTPUT_METER_FLOOR {
            snapshot.output_level_r
        } else {
            0.0
        };
        self.mic_level = if snapshot.mic_level > MIC_METER_FLOOR {
            snapshot.mic_level
        } else {
            0.0
        };
        self.transport = snapshot.current.clone();
        self.paused = snapshot.paused;
        self.live_sounds = snapshot.playing;

        let mut changed = false;
        let prev_id = prev_transport.as_ref().map(|current| current.sound_id);
        let next_id = self.transport.as_ref().map(|current| current.sound_id);
        if prev_id != next_id {
            changed = true;
            self.playback_elapsed = 0.0;
            self.seek_dragging = false;
            self.seek_preview = 0.0;
            match next_id {
                None => self.end_trim_preview(),
                Some(id) => {
                    if self.rename_target.is_none() && self.trim_target.is_none() {
                        self.selected_id = Some(id);
                    }
                }
            }
        }

        let loop_allowed = self.looping && !self.trim_preview_active;
        if self.transport.is_some() && !self.paused && !loop_allowed {
            let speed = self
                .transport
                .as_ref()
                .map(|current| current.speed)
                .unwrap_or(1.0);
            self.playback_elapsed += delta * speed;
        } else if self.transport.is_none() || loop_allowed {
            self.playback_elapsed = 0.0;
        }

        let reached_end = self.transport.as_ref().is_some_and(|current| {
            current.duration > 0.0
                && (current.position + 0.0005 >= current.duration
                    || playback_watchdog_expired(self.playback_elapsed, current.duration))
        });
        if reached_end && !self.paused && !loop_allowed && !self.polyphonic {
            self.audio.stop_all();
            self.transport = None;
            self.paused = false;
            self.end_trim_preview();
            self.playback_elapsed = 0.0;
            changed = true;
        }

        let prev_db = peak_to_db(prev_level_l.max(prev_level_r)).map(|db| (db * 10.0).round());
        let next_db =
            peak_to_db(self.output_level_l.max(self.output_level_r)).map(|db| (db * 10.0).round());
        if (normalize_peak(self.output_level_l) - normalize_peak(prev_level_l)).abs() > 0.004
            || (normalize_peak(self.output_level_r) - normalize_peak(prev_level_r)).abs() > 0.004
            || (normalize_peak(self.mic_level) - normalize_peak(prev_mic)).abs() > 0.004
            || prev_db != next_db
            || self.paused != prev_paused
        {
            changed = true;
        }

        if let Some(current) = self.transport.clone() {
            if self.trim_preview_active {
                let full_duration = self
                    .trim_target
                    .and_then(|id| self.sounds.iter().find(|sound| sound.id == id))
                    .map(|sound| sound.full_duration())
                    .unwrap_or(0.0);
                if full_duration > 0.0 {
                    let next = ((self.trim_preview_offset + current.position) / full_duration
                        * 100.0)
                        .clamp(0.0, 100.0);
                    if (self.trim_cursor_pct - next).abs() > 0.01 {
                        self.trim_cursor_pct = next;
                        changed = true;
                    }
                }
            }
            let moved = match &prev_transport {
                Some(prev) => (current.position - prev.position).abs() > 0.02,
                None => true,
            };
            if moved {
                changed = true;
            }
        }

        changed
    }

    pub(crate) fn output_is_virtual(&self) -> bool {
        self.output_device
            .as_ref()
            .and_then(|name| {
                self.output_devices
                    .iter()
                    .find(|choice| &choice.name == name)
            })
            .is_some_and(|choice| choice.is_virtual)
    }

    fn output_error_if_missing(&self) -> bool {
        self.output_device.as_ref().is_some_and(|name| {
            !self
                .output_devices
                .iter()
                .any(|choice| &choice.name == name)
        })
    }

    pub(crate) fn choose_output(&mut self, index: usize) {
        let Some(choice) = self.output_devices.get(index).cloned() else {
            return;
        };
        match self.audio.set_output_device(&choice.name) {
            Ok(returned) => {
                if self.monitor_device.as_deref() == Some(returned.as_str()) {
                    self.audio.clear_monitor_device();
                    self.monitor_device = None;
                    self.drop_headphones_only();
                }
                self.output_device = Some(returned);
                self.sync_monitor_devices();
                self.audio_error = None;
                self.save_state();
                self.toast("Audio output updated.");
            }
            Err(error) => {
                self.audio_error = Some(error.to_string());
                self.toast(format!("Could not open {}: {error}", choice.name));
            }
        }
    }

    pub(crate) fn choose_input(&mut self, index: usize) {
        let Some(choice) = self.input_devices.get(index).cloned() else {
            return;
        };
        match self.audio.set_input_device(&choice.name) {
            Ok(returned) => {
                self.input_device = Some(returned);
                self.save_state();
                self.toast("Microphone updated.");
            }
            Err(error) => {
                self.toast(format!("Could not open {}: {error}", choice.name));
            }
        }
    }

    /// Monitor index 0 is "None"; index `n + 1` picks `monitor_devices[n]`.
    pub(crate) fn choose_monitor(&mut self, index: usize) {
        let name = if index == 0 {
            None
        } else {
            self.monitor_devices
                .get(index - 1)
                .map(|choice| choice.name.clone())
        };
        match name {
            Some(name) => {
                if self.output_device.as_deref() == Some(name.as_str()) {
                    self.toast("The headphone monitor must differ from the main output.");
                    return;
                }
                match self.audio.set_monitor_device(&name) {
                    Ok(returned) => {
                        self.monitor_device = Some(returned);
                        self.save_state();
                        self.toast("Headphone monitor on.");
                    }
                    Err(error) => {
                        self.audio.clear_monitor_device();
                        self.monitor_device = None;
                        self.drop_headphones_only();
                        self.save_state();
                        self.toast(format!("Could not open the headphone monitor: {error}"));
                    }
                }
            }
            None => {
                self.audio.clear_monitor_device();
                self.monitor_device = None;
                self.drop_headphones_only();
                self.save_state();
                self.toast("Headphone monitor off.");
            }
        }
    }

    fn sync_monitor_devices(&mut self) {
        self.monitor_devices =
            build_monitor_devices(&self.output_devices, self.output_device.as_deref());
        let stored_gone = self.monitor_device.as_ref().is_some_and(|name| {
            !self
                .monitor_devices
                .iter()
                .any(|choice| &choice.name == name)
        });
        if stored_gone {
            self.audio.clear_monitor_device();
            self.monitor_device = None;
            self.drop_headphones_only();
        }
    }

    pub(crate) fn refresh_devices(&mut self) {
        self.output_devices = audio::list_output_devices();
        self.input_devices = audio::list_input_devices();

        if self.output_device.is_none() {
            let fallback = self
                .output_devices
                .iter()
                .position(|choice| choice.is_default)
                .or((!self.output_devices.is_empty()).then_some(0));
            if let Some(index) = fallback {
                self.choose_output(index);
            }
        } else if self.output_error_if_missing() {
            self.audio_error = Some("The selected output is no longer available".into());
        }

        if self.input_device.is_none() {
            let fallback = self
                .input_devices
                .iter()
                .position(|choice| choice.is_default)
                .or((!self.input_devices.is_empty()).then_some(0));
            if let Some(index) = fallback {
                self.choose_input(index);
            }
        }

        if self.input_device.is_none() && self.mic_monitor {
            self.mic_monitor = false;
            self.audio.set_mic_monitor(false);
        }

        self.sync_monitor_devices();
        self.toast("Audio devices refreshed.");
    }

    pub(crate) fn input_summary(&self) -> String {
        self.input_device
            .clone()
            .unwrap_or_else(|| "No microphone".into())
    }

    pub(crate) fn volume_summary(&self) -> String {
        if self.muted {
            "Muted".into()
        } else {
            format_percent(self.master_volume)
        }
    }

    pub(crate) fn playhead_ratio(&self) -> f32 {
        if self.seek_dragging {
            return self.seek_preview.clamp(0.0, 1.0);
        }
        match &self.transport {
            Some(current) if current.duration > 0.0 => {
                (current.position / current.duration).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    pub(crate) fn playhead_time(&self) -> String {
        if self.seek_dragging {
            let duration = self.selected_duration();
            return crate::model::format_elapsed(duration * self.playhead_ratio());
        }
        match &self.transport {
            Some(current) => crate::model::format_elapsed(current.position),
            None => "00:00".into(),
        }
    }

    pub(crate) fn selected_duration(&self) -> f32 {
        if let Some(current) = &self.transport {
            return current.duration;
        }
        self.selected_sound()
            .map(|sound| sound.duration())
            .unwrap_or(0.0)
    }
}

impl SoundboardApp {
    pub(crate) fn toggle_settings(&mut self) {
        if self.settings_open {
            self.close_settings();
        } else {
            self.open_settings();
        }
    }

    pub(crate) fn open_settings(&mut self) {
        self.settings_open = true;
        self.menu = None;
        if self.latest_release.is_none() {
            self.check_updates();
        }
    }

    pub(crate) fn close_settings(&mut self) {
        self.settings_open = false;
    }

    pub(crate) fn choose_settings_section(&mut self, section: SettingsSection) {
        if section != self.settings_section {
            self.settings_section = section;
        }
    }

    pub(crate) fn check_updates(&mut self) {
        if self.checking_updates {
            return;
        }
        self.checking_updates = true;
        self.update_check_error = None;
        self.update_error = None;
        self.spawn_update_check(true);
    }

    pub(crate) fn dismiss_update(&mut self) {
        self.update_dismissed = true;
    }

    pub(crate) fn show_release_notes(&mut self) {
        self.update_dismissed = true;
        self.settings_section = SettingsSection::About;
        self.open_settings();
    }

    pub(crate) fn open_release_page(&self, tx: &mut Tx) {
        let url = self
            .latest_release
            .as_ref()
            .map(|release| release.release_url.clone())
            .or_else(|| {
                self.available_update
                    .as_ref()
                    .map(|update| update.release_url.clone())
            });
        if let Some(url) = url {
            let _ = tx.open_url(&url);
        }
    }

    pub(crate) fn install_update(&mut self) {
        if self.update_downloading {
            return;
        }
        let Some(available) = self.available_update.clone() else {
            return;
        };
        self.update_downloading = true;
        self.update_error = None;
        self.spawn_install(available);
    }

    pub(crate) fn add_paths(&mut self, paths: Vec<PathBuf>) {
        let mut added = 0usize;
        let mut unsupported = 0usize;
        let mut failed = 0usize;
        for path in paths {
            if !path.is_file() || !is_supported_audio(&path) {
                unsupported += 1;
                continue;
            }
            let path = normalize_path(&path);
            let id = fresh_sound_id(&path, |candidate| {
                self.sounds.iter().any(|sound| sound.id == candidate)
            });
            let mut sound = Sound::with_id(id, path.clone(), 1.0);
            let metadata_ok = match fs::metadata(&path) {
                Ok(_) => true,
                Err(error) => {
                    sound.set_failed(error.to_string());
                    failed += 1;
                    false
                }
            };
            self.sounds.push(sound);
            if metadata_ok {
                self.load_sound(id, path.clone(), true);
            }
            if self.selected_id.is_none() {
                self.selected_id = Some(id);
            }
            added += 1;
        }
        if added == 0 && unsupported == 0 {
            return;
        }
        let mut parts: Vec<String> = Vec::new();
        if added > 0 {
            parts.push(if added == 1 {
                "1 sound added".into()
            } else {
                format!("{added} sounds added")
            });
        }
        if unsupported > 0 {
            parts.push(if unsupported == 1 {
                "1 format skipped".into()
            } else {
                format!("{unsupported} formats skipped")
            });
        }
        if failed > 0 {
            parts.push(if failed == 1 {
                "1 unreadable file".into()
            } else {
                format!("{failed} unreadable files")
            });
        }
        self.toast(parts.join(" · "));
        self.save_state();
    }

    pub(crate) fn open_file_dialog(&mut self, tx: &mut Tx) {
        let options = rune::FileDialogOptions {
            title: "Add sounds to the bank".into(),
            filters: vec![(
                "Audio".into(),
                vec!["mp3".into(), "wav".into(), "ogg".into(), "flac".into()],
            )],
            ..Default::default()
        };
        tx.open_files(options, |s: &mut SoundboardApp, result, _| {
            if let Ok(Some(paths)) = result {
                s.add_paths(paths);
            }
        });
    }

    pub(crate) fn remove_sound(&mut self, id: SoundId) {
        let Some(index) = self.sounds.iter().position(|sound| sound.id == id) else {
            return;
        };
        self.audio.stop_sound(id);
        if self.trim_target == Some(id) {
            self.end_trim_preview();
        }
        self.sounds.remove(index);
        self.audio.remove_sound_eq(id);
        if self.eq_drag.is_some_and(|drag| drag.sound_id == id) {
            self.eq_drag = None;
        }
        self.eq_hover = None;
        self.pending_trims.retain(|pending| *pending != id);
        self.pending_plays.remove(&id);
        let trim_open = self.trim_target == Some(id);
        if self.rename_target == Some(id) {
            self.rename_target = None;
        }
        if trim_open {
            self.trim_target = None;
            self.trim_drag = None;
            self.trim_pan = None;
            self.seek_dragging = false;
        }
        if self.volume_target == Some(id) {
            self.volume_target = None;
        }
        if self.speed_panel == Some(id) {
            self.speed_panel = None;
        }
        if self.eq_panel == Some(id) {
            self.eq_panel = None;
        }
        if self.menu.is_some_and(|menu| menu.sound_id == id) {
            self.menu = None;
        }
        if self.tile_drag.is_some_and(|drag| drag.dragged == id) {
            self.tile_drag = None;
        }
        if self.selected_id == Some(id) {
            self.selected_id = if self.sounds.is_empty() {
                None
            } else if index < self.sounds.len() {
                Some(self.sounds[index].id)
            } else {
                Some(self.sounds[index.saturating_sub(1)].id)
            };
        }
        if self
            .transport
            .as_ref()
            .is_some_and(|current| current.sound_id == id)
        {
            self.transport = None;
            self.paused = false;
            self.playback_elapsed = 0.0;
            self.seek_dragging = false;
        }
        if self.sounds.is_empty() {
            self.search_edit.clear();
            self.search_query.clear();
            self.page = 0;
        }
        self.clamp_page();
        self.save_state();
        if trim_open {
            self.maybe_open_next_trim();
        }
        self.toast("Sound removed from the bank.");
    }

    pub(crate) fn move_sound(&mut self, dragged: SoundId, target: SoundId) {
        if dragged == target {
            return;
        }
        let Some(from) = self.sounds.iter().position(|sound| sound.id == dragged) else {
            return;
        };
        let Some(to) = self.sounds.iter().position(|sound| sound.id == target) else {
            return;
        };
        let sound = self.sounds.remove(from);
        let to = to.min(self.sounds.len());
        self.sounds.insert(to, sound);
        self.save_state();
    }

    pub(crate) fn save_state(&self) {
        let Some(path) = state_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let persisted = PersistedState {
            version: STATE_VERSION,
            sounds: self
                .sounds
                .iter()
                .map(|sound| PersistedSound {
                    path: sound.path.to_string_lossy().into_owned(),
                    id: Some(sound.id),
                    volume: sound.volume,
                    playback_speed: sound.playback_speed,
                    eq: Some(sound.eq),
                    title: Some(sound.title.clone()),
                    trim_start: Some(sound.trim_start),
                    trim_end: Some(sound.trim_end),
                    shortcut: sound.shortcut.clone(),
                })
                .collect(),
            selected_path: self
                .selected_sound()
                .map(|sound| sound.path.to_string_lossy().into_owned()),
            selected_id: self.selected_id,
            master_volume: Some(self.master_volume),
            mic_monitor: Some(self.mic_monitor),
            mic_gain: Some(self.mic_gain),
            looping: Some(self.looping),
            output_device: self.output_device.clone(),
            input_device: self.input_device.clone(),
            monitor_device: self.monitor_device.clone(),
            monitor_enabled: Some(self.monitor_device.is_some()),
            per_page: self.page_size.saved(),
            headphones_only: Some(self.headphones_only),
            polyphonic: Some(self.polyphonic),
            fps_limit: self.fps_limit,
        };
        let Ok(json) = serde_json::to_string_pretty(&persisted) else {
            return;
        };
        if let Err(error) = fs::write(&path, json) {
            eprintln!("Could not save state to {}: {error}", path.display());
        }
    }

    pub(crate) fn state_file_path(&self) -> Option<PathBuf> {
        state_path()
    }

    pub(crate) fn seek_slider_change(&mut self, value: f32, done: bool) {
        if done {
            self.seek_dragging = false;
            self.audio.seek_ratio(value / 100.0);
            self.seek_preview = value / 100.0;
            let duration = self
                .transport
                .as_ref()
                .map(|current| current.duration)
                .unwrap_or(0.0);
            self.playback_elapsed = duration * value / 100.0;
            self.last_telemetry = Instant::now();
        } else {
            self.seek_dragging = true;
            self.seek_preview = value / 100.0;
        }
    }

    pub(crate) fn apply_sound_volume_value(&mut self, id: SoundId, volume: f32) {
        let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id) else {
            return;
        };
        sound.volume = volume.clamp(0.0, MAX_SOUND_VOLUME);
        let volume = sound.volume;
        self.audio.set_sound_volume(id, volume);
    }

    pub(crate) fn apply_sound_speed(&mut self, id: SoundId, speed: f32) {
        let speed = normalize_playback_speed(speed);
        let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id) else {
            return;
        };
        if (sound.playback_speed - speed).abs() < f32::EPSILON {
            return;
        }
        sound.playback_speed = speed;
        self.audio.set_playback_speed(id, speed);
    }

    pub(crate) fn apply_sound_eq_band(
        &mut self,
        id: SoundId,
        band: usize,
        freq: f32,
        gain_db: f32,
        q: f32,
    ) {
        let next = EqBand::new(freq, gain_db, q);
        let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id) else {
            return;
        };
        let Some(slot) = sound.eq.get_mut(band) else {
            return;
        };
        if *slot == next {
            return;
        }
        *slot = next;
        let bands = sound.eq;
        self.audio.set_sound_eq(id, bands);
    }

    pub(crate) fn update_sound_eq_drag(&mut self, freq: f32, gain_db: f32) {
        let Some(drag) = self.eq_drag else {
            return;
        };
        let q = self
            .sounds
            .iter()
            .find(|sound| sound.id == drag.sound_id)
            .and_then(|sound| sound.eq.get(drag.band))
            .map(|band| band.q)
            .unwrap_or(1.0);
        self.apply_sound_eq_band(drag.sound_id, drag.band, freq, gain_db, q);
    }

    pub(crate) fn adjust_sound_eq_width(&mut self, id: SoundId, band: usize, steps: f32) {
        let Some(node) = self
            .sounds
            .iter()
            .find(|sound| sound.id == id)
            .and_then(|sound| sound.eq.get(band).copied())
        else {
            return;
        };
        let q = (node.q * 1.25f32.powf(steps.clamp(-8.0, 8.0))).clamp(EQ_MIN_Q, EQ_MAX_Q);
        if (q - node.q).abs() < f32::EPSILON {
            return;
        }
        self.apply_sound_eq_band(id, band, node.freq, node.gain_db, q);
    }

    pub(crate) fn reset_sound_eq(&mut self, id: SoundId) {
        let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id) else {
            return;
        };
        if sound.eq == default_eq_bands() {
            return;
        }
        sound.eq = default_eq_bands();
        let bands = sound.eq;
        self.audio.set_sound_eq(id, bands);
        self.save_state();
    }

    pub(crate) fn begin_eq_drag(&mut self, id: SoundId, band: usize) {
        self.eq_drag = Some(EqDrag { sound_id: id, band });
        self.eq_hover = Some(band);
    }

    pub(crate) fn end_eq_drag(&mut self) {
        if self.eq_drag.take().is_some() {
            self.save_state();
        }
    }

    pub(crate) fn set_eq_hover(&mut self, band: Option<usize>) {
        if self.eq_drag.is_some() || self.eq_hover == band {
            return;
        }
        self.eq_hover = band;
    }
}

impl SoundboardApp {
    fn maybe_open_next_trim(&mut self) {
        if self.trim_target.is_some() || self.rename_target.is_some() {
            return;
        }
        while let Some(id) = self.pending_trims.pop_front() {
            let valid = self
                .sounds
                .iter()
                .any(|sound| sound.id == id && sound.full_pcm_loaded());
            if valid {
                self.open_trim_for(id);
                return;
            }
        }
    }

    pub(crate) fn open_trim_for(&mut self, id: SoundId) {
        let Some((duration, trim_start, trim_end, full_pcm, ready)) = self
            .sounds
            .iter()
            .find(|sound| sound.id == id)
            .map(|sound| {
                (
                    sound.full_duration(),
                    sound.trim_start,
                    sound.trim_end,
                    sound.full_pcm_loaded(),
                    matches!(sound.status, SoundStatus::Ready),
                )
            })
        else {
            return;
        };
        // The editor edits the full PCM; a pad that only holds its trimmed
        // clip reloads the whole file first and the editor opens from the
        // pending-trim queue when it lands.
        if ready && !full_pcm {
            self.ensure_pcm(id, None, true);
            return;
        }
        if duration <= 0.0 {
            return;
        }
        self.touch_pcm(id);
        if self.trim_preview_active {
            self.stop_playback();
        }
        let min_gap = (0.05 / duration * 100.0).clamp(0.05, 99.0);
        let start = (trim_start / duration * 100.0).clamp(0.0, 100.0 - min_gap);
        let end = (trim_end / duration * 100.0).clamp(start + min_gap, 100.0);
        let (view_start, view_end) = initial_trim_view(duration, start, end);
        self.selected_id = Some(id);
        self.trim_target = Some(id);
        self.trim_start_pct = start;
        self.trim_end_pct = end;
        self.trim_view_start_pct = view_start;
        self.trim_view_end_pct = view_end;
        self.trim_drag = None;
        self.trim_pan = None;
        self.trim_cursor_pct = start;
        self.trim_preview_origin = start;
        self.trim_preview_offset = 0.0;
    }

    pub(crate) fn cancel_trim(&mut self) {
        if self.trim_preview_active {
            self.stop_playback();
        }
        let Some(id) = self.trim_target.take() else {
            return;
        };
        self.trim_drag = None;
        self.trim_pan = None;
        // The editor was the only thing that needed the whole file.
        if let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id) {
            sound.release_full_pcm();
        }
        self.enforce_pcm_budget();
        self.maybe_open_next_trim();
    }

    fn trim_min_gap_pct(&self) -> f32 {
        let duration = self
            .trim_target
            .and_then(|id| self.sounds.iter().find(|sound| sound.id == id))
            .map(|sound| sound.full_duration())
            .unwrap_or(1.0)
            .max(0.01);
        (0.05 / duration * 100.0).clamp(0.05, 99.0)
    }

    pub(crate) fn trim_view_span_pct(&self) -> f32 {
        (self.trim_view_end_pct - self.trim_view_start_pct).max(MIN_TRIM_VIEW_SPAN_PCT)
    }

    pub(crate) fn zoom_trim_view(&mut self, anchor_pct: f32, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let span = self.trim_view_span_pct();
        let anchor_frac = ((anchor_pct - self.trim_view_start_pct) / span).clamp(0.0, 1.0);
        let new_span = snapped_zoom_span(span, factor);
        let (start, end) = if factor > 1.0 && new_span >= 100.0 - FULL_TRIM_VIEW_TOLERANCE_PCT {
            (0.0, 100.0)
        } else {
            let mut start = anchor_pct - new_span * anchor_frac;
            let mut end = start + new_span;
            if start < 0.0 {
                start = 0.0;
                end = new_span;
            }
            if end > 100.0 {
                end = 100.0;
                start = (100.0 - new_span).max(0.0);
            }
            (start, end)
        };
        if (start - self.trim_view_start_pct).abs() < f32::EPSILON
            && (end - self.trim_view_end_pct).abs() < f32::EPSILON
        {
            return;
        }
        self.trim_view_start_pct = start;
        self.trim_view_end_pct = end;
    }

    pub(crate) fn pan_trim_view(&mut self, delta_pct: f32) {
        if !delta_pct.is_finite() || delta_pct == 0.0 {
            return;
        }
        let span = self.trim_view_span_pct();
        if span >= 99.75 {
            if self.trim_view_start_pct != 0.0 || self.trim_view_end_pct != 100.0 {
                self.trim_view_start_pct = 0.0;
                self.trim_view_end_pct = 100.0;
            }
            return;
        }
        let start = (self.trim_view_start_pct + delta_pct).clamp(0.0, 100.0 - span);
        self.trim_view_start_pct = start;
        self.trim_view_end_pct = start + span;
    }

    pub(crate) fn begin_trim_pan(&mut self, origin_x: f32) {
        self.trim_pan = Some(TrimPan {
            origin_x,
            view_start_pct: self.trim_view_start_pct,
            span_pct: self.trim_view_span_pct(),
        });
    }

    pub(crate) fn update_trim_pan(&mut self, pointer_x: f32, usable_width: f32) {
        let Some(pan) = self.trim_pan else {
            return;
        };
        let delta_pct = (pointer_x - pan.origin_x) / usable_width.max(1.0) * pan.span_pct;
        let start = trim_view_start_after_pan(pan.view_start_pct, pan.span_pct, delta_pct);
        if (start - self.trim_view_start_pct).abs() < f32::EPSILON {
            return;
        }
        self.trim_view_start_pct = start;
        self.trim_view_end_pct = start + pan.span_pct;
    }

    pub(crate) fn end_trim_pan(&mut self) {
        self.trim_pan.take();
    }

    pub(crate) fn fit_trim_view_to_clip(&mut self) {
        self.trim_view_start_pct = 0.0;
        self.trim_view_end_pct = 100.0;
    }

    pub(crate) fn fit_trim_view_to_selection(&mut self) {
        let (start, end) = padded_trim_view(self.trim_start_pct, self.trim_end_pct);
        self.trim_view_start_pct = start;
        self.trim_view_end_pct = end;
    }

    fn snap_to_cursor(&self, pointer: f32, snap_pct: f32) -> f32 {
        if self.trim_cursor_lock && (pointer - self.trim_cursor_pct).abs() <= snap_pct {
            self.trim_cursor_pct
        } else {
            pointer
        }
    }

    pub(crate) fn begin_trim_drag(&mut self, kind: TrimDrag, pointer: f32, snap_pct: f32) {
        if self.trim_target.is_none() {
            return;
        }
        if self.trim_preview_active {
            self.stop_playback();
        }
        let pointer = pointer.clamp(0.0, 100.0);
        let min_gap = self.trim_min_gap_pct();
        match kind {
            TrimDrag::Start => {
                let snapped = self.snap_to_cursor(pointer, snap_pct);
                self.trim_start_pct = snapped.clamp(0.0, (self.trim_end_pct - min_gap).max(0.0));
            }
            TrimDrag::End => {
                let snapped = self.snap_to_cursor(pointer, snap_pct);
                self.trim_end_pct =
                    snapped.clamp((self.trim_start_pct + min_gap).min(100.0), 100.0);
            }
            TrimDrag::Window { .. } => {}
            TrimDrag::Cursor => {
                self.trim_cursor_pct = pointer;
            }
        }
        self.trim_drag = Some(kind);
    }

    pub(crate) fn update_trim_drag(&mut self, pointer: f32, snap_pct: f32) {
        let Some(kind) = self.trim_drag else {
            return;
        };
        let pointer = pointer.clamp(0.0, 100.0);
        let min_gap = self.trim_min_gap_pct();
        match kind {
            TrimDrag::Start => {
                let snapped = self.snap_to_cursor(pointer, snap_pct);
                self.trim_start_pct = snapped.clamp(0.0, (self.trim_end_pct - min_gap).max(0.0));
            }
            TrimDrag::End => {
                let snapped = self.snap_to_cursor(pointer, snap_pct);
                self.trim_end_pct =
                    snapped.clamp((self.trim_start_pct + min_gap).min(100.0), 100.0);
            }
            TrimDrag::Cursor => {
                self.trim_cursor_pct = pointer;
            }
            TrimDrag::Window {
                grab,
                click_pct,
                click_slop_pct,
            } => {
                let mut grab = grab;
                if let Some(press_pct) = click_pct {
                    if (pointer - press_pct).abs() <= click_slop_pct {
                        return;
                    }
                    grab += pointer - press_pct;
                    self.trim_drag = Some(TrimDrag::Window {
                        grab,
                        click_pct: None,
                        click_slop_pct,
                    });
                }
                let span = (self.trim_end_pct - self.trim_start_pct).max(min_gap);
                let start = (pointer - grab).clamp(0.0, 100.0 - span);
                self.trim_start_pct = start;
                self.trim_end_pct = start + span;
            }
        }
    }

    pub(crate) fn end_trim_drag(&mut self) {
        let Some(kind) = self.trim_drag.take() else {
            return;
        };
        if let TrimDrag::Window {
            click_pct: Some(pct),
            ..
        } = kind
        {
            self.trim_cursor_pct = pct.clamp(0.0, 100.0);
        }
    }

    pub(crate) fn toggle_trim_preview(&mut self) {
        if self.trim_preview_active {
            self.stop_playback();
            return;
        }
        let Some(id) = self.trim_target else {
            return;
        };
        let Some((source, volume, speed)) = self
            .sounds
            .iter()
            .find(|sound| sound.id == id)
            .and_then(|sound| {
                sound
                    .source
                    .clone()
                    .map(|source| (source, sound.volume, sound.playback_speed))
            })
        else {
            return;
        };
        let duration = source.duration;
        let from = duration * self.trim_cursor_pct / 100.0;
        let selection_end = duration * self.trim_end_pct / 100.0;
        let to = if from < selection_end {
            selection_end
        } else {
            duration
        };
        if to - from < 0.05 {
            self.toast("Move the cursor earlier in the clip to play from it.");
            return;
        }
        self.launch_trim_preview(id, source, volume, speed, from, to - from);
    }

    fn launch_trim_preview(
        &mut self,
        id: SoundId,
        source: Arc<audio::DecodedSound>,
        volume: f32,
        speed: f32,
        from_seconds: f32,
        preview_duration: f32,
    ) {
        let preview = source.trimmed(from_seconds, from_seconds + preview_duration);
        self.trim_preview_origin = self.trim_cursor_pct;
        self.audio
            .trigger(id, Arc::new(preview), volume, false, 0.0, speed);
        self.selected_id = Some(id);
        self.paused = false;
        self.trim_preview_active = true;
        self.trim_preview_offset = from_seconds;
        self.playback_elapsed = 0.0;
        self.playback_generation = self.playback_generation.wrapping_add(1);
        let generation = self.playback_generation;
        self.last_telemetry = Instant::now();
        self.seek_dragging = false;
        self.seek_preview = 0.0;
        self.transport = self.audio.snapshot().current;
        self.schedule_playback_fallback(preview_duration, generation);
    }

    pub(crate) fn end_trim_preview(&mut self) {
        if self.trim_preview_active {
            self.trim_cursor_pct = self.trim_preview_origin;
        }
        self.trim_preview_active = false;
    }

    pub(crate) fn toggle_trim_cursor_lock(&mut self) {
        self.trim_cursor_lock = !self.trim_cursor_lock;
    }

    pub(crate) fn apply_trim(&mut self) {
        let Some(id) = self.trim_target else {
            return;
        };
        let Some(sound) = self.sounds.iter().find(|sound| sound.id == id) else {
            self.trim_target = None;
            return;
        };
        let duration = sound.full_duration();
        if duration <= 0.0 {
            return;
        }
        let start = duration * self.trim_start_pct / 100.0;
        let end = duration * self.trim_end_pct / 100.0;
        if end - start < 0.05 {
            self.toast("The trim must last at least 0.05 seconds.");
            return;
        }
        let applied = self
            .sounds
            .iter_mut()
            .find(|sound| sound.id == id)
            .is_some_and(|sound| sound.apply_trim(start, end));
        if !applied {
            self.toast("Could not apply the trim.");
            return;
        }
        self.audio.stop_sound(id);
        self.end_trim_preview();
        if self
            .transport
            .as_ref()
            .is_some_and(|current| current.sound_id == id)
        {
            self.transport = None;
            self.paused = false;
            self.playback_elapsed = 0.0;
            self.seek_dragging = false;
        }
        self.trim_target = None;
        self.trim_drag = None;
        self.trim_pan = None;
        self.save_state();
        self.touch_pcm(id);
        self.enforce_pcm_budget();
        self.maybe_open_next_trim();
        self.toast("Trim applied.");
    }

    pub(crate) fn begin_rename(&mut self, id: SoundId) {
        if self.trim_target.is_some() {
            return;
        }
        let Some(sound) = self.sounds.iter().find(|sound| sound.id == id) else {
            return;
        };
        let title = sound.title.clone();
        self.selected_id = Some(id);
        self.rename_target = Some(id);
        self.rename_edit.replace_text(title);
        select_all(&mut self.rename_edit);
    }

    pub(crate) fn commit_rename(&mut self) {
        let Some(id) = self.rename_target else {
            return;
        };
        let title = self.rename_edit.text.trim().to_string();
        if title.is_empty() {
            self.toast("The pad name cannot be empty.");
            return;
        }
        let found = self
            .sounds
            .iter_mut()
            .find(|sound| sound.id == id)
            .map(|sound| sound.title = title)
            .is_some();
        if !found {
            self.rename_target = None;
            return;
        }
        self.rename_target = None;
        self.save_state();
        self.maybe_open_next_trim();
        self.toast("Pad renamed.");
    }

    pub(crate) fn cancel_rename(&mut self) {
        self.rename_target = None;
        self.maybe_open_next_trim();
    }

    pub(crate) fn begin_volume_edit(&mut self, id: SoundId) {
        let Some(sound) = self.sounds.iter().find(|sound| sound.id == id) else {
            return;
        };
        let percent = format!("{}", (sound.volume * 100.0).round());
        self.selected_id = Some(id);
        self.volume_target = Some(id);
        self.volume_edit.replace_text(percent);
        select_all(&mut self.volume_edit);
    }

    fn apply_volume_edit_text(&mut self, id: SoundId) -> bool {
        let raw = self
            .volume_edit
            .text
            .trim()
            .trim_end_matches('%')
            .trim()
            .to_string();
        let Ok(pct) = raw.parse::<f32>() else {
            return false;
        };
        if !pct.is_finite() {
            return false;
        }
        let volume = (pct / 100.0).clamp(0.0, MAX_SOUND_VOLUME);
        self.apply_sound_volume_value(id, volume);
        true
    }

    pub(crate) fn commit_volume_edit(&mut self) {
        let Some(id) = self.volume_target else {
            return;
        };
        if !self.apply_volume_edit_text(id) {
            self.toast(format!(
                "Enter a percentage between 0 and {}.",
                (MAX_SOUND_VOLUME * 100.0) as u32
            ));
            return;
        }
        self.volume_target = None;
        self.save_state();
    }

    pub(crate) fn blur_volume_edit(&mut self) {
        let Some(id) = self.volume_target else {
            return;
        };
        if self.apply_volume_edit_text(id) {
            self.save_state();
        }
        self.volume_target = None;
    }

    pub(crate) fn cancel_volume_edit(&mut self) {
        self.volume_target = None;
    }

    pub(crate) fn begin_shortcut_capture(&mut self, id: SoundId) {
        self.shortcut_target = Some(id);
        self.shortcut_error = None;
        self.menu = None;
    }

    pub(crate) fn cancel_shortcut_capture(&mut self) {
        self.shortcut_target = None;
        self.shortcut_error = None;
    }

    pub(crate) fn clear_shortcut(&mut self, id: SoundId) {
        if let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == id) {
            sound.shortcut = None;
        }
        if self.shortcut_target == Some(id) {
            self.shortcut_target = None;
            self.shortcut_error = None;
        }
        self.save_state();
        self.menu = None;
    }

    /// Shortcut capture and pad-shortcut triggering. Returns true when the
    /// key was consumed.
    fn on_shortcut_key(&mut self, stroke: &KeyStroke) -> bool {
        if self.settings_open {
            return true;
        }
        if let Some(target) = self.shortcut_target {
            if stroke.key.eq_ignore_ascii_case("escape") {
                self.cancel_shortcut_capture();
                return true;
            }
            let Some(shortcut) = KeyShortcut::from_keystroke(stroke) else {
                self.shortcut_error = Some(
                    "That shortcut is reserved or not valid. Try Ctrl/Alt + key or an F-key."
                        .into(),
                );
                return true;
            };
            if let Some(other) = self
                .sounds
                .iter()
                .find(|sound| sound.id != target && sound.shortcut.as_ref() == Some(&shortcut))
            {
                self.shortcut_error = Some(format!("Already used by “{}”.", other.title));
                return true;
            }
            if let Some(sound) = self.sounds.iter_mut().find(|sound| sound.id == target) {
                sound.shortcut = Some(shortcut);
            }
            self.shortcut_target = None;
            self.shortcut_error = None;
            self.save_state();
            return true;
        }
        let Some(shortcut) = KeyShortcut::from_keystroke(stroke) else {
            return false;
        };
        let Some(sound) = self
            .sounds
            .iter()
            .find(|sound| sound.shortcut.as_ref() == Some(&shortcut))
        else {
            return false;
        };
        let id = sound.id;
        self.reveal_sound(id);
        self.activate_sound(id);
        true
    }

    pub(crate) fn toggle_speed_panel(&mut self, id: SoundId) {
        self.speed_panel = if self.speed_panel == Some(id) {
            None
        } else {
            self.eq_panel = None;
            Some(id)
        };
    }

    pub(crate) fn toggle_eq_panel(&mut self, id: SoundId) {
        self.eq_panel = if self.eq_panel == Some(id) {
            None
        } else {
            self.speed_panel = None;
            Some(id)
        };
    }

    pub(crate) fn close_panels(&mut self) {
        self.speed_panel = None;
        self.eq_panel = None;
    }
}

fn select_all(edit: &mut TextEdit) {
    edit.anchor = 0;
    edit.focus = edit.text.len();
}

/// Map a Rune key event to the toolkit-neutral stroke the model validates
/// shortcuts against. Names match the ones older state files were written
/// with (`"f5"`, `"space"`, `"pageup"`, single lower-case characters).
fn key_stroke(ev: &KeyEvent) -> Option<KeyStroke> {
    let key = match &ev.key {
        Key::Text(text) => {
            if text == " " {
                "space".to_string()
            } else {
                let mut chars = text.chars();
                let first = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                first.to_lowercase().collect()
            }
        }
        Key::Command(c) => c.to_lowercase().collect(),
        Key::Function(n) => format!("f{n}"),
        Key::Enter => "enter".into(),
        Key::Backspace => "backspace".into(),
        Key::Delete => "delete".into(),
        Key::Insert => "insert".into(),
        Key::Home => "home".into(),
        Key::End => "end".into(),
        Key::PageUp => "pageup".into(),
        Key::PageDown => "pagedown".into(),
        Key::Up => "up".into(),
        Key::Down => "down".into(),
        Key::Left => "left".into(),
        Key::Right => "right".into(),
        Key::Tab => "tab".into(),
        Key::Escape => "escape".into(),
        _ => return None,
    };
    Some(KeyStroke {
        key,
        control: ev.mods.ctrl,
        alt: ev.mods.alt,
        shift: ev.mods.shift,
        platform: ev.mods.logo,
    })
}

fn command_char(key: &Key) -> Option<char> {
    match key {
        Key::Command(c) => Some(c.to_ascii_lowercase()),
        Key::Text(text) => {
            let mut chars = text.chars();
            let first = chars.next()?;
            (chars.next().is_none() && first.is_ascii()).then(|| first.to_ascii_lowercase())
        }
        _ => None,
    }
}

/// Window-wide key capture (runs before focused routing): shortcut capture,
/// the Escape cascade, the global transport/search/open chords, hardware
/// media keys, then per-pad shortcuts.
pub(crate) fn on_key_capture(s: &mut SoundboardApp, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if let Key::Media(media) = ev.key {
        if s.settings_open || s.shortcut_target.is_some() {
            return false;
        }
        match media {
            rune::MediaKey::PlayPause | rune::MediaKey::Play | rune::MediaKey::Pause => {
                s.toggle_playback();
            }
            rune::MediaKey::Next | rune::MediaKey::FastForward => s.skip(1),
            rune::MediaKey::Previous | rune::MediaKey::Rewind => s.previous(),
            rune::MediaKey::Stop => s.stop_playback(),
            _ => {}
        }
        return true;
    }

    if s.shortcut_target.is_some() {
        return match key_stroke(ev) {
            Some(stroke) => s.on_shortcut_key(&stroke),
            // Lone modifiers and other unmappable keys are swallowed silently
            // while capturing, matching the old capture handler.
            None => true,
        };
    }

    // An open kit select owns Escape (it closes itself).
    let select_open = s.output_picker.is_open()
        || s.input_picker.is_open()
        || s.monitor_picker.is_open()
        || s.page_size_picker.is_open();
    if select_open && matches!(ev.key, Key::Escape) {
        return false;
    }

    if matches!(ev.key, Key::Escape) {
        if s.menu.is_some() {
            s.menu = None;
            return true;
        }
        if s.nav_menu_open {
            s.nav_menu_open = false;
            return true;
        }
        if s.speed_panel.is_some() || s.eq_panel.is_some() {
            s.close_panels();
            return true;
        }
        if s.settings_open {
            s.close_settings();
            return true;
        }
        if s.rename_target.is_some() {
            s.cancel_rename();
            return true;
        }
        if s.volume_target.is_some() {
            s.cancel_volume_edit();
            return true;
        }
        if s.trim_target.is_some() {
            s.cancel_trim();
            return true;
        }
        s.stop_playback();
        return true;
    }

    let primary = ev.mods.ctrl || ev.mods.cmd;
    if primary && !ev.mods.alt && !ev.mods.shift && !s.settings_open {
        match command_char(&ev.key) {
            Some('p') => {
                s.toggle_playback();
                return true;
            }
            Some('o') => {
                s.open_file_dialog(tx);
                return true;
            }
            Some('l') => {
                s.toggle_loop();
                return true;
            }
            Some('f') => {
                tx.focus("search-input", false);
                return true;
            }
            _ => {}
        }
    }

    if !s.settings_open
        && let Some(stroke) = key_stroke(ev)
    {
        return s.on_shortcut_key(&stroke);
    }
    false
}

const SPEED_SLIDER_MAX: f32 = 48.0;
const SPEED_SLIDER_NORMAL: f32 = 24.0;

fn speed_slider_position(speed: f32) -> f32 {
    let speed = normalize_playback_speed(speed);
    if speed <= 1.0 {
        (speed - MIN_PLAYBACK_SPEED) / (1.0 - MIN_PLAYBACK_SPEED) * SPEED_SLIDER_NORMAL
    } else {
        SPEED_SLIDER_NORMAL
            + (speed - 1.0) / (MAX_PLAYBACK_SPEED - 1.0) * (SPEED_SLIDER_MAX - SPEED_SLIDER_NORMAL)
    }
}

fn speed_from_position(position: f32) -> f32 {
    let position = position.clamp(0.0, SPEED_SLIDER_MAX);
    let speed = if position <= SPEED_SLIDER_NORMAL {
        MIN_PLAYBACK_SPEED + position / SPEED_SLIDER_NORMAL * (1.0 - MIN_PLAYBACK_SPEED)
    } else {
        1.0 + (position - SPEED_SLIDER_NORMAL) / (SPEED_SLIDER_MAX - SPEED_SLIDER_NORMAL)
            * (MAX_PLAYBACK_SPEED - 1.0)
    };
    normalize_playback_speed(speed)
}

fn playback_watchdog_expired(elapsed: f32, duration: f32) -> bool {
    duration > 0.0 && elapsed + 0.05 >= duration
}

fn build_monitor_devices(
    output_devices: &[DeviceChoice],
    current_output: Option<&str>,
) -> Vec<DeviceChoice> {
    let mut devices: Vec<DeviceChoice> = output_devices
        .iter()
        .filter(|choice| !choice.is_virtual && Some(choice.name.as_str()) != current_output)
        .cloned()
        .collect();
    devices.sort_by(|a, b| {
        (a.is_virtual, !a.is_default, &a.name).cmp(&(b.is_virtual, !b.is_default, &b.name))
    });
    devices
}

fn auto_monitor_device(devices: &[DeviceChoice]) -> Option<String> {
    devices
        .iter()
        .find(|choice| {
            let name = choice.name.to_lowercase();
            name.contains("headphone") || name.contains("headset") || name.contains("cuffie")
        })
        .or_else(|| devices.iter().find(|choice| !choice.is_virtual))
        .map(|choice| choice.name.clone())
}

fn monitor_device_labels(devices: &[DeviceChoice]) -> Vec<String> {
    std::iter::once("None".to_string())
        .chain(devices.iter().map(|choice| choice.label()))
        .collect()
}

fn device_labels(devices: &[DeviceChoice]) -> Vec<String> {
    devices.iter().map(|choice| choice.label()).collect()
}

fn fresh_sound_id(path: &Path, used: impl Fn(SoundId) -> bool) -> SoundId {
    let mut id = sound_id(path);
    if id == 0 {
        id = 1;
    }
    while used(id) {
        id = mix_sound_id(id);
        if id == 0 {
            id = 1;
        }
    }
    id
}

fn mix_sound_id(mut id: SoundId) -> SoundId {
    id = id.wrapping_add(0x9E37_79B9_7F4A_7C15);
    id = (id ^ (id >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    id = (id ^ (id >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    id ^ (id >> 31)
}

fn decode_cache_key(path: &Path, window: Option<(f32, f32)>) -> DecodeCacheKey {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let (length, modified_secs, modified_nanos) = match fs::metadata(&canonical) {
        Ok(metadata) => {
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| (duration.as_secs(), u64::from(duration.subsec_nanos())))
                .unwrap_or((0, 0));
            (metadata.len(), modified.0, modified.1)
        }
        Err(_) => (0, 0, 0),
    };
    // Milliseconds are close enough for a cache key: a trim difference finer
    // than that decodes to the same frames anyway.
    let window = window.map(|(start, end)| {
        (
            (start.max(0.0) * 1000.0).round() as u32,
            (end.max(0.0) * 1000.0).round() as u32,
        )
    });
    DecodeCacheKey {
        path: canonical,
        length,
        modified_secs,
        modified_nanos,
        window,
    }
}

/// Total PCM bytes retained by the bank, counting each distinct sample
/// allocation once: pads sharing a decoded file (duplicate imports, or a pad
/// whose `decoded` is the `source` clone) reference the same allocation, while
/// a clip cut out of a file is its own allocation.
fn retained_pcm_bytes(sounds: &[Sound]) -> usize {
    let mut seen: HashSet<usize> = HashSet::new();
    let mut total = 0usize;
    for sound in sounds {
        for decoded in [sound.source.as_ref(), sound.decoded.as_ref()]
            .into_iter()
            .flatten()
        {
            let bytes = decoded.samples.len() * std::mem::size_of::<f32>();
            if bytes == 0 {
                continue;
            }
            let allocation = decoded.samples.as_ptr() as usize;
            if seen.insert(allocation) {
                total += bytes;
            }
        }
    }
    total
}

/// The next pad to unload under memory pressure: a ready pad with PCM
/// retained, not protected (selected / on air / being trimmed), least
/// recently touched first. Ties break on the smaller sound id so the choice
/// is deterministic.
fn eviction_candidate(sounds: &[Sound], protected: &HashSet<SoundId>) -> Option<SoundId> {
    sounds
        .iter()
        .filter(|sound| {
            sound.pcm_loaded()
                && matches!(sound.status, SoundStatus::Ready)
                && !protected.contains(&sound.id)
        })
        .min_by_key(|sound| (sound.pcm_touch, sound.id))
        .map(|sound| sound.id)
}

fn normalize_path(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        let text = canonical.to_string_lossy().into_owned();
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    canonical
}

fn state_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|profile| PathBuf::from(profile).join("AppData").join("Roaming"))
        })
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join(profile_directory()).join("state.json"))
}

fn profile_directory() -> &'static str {
    if cfg!(debug_assertions) {
        "SimpleSoundboard-Dev"
    } else {
        "SimpleSoundboard"
    }
}

fn load_state() -> PersistedState {
    let Some(path) = state_path() else {
        return PersistedState::default();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return PersistedState::default();
    };
    let Ok(state) = serde_json::from_str::<PersistedState>(&text) else {
        return PersistedState::default();
    };
    if state.version == 0 || state.version <= STATE_VERSION {
        state
    } else {
        PersistedState::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DecodeWaiter, FPS_LIMIT_OPTIONS, LibraryMetrics, PageSize, PersistedSound, PersistedState,
        SoundboardApp, build_monitor_devices, decode_cache_key, eviction_candidate, fps_from_label,
        fps_limit_labels, fps_monitor_label, fresh_sound_id, initial_trim_view, normalize_path,
        page_size_labels, playback_watchdog_expired, retained_pcm_bytes, snapped_zoom_span,
        speed_from_position, speed_slider_position, state_path, trim_fraction_to_pct,
        trim_pct_to_fraction, trim_view_start_after_pan, waveform_bar_filled, waveform_ratio,
        waveform_seek_ratio,
    };

    fn auto_page_size_for(width: f32, height: f32, rem: f32) -> usize {
        LibraryMetrics::for_viewport(width, height, rem, true).per_page
    }
    use crate::audio::DeviceChoice;
    use crate::model::{Sound, SoundStatus, is_supported_audio};
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::Arc;

    /// A ready pad backed by `samples` f32 of fake PCM at 50 Hz stereo
    /// (so its duration is `samples / 100` seconds).
    fn fake_sound(id: u64, samples: usize) -> Sound {
        fake_sound_decoded(
            id,
            Arc::new(crate::audio::DecodedSound {
                samples: Arc::from(vec![0.5f32; samples].into_boxed_slice()),
                sample_rate: 50,
                duration: samples as f32 / 100.0,
                full_duration: samples as f32 / 100.0,
                waveform: Arc::from(vec![0.25f32; 48].into_boxed_slice()),
            }),
        )
    }

    fn fake_sound_decoded(id: u64, decoded: Arc<crate::audio::DecodedSound>) -> Sound {
        let mut sound = Sound::with_id(id, PathBuf::from(format!("{id}.wav")), 1.0);
        sound.set_source(decoded);
        sound
    }

    #[test]
    fn waveform_clicks_map_to_positions_inside_the_clip() {
        assert_eq!(waveform_ratio(0.0, 100.0), Some(0.0));
        assert_eq!(waveform_ratio(50.0, 100.0), Some(0.5));
        assert_eq!(waveform_ratio(100.0, 100.0), Some(1.0));
        assert_eq!(waveform_ratio(150.0, 100.0), Some(1.0));
        assert_eq!(waveform_ratio(-10.0, 100.0), Some(0.0));
        assert_eq!(waveform_ratio(50.0, 0.0), None);
    }

    #[test]
    fn fps_limit_labels_roundtrip_through_the_monitor_entry() {
        let labels = fps_limit_labels(240);
        assert_eq!(labels[0], fps_monitor_label(240));
        assert_eq!(labels[0], "Monitor · 240 Hz");
        assert_eq!(labels.len(), FPS_LIMIT_OPTIONS.len() + 1);
        assert_eq!(fps_from_label(&labels[0], 240), Some(None));
        for (label, fps) in labels[1..].iter().zip(FPS_LIMIT_OPTIONS) {
            assert_eq!(fps_from_label(label, 240), Some(Some(fps)));
        }
        // Unknown labels and caps the select never offered match nothing.
        assert_eq!(fps_from_label("Monitor · 60 Hz", 240), None);
        assert_eq!(fps_from_label("45", 240), None);
        assert_eq!(fps_from_label("auto", 240), None);
    }

    #[test]
    fn effective_fps_defaults_to_the_monitor_and_clamps_stray_values() {
        let mut app = SoundboardApp::for_test();
        assert_eq!(app.fps_limit, None);
        assert_eq!(app.effective_fps(), super::monitor_refresh_hz());
        app.fps_limit = Some(60);
        assert_eq!(app.effective_fps(), 60);
        app.fps_limit = Some(0);
        assert_eq!(app.effective_fps(), super::monitor_refresh_hz());
        app.fps_limit = Some(5000);
        assert_eq!(app.effective_fps(), 1000);
        app.fps_limit = Some(5);
        assert_eq!(app.effective_fps(), 10);
    }

    #[test]
    fn window_move_pauses_telemetry_and_pointer_activity_resumes_it() {
        let mut app = SoundboardApp::for_test();
        app.mic_monitor = true;
        app.last_telemetry = std::time::Instant::now() - std::time::Duration::from_secs(1);
        app.toast("hello");

        let mut tx = rune::Tx::default();
        assert!(!super::on_window_event(
            &mut app,
            &rune::WindowEvent::Moved { x: 100, y: 50 },
            &mut tx,
        ));
        assert!(app.window_moving_until.is_some());

        // While the window is moving, poll defers telemetry and toast expiry
        // without reporting changes (so no GPU frame is presented mid-drag).
        let mut poll_tx = rune::Tx::default();
        assert!(!super::poll(&mut app, 0.0, &mut poll_tx));
        assert!(app.window_moving_until.is_some());
        assert!(app.toast.is_some());

        // Returning pointer input clears the move quiet window immediately.
        let mut resume_tx = rune::Tx::default();
        assert!(!super::on_window_event(
            &mut app,
            &rune::WindowEvent::PointerMoved {
                x: 10.0,
                y: 10.0,
                physical_x: 10.0,
                physical_y: 10.0,
                mods: rune::Mods::default(),
            },
            &mut resume_tx,
        ));
        assert!(app.window_moving_until.is_none());
    }

    #[test]
    fn paused_idle_state_has_no_live_telemetry() {
        let mut app = SoundboardApp::for_test();
        assert!(!app.has_live_telemetry());

        app.mic_level = 0.002; // below -48 dB meter floor
        assert!(!app.has_live_telemetry());

        app.output_level_l = 0.05;
        assert!(app.has_live_telemetry());

        app.output_level_l = 0.0;
        app.mic_monitor = true;
        assert!(app.has_live_telemetry());
    }

    #[test]
    fn waveform_seek_zone_includes_a_small_margin_below_the_bars() {
        assert_eq!(waveform_seek_ratio(50.0, 20.0, 100.0, 20.0), Some(0.5));
        assert_eq!(waveform_seek_ratio(50.0, 23.0, 100.0, 20.0), Some(0.5));
        assert_eq!(waveform_seek_ratio(50.0, 30.0, 100.0, 20.0), None);
        assert_eq!(waveform_seek_ratio(50.0, -1.0, 100.0, 20.0), None);
    }

    #[test]
    fn waveform_fill_uses_bar_centres() {
        assert!(waveform_bar_filled(0, 4, 0.125));
        assert!(!waveform_bar_filled(1, 4, 0.125));
        assert!(waveform_bar_filled(1, 4, 0.375));
        assert!(!waveform_bar_filled(0, 0, 1.0));
    }

    #[test]
    fn pads_keep_the_standard_size_on_short_last_pages() {
        let metrics = LibraryMetrics::for_viewport(1280.0, 860.0, 16.0, true);
        let one = metrics.tile_size_for_page(1, 6);
        let full = metrics.tile_size_for_page(6, 6);
        assert_eq!(one.width, full.width);
        assert_eq!(one.height, full.height);
        assert_eq!(one.height, 192.0);
    }

    #[test]
    fn auto_page_size_fills_the_library_with_whole_rows() {
        // 1280x860 (paged, side rails included): 3 columns of >=256pt pads,
        // 3 whole 192pt rows.
        assert_eq!(auto_page_size_for(1280.0, 860.0, 16.0), 9);
        // Wider and taller windows gain columns and rows.
        assert!(auto_page_size_for(1920.0, 1080.0, 16.0) > 6);
        assert_eq!(auto_page_size_for(1120.0, 760.0, 16.0), 4);
    }

    #[test]
    fn library_pads_never_overflow_their_row() {
        for (width, height) in [
            (1280.0, 860.0),
            (1920.0, 1080.0),
            (1120.0, 760.0),
            (800.0, 600.0),
        ] {
            let metrics = LibraryMetrics::for_viewport(width, height, 16.0, true);
            // Window minus routing chrome (20rem), the side page rails
            // (6rem) and 4.5rem of floating-pane margins + grid padding -
            // the space a tile row gets.
            let content_width = (width - 20.0 * 16.0 - 6.0 * 16.0 - 4.5 * 16.0).max(1.0);
            let used = metrics.tile_width * metrics.columns as f32
                + 12.0 * (metrics.columns.saturating_sub(1) as f32);
            assert!(
                used <= content_width + 0.01,
                "{width}x{height}: {used} > {content_width}"
            );
        }
    }

    #[test]
    fn speed_slider_centers_normal_speed() {
        assert_eq!(speed_slider_position(1.0), 24.0);
        assert_eq!(speed_from_position(24.0), 1.0);
        for (speed, position) in [
            (0.25, 0.0),
            (0.5, 8.0),
            (0.75, 16.0),
            (1.25, 30.0),
            (1.5, 36.0),
            (1.75, 42.0),
            (2.0, 48.0),
        ] {
            assert_eq!(speed_slider_position(speed), position, "{speed}");
            assert_eq!(speed_from_position(position), speed, "{position}");
        }
    }

    #[test]
    fn page_size_round_trips_through_saved_state() {
        assert_eq!(PageSize::from_saved(None), PageSize::Auto);
        assert_eq!(PageSize::Auto.saved(), None);
        assert_eq!(PageSize::from_saved(Some(12)), PageSize::Fixed(12));
        assert_eq!(PageSize::Fixed(12).saved(), Some(12));
        assert_eq!(PageSize::from_saved(Some(7)), PageSize::Auto);
        assert_eq!(PageSize::Fixed(12).label(), "12");
        assert_eq!(PageSize::from_label("auto"), Some(PageSize::Auto));
        assert_eq!(PageSize::from_label("18"), Some(PageSize::Fixed(18)));
        assert_eq!(PageSize::from_label("7"), None);
        // Infinite persists as the Some(0) sentinel and labels back.
        assert_eq!(PageSize::from_saved(Some(0)), PageSize::Infinite);
        assert_eq!(PageSize::Infinite.saved(), Some(0));
        assert_eq!(PageSize::Infinite.label(), "Infinite");
        assert_eq!(PageSize::from_label("infinite"), Some(PageSize::Infinite));
        assert_eq!(PageSize::from_label("Infinite"), Some(PageSize::Infinite));
        let labels = page_size_labels();
        assert_eq!(labels.first().map(String::as_str), Some("Auto"));
        assert_eq!(labels.last().map(String::as_str), Some("Infinite"));
    }

    #[test]
    fn duplicate_files_get_distinct_pad_ids() {
        let path = PathBuf::from("clip.mp3");
        let mut used = Vec::new();
        let first = fresh_sound_id(&path, |id| used.contains(&id));
        used.push(first);
        let second = fresh_sound_id(&path, |id| used.contains(&id));
        assert_ne!(first, second);
        let third = fresh_sound_id(&path, |id| used.contains(&id) || id == second);
        assert_ne!(third, first);
        assert_ne!(third, second);
    }

    #[test]
    fn duplicate_files_round_trip_through_saved_state() {
        let state = PersistedState {
            version: 2,
            sounds: vec![
                PersistedSound {
                    path: "C:\\music\\clip.mp3".into(),
                    id: Some(111),
                    ..Default::default()
                },
                PersistedSound {
                    path: "C:\\music\\clip.mp3".into(),
                    id: Some(222),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let json = serde_json::to_string(&state).expect("serialize");
        let back: PersistedState = serde_json::from_str(&json).expect("parse");
        assert_eq!(back.sounds.len(), 2);
        assert_eq!(back.sounds[0].id, Some(111));
        assert_eq!(back.sounds[1].id, Some(222));
    }

    #[test]
    fn the_decode_cache_key_tracks_file_changes() {
        let path = std::env::temp_dir().join(format!(
            "simple-soundboard-cache-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::write(&path, b"a").expect("write");
        let before = decode_cache_key(&path, None);
        std::fs::write(&path, b"abcd").expect("rewrite");
        let after = decode_cache_key(&path, None);
        let _ = std::fs::remove_file(&path);
        assert_ne!(before, after);
    }

    #[test]
    fn long_clips_open_the_trim_editor_zoomed_on_the_valid_portion() {
        // Short clips always fit whole.
        assert_eq!(initial_trim_view(30.0, 0.0, 100.0), (0.0, 100.0));
        // A long untouched clip opens on its first minute.
        let (start, end) = initial_trim_view(600.0, 0.0, 100.0);
        assert_eq!(start, 0.0);
        assert!((end - 10.0).abs() < 0.001);
        // A long clip with a valid portion opens zoomed onto it (with padding).
        let (start, end) = initial_trim_view(600.0, 40.0, 60.0);
        assert!(start < 40.0 && end > 60.0, "{start}..{end}");
    }

    #[test]
    fn trim_view_mapping_round_trips_absolute_positions() {
        for pct in [20.0, 25.0, 50.0, 59.5, 60.0] {
            let fraction = trim_pct_to_fraction(pct, 20.0, 60.0);
            let back = trim_fraction_to_pct(fraction, 20.0, 60.0);
            assert!((back - pct).abs() < 0.001, "{pct} -> {fraction} -> {back}");
        }
        assert_eq!(trim_pct_to_fraction(20.0, 20.0, 60.0), 0.0);
        assert_eq!(trim_pct_to_fraction(60.0, 20.0, 60.0), 1.0);
    }

    #[test]
    fn middle_drag_pans_the_trim_view_and_stays_inside_the_clip() {
        // Dragging right reveals earlier audio.
        assert_eq!(trim_view_start_after_pan(40.0, 20.0, 10.0), 30.0);
        assert_eq!(trim_view_start_after_pan(40.0, 20.0, -10.0), 50.0);
        // Clamped inside the clip.
        assert_eq!(trim_view_start_after_pan(10.0, 20.0, 50.0), 0.0);
        assert_eq!(trim_view_start_after_pan(70.0, 20.0, -50.0), 80.0);
    }

    #[test]
    fn zooming_out_from_a_sliver_away_snaps_to_the_whole_clip() {
        assert_eq!(snapped_zoom_span(99.9, 1.5), 100.0);
        assert_eq!(snapped_zoom_span(50.0, 1.5), 75.0);
        assert_eq!(snapped_zoom_span(50.0, 0.5), 25.0);
    }

    #[test]
    fn pad_playback_speed_round_trips_through_saved_state() {
        let mut sound = Sound::new(PathBuf::from("clip.mp3"), 1.0);
        sound.playback_speed = 1.5;
        let persisted = PersistedSound {
            path: "clip.mp3".into(),
            id: Some(sound.id),
            playback_speed: sound.playback_speed,
            ..Default::default()
        };
        let json = serde_json::to_string(&persisted).expect("serialize");
        let back: PersistedSound = serde_json::from_str(&json).expect("parse");
        assert_eq!(back.playback_speed, 1.5);
    }

    #[test]
    fn pad_eq_round_trips_through_saved_state() {
        let mut sound = Sound::new(PathBuf::from("clip.mp3"), 1.0);
        sound.eq[2] = crate::model::EqBand::new(1_000.0, 3.0, 2.0);
        let persisted = PersistedSound {
            path: "clip.mp3".into(),
            id: Some(sound.id),
            eq: Some(sound.eq),
            ..Default::default()
        };
        let json = serde_json::to_string(&persisted).expect("serialize");
        let back: PersistedSound = serde_json::from_str(&json).expect("parse");
        assert_eq!(back.eq, Some(sound.eq));
    }

    #[test]
    fn state_path_is_outside_the_project_when_appdata_exists() {
        // Shared scratch root with the Runtime tests (see test_appdata in
        // view.rs): every test that touches APPDATA sets this same value,
        // so parallel tests cannot observe a different one.
        let root = std::env::temp_dir().join("simple-soundboard-appdata-test");
        // SAFETY: only ever sets the shared scratch root.
        unsafe {
            std::env::set_var("APPDATA", &root);
        }
        let path = state_path();
        let path = path.expect("state path");
        assert!(path.starts_with(&root), "{}", path.display());
        assert!(path.ends_with("state.json"), "{}", path.display());
        let profile = if cfg!(debug_assertions) {
            "SimpleSoundboard-Dev"
        } else {
            "SimpleSoundboard"
        };
        assert!(
            path.to_string_lossy().contains(profile),
            "{}",
            path.display()
        );
    }

    #[test]
    fn playback_watchdog_expires_only_at_the_end() {
        assert!(!playback_watchdog_expired(1.0, 2.0));
        assert!(!playback_watchdog_expired(0.0, 0.0));
        assert!(playback_watchdog_expired(1.99, 2.0));
        assert!(playback_watchdog_expired(2.0, 2.0));
    }

    #[test]
    fn monitor_preferences_exclude_the_main_and_virtual_devices() {
        let devices = vec![
            DeviceChoice {
                name: "Speakers".into(),
                is_default: true,
                is_virtual: false,
            },
            DeviceChoice {
                name: "CABLE Input".into(),
                is_default: false,
                is_virtual: true,
            },
            DeviceChoice {
                name: "Headphones".into(),
                is_default: false,
                is_virtual: false,
            },
        ];
        let monitors = build_monitor_devices(&devices, Some("Speakers"));
        assert_eq!(monitors.len(), 1);
        assert_eq!(monitors[0].name, "Headphones");
        let monitors = build_monitor_devices(&devices, Some("CABLE Input"));
        assert_eq!(monitors.len(), 2);
        assert_eq!(monitors[0].name, "Speakers", "default first");
    }

    #[test]
    fn wav_paths_are_supported() {
        assert!(is_supported_audio(&PathBuf::from("a.wav")));
        assert!(is_supported_audio(&PathBuf::from("a.WAV")));
        assert!(is_supported_audio(&PathBuf::from("a.mp3")));
        assert!(is_supported_audio(&PathBuf::from("a.ogg")));
        assert!(is_supported_audio(&PathBuf::from("a.flac")));
        assert!(!is_supported_audio(&PathBuf::from("a.txt")));
        assert!(!is_supported_audio(&PathBuf::from("noext")));
    }

    #[test]
    fn normalize_path_strips_the_extended_length_prefix() {
        let plain = normalize_path(&std::env::temp_dir());
        assert!(!plain.to_string_lossy().starts_with(r"\\?\"));
    }

    #[test]
    fn retained_pcm_counts_shared_allocations_once() {
        let first = fake_sound(1, 200);
        let mut twin = Sound::with_id(2, PathBuf::from("1.wav"), 1.0);
        twin.set_source(first.source.clone().expect("shared source"));
        let separate = fake_sound(3, 200);
        // first+twin share one 800-byte allocation; separate has its own.
        assert_eq!(
            retained_pcm_bytes(&[first.clone(), twin, separate]),
            200 * 4 * 2
        );

        // A trimmed pad keeps only the region it plays: 50 samples
        // (0.5s..1.0s at 50 Hz) instead of the 200-sample file behind it.
        let mut trimmed = fake_sound(4, 200);
        assert!(trimmed.apply_trim(0.5, 1.0));
        assert_eq!(retained_pcm_bytes(&[trimmed]), 50 * 4);
    }

    #[test]
    fn eviction_picks_the_least_recently_touched_unprotected_pad() {
        let mut a = fake_sound(1, 200);
        a.pcm_touch = 10;
        let mut b = fake_sound(2, 200);
        b.pcm_touch = 5;
        let mut c = fake_sound(3, 200);
        c.pcm_touch = 7;
        let sounds = vec![a, b, c];

        assert_eq!(eviction_candidate(&sounds, &HashSet::new()), Some(2));
        let protected: HashSet<u64> = [2].into_iter().collect();
        assert_eq!(eviction_candidate(&sounds, &protected), Some(3));
        let all: HashSet<u64> = [1, 2, 3].into_iter().collect();
        assert_eq!(eviction_candidate(&sounds, &all), None);
    }

    #[test]
    fn pcm_budget_unloads_idle_pads_but_keeps_the_selected_one() {
        let mut app = SoundboardApp::for_test();
        let mut idle = fake_sound(1, 1_000);
        idle.pcm_touch = 1;
        let mut selected = fake_sound(2, 1_000);
        selected.pcm_touch = 2;
        app.sounds = vec![idle, selected];
        app.selected_id = Some(2);

        // Room for exactly one of the two allocations.
        app.enforce_pcm_budget_within(1_000 * 4);

        assert!(!app.sounds[0].pcm_loaded());
        assert!(app.sounds[1].pcm_loaded());
        // The unloaded pad still reports its durations from metadata.
        assert_eq!(app.sounds[0].duration(), 10.0);
        assert_eq!(app.sounds[0].full_duration(), 10.0);
    }

    #[test]
    fn unloaded_pad_reloads_and_consumes_its_deferred_play() {
        let mut app = SoundboardApp::for_test();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sine.mp3");
        let mut sound = Sound::with_id(9, path.clone(), 1.0);
        sound.set_source(Arc::new(crate::audio::DecodedSound {
            samples: Arc::from(vec![0.5f32; 200].into_boxed_slice()),
            sample_rate: 50,
            duration: 2.0,
            full_duration: 2.0,
            waveform: Arc::from(vec![0.25f32; 48].into_boxed_slice()),
        }));
        sound.unload_pcm();
        app.sounds = vec![sound];

        app.ensure_pcm(9, Some(0.0), false);
        assert!(app.pending_plays.contains_key(&9));
        assert!(matches!(app.sounds[0].status, SoundStatus::Loading));

        // Simulate the reload landing (the real decode thread is also
        // running on the fixture; its completion is never polled here).
        app.finish_load(
            decode_cache_key(&path, None),
            Ok(Arc::new(crate::audio::DecodedSound {
                samples: Arc::from(vec![0.5f32; 200].into_boxed_slice()),
                sample_rate: 50,
                duration: 2.0,
                full_duration: 2.0,
                waveform: Arc::from(vec![0.25f32; 48].into_boxed_slice()),
            })),
        );

        assert!(app.sounds[0].pcm_loaded());
        assert!(!app.pending_plays.contains_key(&9));
    }

    /// A two-second file at 50 Hz standing in for a long recording.
    fn fake_recording(id: u64, trim_start: f32, trim_end: f32) -> Sound {
        let mut sound = Sound::with_id(id, PathBuf::from(format!("{id}.wav")), 1.0);
        sound.trim_start = trim_start;
        sound.trim_end = trim_end;
        sound.full_duration_secs = 2.0;
        sound
    }

    fn fake_pcm(
        samples: usize,
        duration: f32,
        full_duration: f32,
    ) -> Arc<crate::audio::DecodedSound> {
        Arc::new(crate::audio::DecodedSound {
            samples: Arc::from(vec![0.5f32; samples].into_boxed_slice()),
            sample_rate: 50,
            duration,
            full_duration,
            waveform: Arc::from(vec![0.25f32; 48].into_boxed_slice()),
        })
    }

    #[test]
    fn a_trimmed_pad_only_asks_the_decoder_for_the_region_it_plays() {
        let mut app = SoundboardApp::for_test();
        app.sounds = vec![fake_recording(1, 0.5, 1.0), fake_recording(2, 0.0, 2.0)];

        assert_eq!(app.decode_window(1, false), Some((0.5, 1.0)));
        assert_eq!(
            app.decode_window(2, false),
            None,
            "a pad that plays its whole file decodes all of it"
        );
        assert_eq!(
            app.decode_window(1, true),
            None,
            "the trim editor needs the whole file"
        );
    }

    #[test]
    fn a_windowed_decode_holds_only_the_clip_and_the_trim_editor_reloads_the_file() {
        let mut app = SoundboardApp::for_test();
        app.sounds = vec![fake_recording(1, 0.5, 1.0)];
        let path = app.sounds[0].path.clone();

        // A trim of 0.5s..1.0s of a 2s file: 25 frames at 50 Hz.
        let clip = fake_pcm(50, 0.5, 2.0);
        let key = decode_cache_key(&path, Some((0.5, 1.0)));
        app.decode_inflight.insert(
            key.clone(),
            vec![DecodeWaiter {
                sound_id: 1,
                trim_after_load: false,
            }],
        );
        app.finish_load(key, Ok(clip));

        assert!(app.sounds[0].pcm_loaded());
        assert!(
            !app.sounds[0].full_pcm_loaded(),
            "nothing of the file behind the trim is retained"
        );
        assert_eq!(retained_pcm_bytes(&app.sounds), 50 * 4);
        assert_eq!(app.sounds[0].duration(), 0.5);
        assert_eq!(
            app.sounds[0].full_duration(),
            2.0,
            "the pad still knows how long the file is"
        );

        // Opening the trim editor loads the whole file, and closing it drops
        // the file again while the pad keeps playing its clip.
        app.sounds[0].set_source(fake_pcm(200, 2.0, 2.0));
        assert!(app.sounds[0].full_pcm_loaded());
        app.trim_target = Some(1);
        app.cancel_trim();
        assert!(app.sounds[0].pcm_loaded());
        assert!(
            !app.sounds[0].full_pcm_loaded(),
            "closing the editor releases the whole file"
        );
    }
}
