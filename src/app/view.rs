//! The Rune view tree: title bar with hamburger navigation, pad bank, trim
//! editor, routing console, transport, settings page and overlays. All state lives in
//! [`SoundboardApp`]; this module only decides where things go and wires
//! handlers back into it.

use rune::{
    Color, Cursor, Cx, Drag, El, LineCap, Phase, PointerButton, PointerPress, ScrollSpec, Shape,
    TextStyle, Tx, canvas_with, col, el, icon, row, text,
};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Callout, Card, ControlSize, Dialog, Divider,
    IconButton, IconButtonVariant, Kit, Menu, MenuItem, Placement, Popover, Progress, ScrollBar,
    ScrollBarStyle, SegmentedControl, Select, Slider, Spinner, Switch, TextInput, Toast,
    context_menu,
};
use rune_theme_opencode::icons as ic;

use super::{
    LibraryMetrics, MIN_TRIM_VIEW_SPAN_PCT, PadMenu, PageSize, REM, SoundboardApp, TrimDrag,
    device_labels, fps_from_label, fps_limit_labels, fps_monitor_label, monitor_device_labels,
    monitor_refresh_hz, page_size_labels, waveform_bar_filled, waveform_ratio, waveform_seek_ratio,
};
use crate::model::{
    EQ_MAX_GAIN_DB, EQ_MIN_GAIN_DB, EqBand, Sound, SoundId, format_duration, format_eq_frequency,
    format_eq_gain, format_percent, format_playback_speed, format_time_precise, normalize_peak,
    peak_to_db,
};
use crate::theme::{self, Palette, type_};

const TITLE_H: f32 = 64.0;
const TRANSPORT_H: f32 = 96.0;
const ROUTING_W: f32 = 20.0 * REM;
/// Width of one side page rail beside the pad grid. The 38pt round page
/// button sits flush against the rail's inner edge (toward the grid), so it
/// reads as part of the pad pane instead of clinging to the window edge.
/// [`PAGE_RAIL_WIDTH_REM`] in `app.rs` mirrors this for the Auto page-size
/// geometry; keep the two in sync.
const PAGE_RAIL_W: f32 = 48.0;
/// Corner radius shared by the floating panes (pads, routing, settings).
const PANE_RADIUS: f32 = 16.0;
const TILE_GAP: f32 = 12.0;
const EQ_GRAPH_HEIGHT: f32 = 132.0;

fn p() -> &'static Palette {
    theme::palette()
}

fn ic_el(glyph: &'static rune::Icon, size: f32, color: Color) -> El {
    icon(glyph, size).color(color)
}

fn field_label(label: &str) -> El {
    text(label.to_string())
        .key("label")
        .font(type_::MONO_SMALL)
        .color(p().ink_muted)
}

fn section_label(label: &str, color: Color) -> El {
    text(label.to_string())
        .key("label")
        .font(TextStyle::new(11.0, 500.0).mono())
        .color(color)
}

/// Small ghost icon button used across the console chrome.
fn ghost_icon_button(
    k: &Kit,
    icon: &'static rune::Icon,
    label: &str,
    enabled: bool,
    on_press: impl Fn(&mut SoundboardApp, &mut Tx) + 'static,
) -> El {
    IconButton::new(icon)
        .label(label.to_string())
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .disabled(!enabled)
        .on_press(on_press)
        .build(k)
}

fn small_button(
    k: &Kit,
    label: &str,
    primary: bool,
    enabled: bool,
    on_press: impl Fn(&mut SoundboardApp, &mut Tx) + 'static,
) -> El {
    Button::new(label.to_string())
        .variant(if primary {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Ghost
        })
        .control_size(ControlSize::Small)
        .disabled(!enabled)
        .on_press(on_press)
        .build(k)
}

pub fn view(s: &SoundboardApp, cx: &mut Cx<SoundboardApp>) -> El {
    let size = cx.window_size();
    s.viewport.set(size);
    // Rune draws the platform caption buttons (minimize/maximize/close) over
    // the titlebar's trailing edge, as the OpenCode app does; the glyphs take
    // the cream ink of the rest of the chrome.
    cx.set_titlebar(rune::Titlebar::new(TITLE_H));
    cx.caption_color(p().cream);

    let k = theme::kit();
    let mut layer: Vec<El> = Vec::new();

    // The panes float on the titlebar-dark canvas: each main pane is a
    // detached, shadowed card inset by its own margins, like the player.
    let content: El = if s.settings_open {
        col()
            .key("settings-pane")
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .min_h(0.0)
            .w_full()
            .h_full()
            .px(16.0)
            .pt(8.0)
            .pb(8.0)
            .child(render_settings(s, &k, &mut layer))
    } else {
        let library = render_library(s, &k, &mut layer);
        if s.sounds.is_empty() {
            col()
                .key("library-pane")
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .min_h(0.0)
                .w_full()
                .h_full()
                .px(16.0)
                .pt(8.0)
                .pb(8.0)
                .child(library)
        } else {
            row()
                .key("body")
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .min_h(0.0)
                .w_full()
                .child(
                    col()
                        .key("library-pane")
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .h_full()
                        .pl(16.0)
                        .pr(8.0)
                        .pt(8.0)
                        .pb(8.0)
                        .child(library),
                )
                .child(render_routing(s, &k, &mut layer))
        }
    };

    // The window canvas is the titlebar's dark console tone; every pane and
    // the player float on top of it as lighter, shadowed cards.
    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(p().console)
        .on_drop_files(|s: &mut SoundboardApp, files, _| {
            s.add_paths(files.to_vec());
        })
        .child(render_title_bar(s, &k, &mut layer))
        .child(
            row()
                .key("middle")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(content),
        )
        .child(render_transport(s, &k));

    if !s.settings_open
        && let Some(el) = render_update_toast(s, &k)
    {
        root = root.child(el);
    }
    render_shortcut_capture(s, &k, &mut layer);
    if let Some(trigger) = render_pad_menu(s, &k, &mut layer) {
        root = root.child(trigger);
    }
    if let Some(el) = render_notification(s, &k) {
        root = root.child(el);
    }
    // The reorder ghost rides the overlay layer: painted after the whole
    // view, it stays above neighboring pads instead of disappearing under
    // the next row when the pointer crosses it.
    if let Some(drag) = s.tile_drag
        && let Some(sound) = s.sounds.iter().find(|sound| sound.id == drag.dragged)
    {
        let x = (drag.window.0 - 110.0).clamp(8.0, (size.0 - 228.0).max(8.0));
        let y = (drag.window.1 - 18.0).clamp(8.0, (size.1 - 44.0).max(8.0));
        layer.push(
            row()
                .key("drag-ghost")
                .w(220.0)
                .gap(8.0)
                .items_center()
                .px(12.0)
                .py(8.0)
                .radius(10.0)
                .fill(p().console_hi)
                .border(1.0, p().blue)
                .shadow(4.0, 8.0, Color::BLACK.alpha(0.35))
                .absolute(x, y)
                .child(ic_el(&theme::icons::GRIP_VERTICAL, 16.0, p().cream_muted))
                .child(
                    text(sound.title.clone())
                        .key("ghost-title")
                        .font(type_::BODY_SEMIBOLD)
                        .color(p().cream)
                        .truncate()
                        .grow(1.0),
                ),
        );
    }

    rune_kit::root(root, layer)
}

fn render_title_bar(s: &SoundboardApp, k: &Kit, layer: &mut Vec<El>) -> El {
    let hamburger = IconButton::new(&ic::MENU)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .side(28.0)
        .expanded(s.nav_menu_open)
        .label("Navigation menu")
        .help("Soundboard / Settings")
        .on_press(|s: &mut SoundboardApp, _: &mut Tx| {
            s.nav_menu_open = !s.nav_menu_open;
        })
        .build(k)
        .key("hamburger");
    let mut settings_item = MenuItem::new("Settings")
        .key("nav-settings")
        .icon(&ic::SETTINGS_GEAR)
        .checked(s.settings_open)
        .on_select(|s: &mut SoundboardApp| {
            s.nav_menu_open = false;
            s.toggle_settings();
        });
    if s.available_update.is_some() {
        settings_item = settings_item.badge("Update");
    }
    let nav_trigger = Menu::new("nav-menu")
        .trigger(hamburger)
        .open(s.nav_menu_open)
        .on_close(|s: &mut SoundboardApp| s.nav_menu_open = false)
        .item(
            MenuItem::new("Soundboard")
                .key("nav-soundboard")
                .icon(&theme::icons::LAYOUT_GRID)
                .checked(!s.settings_open)
                .on_select(|s: &mut SoundboardApp| {
                    s.nav_menu_open = false;
                    s.close_settings();
                }),
        )
        .item(settings_item)
        .build(k, layer);

    row()
        .key("titlebar")
        .h(TITLE_H)
        .w_full()
        .fill(p().console)
        .child(
            el().key("hamburger-wrap")
                .h_full()
                .pl(8.0)
                .center_y()
                .child(nav_trigger),
        )
        .child(
            el().key("titlebar-drag")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .window_drag(),
        )
}

fn render_library(s: &SoundboardApp, k: &Kit, layer: &mut Vec<El>) -> El {
    if s.sounds.is_empty() {
        return render_empty_state(s, k);
    }
    let metrics = LibraryMetrics::for_viewport(
        s.viewport().0,
        s.viewport().1,
        REM,
        !s.page_size.is_infinite(),
    );
    let per_page = s.per_page();
    let filtered = s.filtered_sound_indices();
    let total_pages = filtered.len().div_ceil(per_page.max(1)).max(1);
    let page = s.page.min(total_pages - 1);
    let start = page * per_page;
    let end = ((page + 1) * per_page).min(filtered.len());
    let page_indices: Vec<usize> = filtered[start.min(end)..end].to_vec();

    let mut body = col()
        .key("library")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .radius(PANE_RADIUS)
        .fill(p().paper)
        .shadow(6.0, 10.0, Color::BLACK.alpha(0.4))
        .clip_rounded(PANE_RADIUS);
    if s.trim_target.is_some() {
        body = body.child(render_trim_editor(s, k));
    }
    body = body
        .child(render_library_toolbar(s, k, layer, page, total_pages))
        .child(if filtered.is_empty() {
            render_no_results(s, k)
        } else {
            render_grid(s, k, layer, &metrics, &page_indices, page, total_pages)
        });
    body
}

fn render_library_toolbar(
    s: &SoundboardApp,
    k: &Kit,
    layer: &mut Vec<El>,
    page: usize,
    total_pages: usize,
) -> El {
    let count = s.sounds.len();
    let count_text = match count {
        0 => "No sounds".to_string(),
        1 => "1 sound".to_string(),
        n => format!("{n} sounds"),
    };
    let labels = page_size_labels();
    let current = s.page_size.label();
    let page_size_select = Select::new("page-size", &labels)
        .appearance(rune_kit::SelectAppearance::Field)
        .control_size(ControlSize::Small)
        .width(116.0)
        .label("Sounds per page")
        .current(Some(current.as_str()))
        .open_state(&s.page_size_picker, |s: &mut SoundboardApp| {
            &mut s.page_size_picker
        })
        .on_choose(|s: &mut SoundboardApp, v: &str, _| {
            if let Some(size) = PageSize::from_label(v) {
                s.change_page_size(size);
            }
        })
        .build(k, layer);
    let mut right = row().key("toolbar-right").gap(8.0).items_center();
    if !s.page_size.is_infinite() && total_pages > 1 {
        right = right.child(
            text(format!("PAGE {} OF {}", page + 1, total_pages))
                .key("page-label")
                .font(type_::MONO_SMALL)
                .color(p().ink_muted),
        );
    }
    right = right
        .child(field_label("PER PAGE"))
        .child(page_size_select)
        .child(
            Button::new("Add sounds")
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .icon(&ic::PLUS)
                .help("Add sounds · Ctrl+O")
                .on_press(|s: &mut SoundboardApp, tx: &mut Tx| s.open_file_dialog(tx))
                .build(k)
                .key("add-sounds"),
        );
    row()
        .key("library-toolbar")
        .w_full()
        .items_center()
        .gap(12.0)
        .px(40.0)
        .pt(20.0)
        .pb(8.0)
        .child(
            TextInput::new(&s.search_edit)
                .placeholder("Search by title")
                .label("Search by title")
                .leading_icon(&ic::MAGNIFYING_GLASS)
                .clear_button()
                .width(Some(320.0))
                .on_edit(|s: &mut SoundboardApp| &mut s.search_edit)
                .on_change(|s: &mut SoundboardApp, _: &mut Tx| {
                    s.search_query = s.search_edit.text.clone();
                    s.page = 0;
                })
                .build(k)
                .key("search-input"),
        )
        .child(
            text(count_text)
                .key("sound-count")
                .font(type_::MONO_SMALL)
                .color(p().ink_muted),
        )
        .child(el().key("toolbar-spacer").grow(1.0))
        .child(right)
}

fn render_no_results(s: &SoundboardApp, k: &Kit) -> El {
    let _ = k;
    let query = s.search_query.trim();
    col()
        .key("no-results")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .padding(32.0)
        .center()
        .child(
            col()
                .key("no-results-inner")
                .max_w(384.0)
                .items_center()
                .gap(12.0)
                .child(ic_el(&ic::MAGNIFYING_GLASS, 32.0, p().ink_muted))
                .child(
                    text("No sounds found")
                        .key("no-results-title")
                        .font(TextStyle::new(22.0, 600.0))
                        .color(p().cream),
                )
                .child(
                    text(format!("No titles match “{query}”."))
                        .key("no-results-hint")
                        .font(type_::BODY)
                        .color(p().ink_muted)
                        .wrap(),
                )
                .child(small_button(k, "Clear search", false, true, |s, _| {
                    s.clear_search();
                })),
        )
}

fn render_grid(
    s: &SoundboardApp,
    k: &Kit,
    layer: &mut Vec<El>,
    metrics: &LibraryMetrics,
    page_indices: &[usize],
    page: usize,
    total_pages: usize,
) -> El {
    let tile = metrics.tile_size_for_page(page_indices.len(), page_indices.len().max(1));
    let page_ids: Vec<SoundId> = page_indices
        .iter()
        .filter_map(|index| s.sounds.get(*index))
        .map(|sound| sound.id)
        .collect();
    // The grid padding shrank by exactly what the floating pane margins and
    // the wider page rails add, so the Auto tile geometry is unchanged (see
    // `LibraryMetrics::for_viewport`).
    let mut grid = col()
        .key("grid-inner")
        .w_full()
        .px(24.0)
        .pt(8.0)
        .pb(8.0)
        .gap(TILE_GAP);
    for (row_start, chunk) in page_indices.chunks(metrics.columns.max(1)).enumerate() {
        let mut row_el = row()
            .key(format!("grid-row-{row_start}"))
            .w_full()
            .gap(TILE_GAP)
            .items_start();
        for (offset, index) in chunk.iter().enumerate() {
            let position = row_start * metrics.columns.max(1) + offset;
            if let Some(sound) = s.sounds.get(*index) {
                row_el = row_el.child(render_sound_tile(
                    s,
                    k,
                    layer,
                    sound,
                    *index,
                    position,
                    &page_ids,
                    tile,
                    metrics.columns.max(1),
                ));
            }
        }
        grid = grid.child(row_el);
    }
    // Visible whenever the pads overflow the pane (Infinite mode, a fixed
    // page taller than the window, an open speed panel), hidden when the
    // page fits: `always_visible` still hides the bar when the content fits.
    // (The EQ lives in a popup overlay, so it never makes the grid overflow.)
    let bar_style = ScrollBarStyle::from_kit(k)
        .always_visible()
        .thumb(p().cream_muted.alpha(0.45))
        .thumb_hover(p().cream_muted)
        .thumb_press(p().cream);
    let scroller = col()
        .key("grid-scroll")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .fill(p().paper)
        .scroll(ScrollSpec::default())
        .child(grid)
        .scroll_bar_styled(bar_style);
    if s.page_size.is_infinite() {
        // One scrolling page: no rails, the grid takes the full width.
        return row()
            .key("grid-region")
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .min_w(0.0)
            .w_full()
            .child(scroller);
    }
    row()
        .key("grid-region")
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .min_w(0.0)
        .w_full()
        .child(page_rail(
            k,
            "page-prev",
            &ic::CHEVRON_LEFT,
            "Previous page",
            page > 0,
            true,
            |s, _| s.previous_page(),
        ))
        .child(scroller)
        .child(page_rail(
            k,
            "page-next",
            &ic::CHEVRON_RIGHT,
            "Next page",
            page + 1 < total_pages,
            false,
            |s, _| s.next_page(),
        ))
}

