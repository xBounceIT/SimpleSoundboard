use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

/// One key press as the UI layer reports it: enough to build and match a
/// [`KeyShortcut`] without depending on any toolkit's key types.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyStroke {
    /// Logical key name, lower-case: `"1"`, `"f5"`, `"space"`, `"pageup"`.
    pub key: String,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    /// The platform (Windows/Command) key. Shortcuts pressed with it are
    /// rejected, so reserved OS chords stay with the OS.
    pub platform: bool,
}

use crate::audio::DecodedSound;

pub type SoundId = u64;

/// Loudest a pad volume may go. Values above 100% are a boost for quiet
/// clips; the mixer still clamps the final sample to the output range.
pub const MAX_SOUND_VOLUME: f32 = 2.0;

/// Playback rates offered by each pad, slowest first.
pub const PLAYBACK_SPEEDS: [f32; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// Slowest and fastest rate a pad can play at.
pub const MIN_PLAYBACK_SPEED: f32 = PLAYBACK_SPEEDS[0];
pub const MAX_PLAYBACK_SPEED: f32 = PLAYBACK_SPEEDS[PLAYBACK_SPEEDS.len() - 1];

/// Snap a rate to the closest entry in [`PLAYBACK_SPEEDS`].
///
/// Saved JSON is user-editable and the mixer must never see an arbitrary
/// rate: finite values snap to the nearest offered speed, while broken values
/// fall back to normal speed.
pub fn normalize_playback_speed(speed: f32) -> f32 {
    if !speed.is_finite() {
        return 1.0;
    }
    PLAYBACK_SPEEDS
        .into_iter()
        .min_by(|a, b| (a - speed).abs().total_cmp(&(b - speed).abs()))
        .unwrap_or(1.0)
}

/// Number of bell nodes each pad equalizer has.
pub const EQ_BAND_COUNT: usize = 5;

/// Quietest and loudest an EQ node can go, in decibels.
pub const EQ_MIN_GAIN_DB: f32 = -12.0;
pub const EQ_MAX_GAIN_DB: f32 = 12.0;

/// Widest and narrowest bell of an EQ node. Low Q spreads the boost across
/// neighbouring frequencies; high Q focuses it on the node frequency.
pub const EQ_MIN_Q: f32 = 0.5;
pub const EQ_MAX_Q: f32 = 8.0;

/// Ends of the frequency axis, on a log scale in the EQ panel.
pub const EQ_MIN_FREQ: f32 = 40.0;
pub const EQ_MAX_FREQ: f32 = 16_000.0;

/// A gain change below this decibel count reads as a flat band.
pub const EQ_FLAT_DB: f32 = 0.05;

/// One bell node of a pad equalizer: a peaking filter around `freq`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqBand {
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl EqBand {
    /// Build a node, clamping every value into the offered ranges so saved
    /// JSON and drag arithmetic can never hand the mixer an outlier.
    pub fn new(freq: f32, gain_db: f32, q: f32) -> Self {
        Self {
            freq: if freq.is_finite() {
                freq.clamp(EQ_MIN_FREQ, EQ_MAX_FREQ)
            } else {
                1_000.0
            },
            gain_db: if gain_db.is_finite() {
                gain_db.clamp(EQ_MIN_GAIN_DB, EQ_MAX_GAIN_DB)
            } else {
                0.0
            },
            q: if q.is_finite() {
                q.clamp(EQ_MIN_Q, EQ_MAX_Q)
            } else {
                1.0
            },
        }
    }

    pub fn is_active(&self) -> bool {
        self.gain_db.abs() > EQ_FLAT_DB
    }
}

/// The five bells of one pad, low frequency first.
pub type EqBands = [EqBand; EQ_BAND_COUNT];

/// Node frequencies a fresh equalizer opens with.
pub fn default_eq_bands() -> EqBands {
    [
        EqBand::new(80.0, 0.0, 1.0),
        EqBand::new(300.0, 0.0, 1.0),
        EqBand::new(1_000.0, 0.0, 1.0),
        EqBand::new(3_500.0, 0.0, 1.0),
        EqBand::new(12_000.0, 0.0, 1.0),
    ]
}

/// Whether any node of the set is raised or cut.
pub fn eq_is_active(bands: &EqBands) -> bool {
    bands.iter().any(|band| band.is_active())
}

/// Clamp a saved set of nodes into the offered ranges.
///
/// Saved JSON is user-editable: missing or broken entries fall back to the
/// default node, and every surviving value is clamped by [`EqBand::new`].
pub fn normalize_eq_bands(saved: Option<&EqBands>) -> EqBands {
    let Some(saved) = saved else {
        return default_eq_bands();
    };
    let defaults = default_eq_bands();
    let mut bands = defaults;
    for (index, band) in saved.iter().enumerate() {
        if band.freq.is_finite() && band.gain_db.is_finite() && band.q.is_finite() {
            bands[index] = EqBand::new(band.freq, band.gain_db, band.q);
        } else {
            bands[index] = defaults[index];
        }
    }
    bands
}

/// Format an EQ gain without a leading zero: `+3.0 dB`, `-2.5 dB`, `0.0 dB`.
pub fn format_eq_gain(gain_db: f32) -> String {
    format!("{gain_db:+.1} dB")
}

/// Format an EQ frequency in the shortest readable unit: `80 Hz`, `1.5 kHz`.
pub fn format_eq_frequency(freq: f32) -> String {
    if freq >= 10_000.0 {
        let tenths = (freq / 100.0).round() as u32;
        if tenths.is_multiple_of(10) {
            format!("{} kHz", tenths / 10)
        } else {
            format!("{:.1} kHz", tenths as f32 / 10.0)
        }
    } else if freq >= 1_000.0 {
        format!("{:.1} kHz", freq / 1_000.0)
    } else {
        format!("{} Hz", freq.round() as u32)
    }
}

/// Format a playback rate without trailing zeros: `0.25×`, `1×`, `1.5×`.
pub fn format_playback_speed(speed: f32) -> String {
    let speed = normalize_playback_speed(speed);
    let hundredths = (speed * 100.0).round() as u32;
    if hundredths.is_multiple_of(100) {
        format!("{speed:.0}×")
    } else if hundredths.is_multiple_of(50) {
        format!("{speed:.1}×")
    } else {
        format!("{speed:.2}×")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyShortcut {
    #[serde(default)]
    pub control: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    pub key: String,
}

impl KeyShortcut {
    pub fn from_keystroke(keystroke: &KeyStroke) -> Option<Self> {
        let key = keystroke.key.trim().to_ascii_lowercase();
        if key.is_empty() || is_modifier_key(&key) || keystroke.platform {
            return None;
        }

        let shortcut = Self {
            control: keystroke.control,
            alt: keystroke.alt,
            shift: keystroke.shift,
            key,
        };
        let is_function_key = shortcut.key.len() > 1
            && shortcut.key.starts_with('f')
            && shortcut.key[1..]
                .chars()
                .all(|character| character.is_ascii_digit());
        if (!shortcut.control && !shortcut.alt && !is_function_key) || shortcut.is_reserved() {
            return None;
        }

        Some(shortcut)
    }

    pub fn label(&self) -> String {
        let mut label = String::new();
        if self.control {
            label.push_str("Ctrl+");
        }
        if self.alt {
            label.push_str("Alt+");
        }
        if self.shift {
            label.push_str("Shift+");
        }
        label.push_str(&display_key(&self.key));
        label
    }

    fn is_reserved(&self) -> bool {
        let key = self.key.as_str();
        (self.control
            && !self.alt
            && !self.shift
            && matches!(key, "p" | "o" | "l" | "f" | "escape"))
            || (self.alt && key == "f4")
            || (self.control && self.alt && key == "delete")
    }
}

pub(crate) fn is_modifier_key(key: &str) -> bool {
    matches!(
        key,
        "control"
            | "ctrl"
            | "alt"
            | "shift"
            | "platform"
            | "super"
            | "win"
            | "cmd"
            | "fn"
            | "function"
    )
}

fn display_key(key: &str) -> String {
    match key {
        "space" => "Space".into(),
        "tab" => "Tab".into(),
        "enter" => "Enter".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        "insert" => "Insert".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        "up" => "Up".into(),
        "down" => "Down".into(),
        "left" => "Left".into(),
        "right" => "Right".into(),
        "escape" => "Esc".into(),
        key if key.chars().count() == 1 => key.to_uppercase(),
        key => {
            let mut characters = key.chars();
            match characters.next() {
                Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
                None => key.to_string(),
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum SoundStatus {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Sound {
    pub id: SoundId,
    pub path: PathBuf,
    pub title: String,
    pub volume: f32,
    /// Playback rate for this pad only, snapped to the offered speeds.
    pub playback_speed: f32,
    pub status: SoundStatus,
    /// The whole file, decoded. Only retained while the trim editor can still
    /// move the boundaries — a trimmed pad plays from `decoded`, and keeping
    /// minutes of audio nobody hears costs hundreds of MiB per pad.
    pub source: Option<Arc<DecodedSound>>,
    /// The region this pad plays.
    pub decoded: Option<Arc<DecodedSound>>,
    /// Trim boundaries in seconds on the original file.
    pub trim_start: f32,
    pub trim_end: f32,
    /// The five EQ bells applied to this pad while it plays.
    pub eq: EqBands,
    pub shortcut: Option<KeyShortcut>,
    /// Trimmed-clip duration, kept after the PCM is unloaded so the tile
    /// still shows the right length without retaining the audio.
    pub trimmed_duration: f32,
    /// Full-file duration, kept alongside `trimmed_duration` for the trim
    /// editor's reload path and the transport subtitle.
    pub full_duration_secs: f32,
    /// Peak waveform of the trimmed clip (48 buckets, a few hundred bytes),
    /// retained when the PCM itself is unloaded under memory pressure.
    pub display_waveform: Arc<[f32]>,
    /// App-level tick of the last play/select/trim touch, for LRU eviction
    /// of unloaded pads. Zero means never touched since load.
    pub pcm_touch: u64,
}

impl Sound {
    #[cfg(test)]
    pub fn new(path: PathBuf, volume: f32) -> Self {
        Self::with_id(sound_id(&path), path, volume)
    }

    /// Build a pad with an explicit identity.
    ///
    /// The bank keys every pad by `id`, so two pads can share the same file
    /// and still be trimmed and played independently.
    pub fn with_id(id: SoundId, path: PathBuf, volume: f32) -> Self {
        let title = title_from_path(&path);
        Self {
            id,
            path,
            title,
            volume: volume.clamp(0.0, MAX_SOUND_VOLUME),
            playback_speed: 1.0,
            status: SoundStatus::Loading,
            source: None,
            decoded: None,
            trim_start: 0.0,
            trim_end: 0.0,
            eq: default_eq_bands(),
            shortcut: None,
            trimmed_duration: 0.0,
            full_duration_secs: 0.0,
            display_waveform: Arc::from(Vec::new().into_boxed_slice()),
            pcm_touch: 0,
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.status, SoundStatus::Ready)
    }

    /// Whether any of this pad's EQ bells is raised or cut.
    pub fn eq_is_active(&self) -> bool {
        eq_is_active(&self.eq)
    }

    pub fn duration(&self) -> f32 {
        self.decoded
            .as_ref()
            .map(|s| s.duration)
            .unwrap_or(self.trimmed_duration)
    }

    pub fn waveform(&self) -> &[f32] {
        match self.decoded.as_ref() {
            Some(decoded) => decoded.waveform.as_ref(),
            None => self.display_waveform.as_ref(),
        }
    }

    pub fn full_duration(&self) -> f32 {
        self.source
            .as_ref()
            .map(|s| s.duration)
            .unwrap_or(self.full_duration_secs)
    }

    /// The region of the file this pad plays, in seconds, when one was cut.
    /// `None` plays the whole file, which is also what a pad that was never
    /// trimmed asks the decoder for.
    pub fn trim_window(&self) -> Option<(f32, f32)> {
        let start = self.trim_start.max(0.0);
        let end = self.trim_end;
        if end - start <= 0.05 {
            return None;
        }
        // A range that spans the file is not a trim: keeping all of it is what
        // a full decode would do anyway.
        let spans_file =
            self.full_duration_secs > 0.0 && start <= 0.05 && end >= self.full_duration_secs - 0.05;
        if spans_file {
            return None;
        }
        Some((start, end))
    }

    /// Whether the whole file's PCM is retained. Only the trim editor needs
    /// it: playback runs from `decoded`, and a pad whose `source` was released
    /// reloads the file before its boundaries can be moved again.
    pub fn full_pcm_loaded(&self) -> bool {
        self.source.is_some()
    }

    /// Whether this pad can play right now.
    pub fn pcm_loaded(&self) -> bool {
        self.decoded.is_some()
    }

    /// Drop the retained PCM (the bulk of a pad's memory) while keeping the
    /// metadata the UI renders from. Only meaningful for a ready pad; the
    /// caller reloads via the decode path when the pad is used again.
    pub fn unload_pcm(&mut self) {
        if matches!(self.status, SoundStatus::Ready) {
            self.source = None;
            self.decoded = None;
        }
    }

    /// Drop the whole-file PCM, keeping the clip the pad plays.
    ///
    /// The full copy exists only so the trim handles can be moved without
    /// reading the file again; once the editor is closed it is dead weight, and
    /// the trim editor reloads it on demand. A pad that plays its whole file
    /// keeps the one copy it shares with `decoded`.
    pub fn release_full_pcm(&mut self) {
        let (Some(source), Some(decoded)) = (self.source.as_ref(), self.decoded.as_ref()) else {
            return;
        };
        if !Arc::ptr_eq(source, decoded) {
            self.source = None;
        }
    }

    /// Cut a region out of the original decoded audio and make it the
    /// playable version of this sound.
    ///
    /// The whole-file PCM is released afterwards: the trim editor is done with
    /// it, and it reloads the file if the boundaries are moved again.
    pub fn apply_trim(&mut self, start_seconds: f32, end_seconds: f32) -> bool {
        let Some(source) = self.source.as_ref() else {
            return false;
        };
        let duration = source.duration;
        let start = start_seconds.clamp(0.0, duration);
        let end = end_seconds.clamp(0.0, duration);
        if end - start < 0.05 {
            return false;
        }
        self.trim_start = start;
        self.trim_end = end;
        let decoded = Arc::new(source.trimmed(start, end));
        self.trimmed_duration = decoded.duration;
        self.display_waveform = decoded.waveform.clone();
        self.decoded = Some(decoded);
        self.release_full_pcm();
        true
    }

    pub fn format_label(&self) -> String {
        self.path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_uppercase())
            .unwrap_or_else(|| "AUDIO".to_string())
    }

    pub fn location_label(&self) -> String {
        self.path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("Local folder")
            .to_string()
    }

    /// Attach the whole file, decoded: the trim editor works on it, and the
    /// clip this pad plays is cut out of it here.
    pub fn set_source(&mut self, source: Arc<DecodedSound>) {
        self.source = Some(source.clone());
        self.status = SoundStatus::Ready;
        let duration = source.duration;
        let start = self.trim_start.clamp(0.0, duration);
        let mut end = self.trim_end.clamp(0.0, duration);
        if end - start < 0.05 {
            end = duration;
        }
        self.trim_start = start.min(duration);
        self.trim_end = end;
        let decoded = Arc::new(source.trimmed(self.trim_start, self.trim_end));
        self.full_duration_secs = duration;
        self.trimmed_duration = decoded.duration;
        self.display_waveform = decoded.waveform.clone();
        self.decoded = Some(decoded);
    }

    /// Attach the region this pad plays, as the decoder cut it out of the
    /// file. A region narrower than the file holds nothing else; a clip that
    /// is the whole file is reused as its own source so trimming it needs no
    /// second read.
    pub fn set_clip(&mut self, clip: Arc<DecodedSound>) {
        self.status = SoundStatus::Ready;
        self.full_duration_secs = if clip.full_duration > 0.0 {
            clip.full_duration
        } else {
            clip.duration
        };
        self.trimmed_duration = clip.duration;
        self.display_waveform = clip.waveform.clone();
        self.source = (clip.full_duration <= clip.duration + 0.05).then(|| clip.clone());
        self.decoded = Some(clip);
    }

    pub fn set_failed(&mut self, message: impl Into<String>) {
        self.status = SoundStatus::Failed(message.into());
        self.source = None;
        self.decoded = None;
        self.trimmed_duration = 0.0;
        self.full_duration_secs = 0.0;
        self.display_waveform = Arc::from(Vec::new().into_boxed_slice());
    }
}

pub fn sound_id(path: &Path) -> SoundId {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn title_from_path(path: &Path) -> String {
    let raw = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Untitled sound");
    let title = raw
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        "Untitled sound".to_string()
    } else {
        title
    }
}

pub fn is_supported_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp3" | "wav" | "ogg" | "flac"
            )
        })
        .unwrap_or(false)
}

pub fn format_duration(seconds: f32) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "--:--".into();
    }
    let total = seconds.round().max(0.0) as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

pub fn format_elapsed(seconds: f32) -> String {
    let total = seconds.max(0.0) as u64;
    let minutes = total / 60;
    let secs = total % 60;
    format!("{minutes:02}:{secs:02}")
}

pub fn format_time_precise(seconds: f32) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "0:00.0".into();
    }
    let minutes = (seconds / 60.0).floor() as u64;
    let secs = seconds - minutes as f32 * 60.0;
    format!("{minutes}:{secs:04.1}")
}

