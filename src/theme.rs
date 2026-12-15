//! The product palette and type system, expressed for Rune.
//!
//! Raw colours live here and nowhere else. Every call site reads a named role
//! from [`palette()`]; rune-kit components resolve the same values through the
//! [`Kit`] built by [`kit()`], which seeds its derived tokens from the palette
//! and then pins the semantic roles to the exact studio-console colours.

use std::sync::OnceLock;

use rune::Color;
use rune_kit::{Kit, PaletteFocus, PaletteSeed, Radius};

/// The product palette for the studio-console surface.
pub struct Palette {
    pub paper: Color,
    pub paper_hi: Color,
    pub paper_mid: Color,
    pub paper_lo: Color,
    pub line: Color,
    pub line_strong: Color,

    pub ink: Color,
    pub ink_muted: Color,

    pub console: Color,
    pub console_hi: Color,
    pub console_line: Color,
    pub cream: Color,
    pub cream_muted: Color,

    pub blue: Color,
    pub blue_hover: Color,
    pub blue_soft: Color,

    pub signal: Color,
    pub signal_soft: Color,
    pub amber: Color,
    pub green: Color,

    pub tile: Color,
    pub tile_hover: Color,
    pub tile_active: Color,
    pub meter_face: Color,
}

/// Rune colors carry linear-light components, so an sRGB byte goes through
/// the sRGB transfer curve on the way in.
fn h(hex: u32) -> Color {
    fn linear(byte: u32) -> f32 {
        let c = byte as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    Color {
        r: linear((hex >> 16) & 0xff),
        g: linear((hex >> 8) & 0xff),
        b: linear(hex & 0xff),
        a: 1.0,
    }
}

pub fn palette() -> &'static Palette {
    static PALETTE: OnceLock<Palette> = OnceLock::new();
    PALETTE.get_or_init(|| Palette {
        // Three dark tiers: recessed hardware chrome, the page canvas it
        // frames, and the pads that sit on top of that canvas.
        paper: h(0x15170F),
        paper_hi: h(0x1E2118),
        paper_mid: h(0x272C20),
        paper_lo: h(0x343B2B),
        line: h(0x2B2F23),
        line_strong: h(0x3E4335),

        ink: h(0xF3EBDD),
        ink_muted: h(0xB9B39F),

        console: h(0x0E100A),
        console_hi: h(0x1C1F15),
        console_line: h(0x2C3024),
        cream: h(0xF3EBDD),
        cream_muted: h(0xC0B9A6),

        blue: h(0x4C6CF2),
        blue_hover: h(0x6A86FF),
        blue_soft: h(0x232C5C),

        signal: h(0xDE5638),
        signal_soft: h(0x3A1D17),
        amber: h(0xE0A63A),
        green: h(0x7E9F84),

        tile: h(0x22261B),
        tile_hover: h(0x303627),
        tile_active: h(0x3A4130),
        meter_face: h(0x0A0B07),
    })
}

/// Sans and mono family names for `AppSpec::families`, with an Inter fallback
/// (bundled with Rune) for systems missing the preferred faces.
pub const FAMILIES: (&str, &str) = ("Segoe UI, Inter", "Cascadia Mono, ui-monospace");

/// Text styles for hand-drawn labels, mirroring the old GPUI type ramp.
pub mod type_ {
    use rune::TextStyle;

    /// Panel headings and the selected pad title.
    pub const TITLE: TextStyle = TextStyle::new(15.0, 600.0);
    /// Body copy and button labels.
    pub const BODY: TextStyle = TextStyle::new(14.0, 400.0);
    pub const BODY_MEDIUM: TextStyle = TextStyle::new(14.0, 500.0);
    pub const BODY_SEMIBOLD: TextStyle = TextStyle::new(14.0, 600.0);
    /// Captions, hints and secondary labels.
    pub const LABEL: TextStyle = TextStyle::new(12.0, 400.0);
    /// Times, percentages and key chips.
    pub const MONO_SMALL: TextStyle = TextStyle::new(11.0, 400.0).mono();
}