fn page_rail(
    k: &Kit,
    key: &'static str,
    icon: &'static rune::Icon,
    label: &'static str,
    enabled: bool,
    // True for the left rail: the button hugs the rail's inner (right) edge,
    // toward the grid, instead of the window edge.
    inner_edge: bool,
    on_press: impl Fn(&mut SoundboardApp, &mut Tx) + 'static,
) -> El {
    // A round, filled disc behind the chevron: the buttons stay readable at
    // a glance (and, flush with the grid, a few points in from the sides).
    let disc = el()
        .key(format!("{key}-bg"))
        .size(38.0, 38.0)
        .radius(19.0)
        .fill(if enabled {
            p().paper_mid
        } else {
            p().paper_mid.alpha(0.45)
        })
        .shadow(2.0, 4.0, Color::BLACK.alpha(0.35))
        .clip_rounded(19.0)
        .center()
        .child(
            IconButton::new(icon)
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .side(36.0)
                .disabled(!enabled)
                .label(label)
                .help(label)
                .on_press(on_press)
                .build(k)
                .key(key),
        );
    let rail = col()
        .key(format!("{key}-rail"))
        .w(PAGE_RAIL_W)
        .h_full()
        .justify_center();
    if inner_edge {
        rail.items_end().child(disc)
    } else {
        rail.items_start().child(disc)
    }
}

#[derive(Clone, Copy)]
enum WaveformMode {
    Idle,
    Playing { progress: f32 },
    Hover { ratio: f32 },
}

#[allow(clippy::too_many_arguments)]
fn render_sound_tile(
    s: &SoundboardApp,
    k: &Kit,
    layer: &mut Vec<El>,
    sound: &Sound,
    global_index: usize,
    page_position: usize,
    page_ids: &[SoundId],
    tile: super::TileSize,
    columns: usize,
) -> El {
    let id = sound.id;
    let renaming = s.rename_target == Some(id);
    let selected = s.selected_id == Some(id);
    let capturing = s.shortcut_target == Some(id);
    let hovered = s.hovered_sound == Some(id);
    let playing = s.is_sound_playing(id);
    let ready = sound.is_ready();
    let failed = matches!(sound.status, crate::model::SoundStatus::Failed(_));
    let drag_target = s
        .tile_drag
        .as_ref()
        .is_some_and(|drag| drag.target == Some(id) && drag.dragged != id);

    let fill_color = if selected {
        p().tile_active
    } else if hovered {
        p().tile_hover
    } else {
        p().tile
    };
    // Sections carry no resting outline (the fill tiers separate them); the
    // border only appears for state: selected/renaming in blue, shortcut
    // capture in amber.
    let border_color = if selected || renaming {
        p().blue
    } else if capturing {
        p().amber
    } else {
        fill_color
    };

    // Header: index and format on the left, duration on the right. The right
    // padding reserves the drag-handle slot in the corner.
    let hover_ratio = (s.waveform_hover.is_some_and(|hover| hover.sound_id == id))
        .then(|| s.waveform_hover.unwrap().ratio);
    let time_text = if hovered && ready {
        match hover_ratio {
            Some(ratio) => format_time_precise(sound.duration() * ratio),
            None => format_duration(sound.duration()),
        }
    } else if ready {
        format_duration(sound.duration())
    } else if matches!(sound.status, crate::model::SoundStatus::Loading) {
        "···".to_string()
    } else {
        "--:--".to_string()
    };
    let duration_el: El = if matches!(sound.status, crate::model::SoundStatus::Loading) {
        Spinner::new().size(14.0).build(k).key("loading-spinner")
    } else {
        text(time_text)
            .key("duration")
            .font(type_::MONO_SMALL)
            .color(if hover_ratio.is_some() && ready {
                p().cream
            } else {
                p().cream_muted
            })
    };
    let header = row()
        .key("tile-header")
        .w_full()
        .h(28.0)
        .items_center()
        .justify_between()
        .gap(8.0)
        .pr(if renaming { 0.0 } else { 36.0 })
        .on_press(move |s: &mut SoundboardApp| s.activate_sound(id))
        .child(
            row()
                .key("tile-badges")
                .gap(8.0)
                .items_center()
                .child(
                    Badge::new(format!("{:02}", global_index + 1))
                        .variant(if selected {
                            BadgeVariant::Accent
                        } else {
                            BadgeVariant::Neutral
                        })
                        .mono()
                        .build(k)
                        .key("index-badge"),
                )
                .child(
                    text(sound.format_label())
                        .key("format")
                        .font(type_::MONO_SMALL)
                        .color(p().cream_muted),
                ),
        )
        .child(duration_el);

    // Title (or the inline rename field).
    let title_row: El = if renaming {
        TextInput::new(&s.rename_edit)
            .placeholder("Pad name")
            .label("Pad name")
            .width(None)
            .on_edit(|s: &mut SoundboardApp| &mut s.rename_edit)
            .on_submit(|s: &mut SoundboardApp, _: &mut Tx| s.commit_rename())
            .build(k)
            .key(format!("rename-input-{id}"))
            .grow(1.0)
            .shrink()
    } else {
        let mut row_el = row()
            .key("tile-title-row")
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                text(sound.title.clone())
                    .key("tile-title")
                    .font(type_::TITLE)
                    .color(if failed { p().signal } else { p().cream })
                    .truncate()
                    .grow(1.0)
                    .shrink()
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut SoundboardApp| s.activate_sound(id)),
            );
        if let Some(shortcut) = &sound.shortcut {
            row_el = row_el.child(
                Badge::new(shortcut.label())
                    .variant(if capturing {
                        BadgeVariant::Warning
                    } else {
                        BadgeVariant::Neutral
                    })
                    .mono()
                    .build(k)
                    .key("shortcut-badge"),
            );
        }
        row_el
    };

    // Waveform or failure line.
    let middle: El = if failed {
        let message = match &sound.status {
            crate::model::SoundStatus::Failed(message) => message.clone(),
            _ => "Read error".to_string(),
        };
        row()
            .key("tile-error")
            .w_full()
            .h(24.0)
            .items_end()
            .on_press(move |s: &mut SoundboardApp| s.activate_sound(id))
            .child(
                text(message)
                    .key("error-text")
                    .font(type_::MONO_SMALL)
                    .color(p().signal)
                    .truncate(),
            )
    } else {
        let hover_this = hover_ratio.is_some();
        let mode = if let Some(ratio) = hover_ratio {
            WaveformMode::Hover { ratio }
        } else if playing {
            let progress = s
                .transport
                .as_ref()
                .filter(|current| current.sound_id == id && current.duration > 0.0)
                .map(|current| (current.position / current.duration).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            WaveformMode::Playing { progress }
        } else {
            WaveformMode::Idle
        };
        let peaks_source: &[f32] = if sound.waveform().is_empty() {
            &[]
        } else {
            sound.waveform()
        };
        let capacity = waveform_bar_capacity(tile.width);
        let peaks: Vec<f32> = if peaks_source.is_empty() {
            fit_peaks(&placeholder_waveform(), capacity)
        } else {
            fit_peaks(peaks_source, capacity)
        };
        let wave_h = if hover_this { 44.0 } else { 26.0 };
        canvas_with(move |[w, h], _scale| waveform_shape(&peaks, mode, w, h))
            .key(format!("waveform-{id}"))
            .w_full()
            .h(wave_h)
            .cursor(if hover_this {
                Cursor::ResizeEw
            } else {
                Cursor::Pointer
            })
            .on_pointer_move_local(move |s: &mut SoundboardApp, ev, _| {
                if s.rename_target.is_some() || ev.pressing {
                    return;
                }
                let ready = s
                    .sounds
                    .iter()
                    .any(|sound| sound.id == id && sound.is_ready());
                if !ready {
                    return;
                }
                s.preview_waveform_hover(id, waveform_ratio(ev.x, ev.w));
            })
            .on_hover_change(move |s: &mut SoundboardApp, hovered, _| {
                if !hovered {
                    s.clear_waveform_hover();
                }
            })
            .on_drag(move |s: &mut SoundboardApp, d: &mut Drag, _| {
                if d.phase != Phase::Down || s.rename_target.is_some() {
                    return;
                }
                if let Some(ratio) = waveform_seek_ratio(d.x, d.y, d.w, d.h) {
                    s.seek_from_waveform(id, ratio);
                }
            })
    };

    let mut tile_body = col()
        .key("tile-body")
        .w_full()
        .h_full()
        .padding(16.0)
        .gap(8.0)
        .radius(12.0)
        .fill(fill_color)
        .border(1.0, border_color)
        .child(header)
        .child(title_row)
        .child(middle)
        .child(
            el().key("tile-spacer")
                .grow(1.0)
                .w_full()
                .on_press(move |s: &mut SoundboardApp| s.activate_sound(id)),
        );

    if s.speed_panel == Some(id) && !renaming {
        tile_body = tile_body.child(render_speed_panel(s, k, sound));
    }
    // The EQ is a popup anchored to the pad's EQ button (see
    // `render_tile_controls`): it overlays the grid instead of growing it.
    tile_body = tile_body.child(render_tile_controls(s, k, layer, sound, renaming));

    // An open speed panel grows the tile instead of overflowing it; the flex
    // spacer in the body absorbs the extra height above the panel.
    let panel_extra = if s.speed_panel == Some(id) && !renaming {
        120.0
    } else {
        0.0
    };
    let mut outer = el()
        .key(format!("tile-{id}"))
        .size(tile.width, tile.height + panel_extra)
        .opacity(if drag_target { 0.55 } else { 1.0 })
        .on_hover_change(move |s: &mut SoundboardApp, hovered, _| {
            if hovered {
                s.hovered_sound = Some(id);
            } else if s.hovered_sound == Some(id) {
                s.hovered_sound = None;
            }
        })
        .on_secondary_press(move |s: &mut SoundboardApp, point, _| {
            if s.rename_target.is_some() {
                return;
            }
            s.selected_id = Some(id);
            s.save_state();
            s.menu = Some(PadMenu {
                sound_id: id,
                point,
            });
        })
        .child(tile_body);

    if !renaming {
        let handle_dragging = s.tile_drag.is_some_and(|drag| drag.dragged == id);
        let page_ids_owned = page_ids.to_vec();
        outer = outer.child(
            el().key("drag-handle")
                .role("button")
                .label("Reorder pad")
                .focusable(true)
                .size(36.0, 36.0)
                .radius(8.0)
                .center()
                .cursor(if handle_dragging {
                    Cursor::Grabbing
                } else {
                    Cursor::Grab
                })
                .hover(p().cream.alpha(0.06))
                .absolute(tile.width - 40.0, 12.0)
                .on_pointer_move(|s: &mut SoundboardApp, p: PointerPress| {
                    s.last_pointer_window = (p.x, p.y);
                })
                .on_drag(self_tile_drag_handler(
                    id,
                    page_position,
                    page_ids_owned,
                    tile.width,
                    tile.height,
                    columns,
                ))
                .child(ic_el(
                    &theme::icons::GRIP_VERTICAL,
                    16.0,
                    p().cream_muted.alpha(0.7),
                )),
        );
    }

    outer
}

fn self_tile_drag_handler(
    id: SoundId,
    page_position: usize,
    page_ids: Vec<SoundId>,
    tile_w: f32,
    tile_h: f32,
    columns: usize,
) -> impl Fn(&mut SoundboardApp, &mut Drag, &mut Tx) + 'static {
    move |s: &mut SoundboardApp, d: &mut Drag, _| {
        match d.phase {
            Phase::Down => {
                // The handle sits at the pad's top-right corner; the press
                // point inside the pad anchors the travel math below.
                let start_local = (tile_w - 40.0 + d.start_x, 12.0 + d.start_y);
                s.tile_drag = Some(super::TileDragState {
                    dragged: id,
                    target: Some(id),
                    local: start_local,
                    start_local,
                    window: s.last_pointer_window,
                    start_window: s.last_pointer_window,
                });
            }
            Phase::Move => {
                let Some(drag) = &mut s.tile_drag else {
                    return;
                };
                if drag.dragged != id {
                    return;
                }
                let pointer = (drag.start_local.0 + d.dx, drag.start_local.1 + d.dy);
                drag.local = pointer;
                drag.window = (drag.start_window.0 + d.dx, drag.start_window.1 + d.dy);
                let cols = columns.max(1);
                let dcol = (pointer.0 / tile_w.max(1.0)).floor() as i32;
                let drow = (pointer.1 / tile_h.max(1.0)).floor() as i32;
                let start_col = (page_position % cols) as i32;
                let start_row = (page_position / cols) as i32;
                let target_col = (start_col + dcol).clamp(0, cols as i32 - 1);
                let target_row = start_row + drow;
                let position = target_row * cols as i32 + target_col;
                let position = position.clamp(0, page_ids.len().saturating_sub(1) as i32);
                drag.target = page_ids.get(position as usize).copied();
            }
            Phase::Up => {
                if let Some(drag) = s.tile_drag.take()
                    && drag.dragged == id
                    && let Some(target) = drag.target
                    && target != id
                {
                    s.move_sound(id, target);
                }
            }
        }
    }
}

fn waveform_shape(peaks: &[f32], mode: WaveformMode, w: f32, h: f32) -> Shape {
    let count = peaks.len();
    if count == 0 || w <= 0.0 || h <= 0.0 {
        return Shape::new();
    }
    let mid = h / 2.0;
    let bar_w = (w / count as f32 * 0.55).max(1.2);
    let mut shape = Shape::new();
    for (i, peak) in peaks.iter().enumerate() {
        let filled = match mode {
            WaveformMode::Hover { ratio } => waveform_bar_filled(i, count, ratio),
            WaveformMode::Playing { progress } => waveform_bar_filled(i, count, progress),
            WaveformMode::Idle => false,
        };
        let color = match mode {
            WaveformMode::Hover { .. } => {
                if filled {
                    p().blue
                } else {
                    p().cream_muted.alpha(0.45)
                }
            }
            WaveformMode::Playing { .. } => {
                if filled {
                    p().signal
                } else {
                    p().cream_muted.alpha(0.28)
                }
            }
            WaveformMode::Idle => p().cream_muted.alpha(0.45),
        };
        let amp = ((0.2 + peak.clamp(0.0, 1.0) * 1.4) / 1.6 * h * 0.5).max(1.0);
        let x = (i as f32 + 0.5) * w / count as f32;
        shape = shape.line([x, mid - amp], [x, mid + amp], bar_w, LineCap::Round, color);
    }
    if let WaveformMode::Hover { ratio } = mode {
        let x = ratio * w;
        shape = shape.line(
            [x, 2.0],
            [x, h - 2.0],
            2.0,
            LineCap::Round,
            p().cream.alpha(0.9),
        );
    }
    shape
}

fn render_speed_panel(_s: &SoundboardApp, k: &Kit, sound: &Sound) -> El {
    let id = sound.id;
    let changed = (sound.playback_speed - 1.0).abs() > f32::EPSILON;
    col()
        .key("speed-panel")
        .w_full()
        .gap(8.0)
        .pt(4.0)
        .child(
            row()
                .key("speed-header")
                .w_full()
                .justify_between()
                .child(field_label("PAD SPEED"))
                .child(
                    text(format_playback_speed(sound.playback_speed))
                        .key("speed-value")
                        .font(type_::MONO_SMALL)
                        .color(if changed { p().amber } else { p().cream }),
                ),
        )
        .child(
            row().key("speed-slider-row").w_full().items_center().child(
                Slider::new(
                    format!("speed-{id}"),
                    super::speed_slider_position(sound.playback_speed),
                )
                .range(0.0..=48.0)
                .step(2.0)
                .control_size(ControlSize::Small)
                .label("Pad playback speed")
                .hide_label()
                .fill()
                .value_text(format_playback_speed(sound.playback_speed))
                .on_change(move |s: &mut SoundboardApp, v, done| {
                    let speed = super::speed_from_position(v);
                    s.apply_sound_speed(id, speed);
                    if done {
                        s.save_state();
                    }
                })
                .build(k)
                .grow(1.0),
            ),
        )
        .child({
            const PRESETS: [f32; 4] = [0.5, 1.0, 1.5, 2.0];
            const LABELS: [&str; 4] = ["0.5×", "1×", "1.5×", "2×"];
            let selected = PRESETS
                .iter()
                .position(|preset| (preset - sound.playback_speed).abs() < 0.01);
            SegmentedControl::new(&LABELS, selected)
                .label("Pad speed presets")
                .on_pick(move |s: &mut SoundboardApp, i: usize, _: &mut Tx| {
                    s.apply_sound_speed(id, PRESETS[i]);
                    s.save_state();
                })
                .build(k)
                .key("speed-presets")
        })
        .child(
            row()
                .key("speed-footer")
                .w_full()
                .justify_between()
                .child(
                    text("0.25×")
                        .key("speed-min")
                        .font(type_::MONO_SMALL)
                        .color(p().cream_muted),
                )
                .child(
                    text("2×")
                        .key("speed-max")
                        .font(type_::MONO_SMALL)
                        .color(p().cream_muted),
                ),
        )
}