pub fn format_percent(value: f32) -> String {
    format!(
        "{:>3.0}%",
        (value.clamp(0.0, MAX_SOUND_VOLUME) * 100.0).round()
    )
}

pub fn normalize_peak(value: f32) -> f32 {
    if !value.is_finite() || value <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * value.log10();
    ((db + 48.0) / 48.0).clamp(0.0, 1.0)
}

pub fn peak_to_db(value: f32) -> Option<f32> {
    if !value.is_finite() || value <= 0.0001 {
        None
    } else {
        Some(20.0 * value.log10())
    }
}
#[cfg(test)]
mod tests {
    use super::KeyStroke;
    use super::{
        EQ_BAND_COUNT, EQ_MAX_FREQ, EQ_MAX_GAIN_DB, EQ_MAX_Q, EQ_MIN_FREQ, EQ_MIN_Q, EqBand,
        KeyShortcut, PLAYBACK_SPEEDS, Sound, default_eq_bands, format_eq_frequency, format_eq_gain,
        format_percent, format_playback_speed, normalize_eq_bands, normalize_playback_speed,
    };
    use std::path::PathBuf;
    use std::sync::Arc;

    use crate::audio::DecodedSound;

    fn fake_decoded(samples: usize, sample_rate: u32, duration: f32) -> DecodedSound {
        DecodedSound {
            samples: Arc::from(vec![0.5f32; samples].into_boxed_slice()),
            sample_rate,
            duration,
            full_duration: duration,
            waveform: Arc::from(vec![0.25f32; 48].into_boxed_slice()),
        }
    }