/// Build the rune-kit token set for the app's dark console palette.
///
/// `Kit::from_palette_focus` derives a coherent warm-tinted dark kit from the
/// paper/ink/blue seed; the overrides then pin the roles the app paints by
/// hand (surfaces, borders, text, accent, status) to the exact palette.
pub fn kit() -> Kit {
    let p = palette();
    let mut k = Kit::from_palette_focus(
        PaletteSeed {
            bg: p.paper,
            fg: p.ink,
            accent: p.blue,
        },
        PaletteFocus::Accent,
    );
    let c = &mut k.c;
    c.page = p.paper;
    c.bg_base = p.paper;
    c.bg_deep = p.console;
    c.layer_01 = p.paper_hi;
    c.layer_02 = p.paper_mid;
    c.layer_03 = p.paper_lo;
    c.layer_04 = p.line_strong;
    c.bg_accent = p.blue;
    c.bg_inverse = p.cream;
    // Primary (Submit/Contrast) buttons wear the console blue, not the
    // kit's cream-on-dark inversion.
    c.bg_contrast = p.blue;
    c.bg_icon_button_contrast = p.blue;
    c.bg_button_neutral = p.paper_hi;
    c.text_base = p.ink;
    c.text_muted = p.ink_muted;
    c.text_faint = p.ink_muted.alpha(0.78);
    c.text_inverse = p.console;
    c.text_contrast = p.cream;
    c.text_accent = p.blue_hover;
    c.icon_base = p.cream;
    c.icon_muted = p.cream_muted;
    c.icon_faint = p.cream_muted.alpha(0.8);
    c.icon_inverse = p.console;
    c.icon_contrast = p.cream;
    c.icon_accent = p.blue_hover;
    c.border_muted = p.line;
    c.border_base = p.line;
    c.border_strong = p.line_strong;
    c.border_focus = p.blue;
    c.knob = p.cream;
    c.knob_on = p.cream;

    c.surface_base = p.paper_hi;
    c.surface_weak = p.paper_mid;
    c.surface_hover = p.paper_mid;
    c.surface_raised = p.paper_mid;
    c.surface_raised_base = p.paper_hi;
    c.surface_raised_hover = p.paper_lo;
    c.surface_float = p.paper_mid;
    c.surface_disabled = p.paper_lo;
    c.border_weak = p.line;
    c.border_hover = p.line_strong;
    c.border_active = p.blue;
    c.border_disabled = p.line;
    c.text_strong = p.ink;
    c.text_weak = p.ink_muted;
    c.text_invert_strong = p.console;
    c.icon_weaker = p.cream_muted;
    c.std_border = p.line_strong;
    c.std_icon = p.cream;
    c.std_icon_invert = p.console;
    c.std_icon_strong = p.ink;
    c.std_text = p.ink;

    c.danger.bg = p.signal_soft;
    c.danger.fg = p.cream;
    c.danger.border = p.signal;
    c.danger.icon = p.signal;
    c.warning.bg = p.paper_lo;
    c.warning.fg = p.amber;
    c.warning.border = p.amber;
    c.warning.icon = p.amber;
    c.success.bg = p.paper_lo;
    c.success.fg = p.green;
    c.success.border = p.green;
    c.success.icon = p.green;
    c.info.bg = p.blue_soft;
    c.info.fg = p.cream;
    c.info.border = p.blue;
    c.info.icon = p.blue_hover;

    k.radius = Radius {
        xs: 4.0,
        sm: 6.0,
        md: 8.0,
        lg: 12.0,
        xl: 16.0,
    };
    k
}

/// Icons the OpenCode catalog does not carry (transport controls, grips and
/// editor tools), drawn in the same Lucide-style stroke language on a
/// 24-unit grid. Window caption glyphs are Rune's own (see `Titlebar`).
pub mod icons {
    use rune::Icon;