fn render_tile_controls(
    s: &SoundboardApp,
    k: &Kit,
    layer: &mut Vec<El>,
    sound: &Sound,
    renaming: bool,
) -> El {
    let id = sound.id;
    let boosted = sound.volume > 1.0;
    let mut row_el = row().key("tile-controls").w_full().gap(8.0).items_center();

    // Volume cluster: icon, slider, percent (or its inline editor).
    let vol_icon = if sound.volume <= 0.0 {
        &theme::icons::VOLUME_X
    } else {
        &theme::icons::VOLUME
    };
    row_el = row_el.child(ic_el(vol_icon, 14.0, p().cream_muted));
    row_el = row_el.child(
        el().key("volume-slider-wrap")
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .px(4.0)
            .child(
                Slider::new(format!("volume-{id}"), sound.volume * 100.0)
                    .range(0.0..=200.0)
                    .step(1.0)
                    .control_size(ControlSize::Small)
                    .label("Pad volume")
                    .hide_label()
                    .fill()
                    .value_text(format_percent(sound.volume))
                    .on_change(move |s: &mut SoundboardApp, v, done| {
                        s.apply_sound_volume_value(id, v / 100.0);
                        if done {
                            s.save_state();
                        }
                    })
                    .build(k),
            ),
    );
    if s.volume_target == Some(id) {
        row_el = row_el.child(
            TextInput::new(&s.volume_edit)
                .placeholder("Volume %")
                .label("Volume percent")
                .width(Some(64.0))
                .on_edit(|s: &mut SoundboardApp| &mut s.volume_edit)
                .on_submit(|s: &mut SoundboardApp, _: &mut Tx| s.commit_volume_edit())
                .on_blur(|s: &mut SoundboardApp, _: &mut Tx| s.blur_volume_edit())
                .build(k)
                .key(format!("volume-input-{id}")),
        );
    } else {
        row_el = row_el.child(
            el().key("volume-percent")
                .role("button")
                .label("Set pad volume")
                .focusable(true)
                .px(4.0)
                .py(2.0)
                .radius(4.0)
                .hover(p().cream.alpha(0.06))
                .cursor(Cursor::Pointer)
                .help("Click to type a value")
                .on_press(move |s: &mut SoundboardApp, tx: &mut Tx| {
                    s.begin_volume_edit(id);
                    tx.focus_when_shown(format!("volume-input-{id}"), false);
                })
                .child(
                    text(format_percent(sound.volume))
                        .key("volume-text")
                        .font(type_::MONO_SMALL)
                        .color(if boosted { p().amber } else { p().cream_muted }),
                ),
        );
    }

    if !renaming {
        let speed_changed = (sound.playback_speed - 1.0).abs() > f32::EPSILON;
        row_el = row_el.child(
            Button::new(format_playback_speed(sound.playback_speed))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .pressed(speed_changed)
                .help(format!(
                    "Pad speed · {}",
                    format_playback_speed(sound.playback_speed)
                ))
                .on_press(move |s: &mut SoundboardApp, _: &mut Tx| s.toggle_speed_panel(id))
                .build(k)
                .key("speed-button"),
        );
        let eq_active = sound.eq_is_active();
        let eq_open = s.eq_panel == Some(id);
        let eq_button = Button::new("EQ")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .pressed(eq_active)
            .help(if eq_active {
                "Pad EQ · shaping the sound"
            } else {
                "Pad EQ"
            })
            .on_press(move |s: &mut SoundboardApp, _: &mut Tx| s.toggle_eq_panel(id))
            .build(k)
            .key(format!("eq-button-{id}"));
        // The EQ opens in a popup anchored to this pad's own EQ button,
        // above it and end-aligned, so editing never reshapes the grid.
        // The panel content is only built for the open pad (its spectrum
        // FFT is not free), and outside presses / Escape close it through
        // `on_close` plus the app's own panel handling.
        let mut eq_popover = Popover::new(format!("eq-{id}"))
            .trigger(eq_button)
            .label("Pad EQ")
            .open(eq_open)
            .placement(Placement::TopEnd)
            .arrow(true)
            .gutter(8.0)
            .width(404.0)
            .padding(14.0)
            .surface_fill(p().paper_hi)
            .on_close(|s: &mut SoundboardApp| s.eq_panel = None);
        if eq_open {
            eq_popover = eq_popover.child(render_eq_panel(s, k, sound));
        }
        row_el = row_el.child(eq_popover.build(k, layer));
    }

    if renaming {
        row_el = row_el
            .child(ghost_icon_button(
                k,
                &ic::CHECK,
                "Save name",
                true,
                |s, _| {
                    s.commit_rename();
                },
            ))
            .child(ghost_icon_button(
                k,
                &ic::CLOSE,
                "Cancel rename",
                true,
                |s, _| {
                    s.cancel_rename();
                },
            ));
    } else {
        let playing = s.is_sound_playing(id);
        row_el = row_el.child(
            IconButton::new(if playing {
                &ic::STOP
            } else {
                &theme::icons::PLAY
            })
            .variant(IconButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .pressed(playing)
            .side(24.0)
            .label(if playing { "Stop pad" } else { "Play pad" })
            .on_press(move |s: &mut SoundboardApp, _: &mut Tx| s.activate_sound(id))
            .build(k)
            .key("play-toggle"),
        );
    }

    row_el
}

fn trim_icon_button(
    k: &Kit,
    icon: &'static rune::Icon,
    label: &str,
    enabled: bool,
    pressed: bool,
    on_press: impl Fn(&mut SoundboardApp, &mut Tx) + 'static,
) -> El {
    IconButton::new(icon)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .side(28.0)
        .pressed(pressed)
        .disabled(!enabled)
        .label(label.to_string())
        .help(label.to_string())
        .on_press(on_press)
        .build(k)
        .key(format!("trim-btn-{label}"))
}

fn render_trim_editor(s: &SoundboardApp, k: &Kit) -> El {
    let Some(id) = s.trim_target else {
        return el().key("trim-empty");
    };
    let Some(sound) = s.sounds.iter().find(|sound| sound.id == id) else {
        return el().key("trim-empty");
    };
    let duration = sound.full_duration();
    let start_s = duration * s.trim_start_pct / 100.0;
    let end_s = duration * s.trim_end_pct / 100.0;
    let selected_s = (end_s - start_s).max(0.0);
    let span = s.trim_view_span_pct();
    let zoomed = span < 100.0 - 0.25;
    let cursor_s = duration * s.trim_cursor_pct / 100.0;
    let show_cursor = !s.trim_preview_active && (s.trim_cursor_pct - s.trim_start_pct).abs() > 0.05
        || s.trim_preview_active
        || matches!(s.trim_drag, Some(TrimDrag::Cursor));

    let source_peaks: &[f32] = sound
        .source
        .as_ref()
        .map(|source| source.waveform.as_ref())
        .unwrap_or(&[]);
    let peaks = peak_bars(
        source_peaks,
        260,
        s.trim_view_start_pct / 100.0,
        s.trim_view_end_pct / 100.0,
    );
    let view_start = s.trim_view_start_pct;
    let view_end = s.trim_view_end_pct;
    let sel_start = s.trim_start_pct;
    let sel_end = s.trim_end_pct;
    let cursor_pct = s.trim_cursor_pct;
    let trim_width = s.trim_width.clone();
    let panning = s.trim_pan.is_some();

    let waveform = canvas_with(move |[w, h], _scale| {
        trim_width.set(w);
        trim_shape(
            &peaks, w, h, view_start, view_end, sel_start, sel_end, cursor_pct,
        )
    })
    .key("trim-waveform")
    .w_full()
    .min_w(0.0)
    .h(64.0)
    .radius(6.0)
    .fill(p().console)
    .border(1.0, p().line_strong)
    .clip_rounded(6.0)
    .cursor(if panning {
        Cursor::Grabbing
    } else {
        Cursor::ResizeEw
    })
    .on_drag(move |s: &mut SoundboardApp, d: &mut Drag, tx| {
        let usable = (d.w - 12.0).max(1.0);
        let fraction = ((d.x - 6.0) / usable).clamp(0.0, 1.0);
        let pct = super::trim_fraction_to_pct(fraction, s.trim_view_start_pct, s.trim_view_end_pct);
        let span = s.trim_view_span_pct();
        let snap_pct = 12.0 / usable * span;
        match tx.button() {
            PointerButton::Middle => match d.phase {
                Phase::Down => s.begin_trim_pan(d.x),
                Phase::Move => s.update_trim_pan(d.x, usable),
                Phase::Up => s.end_trim_pan(),
            },
            _ => match d.phase {
                Phase::Down => {
                    let to_x = |pct: f32| {
                        6.0 + super::trim_pct_to_fraction(
                            pct,
                            s.trim_view_start_pct,
                            s.trim_view_end_pct,
                        ) * usable
                    };
                    let start_x = to_x(s.trim_start_pct);
                    let end_x = to_x(s.trim_end_pct);
                    let cursor_x = to_x(s.trim_cursor_pct);
                    let cursor_dist = (d.x - cursor_x).abs();
                    let in_cursor_zone = cursor_dist <= 14.0
                        && (cursor_dist < (d.x - start_x).abs().min((d.x - end_x).abs())
                            || d.y < 18.0);
                    let kind = if in_cursor_zone {
                        TrimDrag::Cursor
                    } else if (d.x - start_x).abs() <= 14.0 {
                        TrimDrag::Start
                    } else if (d.x - end_x).abs() <= 14.0 {
                        TrimDrag::End
                    } else if pct > s.trim_start_pct && pct < s.trim_end_pct {
                        TrimDrag::Window {
                            grab: pct - s.trim_start_pct,
                            click_pct: Some(pct),
                            click_slop_pct: 3.0 / usable * span,
                        }
                    } else {
                        TrimDrag::Cursor
                    };
                    s.begin_trim_drag(kind, pct, snap_pct);
                }
                Phase::Move => s.update_trim_drag(pct, snap_pct),
                Phase::Up => s.end_trim_drag(),
            },
        }
    })
    .on_wheel(move |s: &mut SoundboardApp, ev, _| {
        let usable = s.trim_width.get().max(1.0);
        let fraction = ((ev.x - 6.0) / usable).clamp(0.0, 1.0);
        let pct = super::trim_fraction_to_pct(fraction, s.trim_view_start_pct, s.trim_view_end_pct);
        if ev.mods.ctrl || ev.mods.cmd {
            let factor = if ev.dy < 0.0 { 0.75 } else { 1.0 / 0.75 };
            s.zoom_trim_view(pct, factor);
        } else {
            let ticks = ev.ticks.unwrap_or((ev.dx + ev.dy) / 40.0) + ev.ticks_x.unwrap_or(0.0);
            let span = s.trim_view_span_pct();
            s.pan_trim_view(ticks * span * 0.08);
        }
        true
    });
    let mut footer = row()
        .key("trim-footer")
        .w_full()
        .items_center()
        .justify_between()
        .gap(12.0)
        .child(
            text("CLICK TO PLACE THE CURSOR · DRAG HANDLES OR SELECTION · MIDDLE-DRAG TO PAN · CTRL+SCROLL TO ZOOM")
                .key("trim-hint")
                .font(type_::MONO_SMALL)
                .color(p().ink_muted)
                .truncate()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        );
    if zoomed {
        footer = footer.child(
            text(format!(
                "VIEW {} – {}",
                format_time_precise(duration * s.trim_view_start_pct / 100.0),
                format_time_precise(duration * s.trim_view_end_pct / 100.0)
            ))
            .key("trim-view-label")
            .font(type_::MONO_SMALL)
            .color(p().ink_muted),
        );
    }
    if show_cursor {
        footer = footer.child(
            text(format!("CURSOR {}", format_time_precise(cursor_s)))
                .key("trim-cursor-label")
                .font(type_::MONO_SMALL)
                .color(p().amber),
        );
    }
    let center_pct = (s.trim_view_start_pct + s.trim_view_end_pct) * 0.5;
    let sel_span = s.trim_end_pct - s.trim_start_pct;
    footer = footer.child(
        row()
            .key("trim-zoom-buttons")
            .gap(4.0)
            .items_center()
            .child(trim_icon_button(
                k,
                &theme::icons::ZOOM_OUT,
                "Zoom the trim waveform out",
                span < 99.75,
                false,
                move |s, _| s.zoom_trim_view(center_pct, 1.5),
            ))
            .child(trim_icon_button(
                k,
                &theme::icons::ZOOM_IN,
                "Zoom the trim waveform in",
                span > MIN_TRIM_VIEW_SPAN_PCT + f32::EPSILON,
                false,
                move |s, _| s.zoom_trim_view(center_pct, 0.65),
            ))
            .child(trim_icon_button(
                k,
                &theme::icons::SCAN,
                "Show the whole clip",
                zoomed,
                false,
                |s, _| s.fit_trim_view_to_clip(),
            ))
            .child(trim_icon_button(
                k,
                &theme::icons::SCAN_SEARCH,
                "Zoom onto the valid portion",
                sel_span < 100.0 - MIN_TRIM_VIEW_SPAN_PCT,
                false,
                |s, _| s.fit_trim_view_to_selection(),
            ))
            .child(trim_icon_button(
                k,
                &theme::icons::MAGNET,
                if s.trim_cursor_lock {
                    "Unlock cursor snap"
                } else {
                    "Lock cursor snap"
                },
                true,
                s.trim_cursor_lock,
                |s, _| s.toggle_trim_cursor_lock(),
            )),
    );

    let previewing = s.trim_preview_active;
    col()
        .key("trim-editor-wrap")
        .w_full()
        .shrink()
        .min_w(0.0)
        .px(24.0)
        .pt(12.0)
        .child(
            row()
                .key("trim-editor")
                .w_full()
                .shrink()
                .min_w(0.0)
                .padding(12.0)
                .gap(12.0)
                .items_center()
                .radius(12.0)
                .fill(p().paper_hi)
                .child(ic_el(&theme::icons::SCISSORS, 16.0, p().blue))
                .child(
                    col()
                        .key("trim-main")
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(8.0)
                        .child(
                            row()
                                .key("trim-header")
                                .w_full()
                                .justify_between()
                                .items_center()
                                .gap(12.0)
                                .child(
                                    col()
                                        .key("trim-title-stack")
                                        .gap(2.0)
                                        .shrink()
                                        .min_w(0.0)
                                        .child(field_label("TRIM"))
                                        .child(
                                            text(format!("Trim “{}”", sound.title))
                                                .key("trim-title")
                                                .font(type_::TITLE)
                                                .color(p().ink)
                                                .truncate()
                                                .shrink()
                                                .min_w(0.0),
                                        ),
                                )
                                .child(
                                    row()
                                        .key("trim-header-actions")
                                        .gap(12.0)
                                        .items_center()
                                        .child(
                                            Button::new(if previewing {
                                                "Stop"
                                            } else {
                                                "Audition"
                                            })
                                            .variant(ButtonVariant::Ghost)
                                            .control_size(ControlSize::Small)
                                            .icon(if previewing {
                                                &ic::STOP
                                            } else {
                                                &theme::icons::PLAY
                                            })
                                            .help(if previewing {
                                                "Stop the audition"
                                            } else {
                                                "Play from the cursor to the end of the selection"
                                            })
                                            .on_press(|s: &mut SoundboardApp, _: &mut Tx| {
                                                s.toggle_trim_preview()
                                            })
                                            .build(k)
                                            .key("trim-audition"),
                                        )
                                        .child(
                                            text(format!(
                                                "{} → {} · {}",
                                                format_time_precise(start_s),
                                                format_time_precise(end_s),
                                                format_time_precise(selected_s)
                                            ))
                                            .key("trim-readout")
                                            .font(type_::MONO_SMALL)
                                            .color(p().ink_muted)
                                            .truncate()
                                            .shrink()
                                            .min_w(0.0),
                                        ),
                                ),
                        )
                        .child(waveform)
                        .child(footer),
                )
                .child(
                    col()
                        .key("trim-side-actions")
                        .gap(8.0)
                        .child(small_button(k, "Cancel", false, true, |s, _| {
                            s.cancel_trim();
                        }))
                        .child(small_button(k, "Apply", true, true, |s, _| s.apply_trim())),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn trim_shape(
    peaks: &[f32],
    w: f32,
    h: f32,
    view_start: f32,
    view_end: f32,
    sel_start: f32,
    sel_end: f32,
    cursor_pct: f32,
) -> Shape {
    if w <= 0.0 || h <= 0.0 {
        return Shape::new();
    }
    let usable = (w - 12.0).max(1.0);
    let to_x = |pct: f32| 6.0 + super::trim_pct_to_fraction(pct, view_start, view_end) * usable;
    let in_view = |pct: f32| pct >= view_start && pct <= view_end;
    let mid = h / 2.0;
    let mut shape = Shape::new();

    if in_view(sel_start) || in_view(sel_end) {
        let x0 = to_x(sel_start.max(view_start));
        let x1 = to_x(sel_end.min(view_end));
        shape = shape.fill(
            vec![[x0, 0.0], [x1, 0.0], [x1, h], [x0, h]],
            p().blue.alpha(0.10),
        );
    }

    let count = peaks.len();
    if count > 0 {
        for (i, peak) in peaks.iter().enumerate() {
            let pct = view_start + (i as f32 + 0.5) / count as f32 * (view_end - view_start);
            let inside = pct >= sel_start && pct <= sel_end;
            let x = 6.0 + (i as f32 + 0.5) / count as f32 * usable;
            let amp = (peak.clamp(0.0, 1.0).sqrt() * h * 0.38).max(1.0);
            shape = shape.line(
                [x, mid - amp],
                [x, mid + amp],
                1.7,
                LineCap::Round,
                if inside {
                    p().blue
                } else {
                    p().ink_muted.alpha(0.45)
                },
            );
        }
    }

    for handle_pct in [sel_start, sel_end] {
        if !in_view(handle_pct) {
            continue;
        }
        let x = to_x(handle_pct);
        shape = shape.line([x, 0.0], [x, h], 1.5, LineCap::Butt, p().blue.alpha(0.5));
        let cap = [
            [x - 5.0, mid - 12.0],
            [x + 5.0, mid - 12.0],
            [x + 5.0, mid + 12.0],
            [x - 5.0, mid + 12.0],
        ];
        shape = shape.fill(cap, p().cream);
        let border_path = rect_path(cap);
        shape = shape.stroke_path(&border_path, 1.5, LineCap::Butt, p().blue);
        for offset in [-4.0, 0.0, 4.0] {
            shape = shape.line(
                [x + offset * 0.5, mid - 5.0],
                [x + offset * 0.5, mid + 5.0],
                1.5,
                LineCap::Round,
                p().blue,
            );
        }
    }

    if in_view(cursor_pct) {
        let x = to_x(cursor_pct);
        shape = shape.line([x, 2.0], [x, h - 4.0], 2.0, LineCap::Round, p().amber);
        let knob = circle_path(x, 7.0, 5.0);
        shape = shape.fill_path(&knob, p().amber);
        shape = shape.stroke_path(&knob, 1.5, LineCap::Butt, p().console);
    }
    shape
}

fn rect_path(corners: [[f32; 2]; 4]) -> rune::Path {
    let mut path = rune::Path::new();
    for (i, point) in corners.iter().enumerate() {
        path = if i == 0 {
            path.move_to(*point)
        } else {
            path.line_to(*point)
        };
    }
    path.close()
}

fn circle_path(cx: f32, cy: f32, r: f32) -> rune::Path {
    let steps = 24;
    let mut path = rune::Path::new();
    for i in 0..steps {
        let angle = i as f32 * std::f32::consts::TAU / steps as f32;
        let point = [cx + angle.cos() * r, cy + angle.sin() * r];
        path = if i == 0 {
            path.move_to(point)
        } else {
            path.line_to(point)
        };
    }
    path.close()
}

/// Peaks of the visible slice of `samples` (interleaved stereo): `bars`
/// stride-sampled maxima, square-root compressed to 0..1.
fn peak_bars(samples: &[f32], bars: usize, start_fraction: f32, end_fraction: f32) -> Vec<f32> {
    let frames = samples.len() / 2;
    if bars == 0 || frames == 0 {
        return Vec::new();
    }
    let start = (start_fraction.clamp(0.0, 1.0) * frames as f32).floor() as usize;
    let end = (end_fraction.clamp(0.0, 1.0) * frames as f32).ceil() as usize;
    let start = start.min(frames);
    let end = end.clamp(start, frames);
    let span = end - start;
    if span == 0 {
        return Vec::new();
    }
    let stride = (span / 64).max(1);
    let mut out = Vec::with_capacity(bars);
    for i in 0..bars {
        let slice_start = start + i * span / bars;
        let slice_end = (start + (i + 1) * span / bars)
            .max(slice_start + 1)
            .min(end);
        let mut peak = 0.0f32;
        let mut frame = slice_start;
        while frame < slice_end {
            let left = samples[frame * 2].abs();
            let right = samples[frame * 2 + 1].abs();
            peak = peak.max(left).max(right);
            frame += stride.max(1);
        }
        out.push(peak.clamp(0.0, 1.0).sqrt());
    }
    out
}

fn fit_peaks(peaks: &[f32], bars: usize) -> Vec<f32> {
    if bars == 0 || peaks.is_empty() {
        return Vec::new();
    }
    if peaks.len() <= bars {
        return peaks.to_vec();
    }
    let mut out = Vec::with_capacity(bars);
    for i in 0..bars {
        let start = i * peaks.len() / bars;
        let end = ((i + 1) * peaks.len() / bars)
            .max(start + 1)
            .min(peaks.len());
        out.push(peaks[start..end].iter().copied().fold(0.0f32, f32::max));
    }
    out
}

fn placeholder_waveform() -> Vec<f32> {
    (0..28)
        .map(|i| 0.2 + (i as f32 * 0.7).sin().abs() * 0.5)
        .collect()
}

fn waveform_bar_capacity(tile_width: f32) -> usize {
    // 34pt of tile chrome (padding + border); bars are 1pt with a 4pt gap.
    (((tile_width - 34.0 + 4.0) / 5.0).floor() as usize).max(1)
}

const EQ_NODE_REACH: f32 = 18.0;

fn eq_freq_to_x(freq: f32, width: f32) -> f32 {
    let t = (freq.clamp(40.0, 16_000.0).log10() - 40.0f32.log10())
        / (16_000.0f32.log10() - 40.0f32.log10());
    t * width.max(1.0)
}

fn eq_x_to_freq(x: f32, width: f32) -> f32 {
    let t = (x / width.max(1.0)).clamp(0.0, 1.0);
    10.0f32.powf(40.0f32.log10() + (16_000.0f32.log10() - 40.0f32.log10()) * t)
}

fn eq_gain_to_y(gain_db: f32, height: f32) -> f32 {
    let t = (gain_db.clamp(EQ_MIN_GAIN_DB, EQ_MAX_GAIN_DB) - EQ_MIN_GAIN_DB)
        / (EQ_MAX_GAIN_DB - EQ_MIN_GAIN_DB);
    (1.0 - t) * height.max(1.0)
}

fn eq_y_to_gain(y: f32, height: f32) -> f32 {
    EQ_MAX_GAIN_DB - (EQ_MAX_GAIN_DB - EQ_MIN_GAIN_DB) * (y / height.max(1.0)).clamp(0.0, 1.0)
}

fn eq_node_at(bands: &[EqBand], x: f32, width: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, band) in bands.iter().enumerate() {
        let dist = (eq_freq_to_x(band.freq, width) - x).abs();
        if dist <= EQ_NODE_REACH && best.is_none_or(|(_, d)| dist < d) {
            best = Some((i, dist));
        }
    }
    best.map(|(i, _)| i)
}

fn eq_response_db(bands: &[EqBand], freq: f32) -> f32 {
    let mut total = 0.0;
    for band in bands.iter().filter(|band| band.is_active()) {
        total += peaking_response_db(band, freq, 48_000.0);
    }
    total.clamp(-18.0, 18.0)
}

fn peaking_response_db(band: &EqBand, freq: f32, sample_rate: f32) -> f32 {
    let a = 10.0f32.powf(band.gain_db / 40.0);
    let omega = 2.0 * std::f32::consts::PI * band.freq / sample_rate;
    let alpha = (omega.sin()) / (2.0 * band.q);
    let cos = omega.cos();
    let (b0, b1, b2) = (1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a);
    let (a0, a1, a2) = (1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a);
    let w = 2.0 * std::f32::consts::PI * freq / sample_rate;
    let (cos_w, sin_w) = (w.cos(), w.sin());
    let num_re = b0 + b1 * cos_w + b2 * (2.0 * cos_w * cos_w - 1.0);
    let num_im = -b1 * sin_w - b2 * 2.0 * sin_w * cos_w;
    let den_re = a0 + a1 * cos_w + a2 * (2.0 * cos_w * cos_w - 1.0);
    let den_im = -a1 * sin_w - a2 * 2.0 * sin_w * cos_w;
    let num_mag2 = num_re * num_re + num_im * num_im;
    let den_mag2 = den_re * den_re + den_im * den_im;
    (10.0 * (num_mag2 / den_mag2).log10()).max(-60.0)
}

const SPECTRUM_SIZE: usize = 2048;
const SPECTRUM_FLOOR_DB: f32 = -54.0;

fn spectrum_magnitudes(samples: &[f32]) -> Vec<f32> {
    let n = samples.len();
    if n == 0 || !n.is_power_of_two() {
        return Vec::new();
    }
    let mut real: Vec<f32> = samples.to_vec();
    let mut imag = vec![0.0f32; n];
    for (i, sample) in real.iter_mut().enumerate() {
        let window = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos();
        *sample *= window;
    }
    fft_in_place(&mut real, &mut imag);
    let scale = n as f32 / 4.0;
    (0..n / 2)
        .map(|i| {
            let magnitude = (real[i] * real[i] + imag[i] * imag[i]).sqrt() / scale;
            20.0 * magnitude.max(1e-6).log10()
        })
        .collect()
}

fn fft_in_place(real: &mut [f32], imag: &mut [f32]) {
    let n = real.len();
    debug_assert!(n.is_power_of_two() && imag.len() == n);
    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            real.swap(i, j);
            imag.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * std::f32::consts::PI / len as f32;
        let (wlen_re, wlen_im) = (angle.cos(), angle.sin());
        for i in (0..n).step_by(len) {
            let (mut w_re, mut w_im) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let u_re = real[i + k];
                let u_im = imag[i + k];
                let v_re = real[i + k + len / 2] * w_re - imag[i + k + len / 2] * w_im;
                let v_im = real[i + k + len / 2] * w_im + imag[i + k + len / 2] * w_re;
                real[i + k] = u_re + v_re;
                imag[i + k] = u_im + v_im;
                real[i + k + len / 2] = u_re - v_re;
                imag[i + k + len / 2] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
        }
        len *= 2;
    }
}

fn render_eq_panel(s: &SoundboardApp, k: &Kit, sound: &Sound) -> El {
    let _ = k;
    let id = sound.id;
    let bands = sound.eq;
    let dragging_this = s.eq_drag.is_some_and(|drag| drag.sound_id == id);
    let focused = if dragging_this {
        s.eq_drag.map(|drag| drag.band)
    } else {
        s.eq_hover
    }
    .unwrap_or(2);
    let focused_band = bands.get(focused).copied().unwrap_or(bands[2]);
    let (magnitudes, spectrum_rate) = match s
        .audio
        .spectrum_capture(id)
        .filter(|(samples, _)| samples.len() >= SPECTRUM_SIZE)
    {
        Some((samples, rate)) => (
            Some(spectrum_magnitudes(
                &samples[..SPECTRUM_SIZE.min(samples.len())],
            )),
            rate,
        ),
        None => (None, 48_000),
    };
    let eq_width = s.eq_width.clone();
    let graph_bands = bands;
    let graph = canvas_with(move |[w, h], _scale| {
        eq_width.set(w);
        eq_graph_shape(
            &graph_bands,
            w,
            h,
            focused,
            magnitudes.as_deref(),
            spectrum_rate,
        )
    })
    .key("eq-graph")
    .w_full()
    .h(EQ_GRAPH_HEIGHT)
    .radius(6.0)
    .fill(p().meter_face)
    .border(1.0, p().console_line)
    .clip_rounded(6.0)
    .cursor(if dragging_this {
        Cursor::Grabbing
    } else {
        Cursor::Pointer
    })
    .on_drag(
        move |s: &mut SoundboardApp, d: &mut Drag, _| match d.phase {
            Phase::Down => {
                let bands_now = s
                    .sounds
                    .iter()
                    .find(|sound| sound.id == id)
                    .map(|sound| sound.eq);
                if let Some(bands_now) = bands_now
                    && let Some(band) = eq_node_at(&bands_now, d.x, d.w)
                {
                    s.begin_eq_drag(id, band);
                }
            }
            Phase::Move => {
                if s.eq_drag.is_some_and(|drag| drag.sound_id == id) {
                    s.update_sound_eq_drag(eq_x_to_freq(d.x, d.w), eq_y_to_gain(d.y, d.h));
                }
            }
            Phase::Up => {
                if s.eq_drag.is_some_and(|drag| drag.sound_id == id) {
                    s.end_eq_drag();
                }
            }
        },
    )
    .on_pointer_move_local(move |s: &mut SoundboardApp, ev, _| {
        if s.eq_drag.is_some() {
            return;
        }
        let bands_now = s
            .sounds
            .iter()
            .find(|sound| sound.id == id)
            .map(|sound| sound.eq);
        if let Some(bands_now) = bands_now {
            s.set_eq_hover(eq_node_at(&bands_now, ev.x, ev.w));
        }
    })
    .on_wheel(move |s: &mut SoundboardApp, ev, _| {
        let width = s.eq_width.get().max(1.0);
        let bands_now = s
            .sounds
            .iter()
            .find(|sound| sound.id == id)
            .map(|sound| sound.eq);
        if let Some(bands_now) = bands_now
            && let Some(band) = eq_node_at(&bands_now, ev.x, width)
        {
            let raw = ev.ticks.unwrap_or(ev.dy / 40.0) + ev.ticks_x.unwrap_or(0.0);
            s.adjust_sound_eq_width(id, band, -raw);
            return true;
        }
        false
    });

    col()
        .key("eq-panel")
        .w_full()
        .gap(8.0)
        .pt(4.0)
        .child(
            row()
                .key("eq-header")
                .w_full()
                .justify_between()
                .items_center()
                .child(field_label("PAD EQ"))
                .child(
                    row()
                        .key("eq-header-actions")
                        .gap(4.0)
                        .items_center()
                        .child(ghost_icon_button(
                            k,
                            &ic::RESET,
                            "Reset the equalizer",
                            true,
                            move |s, _| {
                                s.reset_sound_eq(id);
                            },
                        ))
                        .child(ghost_icon_button(
                            k,
                            &ic::CLOSE,
                            "Close the equalizer",
                            true,
                            move |s, _| {
                                s.toggle_eq_panel(id);
                            },
                        )),
                ),
        )
        .child(graph)
        .child(
            row()
                .key("eq-footer")
                .w_full()
                .justify_between()
                .gap(8.0)
                .child(
                    text(format!(
                        "{} · {} · Q {:.1}",
                        format_eq_frequency(focused_band.freq),
                        format_eq_gain(focused_band.gain_db),
                        focused_band.q
                    ))
                    .key("eq-readout")
                    .font(type_::MONO_SMALL)
                    .color(if focused_band.is_active() {
                        p().amber
                    } else {
                        p().cream_muted
                    })
                    .truncate()
                    .shrink()
                    .min_w(0.0),
                )
                .child(
                    text("drag · scroll")
                        .key("eq-hint")
                        .font(type_::MONO_SMALL)
                        .color(p().cream_muted.alpha(0.8)),
                ),
        )
}

fn eq_graph_shape(
    bands: &[EqBand],
    w: f32,
    h: f32,
    focused: usize,
    magnitudes: Option<&[f32]>,
    rate: u32,
) -> Shape {
    if w <= 0.0 || h <= 0.0 {
        return Shape::new();
    }
    let mut shape = Shape::new();
    // Live spectrum behind everything.
    if let Some(magnitudes) = magnitudes
        && !magnitudes.is_empty()
    {
        let bin_hz = rate.max(1) as f32 / SPECTRUM_SIZE as f32;
        let mut x = 0.0f32;
        while x < w {
            let lo = eq_x_to_freq(x, w) / bin_hz;
            let hi = eq_x_to_freq(x + 4.0, w) / bin_hz;
            let lo_bin = (lo.floor() as usize).min(magnitudes.len() - 1);
            let hi_bin = ((hi.ceil() as usize).max(lo_bin + 1)).min(magnitudes.len());
            let db = magnitudes[lo_bin..hi_bin]
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            if db > SPECTRUM_FLOOR_DB + 0.5 {
                let t = ((db - SPECTRUM_FLOOR_DB) / -SPECTRUM_FLOOR_DB).clamp(0.0, 1.0);
                let bar_h = t * h;
                let quad = [[x, h - bar_h], [x + 3.0, h - bar_h], [x + 3.0, h], [x, h]];
                shape = shape.fill(quad, p().blue.alpha(0.16));
            }
            x += 4.0;
        }
    }
    // dB guides.
    for (gain, alpha) in [(6.0, 0.10), (0.0, 0.30), (-6.0, 0.10)] {
        let y = eq_gain_to_y(gain, h);
        shape = shape.line(
            [0.0, y],
            [w, y],
            1.0,
            LineCap::Butt,
            p().cream_muted.alpha(alpha),
        );
    }
    for band in bands {
        let x = eq_freq_to_x(band.freq, w);
        shape = shape.line(
            [x, 0.0],
            [x, h],
            1.0,
            LineCap::Butt,
            p().cream_muted.alpha(0.10),
        );
    }
    // Response curve.
    let curve: Vec<[f32; 2]> = (0..=(w as usize / 2))
        .map(|i| {
            let x = i as f32 * 2.0;
            let db = eq_response_db(bands, eq_x_to_freq(x, w));
            [x, eq_gain_to_y(db, h)]
        })
        .collect();
    let active = bands.iter().any(|band| band.is_active());
    shape = shape.stroke(
        curve,
        1.6,
        if active {
            p().blue
        } else {
            p().cream_muted.alpha(0.6)
        },
    );
    // Nodes.
    for (i, band) in bands.iter().enumerate() {
        let x = eq_freq_to_x(band.freq, w);
        let y = eq_gain_to_y(band.gain_db, h);
        let is_focused = i == focused;
        let diameter = if is_focused { 14.0 } else { 10.0 };
        if is_focused {
            let halo = circle_path(x, y, (diameter + 8.0) / 2.0);
            shape = shape.fill_path(&halo, p().blue.alpha(0.18));
        }
        let node = circle_path(x, y, diameter / 2.0);
        let fill = if band.is_active() {
            p().amber
        } else {
            p().cream.alpha(0.85)
        };
        shape = shape.fill_path(&node, fill);
        shape = shape.stroke_path(&node, 1.5, LineCap::Butt, p().meter_face);
    }
    shape
}

fn render_routing(s: &SoundboardApp, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut inner = col().key("routing-inner").w_full().padding(16.0).gap(12.0);
    if let Some(error) = &s.audio_error {
        inner = inner.child(
            Callout::danger()
                .description(error.clone())
                .build(k)
                .key("audio-error"),
        );
    }
    inner = inner
        .child(render_routing_plate(s, k, layer))
        .child(render_meter_card(s));

    // Same floating treatment as the pads pane: a detached card over the
    // dark canvas, with the routing plate and meter riding inside it.
    col()
        .key("routing-pane")
        .w(ROUTING_W)
        .h_full()
        .pl(8.0)
        .pr(16.0)
        .pt(8.0)
        .pb(8.0)
        .child(
            col()
                .key("routing")
                .w_full()
                .h_full()
                .radius(PANE_RADIUS)
                .fill(p().paper)
                .shadow(6.0, 10.0, Color::BLACK.alpha(0.4))
                .clip_rounded(PANE_RADIUS)
                .child(
                    col()
                        .key("routing-scroll")
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .scroll(ScrollSpec::default())
                        .child(inner),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn device_select(
    _s: &SoundboardApp,
    k: &Kit,
    layer: &mut Vec<El>,
    key: &'static str,
    labels: &[String],
    current_label: Option<String>,
    placeholder: &'static str,
    a11y: &'static str,
    icon: &'static rune::Icon,
    enabled: bool,
    picker: &rune_kit::SelectState,
    access: fn(&mut SoundboardApp) -> &mut rune_kit::SelectState,
    on_choose: impl Fn(&mut SoundboardApp, &str, &mut Tx) + Clone + 'static,
) -> El {
    Select::new(key, labels)
        .appearance(rune_kit::SelectAppearance::Field)
        .fill()
        .icon(icon)
        .label(a11y)
        .placeholder(placeholder)
        .current(current_label.as_deref())
        .disabled(!enabled)
        .open_state(picker, access)
        .on_choose(on_choose)
        .build(k, layer)
}

fn choice_label(
    devices: &[crate::audio::DeviceChoice],
    selected: &Option<String>,
) -> Option<String> {
    let name = selected.as_ref()?;
    devices
        .iter()
        .find(|choice| &choice.name == name)
        .map(|choice| choice.label())
}

fn render_routing_plate(s: &SoundboardApp, k: &Kit, layer: &mut Vec<El>) -> El {
    let virtual_out = s.output_is_virtual();
    let (route_text, route_color, route_hint): (&str, Color, Option<&str>) =
        if s.output_device.is_none() {
            (
                "NO OUTPUT",
                p().signal,
                Some("Connect a device and press refresh."),
            )
        } else if virtual_out {
            ("VIRTUAL MICROPHONE", p().green, None)
        } else {
            (
                "DIRECT OUTPUT",
                p().amber,
                Some("Choose a virtual cable to send sounds to the microphone."),
            )
        };

    let mut output_block = col()
        .key("output-block")
        .w_full()
        .gap(4.0)
        .child(
            row()
                .key("output-header")
                .w_full()
                .justify_between()
                .items_center()
                .child(field_label("SOUND OUTPUT"))
                .child(ghost_icon_button(
                    k,
                    &ic::REFRESH,
                    "Refresh audio devices",
                    true,
                    |s, _| s.refresh_devices(),
                )),
        )
        .child(device_select(
            s,
            k,
            layer,
            "output-select",
            &device_labels(&s.output_devices),
            choice_label(&s.output_devices, &s.output_device),
            "No output",
            "Audio output",
            &theme::icons::VOLUME,
            !s.output_devices.is_empty(),
            &s.output_picker,
            |s: &mut SoundboardApp| &mut s.output_picker,
            |s: &mut SoundboardApp, v: &str, _| {
                if let Some(index) = s
                    .output_devices
                    .iter()
                    .position(|choice| choice.label() == v)
                {
                    s.choose_output(index);
                }
            },
        ));
    let mut status_row = row()
        .key("output-status")
        .gap(8.0)
        .items_center()
        .child(
            el().key("route-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(route_color),
        )
        .child(
            text(route_text)
                .key("route-label")
                .font(type_::MONO_SMALL)
                .color(route_color),
        );
    output_block = output_block.child(status_row.clone());
    let _ = &mut status_row;
    if let Some(hint) = route_hint {
        output_block = output_block.child(
            text(hint)
                .key("output-hint")
                .font(type_::LABEL)
                .color(p().ink_muted)
                .wrap(),
        );
    }

    let input_ready = s.input_device.is_some();
    let mic_level = normalize_peak(s.mic_level);
    let input_block = col()
        .key("input-block")
        .w_full()
        .gap(4.0)
        .child(field_label("VOICE INPUT"))
        .child(device_select(
            s,
            k,
            layer,
            "input-select",
            &device_labels(&s.input_devices),
            choice_label(&s.input_devices, &s.input_device),
            "No microphone",
            "Input microphone",
            &theme::icons::MIC,
            !s.input_devices.is_empty(),
            &s.input_picker,
            |s: &mut SoundboardApp| &mut s.input_picker,
            |s: &mut SoundboardApp, v: &str, _| {
                if let Some(index) = s
                    .input_devices
                    .iter()
                    .position(|choice| choice.label() == v)
                {
                    s.choose_input(index);
                }
            },
        ))
        .child(
            row()
                .key("input-status")
                .w_full()
                .justify_between()
                .items_center()
                .gap(8.0)
                .child(
                    text(s.input_summary())
                        .key("input-summary")
                        .font(type_::MONO_SMALL)
                        .color(if input_ready {
                            p().ink_muted
                        } else {
                            p().signal
                        })
                        .truncate()
                        .grow(1.0)
                        .shrink(),
                )
                .child(
                    row()
                        .key("mic-signal")
                        .gap(8.0)
                        .items_center()
                        .child(
                            text("SIGNAL")
                                .key("signal-label")
                                .font(type_::MONO_SMALL)
                                .color(p().ink_muted),
                        )
                        .child(
                            el().key("mic-level-wrap").w(64.0).child(
                                Progress::new(Some(mic_level))
                                    .height(4.0)
                                    .color(p().green)
                                    .track_color(p().line)
                                    .build(k)
                                    .key("mic-level"),
                            ),
                        ),
                ),
        );

    let monitor_on = s.monitor_device.is_some();
    let monitor_block = col()
        .key("monitor-block")
        .w_full()
        .gap(4.0)
        .child(field_label("HEADPHONE MONITOR"))
        .child(device_select(
            s,
            k,
            layer,
            "monitor-select",
            &monitor_device_labels(&s.monitor_devices),
            s.monitor_device
                .as_ref()
                .and_then(|name| {
                    s.monitor_devices
                        .iter()
                        .find(|choice| &choice.name == name)
                        .map(|choice| choice.label())
                })
                .or_else(|| Some("None".to_string())),
            "No monitor",
            "Headphone monitor",
            &theme::icons::HEADPHONES,
            s.output_device.is_some(),
            &s.monitor_picker,
            |s: &mut SoundboardApp| &mut s.monitor_picker,
            |s: &mut SoundboardApp, v: &str, _| {
                let index = if v == "None" {
                    0
                } else {
                    s.monitor_devices
                        .iter()
                        .position(|choice| choice.label() == v)
                        .map(|index| index + 1)
                        .unwrap_or(0)
                };
                s.choose_monitor(index);
            },
        ))
        .child(
            row()
                .key("monitor-status")
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    text("HEAR THE MIX IN HEADPHONES")
                        .key("monitor-hint")
                        .font(type_::MONO_SMALL)
                        .color(p().ink_muted)
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    row()
                        .key("monitor-state")
                        .gap(8.0)
                        .items_center()
                        .child(el().key("monitor-dot").size(6.0, 6.0).radius(3.0).fill(
                            if monitor_on {
                                p().green
                            } else {
                                p().line_strong
                            },
                        ))
                        .child(
                            text(if monitor_on { "ON" } else { "OFF" })
                                .key("monitor-state-text")
                                .font(type_::MONO_SMALL)
                                .color(if monitor_on { p().green } else { p().ink_muted }),
                        ),
                ),
        );

    let headphones_only_row = routing_switch_row(
        k,
        "headphones-only-row",
        "Headphones only",
        if s.headphones_only {
            "SOUNDS SKIP THE VIRTUAL MIC".to_string()
        } else {
            "Sounds also go to the virtual mic".to_string()
        },
        if s.headphones_only {
            p().green
        } else {
            p().ink_muted
        },
        Switch::new(s.headphones_only)
            .label("Play the sounds on the headphones only")
            .hide_label()
            .disabled(!monitor_on)
            .on_toggle(|s: &mut SoundboardApp| {
                let next = !s.headphones_only;
                s.toggle_headphones_only(next);
            })
            .build(k),
    );

    let voice_row = routing_switch_row(
        k,
        "voice-mix-row",
        "Mix my voice",
        "Voice + sounds on one channel".to_string(),
        p().ink_muted,
        Switch::new(s.mic_monitor)
            .label("Mix the microphone with the sounds")
            .hide_label()
            .disabled(!input_ready)
            .on_toggle(|s: &mut SoundboardApp| {
                let next = !s.mic_monitor;
                s.toggle_mic_monitor(next);
            })
            .build(k),
    );
    let _ = k;

    col()
        .key("routing-plate")
        .w_full()
        .radius(12.0)
        .fill(p().paper_hi)
        .padding(12.0)
        .gap(8.0)
        .child(output_block)
        .child(Divider::horizontal().build(k).key("plate-divider-1"))
        .child(input_block)
        .child(Divider::horizontal().build(k).key("plate-divider-2"))
        .child(monitor_block)
        .child(Divider::horizontal().build(k).key("plate-divider-3"))
        .child(headphones_only_row)
        .child(voice_row)
}

fn routing_switch_row(
    _k: &Kit,
    key: &'static str,
    title: &'static str,
    subtitle: String,
    subtitle_color: Color,
    switch: El,
) -> El {
    row()
        .key(key)
        .w_full()
        .justify_between()
        .items_center()
        .gap(8.0)
        .pt(8.0)
        .child(
            col()
                .key("switch-text")
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(title)
                        .key("switch-title")
                        .font(type_::BODY_MEDIUM)
                        .color(p().ink),
                )
                .child(
                    text(subtitle)
                        .key("switch-subtitle")
                        .font(type_::MONO_SMALL)
                        .color(subtitle_color)
                        .wrap(),
                ),
        )
        .child(switch)
}

fn render_meter_card(s: &SoundboardApp) -> El {
    let peak = s.output_level_l.max(s.output_level_r);
    let peak_text = match peak_to_db(peak) {
        Some(db) => format!("{db:>5.1}"),
        None => "  −∞  ".to_string(),
    };
    let level_l = normalize_peak(s.output_level_l);
    let level_r = normalize_peak(s.output_level_r);
    let status = if s.headphones_only {
        "HEADPHONES ONLY"
    } else if s.output_is_virtual() {
        "ROUTING ACTIVE"
    } else {
        "MONITOR ONLY"
    };
    col()
        .key("meter-card")
        .w_full()
        .radius(12.0)
        .fill(p().console_hi)
        .padding(12.0)
        .gap(8.0)
        .child(
            row()
                .key("meter-header")
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    text("OUTPUT LEVEL")
                        .key("meter-title")
                        .font(type_::MONO_SMALL)
                        .color(p().cream_muted),
                )
                .child(
                    row()
                        .key("meter-peak")
                        .gap(8.0)
                        .items_center()
                        .child(
                            text(peak_text)
                                .key("peak-value")
                                .font(type_::MONO_SMALL)
                                .color(p().amber),
                        )
                        .child(
                            text("dB")
                                .key("peak-unit")
                                .font(type_::MONO_SMALL)
                                .color(p().cream_muted),
                        ),
                ),
        )
        .child(
            canvas_with(move |[w, h], _scale| vu_meter_shape(level_l, level_r, w, h))
                .key("vu-meter")
                .w_full()
                .h(128.0),
        )
        .child(
            row()
                .key("meter-scale")
                .w_full()
                .px(4.0)
                .justify_between()
                .child(scale_label("-48"))
                .child(scale_label("-24"))
                .child(scale_label("-12"))
                .child(scale_label("-6"))
                .child(scale_label("0")),
        )
        .child(
            row()
                .key("meter-footer")
                .w_full()
                .gap(12.0)
                .items_center()
                .pt(8.0)
                .child(legend_dot(p().amber, "L"))
                .child(legend_dot(p().green, "R"))
                .child(el().key("meter-spacer").grow(1.0))
                .child(
                    text(status)
                        .key("meter-status")
                        .font(type_::MONO_SMALL)
                        .color(p().cream_muted),
                ),
        )
}

fn scale_label(label: &'static str) -> El {
    text(label)
        .font(type_::MONO_SMALL)
        .color(p().cream_muted.alpha(0.55))
}

fn legend_dot(color: Color, label: &'static str) -> El {
    row()
        .key(format!("legend-{label}"))
        .gap(4.0)
        .items_center()
        .child(el().key("dot").size(6.0, 6.0).radius(3.0).fill(color))
        .child(
            text(label)
                .key("legend-label")
                .font(type_::MONO_SMALL)
                .color(color),
        )
}

fn vu_meter_shape(level_l: f32, level_r: f32, w: f32, h: f32) -> Shape {
    if w <= 0.0 || h <= 0.0 {
        return Shape::new();
    }
    let pivot = [w / 2.0, h * 0.91];
    let radius = (w.min(h * 1.6)) * 0.43;
    let angle = |t: f32| (160.0 - 140.0 * t.clamp(0.0, 1.0)).to_radians();
    let point = |t: f32, r: f32| {
        let a = angle(t);
        [pivot[0] + a.cos() * r, pivot[1] - a.sin() * r]
    };
    let mut shape = Shape::new();
    let arc: Vec<[f32; 2]> = (0..=48).map(|i| point(i as f32 / 48.0, radius)).collect();
    shape = shape.stroke(arc, 1.0, p().cream_muted.alpha(0.28));
    for i in 0..=40 {
        let t = i as f32 / 40.0;
        let major = i % 5 == 0;
        let hot = t > 0.88;
        let len = (if major { 10.0 } else { 5.0 }) + if hot { 2.0 } else { 0.0 };
        let color = if hot {
            p().signal.alpha(0.75)
        } else if major {
            p().cream_muted.alpha(0.58)
        } else {
            p().cream_muted.alpha(0.25)
        };
        shape = shape.line(
            point(t, radius),
            point(t, radius + len),
            if major { 1.4 } else { 1.0 },
            LineCap::Butt,
            color,
        );
    }
    // R needle first (under), then L on top.
    shape = shape.line(
        pivot,
        point(level_r, radius * 0.84),
        1.4,
        LineCap::Round,
        p().green,
    );
    shape = shape.line(
        pivot,
        point(level_l, radius * 0.94),
        2.0,
        LineCap::Round,
        p().amber,
    );
    let hub = circle_path(pivot[0], pivot[1], 4.0);
    shape = shape.fill_path(&hub, p().cream);
    shape
}

fn render_transport(s: &SoundboardApp, k: &Kit) -> El {
    let playing = s.is_playing();
    let (status_text, status_color) = if playing {
        ("ON AIR", p().signal)
    } else if s.transport.is_some() {
        ("PAUSED", p().amber)
    } else {
        ("READY", p().cream_muted.alpha(0.45))
    };
    let selected = s.selected_sound();
    let title = selected.map(|sound| sound.title.clone());
    let subtitle = match selected {
        Some(sound) => format!(
            "{} · {} · {}",
            sound.format_label(),
            format_duration(sound.duration()),
            sound.location_label()
        ),
        None => "Choose a pad from the bank to start".to_string(),
    };
    let duration = s.selected_duration();
    let play_label = if playing { "Pause" } else { "Play" };

    let now_playing = col()
        .key("now-playing")
        .w(256.0)
        .gap(4.0)
        .child(
            row()
                .key("transport-status")
                .gap(8.0)
                .items_center()
                .child(
                    el().key("status-dot")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(status_color),
                )
                .child(
                    text(status_text)
                        .key("status-text")
                        .font(type_::MONO_SMALL)
                        .color(p().cream_muted),
                ),
        )
        .child(
            text(title.unwrap_or_else(|| "No sound selected".to_string()))
                .key("transport-title")
                .font(type_::TITLE)
                .color(p().cream)
                .truncate(),
        )
        .child(
            text(subtitle)
                .key("transport-subtitle")
                .font(type_::MONO_SMALL)
                .color(p().cream_muted)
                .truncate(),
        );

    let center = col()
        .key("transport-center")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .justify_center()
        .gap(4.0)
        .child(
            row()
                .key("transport-controls")
                .w_full()
                .justify_center()
                .items_center()
                .gap(8.0)
                .child(ghost_icon_button(
                    k,
                    &theme::icons::SKIP_BACK,
                    "Previous track",
                    !s.sounds.is_empty(),
                    |s, _| {
                        s.previous();
                    },
                ))
                .child(
                    IconButton::new(if playing {
                        &theme::icons::PAUSE
                    } else {
                        &theme::icons::PLAY
                    })
                    .variant(IconButtonVariant::Submit)
                    .control_size(ControlSize::Large)
                    .side(40.0)
                    .label(format!("{play_label} the selected track"))
                    .help(format!("{play_label} · Ctrl+P"))
                    .on_press(|s: &mut SoundboardApp, _: &mut Tx| s.toggle_playback())
                    .build(k)
                    .key("play-pause"),
                )
                .child(ghost_icon_button(
                    k,
                    &ic::STOP,
                    "Stop",
                    s.transport.is_some(),
                    |s, _| {
                        s.stop_playback();
                    },
                ))
                .child(ghost_icon_button(
                    k,
                    &theme::icons::SKIP_FORWARD,
                    "Next track",
                    !s.sounds.is_empty(),
                    |s, _| {
                        s.skip(1);
                    },
                ))
                .child(el().key("transport-spacer").w(8.0))
                .child(
                    IconButton::new(&theme::icons::REPEAT)
                        .variant(IconButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .side(32.0)
                        .pressed(s.looping)
                        .label("Loop the selected track")
                        .help("Loop the track · Ctrl+L")
                        .on_press(|s: &mut SoundboardApp, _: &mut Tx| s.toggle_loop())
                        .build(k)
                        .key("loop-toggle"),
                ),
        )
        .child(
            row()
                .key("timeline")
                .w_full()
                .items_center()
                .gap(12.0)
                .child(
                    text(s.playhead_time())
                        .key("playhead-time")
                        .font(type_::MONO_SMALL)
                        .color(p().cream_muted),
                )
                .child(
                    el().key("seek-wrap")
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .max_w(512.0)
                        .child(
                            Slider::new("seek", s.playhead_ratio() * 100.0)
                                .range(0.0..=100.0)
                                .step(0.1)
                                .label("Track position")
                                .hide_label()
                                .fill()
                                .disabled(duration <= 0.0)
                                .on_change(|s: &mut SoundboardApp, v, done| {
                                    s.seek_slider_change(v, done);
                                })
                                .build(k),
                        ),
                )
                .child(
                    text(format_duration(duration))
                        .key("track-duration")
                        .font(type_::MONO_SMALL)
                        .color(p().cream_muted),
                ),
        );

    let muted_icon = if s.muted || s.master_volume <= 0.001 {
        &theme::icons::VOLUME_X
    } else {
        &theme::icons::VOLUME
    };
    let right = row()
        .key("master-volume")
        .w(224.0)
        .items_center()
        .justify_end()
        .gap(12.0)
        .child(ghost_icon_button(
            k,
            muted_icon,
            if s.muted { "Unmute" } else { "Mute" },
            true,
            |s, _| s.toggle_mute(),
        ))
        .child(
            col()
                .key("master-stack")
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .max_w(128.0)
                .gap(2.0)
                .child(
                    row()
                        .key("master-header")
                        .w_full()
                        .justify_between()
                        .child(
                            text("MASTER")
                                .key("master-label")
                                .font(type_::MONO_SMALL)
                                .color(p().cream_muted),
                        )
                        .child(
                            text(s.volume_summary())
                                .key("master-value")
                                .font(type_::MONO_SMALL)
                                .color(if s.muted { p().amber } else { p().cream_muted }),
                        ),
                )
                .child(
                    Slider::new("master-volume-slider", s.master_volume * 100.0)
                        .range(0.0..=100.0)
                        .step(1.0)
                        .label("Master volume")
                        .hide_label()
                        .fill()
                        .value_text(s.volume_summary())
                        .on_change(|s: &mut SoundboardApp, v, done| {
                            s.apply_master_volume(v / 100.0);
                            if done {
                                s.save_state();
                            }
                        })
                        .build(k),
                ),
        );

    // The player floats: it keeps the old transport bar's 96pt footprint (so
    // the Auto page-size geometry is unchanged) but draws as a detached,
    // shadowed card over the page canvas instead of a docked full-width bar.
    col()
        .key("transport")
        .w_full()
        .h(TRANSPORT_H)
        .px(16.0)
        .pt(4.0)
        .pb(16.0)
        .child(
            col()
                .key("transport-card")
                .w_full()
                .h_full()
                .radius(16.0)
                .fill(p().console_hi)
                .shadow(6.0, 10.0, Color::BLACK.alpha(0.4))
                .child(
                    row()
                        .key("transport-row")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .px(28.0)
                        .gap(32.0)
                        .items_center()
                        .child(now_playing)
                        .child(center)
                        .child(right),
                ),
        )
}

fn render_empty_state(s: &SoundboardApp, k: &Kit) -> El {
    let _ = s;
    let mut bars = row().key("slot-bars").w_full().h(32.0).gap(4.0).items_end();
    for i in 0..24 {
        let height =
            4.0 + (i as f32 * 0.73).sin().abs() * 22.0 + (i as f32 * 0.21).cos().abs() * 8.0;
        bars = bars.child(
            el().key(format!("slot-bar-{i}"))
                .grow(1.0)
                .h(height)
                .radius(2.0)
                .fill(if i % 7 == 0 {
                    p().cream_muted.alpha(0.4)
                } else {
                    p().console_line
                }),
        );
    }
    col()
        .key("empty-state")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .radius(PANE_RADIUS)
        .fill(p().paper)
        .shadow(6.0, 10.0, Color::BLACK.alpha(0.4))
        .clip_rounded(PANE_RADIUS)
        .padding(32.0)
        .center()
        .child(
            row()
                .key("empty-card")
                .w_full()
                .max_w(900.0)
                .radius(12.0)
                .fill(p().paper_hi)
                .clip_rounded(12.0)
                .child(
                    col()
                        .key("empty-left")
                        .grow(1.0)
                        .min_w(0.0)
                        .padding(24.0)
                        .gap(16.0)
                        .items_start()
                        .child(section_label("EMPTY BANK", p().signal))
                        .child(
                            text("Put your first\nsound on air.")
                                .key("empty-title")
                                .font(TextStyle::new(28.0, 600.0).lh(30.0))
                                .color(p().ink)
                                .wrap(),
                        )
                        .child(
                            text("Add an audio file and turn it into a pad on your console. You can also drop it here.")
                                .key("empty-hint")
                                .font(type_::BODY)
                                .color(p().ink_muted)
                                .wrap()
                                .max_w(384.0),
                        )
                        .child(
                            Button::new("Add your first sound…")
                                .variant(ButtonVariant::Submit)
                                .icon(&ic::PLUS)
                                .on_press(|s: &mut SoundboardApp, tx: &mut Tx| {
                                    s.open_file_dialog(tx)
                                })
                                .build(k)
                                .key("empty-add"),
                        )
                        .child(
                            row()
                                .key("empty-formats")
                                .gap(8.0)
                                .items_center()
                                .child(ic_el(&ic::WAVEFORM, 14.0, p().ink_muted))
                                .child(
                                    text("MP3 · WAV · OGG · FLAC")
                                        .key("formats-label")
                                        .font(type_::MONO_SMALL)
                                        .color(p().ink_muted),
                                ),
                        ),
                )
                .child(
                    col()
                        .key("empty-slot")
                        .w(192.0)

                        .h_full()
                        .fill(p().console)
                        .padding(20.0)
                        .gap(12.0)
                        .justify_between()
                        .child(
                            row()
                                .key("slot-top")
                                .w_full()
                                .justify_between()
                                .items_center()
                                .child(
                                    text("SLOT 01")
                                        .key("slot-label")
                                        .font(type_::MONO_SMALL)
                                        .color(p().cream_muted),
                                )
                                .child(
                                    Badge::new("EMPTY")
                                        .mono()
                                        .build(k)
                                        .key("slot-badge"),
                                ),
                        )
                        .child(
                            text("Waiting for\nthe first file.")
                                .key("slot-message")
                                .font(TextStyle::new(22.0, 600.0).lh(25.0))
                                .color(p().cream)
                                .wrap(),
                        )
                        .child(bars),
                ),
        )
}

fn render_settings(s: &SoundboardApp, k: &Kit, layer: &mut Vec<El>) -> El {
    let panel: El = match s.settings_section {
        super::SettingsSection::Preferences => render_settings_preferences(s, k, layer),
        super::SettingsSection::About => render_settings_about(s, k),
    };
    col()
        .key("settings")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .radius(PANE_RADIUS)
        .fill(p().paper)
        .shadow(6.0, 10.0, Color::BLACK.alpha(0.4))
        .clip_rounded(PANE_RADIUS)
        .px(40.0)
        .py(32.0)
        .gap(16.0)
        .child(
            row()
                .key("settings-header")
                .w_full()
                .justify_between()
                .items_end()
                .gap(12.0)
                .child(
                    text("Settings")
                        .key("settings-title")
                        .font(TextStyle::new(18.0, 600.0))
                        .color(p().cream),
                )
                .child(
                    Button::new("Back to the board")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .leading(ic_el(&ic::ARROW_LEFT, 14.0, p().cream))
                        .on_press(|s: &mut SoundboardApp, _: &mut Tx| s.close_settings())
                        .build(k)
                        .key("settings-back"),
                ),
        )
        .child(
            row()
                .key("settings-body")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .items_stretch()
                .gap(16.0)
                .child(render_settings_nav(s))
                .child(
                    col()
                        .key("settings-panel")
                        .grow(1.0)
                        .min_w(0.0)
                        .radius(12.0)
                        .fill(p().paper_hi)
                        .padding(16.0)
                        .gap(12.0)
                        .child(panel),
                ),
        )
}

fn render_settings_nav(s: &SoundboardApp) -> El {
    let mut nav = col().key("settings-nav").w(232.0).gap(4.0);
    for section in super::SettingsSection::ALL {
        let selected = s.settings_section == section;
        nav = nav.child(
            el().key(format!("settings-nav-{}", label_key(section)))
                .role("button")
                .label(section.label())
                .focusable(true)
                .checked(selected)
                .w_full()
                .h(36.0)
                .px(12.0)
                .radius(8.0)
                .fill(if selected { p().paper_lo } else { p().paper_hi })
                .hover(p().paper_lo)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut SoundboardApp, _: &mut Tx| {
                    s.choose_settings_section(section)
                })
                .child(
                    row()
                        .key("nav-row")
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            text(section.label())
                                .key("nav-label")
                                .font(type_::MONO_SMALL)
                                .color(if selected { p().cream } else { p().ink_muted }),
                        )
                        .child(ic_el(
                            &ic::CHEVRON_RIGHT,
                            12.0,
                            if selected {
                                p().blue
                            } else {
                                p().ink_muted.alpha(0.35)
                            },
                        )),
                ),
        );
    }
    nav
}

fn label_key(section: super::SettingsSection) -> &'static str {
    match section {
        super::SettingsSection::Preferences => "preferences",
        super::SettingsSection::About => "about",
    }
}

fn settings_heading(title: &str, subtitle: &str) -> El {
    col()
        .key("settings-heading")
        .gap(4.0)
        .child(
            text(title.to_string())
                .key("heading-title")
                .font(TextStyle::new(17.0, 600.0))
                .color(p().ink)
                .truncate(),
        )
        .child(
            text(subtitle.to_string())
                .key("heading-subtitle")
                .font(TextStyle::new(11.0, 400.0).mono().lh(15.0))
                .color(p().ink_muted)
                .wrap(),
        )
}

fn render_settings_preferences(s: &SoundboardApp, k: &Kit, layer: &mut Vec<El>) -> El {
    let on = s.polyphonic;
    let monitor_hz = monitor_refresh_hz();
    let fps_labels = fps_limit_labels(monitor_hz);
    let fps_current = match s.fps_limit {
        Some(fps) => fps.to_string(),
        None => fps_monitor_label(monitor_hz),
    };
    col()
        .key("settings-preferences")
        .gap(20.0)
        .child(settings_heading(
            "Preferences",
            "How the board behaves while you play.",
        ))
        .child(Divider::horizontal().build(k).key("pref-rule"))
        .child(
            row()
                .key("polyphonic-row")
                .w_full()
                .justify_between()
                .items_center()
                .gap(24.0)
                .pt(4.0)
                .child(
                    col()
                        .key("polyphonic-text")
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            text("Overlapping sounds")
                                .key("polyphonic-title")
                                .font(type_::BODY_MEDIUM)
                                .color(p().ink),
                        )
                        .child(
                            text("A new pad plays on top of the one already on air instead of interrupting it, so a sting can sit under a voice or two clips can run together. Triggering the same pad again restarts it; stop or Esc still silences everything.")
                                .key("polyphonic-desc")
                                .font(TextStyle::new(14.0, 400.0).lh(20.0))
                                .color(p().ink_muted)
                                .wrap()
                                .max_w(640.0),
                        ),
                )
                .child(
                    row()
                        .key("polyphonic-control")
                        .gap(12.0)
                        .items_center()
                        .child(
                            text(if on { "ON" } else { "OFF" })
                                .key("polyphonic-state")
                                .font(type_::MONO_SMALL)
                                .color(if on { p().green } else { p().ink_muted }),
                        )
                        .child(
                            Switch::new(on)
                                .label("Play pads on top of each other")
                                .hide_label()
                                .on_toggle(|s: &mut SoundboardApp| {
                                    let next = !s.polyphonic;
                                    s.toggle_polyphonic(next);
                                })
                                .build(k)
                                .key("polyphonic-switch"),
                        ),
                ),
        )
        .child(
            row()
                .key("fps-limit-row")
                .w_full()
                .justify_between()
                .items_center()
                .gap(24.0)
                .pt(4.0)
                .child(
                    col()
                        .key("fps-limit-text")
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            text("Frame rate limit")
                                .key("fps-limit-title")
                                .font(type_::BODY_MEDIUM)
                                .color(p().ink),
                        )
                        .child(
                            text("Caps how often the interface refreshes while sound plays — meters and seek bar included. The default follows your monitor's refresh rate; lower it to spend less CPU while a clip is on air.")
                                .key("fps-limit-desc")
                                .font(TextStyle::new(14.0, 400.0).lh(20.0))
                                .color(p().ink_muted)
                                .wrap()
                                .max_w(640.0),
                        ),
                )
                .child(
                    // No `.key(...)` after `build`: the trigger must keep the
                    // `{key}-trigger` key the listbox anchors to.
                    Select::new("fps-limit", &fps_labels)
                        .appearance(rune_kit::SelectAppearance::Field)
                        .label("Frame rate limit")
                        .width(196.0)
                        .current(Some(fps_current.as_str()))
                        .open_state(&s.fps_picker, |s: &mut SoundboardApp| &mut s.fps_picker)
                        .on_choose(move |s: &mut SoundboardApp, v: &str, _| {
                            if let Some(limit) = fps_from_label(v, monitor_hz) {
                                s.set_fps_limit(limit);
                            }
                        })
                        .build(k, layer),
                ),
        )
}