    fn keystroke(key: &str, control: bool, alt: bool, shift: bool) -> KeyStroke {
        KeyStroke {
            control,
            alt,
            shift,
            platform: false,
            key: key.into(),
        }
    }

    #[test]
    fn shortcuts_require_a_modifier_or_a_function_key() {
        assert!(KeyShortcut::from_keystroke(&keystroke("1", true, true, false)).is_some());
        assert!(KeyShortcut::from_keystroke(&keystroke("f5", false, false, false)).is_some());
        assert!(KeyShortcut::from_keystroke(&keystroke("a", false, false, false)).is_none());
        assert!(KeyShortcut::from_keystroke(&keystroke("control", true, false, false)).is_none());
    }

    #[test]
    fn playback_speeds_snap_to_the_offered_rates() {
        for (speed, expected) in [
            (0.1, 0.25),
            (0.25, 0.25),
            (0.37, 0.25),
            (0.4, 0.5),
            (0.6, 0.5),
            (0.65, 0.75),
            (0.9, 1.0),
            (1.12, 1.0),
            (1.13, 1.25),
            (1.49, 1.5),
            (1.9, 2.0),
            (3.0, 2.0),
            (f32::NAN, 1.0),
            (f32::INFINITY, 1.0),
        ] {
            assert_eq!(normalize_playback_speed(speed), expected, "{speed}");
        }
    }