    pub static PLAY: Icon = Icon {
        name: "play",
        view: 24.0,
        body: r#"<path d="M7 4.8v14.4L19.2 12z" fill="currentColor"/>"#,
    };
    pub static PAUSE: Icon = Icon {
        name: "pause",
        view: 24.0,
        body: r#"<rect x="6" y="4.5" width="4" height="15" rx="1" fill="currentColor"/><rect x="14" y="4.5" width="4" height="15" rx="1" fill="currentColor"/>"#,
    };
    pub static SKIP_BACK: Icon = Icon {
        name: "skip-back",
        view: 24.0,
        body: r#"<path d="M6 5v14" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"/><path d="M19 5.2v13.6L8.8 12z" fill="currentColor"/>"#,
    };
    pub static SKIP_FORWARD: Icon = Icon {
        name: "skip-forward",
        view: 24.0,
        body: r#"<path d="M18 5v14" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"/><path d="M5 5.2v13.6L15.2 12z" fill="currentColor"/>"#,
    };
    pub static VOLUME: Icon = Icon {
        name: "volume-2",
        view: 24.0,
        body: r#"<path d="M11 5 6.8 9H3.2v6h3.6L11 19z" fill="currentColor"/><path d="M14.8 9.4a3.8 3.8 0 0 1 0 5.2M17.2 6.8a7.4 7.4 0 0 1 0 10.4" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round"/>"#,
    };
    pub static VOLUME_X: Icon = Icon {
        name: "volume-x",
        view: 24.0,
        body: r#"<path d="M11 5 6.8 9H3.2v6h3.6L11 19z" fill="currentColor"/><path d="m15.5 9.8 4.6 4.6m0-4.6-4.6 4.6" stroke="currentColor" stroke-width="1.9" fill="none" stroke-linecap="round"/>"#,
    };
    pub static GRIP_VERTICAL: Icon = Icon {
        name: "grip-vertical",
        view: 24.0,
        body: r#"<circle cx="9" cy="5.5" r="1.5" fill="currentColor"/><circle cx="15" cy="5.5" r="1.5" fill="currentColor"/><circle cx="9" cy="12" r="1.5" fill="currentColor"/><circle cx="15" cy="12" r="1.5" fill="currentColor"/><circle cx="9" cy="18.5" r="1.5" fill="currentColor"/><circle cx="15" cy="18.5" r="1.5" fill="currentColor"/>"#,
    };
    pub static REPEAT: Icon = Icon {
        name: "repeat",
        // Two straight cycle arrows instead of Lucide's arc-based repeat: at
        // transport-button sizes (16-20pt) the arcs and arrowheads crowded
        // into ambiguity, while these read as "loop" at a glance.
        view: 24.0,
        body: r#"<path d="M4 8h12.5M13.5 4.8 17 8l-3.5 3.2M20 16H7.5M10.5 12.8 7 16l3.5 3.2" stroke="currentColor" stroke-width="2.1" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };
    pub static LAYOUT_GRID: Icon = Icon {
        name: "layout-grid",
        view: 24.0,
        body: r#"<rect x="3.5" y="3.5" width="7" height="7" rx="1.5" stroke="currentColor" stroke-width="1.8" fill="none"/><rect x="13.5" y="3.5" width="7" height="7" rx="1.5" stroke="currentColor" stroke-width="1.8" fill="none"/><rect x="3.5" y="13.5" width="7" height="7" rx="1.5" stroke="currentColor" stroke-width="1.8" fill="none"/><rect x="13.5" y="13.5" width="7" height="7" rx="1.5" stroke="currentColor" stroke-width="1.8" fill="none"/>"#,
    };
    pub static SCISSORS: Icon = Icon {
        name: "scissors",
        view: 24.0,
        body: r#"<circle cx="6" cy="6" r="2.6" stroke="currentColor" stroke-width="1.8" fill="none"/><circle cx="6" cy="18" r="2.6" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="M8.2 7.8 20 19.5M8.2 16.2 20 4.5" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round"/>"#,
    };
    pub static ZOOM_IN: Icon = Icon {
        name: "zoom-in",
        view: 24.0,
        body: r#"<circle cx="11" cy="11" r="6.5" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="m20.5 20.5-4.8-4.8M11 8.2v5.6M8.2 11h5.6" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round"/>"#,
    };
    pub static ZOOM_OUT: Icon = Icon {
        name: "zoom-out",
        view: 24.0,
        body: r#"<circle cx="11" cy="11" r="6.5" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="m20.5 20.5-4.8-4.8M8.2 11h5.6" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round"/>"#,
    };
    pub static SCAN: Icon = Icon {
        name: "scan",
        view: 24.0,
        body: r#"<path d="M3.5 7.5v-3a1.5 1.5 0 0 1 1.5-1.5h3M16 3h3a1.5 1.5 0 0 1 1.5 1.5v3M20.5 16v3A1.5 1.5 0 0 1 19 20.5h-3M8 20.5H5A1.5 1.5 0 0 1 3.5 19v-3M7.5 12h9" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round"/>"#,
    };
    pub static SCAN_SEARCH: Icon = Icon {
        name: "scan-search",
        view: 24.0,
        body: r#"<path d="M3.5 7.5v-3A1.5 1.5 0 0 1 5 3h3M16 3h3a1.5 1.5 0 0 1 1.5 1.5v3M20.5 16v3a1.5 1.5 0 0 1-1.5 1.5h-3M8 20.5H5a1.5 1.5 0 0 1-1.5-1.5v-3" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round"/><circle cx="11" cy="11" r="3.6" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="m13.8 13.8 3.7 3.7" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"#,
    };
    pub static MAGNET: Icon = Icon {
        name: "magnet",
        view: 24.0,
        body: r#"<path d="m6.5 14.5-3.6-3.6a7.2 7.2 0 0 1 10.2-10.2L21 8.6a7.2 7.2 0 0 1-10.2 10.2l-3.6-3.6M8 11.5l5.5 5.5" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };
    pub static MIC: Icon = Icon {
        name: "mic",
        view: 24.0,
        body: r#"<rect x="9" y="2.8" width="6" height="11" rx="3" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="M5.4 11.2a6.6 6.6 0 0 0 13.2 0M12 17.8V21M8.8 21h6.4" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round"/>"#,
    };
    pub static HEADPHONES: Icon = Icon {
        name: "headphones",
        view: 24.0,
        body: r#"<path d="M4.5 16.5v-3.2a7.5 7.5 0 0 1 15 0v3.2" stroke="currentColor" stroke-width="1.8" fill="none"/><rect x="3" y="14.5" width="4.6" height="6.4" rx="2" fill="currentColor"/><rect x="16.4" y="14.5" width="4.6" height="6.4" rx="2" fill="currentColor"/>"#,
    };
}