fn render_settings_about(s: &SoundboardApp, k: &Kit) -> El {
    let release = s.latest_release.as_ref();
    let latest_text = release
        .map(|r| format!("v{}", r.version))
        .unwrap_or_else(|| "—".into());
    let latest_color = match release {
        Some(r) if r.is_newer() => p().green,
        _ => p().ink,
    };
    let build_text = if cfg!(debug_assertions) {
        "Development"
    } else {
        "Release"
    };
    let build_color = if cfg!(debug_assertions) {
        p().amber
    } else {
        p().ink
    };

    let (status_text, status_color): (String, Color) = if s.checking_updates {
        (
            "Checking GitHub for the latest release…".into(),
            p().ink_muted,
        )
    } else if let Some(error) = &s.update_check_error {
        (error.clone(), p().signal)
    } else {
        match release {
            Some(r) if r.is_newer() && r.setup.is_some() => (
                format!(
                    "v{} is ready: download it and the setup does the rest.",
                    r.version
                ),
                p().green,
            ),
            Some(r) if r.is_newer() => (
                format!("v{} is published without a Windows setup.", r.version),
                p().amber,
            ),
            Some(_) => (
                format!(
                    "You are on the latest release, v{}.",
                    crate::update::CURRENT_VERSION
                ),
                p().ink_muted,
            ),
            None => ("No release found on GitHub yet.".into(), p().ink_muted),
        }
    };

    let notes_meta = match release {
        Some(r) => match &r.published_at {
            Some(date) if date.len() >= 10 => {
                format!("v{} · published {}", r.version, &date[..10])
            }
            _ => format!("v{}", r.version),
        },
        None => "Nothing to show yet".to_string(),
    };

    let notes_body: El = match release {
        None if s.checking_updates => row()
            .key("checking-row")
            .gap(8.0)
            .items_center()
            .child(Spinner::new().size(14.0).build(k).key("checking-spinner"))
            .child(settings_placeholder("Checking GitHub…", p().ink_muted)),
        None if s.update_check_error.is_some() => settings_placeholder(
            s.update_check_error.as_deref().unwrap_or_default(),
            p().signal,
        ),
        None => settings_placeholder(
            "No published release to read. Publish one on GitHub and press Check for updates.",
            p().ink_muted,
        ),
        Some(r) if r.notes.trim().is_empty() => {
            settings_placeholder("This release has no notes.", p().ink_muted)
        }
        Some(r) => release_notes_body(&r.notes),
    };

    let mut updates_card = Card::new()
        .accent(p().blue)
        .title("Updates", Some(&ic::DOWNLOAD))
        .child(
            row()
                .key("about-facts")
                .gap(32.0)
                .pt(4.0)
                .child(
                    col()
                        .key("fact-latest")
                        .gap(4.0)
                        .child(field_label("LATEST"))
                        .child(
                            text(latest_text)
                                .key("latest-value")
                                .font(TextStyle::new(14.0, 400.0).mono())
                                .color(latest_color),
                        ),
                )
                .child(
                    col()
                        .key("fact-build")
                        .gap(4.0)
                        .child(field_label("BUILD"))
                        .child(
                            text(build_text)
                                .key("build-value")
                                .font(TextStyle::new(14.0, 400.0).mono())
                                .color(build_color),
                        ),
                ),
        )
        .child(
            text(status_text)
                .key("update-status")
                .font(TextStyle::new(14.0, 400.0).lh(20.0))
                .color(status_color)
                .wrap()
                .w_full(),
        );
    if let Some(error) = &s.update_error {
        updates_card = updates_card.child(
            Callout::danger()
                .description(error.clone())
                .build(k)
                .key("update-error-box"),
        );
    }
    let version_block = updates_card
        .action(
            Button::new(if s.checking_updates {
                "Checking…"
            } else {
                "Check for updates"
            })
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .icon(&ic::REFRESH)
            .disabled(s.checking_updates || s.update_downloading)
            .on_press(|s: &mut SoundboardApp, _: &mut Tx| s.check_updates())
            .build(k)
            .key("check-updates"),
        )
        .action(
            Button::new(if s.update_downloading {
                "Downloading…"
            } else {
                "Install update"
            })
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .icon(&ic::CIRCLE_CHECK)
            .disabled(!(s.available_update.is_some() && !s.update_downloading))
            .on_press(|s: &mut SoundboardApp, _: &mut Tx| s.install_update())
            .build(k)
            .key("install-update"),
        )
        .build(k)
        .key("about-version");

    col()
        .key("settings-about")
        .grow(1.0)
        .min_h(0.0)
        .gap(16.0)
        .child(settings_heading(
            &format!("SimpleSoundboard {}", crate::update::CURRENT_TAG),
            "Version, updates, release notes and where the bank is saved.",
        ))
        .child(version_block)
        .child(Divider::horizontal().build(k).key("about-rule"))
        .child(
            col()
                .key("release-notes-block")
                .grow(1.0)
                .min_h(0.0)
                .gap(12.0)
                .pt(4.0)
                .child(
                    row()
                        .key("notes-header")
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(
                            col()
                                .key("notes-meta-stack")
                                .gap(4.0)
                                .child(section_label("RELEASE NOTES", p().ink_muted))
                                .child(
                                    text(notes_meta)
                                        .key("notes-meta")
                                        .font(type_::MONO_SMALL)
                                        .color(p().ink_muted),
                                ),
                        )
                        .child(
                            Button::new("Open on GitHub")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Small)
                                .icon(&ic::SQUARE_ARROW_TOP_RIGHT)
                                .disabled(release.is_none())
                                .on_press(|s: &mut SoundboardApp, tx: &mut Tx| {
                                    s.open_release_page(tx)
                                })
                                .build(k)
                                .key("open-github"),
                        ),
                )
                .child(
                    col()
                        .key("release-notes-scroll")
                        .grow(1.0)
                        .shrink()
                        .min_h(0.0)
                        .w_full()
                        .scroll(ScrollSpec::default())
                        .child(notes_body),
                ),
        )
        .child(
            row()
                .key("settings-file-row")
                .gap(8.0)
                .items_center()
                .child(field_label("SETTINGS FILE"))
                .child(
                    text(match s.state_file_path() {
                        Some(path) => path.to_string_lossy().into_owned(),
                        None => "Not available".into(),
                    })
                    .key("settings-file-path")
                    .font(type_::MONO_SMALL)
                    .color(p().ink_muted)
                    .truncate()
                    .grow(1.0)
                    .shrink(),
                ),
        )
}