    #[test]
    fn playback_speed_labels_skip_trailing_zeros() {
        assert_eq!(format_playback_speed(0.25), "0.25×");
        assert_eq!(format_playback_speed(0.5), "0.5×");
        assert_eq!(format_playback_speed(0.75), "0.75×");
        assert_eq!(format_playback_speed(1.0), "1×");
        assert_eq!(format_playback_speed(1.25), "1.25×");
        assert_eq!(format_playback_speed(1.5), "1.5×");
        assert_eq!(format_playback_speed(2.0), "2×");
        assert_eq!(PLAYBACK_SPEEDS.len(), 8);
    }

    #[test]
    fn pad_volume_accepts_a_boost_up_to_two_hundred_percent() {
        let sound = Sound::new(PathBuf::from("clip.mp3"), 3.0);
        assert_eq!(sound.volume, 2.0);
        assert_eq!(sound.playback_speed, 1.0);
        assert_eq!(format_percent(2.0), "200%");
        assert_eq!(format_percent(1.0), "100%");
    }

    #[test]
    fn reserved_shortcuts_are_rejected_and_labels_are_readable() {
        assert!(KeyShortcut::from_keystroke(&keystroke("p", true, false, false)).is_none());
        assert!(KeyShortcut::from_keystroke(&keystroke("f4", false, true, false)).is_none());
        let shortcut =
            KeyShortcut::from_keystroke(&keystroke("1", true, true, false)).expect("shortcut");
        assert_eq!(shortcut.label(), "Ctrl+Alt+1");
    }

    #[test]
    fn eq_bands_clamp_out_of_range_values() {
        let band = EqBand::new(1.0, 40.0, 100.0);
        assert_eq!(band.freq, EQ_MIN_FREQ);
        assert_eq!(band.gain_db, EQ_MAX_GAIN_DB);
        assert_eq!(band.q, EQ_MAX_Q);
        assert_eq!(EqBand::new(50_000.0, 0.0, 1.0).freq, EQ_MAX_FREQ);
        assert!(!EqBand::new(1_000.0, 0.0, 1.0).is_active());
        assert!(EqBand::new(1_000.0, 0.1, 1.0).is_active());

        let broken = [EqBand {
            freq: f32::NAN,
            gain_db: f32::NAN,
            q: f32::NAN,
        }; EQ_BAND_COUNT];
        let normalized = normalize_eq_bands(Some(&broken));
        assert_eq!(normalized, default_eq_bands());
        assert_eq!(normalize_eq_bands(None), default_eq_bands());
        assert_eq!(
            normalize_eq_bands(Some(&[EqBand::new(20.0, 30.0, 0.1); EQ_BAND_COUNT])),
            [EqBand::new(EQ_MIN_FREQ, EQ_MAX_GAIN_DB, EQ_MIN_Q); EQ_BAND_COUNT]
        );
    }