fn settings_placeholder(message: &str, color: Color) -> El {
    text(message.to_string())
        .key("settings-placeholder")
        .font(TextStyle::new(14.0, 400.0).lh(20.0))
        .color(color)
        .w_full()
        .wrap()
}

#[derive(Clone, Debug, PartialEq)]
enum ReleaseNoteLine {
    Heading(String),
    Bullet(String),
    Text(String),
}

fn release_note_lines(body: &str) -> Vec<ReleaseNoteLine> {
    let mut out = Vec::new();
    for raw in body.lines() {
        let line = raw.trim();
        if line.is_empty() || line == "---" || line == "***" {
            continue;
        }
        if let Some(rest) = line.strip_prefix('#') {
            out.push(ReleaseNoteLine::Heading(strip_note_markup(rest.trim())));
        } else if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out.push(ReleaseNoteLine::Bullet(strip_note_markup(rest.trim())));
        } else {
            out.push(ReleaseNoteLine::Text(strip_note_markup(line)));
        }
    }
    out
}

fn strip_note_markup(text: &str) -> String {
    text.replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn release_notes_body(body: &str) -> El {
    let mut col_el = col().key("release-notes").w_full().gap(8.0).pb(8.0);
    for (i, line) in release_note_lines(body).into_iter().enumerate() {
        col_el = match line {
            ReleaseNoteLine::Heading(value) => col_el.child(
                el().key(format!("note-heading-{i}"))
                    .w_full()
                    .pt(4.0)
                    .child(
                        text(value)
                            .key("heading")
                            .font(TextStyle::new(11.0, 500.0).mono())
                            .color(p().ink_muted)
                            .wrap(),
                    ),
            ),
            ReleaseNoteLine::Bullet(value) => col_el.child(
                row()
                    .key(format!("note-bullet-{i}"))
                    .w_full()
                    .gap(8.0)
                    .items_start()
                    .child(
                        text("•")
                            .key("bullet-dot")
                            .font(TextStyle::new(14.0, 400.0).lh(20.0))
                            .color(p().ink_muted),
                    )
                    .child(
                        text(value)
                            .key("bullet-text")
                            .font(TextStyle::new(14.0, 400.0).lh(20.0))
                            .color(p().ink)
                            .wrap()
                            .grow(1.0)
                            .shrink(),
                    ),
            ),
            ReleaseNoteLine::Text(value) => col_el.child(
                text(value)
                    .key(format!("note-text-{i}"))
                    .font(TextStyle::new(14.0, 400.0).lh(20.0))
                    .color(p().ink)
                    .w_full()
                    .wrap(),
            ),
        };
    }
    col_el
}

fn render_update_toast(s: &SoundboardApp, k: &Kit) -> Option<El> {
    let update = s.available_update.as_ref()?;
    if s.update_dismissed {
        return None;
    }
    let downloading = s.update_downloading;
    let mut toast = Toast::new(
        "update-toast",
        format!("SimpleSoundboard v{} is now available", update.version),
    )
    .description(if downloading {
        "Downloading the setup… The app will close and reopen automatically.".to_string()
    } else {
        format!(
            "You are on v{}. Download and install the update automatically.",
            crate::update::CURRENT_VERSION
        )
    })
    .wrap_title(true)
    .icon(k, &ic::DOWNLOAD)
    .width(404.0);
    if !downloading {
        toast = toast.on_close(|s: &mut SoundboardApp| s.dismiss_update());
    }
    if let Some(error) = &s.update_error {
        toast = toast.child(
            Callout::danger()
                .description(error.clone())
                .build(k)
                .key("toast-error"),
        );
    }
    let card = toast.child(
        row()
            .key("toast-actions")
            .w_full()
            .justify_end()
            .gap(8.0)
            .child(small_button(
                k,
                "See changes",
                false,
                !downloading,
                |s, _| {
                    s.show_release_notes();
                },
            ))
            .child(
                Button::new(if downloading {
                    "Downloading…"
                } else {
                    "Update now"
                })
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .disabled(downloading)
                .on_press(|s: &mut SoundboardApp, _: &mut Tx| s.install_update())
                .build(k)
                .key("toast-install"),
            ),
    );
    Some(
        el().key("update-toast-anchor")
            .pin(None, None, Some(24.0), Some(TRANSPORT_H + 16.0))
            .child(card.build(k)),
    )
}

fn render_shortcut_capture(s: &SoundboardApp, k: &Kit, layer: &mut Vec<El>) {
    let Some(target) = s.shortcut_target else {
        return;
    };
    let Some(sound) = s.sounds.iter().find(|sound| sound.id == target) else {
        return;
    };
    let title = sound.title.clone();
    // The keystrokes themselves are still consumed by the app-level capture
    // hook (`on_key_capture`), which runs ahead of the dialog's focus trap;
    // the dialog owns the modal surface, scrim and Escape/outside dismissal.
    let mut dialog = Dialog::new(
        "shortcut-capture",
        format!("Press the shortcut for “{title}”"),
    )
    .open(true)
    .modal(true)
    .fit()
    .width(480.0)
    .description("Ctrl or Alt + key, or F1–F12 · Esc to cancel")
    .click_outside(true)
    .close_button(false)
    .on_close_tx(|s: &mut SoundboardApp, _: &mut Tx| s.cancel_shortcut_capture())
    .footer(
        row().key("shortcut-actions").w_full().justify_end().child(
            small_button(k, "Cancel", false, true, |s, _| {
                s.cancel_shortcut_capture();
            })
            .key("shortcut-cancel"),
        ),
    );
    if let Some(error) = &s.shortcut_error {
        dialog = dialog.child(
            Callout::danger()
                .description(error.clone())
                .build(k)
                .key("shortcut-error"),
        );
    }
    dialog.build(k, layer);
}

fn render_pad_menu(s: &SoundboardApp, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    let menu = s.menu?;
    let sound = s.sounds.iter().find(|sound| sound.id == menu.sound_id)?;
    let renaming = s.rename_target.is_some();
    let trim_open = s.trim_target.is_some();
    let has_shortcut = sound.shortcut.is_some();
    let id = menu.sound_id;
    let set_label: &'static str = if has_shortcut {
        "Change shortcut…"
    } else {
        "Set shortcut…"
    };
    // The tiles own the secondary press and store it in `s.menu`; the kit
    // context menu anchors (and flips inside the viewport) from that point
    // itself. The trigger it returns is a placeholder we park out of flow —
    // the pads are the real surface it opens over.
    let trigger = el().key("pad-menu-trigger").size(1.0, 1.0);
    let trigger = context_menu("pad", trigger, Some(menu.point))
        .on_close(|s: &mut SoundboardApp| s.menu = None)
        .item(
            MenuItem::new(set_label)
                .key("menu-set-shortcut")
                .icon(&ic::KEYBOARD)
                .disabled(trim_open || renaming)
                .on_select(move |s: &mut SoundboardApp| {
                    s.menu = None;
                    s.begin_shortcut_capture(id);
                }),
        )
        .item(
            MenuItem::new("Clear shortcut")
                .key("menu-clear-shortcut")
                .disabled(!has_shortcut || trim_open || renaming)
                .on_select(move |s: &mut SoundboardApp| {
                    s.menu = None;
                    s.clear_shortcut(id);
                }),
        )
        .separator()
        .item(
            MenuItem::new("Rename")
                .key("menu-rename")
                .icon(&ic::EDIT)
                .disabled(trim_open)
                .on_select(move |s: &mut SoundboardApp| {
                    s.menu = None;
                    s.begin_rename(id);
                }),
        )
        .item(
            MenuItem::new("Trim")
                .key("menu-trim")
                .icon(&theme::icons::SCISSORS)
                .disabled(!sound.is_ready())
                .on_select(move |s: &mut SoundboardApp| {
                    s.menu = None;
                    s.open_trim_for(id);
                }),
        )
        .separator()
        .item(
            MenuItem::new("Delete")
                .key("menu-delete")
                .icon(&ic::TRASH)
                .danger(true)
                .on_select(move |s: &mut SoundboardApp| {
                    s.menu = None;
                    s.remove_sound(id);
                }),
        )
        .build(k, layer);
    Some(trigger.absolute(0.0, 0.0))
}