    #[test]
    fn eq_labels_are_short_and_signed() {
        assert_eq!(format_eq_gain(3.0), "+3.0 dB");
        assert_eq!(format_eq_gain(-2.5), "-2.5 dB");
        assert_eq!(format_eq_gain(0.0), "+0.0 dB");
        assert_eq!(format_eq_frequency(80.0), "80 Hz");
        assert_eq!(format_eq_frequency(300.0), "300 Hz");
        assert_eq!(format_eq_frequency(1_000.0), "1.0 kHz");
        assert_eq!(format_eq_frequency(3_500.0), "3.5 kHz");
        assert_eq!(format_eq_frequency(12_000.0), "12 kHz");
    }

    #[test]
    fn unloaded_pads_keep_duration_and_waveform_metadata() {
        let mut sound = Sound::with_id(7, PathBuf::from("clip.wav"), 1.0);
        sound.set_source(Arc::new(fake_decoded(200, 50, 2.0)));
        assert!(sound.pcm_loaded());
        assert_eq!(sound.duration(), 2.0);
        assert_eq!(sound.waveform().len(), 48);

        sound.unload_pcm();
        assert!(!sound.pcm_loaded());
        assert!(sound.is_ready(), "an unloaded pad is still a ready pad");
        assert_eq!(sound.duration(), 2.0);
        assert_eq!(sound.full_duration(), 2.0);
        assert_eq!(sound.waveform().len(), 48);
        assert!(sound.waveform().iter().all(|peak| *peak == 0.25));
    }