fn render_notification(s: &SoundboardApp, k: &Kit) -> Option<El> {
    let (message, _) = s.toast.as_ref()?;
    Some(
        el().key("notification-anchor")
            .pin(None, Some(76.0), Some(24.0), None)
            .child(
                Toast::new("notification", message.clone())
                    .wrap_title(true)
                    .icon(k, &ic::CIRCLE_CHECK)
                    .build(k),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        ReleaseNoteLine, fit_peaks, peak_bars, placeholder_waveform, release_note_lines,
        waveform_bar_capacity,
    };

    #[test]
    fn release_notes_split_headings_bullets_and_text() {
        let body = "# What's new\n\n- **Bold** item\nplain `code` line\n---\n* second\n";
        let lines = release_note_lines(body);
        assert_eq!(
            lines,
            vec![
                ReleaseNoteLine::Heading("What's new".into()),
                ReleaseNoteLine::Bullet("Bold item".into()),
                ReleaseNoteLine::Text("plain code line".into()),
                ReleaseNoteLine::Bullet("second".into()),
            ]
        );
    }

    #[test]
    fn fit_peaks_pools_neighbours_and_keeps_the_loudest() {
        assert_eq!(fit_peaks(&[], 4), Vec::<f32>::new());
        assert_eq!(fit_peaks(&[0.5], 0), Vec::<f32>::new());
        assert_eq!(fit_peaks(&[0.1, 0.2], 4), vec![0.1, 0.2]);
        assert_eq!(fit_peaks(&[0.1, 0.9, 0.2, 0.3], 2), vec![0.9, 0.3]);
    }

    #[test]
    fn narrow_pads_fit_the_waveform_inside_the_tile() {
        assert_eq!(waveform_bar_capacity(256.0), 45);
        assert!(waveform_bar_capacity(600.0) >= 48);
        assert_eq!(waveform_bar_capacity(10.0), 1);
    }

    #[test]
    fn wide_pads_have_room_for_every_bar() {
        // Fewer source peaks than the capacity: kept as-is, one bar each.
        let peaks = fit_peaks(&placeholder_waveform(), waveform_bar_capacity(800.0));
        assert_eq!(peaks.len(), placeholder_waveform().len());
        assert!(waveform_bar_capacity(800.0) >= 48);
    }

    #[test]
    fn trim_peaks_only_read_the_visible_slice() {
        // Interleaved stereo: 100 frames, loud (1.0) everywhere.
        let samples = [1.0f32, 1.0].repeat(100);
        let peaks = peak_bars(&samples, 10, 0.25, 0.75);
        assert_eq!(peaks.len(), 10);
        assert!(peaks.iter().all(|peak| (*peak - 1.0).abs() < 0.001));
        // A silent first half reads silent in the first slice.
        let mut samples = [1.0f32, 1.0].repeat(100);
        for sample in &mut samples[..100] {
            *sample = 0.0;
        }
        let peaks = peak_bars(&samples, 4, 0.0, 0.5);
        assert!(peaks.iter().all(|peak| *peak == 0.0));
        // The empty slice at the very end yields nothing.
        assert!(peak_bars(&samples, 4, 1.0, 1.0).is_empty());
    }

    use crate::app::SoundboardApp;
    use crate::audio::DecodedSound;
    use crate::model::Sound;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};
    use std::path::PathBuf;
    use std::sync::Arc;

    fn tone() -> DecodedSound {
        let frames = 48_000 * 2;
        DecodedSound {
            samples: Arc::from(vec![0.25f32; frames * 2].into_boxed_slice()),
            sample_rate: 48_000,
            duration: 2.0,
            full_duration: 2.0,
            waveform: Arc::from(vec![0.5f32; 48].into_boxed_slice()),
        }
    }

    /// Point APPDATA at a scratch directory once per test process, so the
    /// save paths exercised by playback/edits never touch a real profile.
    fn test_appdata() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let root = std::env::temp_dir().join("simple-soundboard-appdata-test");
            // SAFETY: set once, before any test_app() construction, and only
            // ever to this scratch root.
            unsafe {
                std::env::set_var("APPDATA", &root);
            }
        });
    }

    fn test_app() -> SoundboardApp {
        test_appdata();
        let mut app = SoundboardApp::for_test();
        for (index, title) in ["Air horn", "Second pad"].iter().enumerate() {
            let mut sound = Sound::with_id(
                100 + index as u64,
                PathBuf::from(format!("clip{index}.mp3")),
                1.0,
            );
            sound.title = (*title).to_string();
            sound.set_source(Arc::new(tone()));
            app.sounds.push(sound);
        }
        app.selected_id = Some(100);
        // Pretend a device is chosen so playback paths run without hardware.
        app.output_device = Some("Test output".into());
        app
    }

    fn runtime(app: SoundboardApp) -> Runtime<SoundboardApp> {
        let mut rt = Runtime::new(
            app,
            super::super::view,
            (1280.0, 860.0),
            Env::new(true, 1.0),
        );
        rt.poll = Some(crate::app::poll);
        rt.frame(0.0);
        rt
    }

    fn rect(rt: &Runtime<SoundboardApp>, key: &str) -> [f32; 4] {
        rt.presented(key)
            .unwrap_or_else(|| panic!("no element {key}"))
            .0
    }

    fn tap(rt: &mut Runtime<SoundboardApp>, x: f32, y: f32) {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    #[test]
    fn tapping_a_pad_puts_it_on_air() {
        let mut rt = runtime(test_app());
        let tile = rect(&rt, "tile-100");
        tap(&mut rt, tile[0] + 30.0, tile[1] + 120.0);
        rt.frame(0.0);
        let transport = rt.state.transport.as_ref().expect("on air");
        assert_eq!(transport.sound_id, 100);
        assert_eq!(rt.state.selected_id, Some(100));
    }

    #[test]
    fn clicking_the_waveform_seeks_the_clip_on_air() {
        let mut rt = runtime(test_app());
        rt.update(|s, _| s.play_sound(100));
        rt.frame(0.0);
        assert!(rt.state.transport.is_some());
        let wave = rect(&rt, "waveform-100");
        tap(&mut rt, wave[0] + wave[2] * 0.75, wave[1] + wave[3] * 0.5);
        rt.frame(0.0);
        let position = rt.state.transport.as_ref().expect("still on air").position;
        assert!(position > 1.0, "seek to ~1.5s of 2s, got {position}");
    }

    #[test]
    fn trim_editor_drags_its_handles() {
        let mut rt = runtime(test_app());
        rt.update(|s, _| s.open_trim_for(100));
        for i in 0..5 {
            rt.frame(i as f64 / 60.0);
        }
        assert_eq!(rt.state.trim_target, Some(100));
        let wave = rect(&rt, "trim-waveform");
        let start_x = wave[0] + 6.0;
        let y = wave[1] + wave[3] * 0.5;
        rt.pointer_down(start_x, y);
        rt.pointer_move(wave[0] + wave[2] * 0.3, y);
        rt.pointer_up(wave[0] + wave[2] * 0.3, y);
        rt.frame(0.0);
        assert!(
            rt.state.trim_start_pct > 5.0,
            "start handle moved, got {}",
            rt.state.trim_start_pct
        );
    }

    #[test]
    fn trim_wheel_zooms_with_ctrl_and_pans_without() {
        let mut rt = runtime(test_app());
        rt.update(|s, _| s.open_trim_for(100));
        for i in 0..5 {
            rt.frame(i as f64 / 60.0);
        }
        let wave = rect(&rt, "trim-waveform");
        let (cx, cy) = (wave[0] + wave[2] / 2.0, wave[1] + wave[3] / 2.0);
        rt.wheel_event(rune::WheelEvent::new(0.0, -120.0).at(cx, cy).mods(Mods {
            ctrl: true,
            ..Mods::default()
        }));
        rt.frame(0.0);
        let span = rt.state.trim_view_span_pct();
        assert!(span < 99.0, "ctrl+wheel zoomed in, span {span}");
        let start = rt.state.trim_view_start_pct;
        rt.wheel_event(rune::WheelEvent::new(0.0, 120.0).at(cx, cy));
        rt.frame(0.0);
        assert!(
            rt.state.trim_view_start_pct > start,
            "plain wheel panned forward: {} -> {}",
            start,
            rt.state.trim_view_start_pct
        );
    }

    #[test]
    fn reorder_drag_moves_the_pad() {
        let mut rt = runtime(test_app());
        let first = rect(&rt, "tile-100");
        let second = rect(&rt, "tile-101");
        let handle = rect(&rt, "drag-handle");
        let (hx, hy) = (handle[0] + handle[2] / 2.0, handle[1] + handle[3] / 2.0);
        rt.pointer_down(hx, hy);
        rt.pointer_move(second[0] + second[2] * 0.5, second[1] + second[3] * 0.5);
        rt.frame(0.0);
        // The ghost rides the overlay layer during the drag, above the pads.
        let ghost = rect(&rt, "drag-ghost");
        assert!(
            ghost[0] >= 0.0 && ghost[1] >= 0.0,
            "ghost stays inside the window: {ghost:?}"
        );
        rt.pointer_up(second[0] + second[2] * 0.5, second[1] + second[3] * 0.5);
        rt.frame(0.0);
        assert_eq!(rt.state.sounds[0].id, 101, "second pad moved first");
        assert_eq!(rt.state.sounds[1].id, 100);
        let _ = first;
    }

    #[test]
    fn side_rails_change_the_page() {
        let mut rt = runtime(test_app());
        rt.update(|s, _| s.page_size = super::super::PageSize::Fixed(1));
        for i in 0..30 {
            rt.frame(i as f64 / 60.0);
        }
        // One pad per page: the rails flank the grid, the old footer is gone.
        // `find` (unlike `presented`) ignores elements on their way out.
        assert!(rt.find("page-prev").is_some());
        assert!(rt.find("page-next").is_some());
        assert!(rt.find("page-label").is_some());
        assert!(rt.find("showing").is_none());
        assert!(rt.find("pagination").is_none());
        assert!(rt.find("tile-100").is_some());
        assert!(rt.find("tile-101").is_none());
        let next = rect(&rt, "page-next");
        tap(&mut rt, next[0] + next[2] / 2.0, next[1] + next[3] / 2.0);
        assert_eq!(rt.state.page, 1);
        assert!(rt.find("tile-101").is_some());
        let prev = rect(&rt, "page-prev");
        tap(&mut rt, prev[0] + prev[2] / 2.0, prev[1] + prev[3] / 2.0);
        assert_eq!(rt.state.page, 0);
        assert!(rt.find("tile-100").is_some());
    }

    #[test]
    fn infinite_page_size_shows_every_pad_without_rails() {
        let mut rt = runtime(test_app());
        rt.update(|s, _| s.page_size = super::super::PageSize::Infinite);
        for i in 0..30 {
            rt.frame(i as f64 / 60.0);
        }
        assert!(rt.find("tile-100").is_some());
        assert!(rt.find("tile-101").is_some());
        assert!(rt.find("page-prev").is_none());
        assert!(rt.find("page-next").is_none());
        assert!(rt.find("page-label").is_none());
        // The per-page select lives in the toolbar next to Add sounds.
        assert!(rt.presented("page-size-trigger").is_some());
        assert!(rt.presented("add-sounds").is_some());
    }

    #[test]
    fn infinite_mode_lays_out_pads_past_the_fold_for_the_scrollbar() {
        let mut rt = runtime(test_app());
        rt.update(|s, _| {
            s.page_size = super::super::PageSize::Infinite;
            for i in 0..30 {
                let mut extra = s.sounds[0].clone();
                extra.id = 200 + i;
                extra.title = format!("Extra pad {i}");
                s.sounds.push(extra);
            }
        });
        for i in 0..30 {
            rt.frame(i as f64 / 60.0);
        }
        // The grid overflows the pane (the scrollbar's cue): the last pad is
        // laid out well below the first row, inside the scroll viewport.
        let first = rect(&rt, "tile-100");
        let last = rt
            .find("tile-229")
            .expect("last pad laid out in the overflow");
        assert!(
            last.1 > first[1] + first[3],
            "last pad {last:?} sits below the first row {first:?}"
        );
        assert!(rt.presented("grid-scroll").is_some());
    }

    #[test]
    fn player_floats_without_pane_dividers() {
        let rt = runtime(test_app());
        // Floating player card, no hairlines between the panes.
        assert!(rt.find("transport-card").is_some());
        assert!(rt.find("transport-rule").is_none());
        assert!(rt.find("routing-rule").is_none());
        let card = rect(&rt, "transport-card");
        let transport = rect(&rt, "transport");
        assert!(card[0] > transport[0], "card is inset from the left edge");
        assert!(
            card[0] + card[2] < transport[0] + transport[2],
            "card is inset from the right edge"
        );
    }

    #[test]
    fn panes_float_and_page_buttons_sit_inward_on_discs() {
        let mut rt = runtime(test_app());
        rt.update(|s, _| s.page_size = super::super::PageSize::Fixed(1));
        for i in 0..30 {
            rt.frame(i as f64 / 60.0);
        }
        // The pads and routing panes are detached cards over the canvas,
        // with a clear gap between them and margins from the window edges.
        let root = rect(&rt, "root");
        let library = rect(&rt, "library");
        let routing = rect(&rt, "routing");
        assert!(
            library[0] > root[0] + 8.0,
            "pads pane inset from the left edge"
        );
        assert!(
            library[0] + library[2] < routing[0] - 4.0,
            "a gap separates the pads and routing panes"
        );
        assert!(
            routing[0] + routing[2] < root[0] + root[2] - 8.0,
            "routing pane inset from the right edge"
        );
        // Each page button rides a filled disc flush with the grid side of
        // its rail: centres sit past the rail midpoint, toward the pads.
        let prev_bg = rect(&rt, "page-prev-bg");
        let next_bg = rect(&rt, "page-next-bg");
        let library_right = library[0] + library[2];
        assert!(
            prev_bg[0] + prev_bg[2] / 2.0 > library[0] + 24.0,
            "previous-page disc moved inward from the left edge"
        );
        assert!(
            next_bg[0] + next_bg[2] / 2.0 < library_right - 24.0,
            "next-page disc moved inward from the right edge"
        );
        // The settings page floats the same way.
        rt.update(|s, _| s.toggle_settings());
        for i in 0..30 {
            rt.frame(i as f64 / 60.0);
        }
        let pane = rect(&rt, "settings-pane");
        let settings = rect(&rt, "settings");
        assert!(
            settings[0] > pane[0] + 8.0,
            "settings card inset in its pane"
        );
        assert!(
            settings[0] + settings[2] < pane[0] + pane[2] - 8.0,
            "settings card inset from the pane's right edge"
        );
    }

    #[test]
    fn eq_opens_in_a_popup_without_growing_the_tile() {
        let mut rt = runtime(test_app());
        // Closed: no popup content, and both pads keep the standard height.
        assert!(rt.find("eq-100-content").is_none());
        let grown = rect(&rt, "tile-100");
        let plain = rect(&rt, "tile-101");
        assert_eq!(grown[3], plain[3], "tiles start at the standard height");

        let button = rect(&rt, "eq-button-100");
        tap(
            &mut rt,
            button[0] + button[2] / 2.0,
            button[1] + button[3] / 2.0,
        );
        assert_eq!(rt.state.eq_panel, Some(100));
        for i in 0..30 {
            rt.frame(i as f64 / 60.0);
        }
        // The popup carries the graph and overlays the board: the pad
        // itself did not grow to make room for it.
        assert!(rt.find("eq-100-content").is_some());
        assert!(rt.find("eq-graph").is_some());
        assert_eq!(
            rect(&rt, "tile-100")[3],
            plain[3],
            "the EQ popup does not grow its pad"
        );

        // Dragging the focused (1 kHz) node up boosts it, inside the popup.
        let graph = rect(&rt, "eq-graph");
        let node_x = graph[0] + graph[2] * 0.537;
        let node_y = graph[1] + graph[3] * 0.5;
        rt.pointer_down(node_x, node_y);
        rt.pointer_move(node_x, node_y - 24.0);
        rt.pointer_up(node_x, node_y - 24.0);
        rt.frame(0.0);
        assert!(
            rt.state.sounds[0].eq[2].gain_db > 1.0,
            "node drag boosted the band, got {}",
            rt.state.sounds[0].eq[2].gain_db
        );

        // Pressing outside the popup dismisses it, like a native popover.
        tap(&mut rt, 640.0, 760.0);
        for i in 0..30 {
            rt.frame(i as f64 / 60.0);
        }
        assert_eq!(rt.state.eq_panel, None, "outside press closed the popup");
        assert!(rt.find("eq-100-content").is_none());

        // Reopen, then Escape closes the popup (and only the popup).
        let button = rect(&rt, "eq-button-100");
        tap(
            &mut rt,
            button[0] + button[2] / 2.0,
            button[1] + button[3] / 2.0,
        );
        assert_eq!(rt.state.eq_panel, Some(100));
        let esc = KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        };
        rt.update(|s, tx| {
            crate::app::on_key_capture(s, &esc, tx);
        });
        for i in 0..30 {
            rt.frame(i as f64 / 60.0);
        }
        assert_eq!(rt.state.eq_panel, None);
        assert!(rt.find("eq-100-content").is_none());
    }

    #[test]
    fn rename_editor_commits_on_enter() {
        let mut rt = runtime(test_app());
        rt.update(|s, tx| {
            s.begin_rename(100);
            tx.focus_when_shown("rename-input-100", false);
        });
        rt.frame(0.0);
        rt.frame(0.0);
        for ch in "!".chars() {
            rt.key(KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            });
            rt.frame(0.0);
        }
        assert!(
            rt.state.rename_edit.text.contains('!'),
            "typed into rename field, got {:?}",
            rt.state.rename_edit.text
        );
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.rename_target, None);
        assert!(rt.state.sounds[0].title.ends_with('!'));
    }

    #[test]
    fn shortcut_capture_assigns_a_pad_shortcut() {
        let mut rt = runtime(test_app());
        rt.update(|s, _| s.begin_shortcut_capture(101));
        rt.frame(0.0);
        let ev = KeyEvent {
            key: Key::Command('1'),
            mods: Mods {
                ctrl: true,
                alt: true,
                ..Mods::default()
            },
        };
        let consumed = std::cell::Cell::new(false);
        rt.update(|s, tx| consumed.set(crate::app::on_key_capture(s, &ev, tx)));
        assert!(consumed.get());
        rt.frame(0.0);
        assert_eq!(rt.state.shortcut_target, None);
        assert_eq!(
            rt.state.sounds[1].shortcut.as_ref().map(|s| s.label()),
            Some("Ctrl+Alt+1".to_string())
        );
    }

    #[test]
    fn global_keys_drive_playback_and_escape_stops() {
        let mut rt = runtime(test_app());
        let play = KeyEvent {
            key: Key::Command('p'),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        };
        rt.update(|s, tx| {
            crate::app::on_key_capture(s, &play, tx);
        });
        rt.frame(0.0);
        assert!(
            rt.state.transport.is_some(),
            "Ctrl+P started the selected pad"
        );
        let esc = KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        };
        rt.update(|s, tx| {
            crate::app::on_key_capture(s, &esc, tx);
        });
        rt.frame(0.0);
        assert!(rt.state.transport.is_none(), "Escape stopped playback");
    }

    #[test]
    fn search_filters_pads_as_you_type() {
        let mut rt = runtime(test_app());
        rt.update(|_s, tx| {
            tx.focus("search-input", false);
        });
        rt.frame(0.0);
        rt.frame(0.0);
        for ch in "second".chars() {
            rt.key(KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            });
            rt.frame(0.0);
        }
        assert_eq!(rt.state.search_query, "second");
        assert_eq!(rt.state.filtered_sound_indices(), vec![1]);
    }

    #[test]
    fn context_menu_opens_the_trim_editor() {
        let mut rt = runtime(test_app());
        let tile = rect(&rt, "tile-100");
        let (x, y) = (tile[0] + 40.0, tile[1] + 60.0);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.0);
        assert!(rt.presented("pad-menu").is_some(), "context menu shown");
        assert_eq!(rt.state.selected_id, Some(100));
        let item = rect(&rt, "menu-trim");
        tap(&mut rt, item[0] + item[2] / 2.0, item[1] + item[3] / 2.0);
        assert_eq!(rt.state.trim_target, Some(100));
        assert!(rt.state.menu.is_none());
    }

    #[test]
    fn dragging_the_volume_slider_changes_the_pad_volume() {
        let mut rt = runtime(test_app());
        let slider = rect(&rt, "volume-100");
        let y = slider[1] + slider[3] / 2.0;
        rt.pointer_down(slider[0] + slider[2] * 0.9, y);
        rt.pointer_move(slider[0] + slider[2] * 0.25, y);
        rt.pointer_up(slider[0] + slider[2] * 0.25, y);
        rt.frame(0.0);
        let volume = rt.state.sounds[0].volume;
        assert!(
            volume > 0.05 && volume < 0.6,
            "volume dragged down from 1.0, got {volume}"
        );
    }

    #[test]
    fn settings_page_opens_from_the_hamburger_menu() {
        let mut rt = runtime(test_app());
        let burger = rect(&rt, "hamburger");
        tap(
            &mut rt,
            burger[0] + burger[2] / 2.0,
            burger[1] + burger[3] / 2.0,
        );
        assert!(rt.state.nav_menu_open);
        for i in 0..30 {
            rt.frame(i as f64 / 60.0);
        }
        let item = rect(&rt, "nav-settings");
        tap(&mut rt, item[0] + item[2] / 2.0, item[1] + item[3] / 2.0);
        assert!(rt.state.settings_open);
        assert!(!rt.state.nav_menu_open);
        assert!(rt.presented("settings-panel").is_some());
        // The settings page keeps its own category sidebar.
        assert!(rt.presented("settings-nav-preferences").is_some());
        assert!(rt.presented("settings-nav-about").is_some());
    }
}