    #[test]
    fn trim_updates_the_retained_metadata() {
        let mut sound = Sound::with_id(8, PathBuf::from("clip.wav"), 1.0);
        sound.set_source(Arc::new(fake_decoded(200, 50, 2.0)));
        assert!(sound.apply_trim(0.5, 1.5));
        assert_eq!(sound.duration(), 1.0);

        sound.unload_pcm();
        assert_eq!(sound.duration(), 1.0);
        assert_eq!(sound.full_duration(), 2.0);
        assert_eq!(sound.waveform().len(), 48);
    }

    #[test]
    fn a_trim_window_is_the_region_a_pad_plays() {
        let mut sound = Sound::with_id(10, PathBuf::from("clip.wav"), 1.0);
        assert_eq!(sound.trim_window(), None, "an untouched pad plays it all");

        sound.set_source(Arc::new(fake_decoded(200, 50, 2.0)));
        assert_eq!(
            sound.trim_window(),
            None,
            "reading the file widens the padding to the whole clip"
        );

        assert!(sound.apply_trim(0.5, 1.5));
        assert_eq!(sound.trim_window(), Some((0.5, 1.5)));
        assert!(
            !sound.full_pcm_loaded(),
            "applying a trim releases the file behind it"
        );
        assert!(sound.pcm_loaded(), "the pad still plays its clip");

        // A trim that spans the file is not a trim.
        sound.trim_start = 0.0;
        sound.trim_end = 2.0;
        assert_eq!(sound.trim_window(), None);
    }

    #[test]
    fn a_clip_that_is_the_whole_file_needs_no_second_read_to_trim() {
        let mut sound = Sound::with_id(11, PathBuf::from("clip.wav"), 1.0);
        let whole = Arc::new(fake_decoded(200, 50, 2.0));
        sound.set_clip(whole.clone());
        assert!(sound.pcm_loaded());
        assert!(
            sound.full_pcm_loaded(),
            "a clip of the whole file is its own source"
        );
        sound.release_full_pcm();
        assert!(
            sound.full_pcm_loaded(),
            "the one copy is the audio the pad plays; it stays"
        );
        assert!(sound.pcm_loaded());

        let region = Arc::new(DecodedSound {
            samples: Arc::from(vec![0.5f32; 100].into_boxed_slice()),
            sample_rate: 50,
            duration: 1.0,
            full_duration: 2.0,
            waveform: Arc::from(vec![0.25f32; 48].into_boxed_slice()),
        });
        sound.set_clip(region);
        assert!(sound.pcm_loaded());
        assert!(
            !sound.full_pcm_loaded(),
            "a cut-down clip holds nothing of the file behind it"
        );
        assert_eq!(sound.duration(), 1.0);
    }
}
