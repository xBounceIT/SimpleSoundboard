use std::{cell::Cell, rc::Rc};

use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
    button::ButtonCustomVariant,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    menu::{ContextMenuExt as _, PopupMenuItem},
    popover::Popover,
    scroll::ScrollableElement as _,
    select::Select,
    slider::Slider,
    switch::Switch,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    Anchor, AnimationExt as _, AnyElement, App, AppContext as _, Bounds, ClickEvent, CursorStyle,
    ExternalPaths, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Pixels,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder,
    Render, ScrollDelta, ScrollEvent, SharedString, SpringAnimation, SpringConfig,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, WindowControlArea, canvas,
    div, point, prelude::FluentBuilder as _, px, quad, relative, rems, size, transparent_black,
};

use super::{
    FULL_TRIM_VIEW_TOLERANCE_PCT, MIN_TRIM_VIEW_SPAN_PCT, ROUTING_PANEL_WIDTH_REM,
    SIDEBAR_WIDTH_REM, SettingsSection, SoundboardApp, TrimDrag, trim_fraction_to_pct,
    trim_pct_to_fraction,
};
use crate::{
    model::{
        EqBand, EqBands, Sound, SoundId, SoundStatus, EQ_MAX_FREQ, EQ_MAX_GAIN_DB, EQ_MIN_FREQ,
        EQ_MIN_GAIN_DB, default_eq_bands, format_duration, format_eq_frequency, format_eq_gain,
        format_percent, format_playback_speed, format_time_precise, normalize_peak, peak_to_db,
    },
    theme::{BODY_FONT, DISPLAY_FONT, MONO_FONT, Palette, palette},
    update,
};

impl Render for SoundboardApp {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        let p = palette();
        let content = if self.settings_open {
            self.render_settings(cx)
        } else {
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .items_stretch()
                .child(self.render_library(window, cx))
                .child(self.render_routing(cx))
                .into_any_element()
        };
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_stretch()
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .items_stretch()
                    .child(content),
            );
        let toast = if self.settings_open {
            div().into_any_element()
        } else {
            self.render_update_toast(cx)
        };

        div()
            .id("soundboard")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.paper)
            .text_color(p.ink)
            .font_family(BODY_FONT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_play_pause_action))
            .on_action(cx.listener(Self::on_stop_action))
            .on_action(cx.listener(Self::on_next_action))
            .on_action(cx.listener(Self::on_previous_action))
            .on_action(cx.listener(Self::on_add_action))
            .on_action(cx.listener(Self::on_loop_action))
            .on_action(cx.listener(Self::on_focus_search))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_shortcut_key(event, window, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.add_paths(paths.0.to_vec(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.close_volume_edit_outside(event.position, window, cx);
                }),
            )
            .child(self.render_title_bar(window, cx))
            .child(body)
            .child(self.render_transport(cx))
            .child(toast)
            .child(self.render_shortcut_capture(cx))
    }
}

impl SoundboardApp {
    fn render_sidebar(&mut self, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let p = palette();
        let board_active = !self.settings_open;
        let settings_active = self.settings_open;
        let update_available = self.available_update.is_some();

        let board = sidebar_nav_button(
            cx,
            "nav-board",
            AppIcon::LayoutGrid,
            "BOARD",
            board_active,
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx)));

        let settings = sidebar_nav_button(
            cx,
            "open-settings",
            AppIcon::Settings,
            "SETTINGS",
            settings_active,
            update_available,
        )
        .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx)));

        v_flex()
            .id("sidebar")
            .w(rems(SIDEBAR_WIDTH_REM))
            .h_full()
            .flex_shrink_0()
            .items_center()
            .py_3()
            .gap_2()
            .bg(p.console)
            .border_r_1()
            .border_color(p.console_line)
            .child(board)
            .child(div().flex_1())
            .child(settings)
    }

    fn render_shortcut_capture(&self, cx: &mut gpui_kit::Context<Self>) -> AnyElement {
        let p = palette();
        let Some(id) = self.shortcut_target else {
            return div().into_any_element();
        };
        let Some(sound) = self.sounds.iter().find(|sound| sound.id == id) else {
            return div().into_any_element();
        };

        div()
            .absolute()
            .top(px(76.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                h_flex()
                    .w(px(520.0))
                    .items_start()
                    .gap_3()
                    .p_3()
                    .rounded(cx.theme().radius_lg)
                    .border_1()
                    .border_color(p.amber.opacity(0.7))
                    .bg(p.paper_mid)
                    .shadow_lg()
                    .child(Icon::new(AppIcon::Keyboard).size_5().text_color(p.amber))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(p.amber)
                                    .child("KEYBOARD SHORTCUT"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(DISPLAY_FONT)
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.cream)
                                    .child(format!("Press the shortcut for “{}”", sound.title)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .line_height(relative(1.4))
                                    .text_color(p.ink_muted)
                                    .child("Ctrl or Alt + key, or F1–F12 · Esc to cancel"),
                            )
                            .when_some(self.shortcut_error.as_ref(), |this, error| {
                                this.child(
                                    div()
                                        .rounded(cx.theme().radius)
                                        .bg(p.signal_soft)
                                        .px_2()
                                        .py_1()
                                        .text_xs()
                                        .text_color(p.cream)
                                        .child(error.clone()),
                                )
                            }),
                    )
                    .child(
                        Button::new("cancel-shortcut")
                            .label("Cancel")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_shortcut_capture(cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_update_toast(&self, cx: &mut gpui_kit::Context<Self>) -> AnyElement {
        let p = palette();
        let Some(available) = self.available_update.as_ref() else {
            return div().into_any_element();
        };
        if self.update_dismissed {
            return div().into_any_element();
        }

        let downloading = self.update_downloading;
        let close = Button::new("dismiss-update")
            .icon(Icon::new(AppIcon::X))
            .small()
            .ghost()
            .accessibility_label("Dismiss update notification")
            .disabled(downloading)
            .on_click(cx.listener(|this, _, _, cx| this.dismiss_update(cx)));

        let update_button = Button::new("update-now")
            .label(if downloading {
                "Downloading…"
            } else {
                "Update now"
            })
            .primary()
            .small()
            .disabled(downloading)
            .on_click(cx.listener(|this, _, window, cx| this.install_update(window, cx)));

        let notes_button = Button::new("update-notes")
            .label("See changes")
            .ghost()
            .small()
            .on_click(cx.listener(|this, _, window, cx| {
                this.show_release_notes(window, cx);
            }));

        div()
            .absolute()
            .right(px(24.0))
            .bottom(px(112.0))
            .w(px(404.0))
            .v_flex()
            .gap_3()
            .p_4()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(p.blue.opacity(0.55))
            .bg(p.paper_mid)
            .shadow_lg()
            .child(
                h_flex()
                    .justify_between()
                    .items_start()
                    .gap_3()
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.blue)
                                    .child("UPDATE AVAILABLE"),
                            )
                            .child(
                                div()
                                    .font_family(DISPLAY_FONT)
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .line_height(relative(1.15))
                                    .text_color(p.cream)
                                    .child(format!(
                                        "SimpleSoundboard v{} is now available",
                                        available.version
                                    )),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .line_height(relative(1.4))
                                    .text_color(p.ink_muted)
                                    .child(if downloading {
                                        "Downloading the setup… The app will close and reopen automatically.".to_string()
                                    } else {
                                        format!(
                                            "You are on v{}. Download and install the update automatically.",
                                            update::CURRENT_VERSION
                                        )
                                    }),
                            ),
                    )
                    .child(close),
            )
            .when_some(self.update_error.as_ref(), |this, error| {
                this.child(
                    div()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(p.signal.opacity(0.4))
                        .bg(p.signal_soft)
                        .px_3()
                        .py_2()
                        .text_xs()
                        .line_height(relative(1.4))
                        .text_color(p.cream)
                        .child(error.clone()),
                )
            })
            .child(
                h_flex()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .child(notes_button)
                    .child(update_button),
            )
            .into_any_element()
    }
}

impl SoundboardApp {
    fn render_title_bar(
        &mut self,
        window: &mut Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        let p = palette();
        let expanded = window.is_maximized() || window.is_fullscreen();

        let drag_zone = h_flex()
            .id("title-drag-zone")
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap_4()
            .pl_5()
            .window_control_area(WindowControlArea::Drag)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .size_10()
                            .rounded(cx.theme().radius_lg)
                            .bg(p.signal)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(AppIcon::AudioLines).size_5().text_color(p.cream)),
                    )
                    .child(
                        h_flex()
                            .items_baseline()
                            .gap_1p5()
                            .child(
                                div()
                                    .font_family(DISPLAY_FONT)
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.cream)
                                    .child("SimpleSoundboard"),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    // Cascadia's descent is deeper than Bahnschrift's,
                                    // so baseline alignment leaves the label ~2px below
                                    // the title: lift it back onto the same line.
                                    .relative()
                                    .top(px(-2.0))
                                    .text_color(p.cream_muted)
                                    .child(update::CURRENT_TAG),
                            ),
                    )
                    .when(cfg!(debug_assertions), |this| {
                        this.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(cx.theme().radius)
                                .border_1()
                                .border_color(p.amber.opacity(0.45))
                                .font_family(MONO_FONT)
                                .text_xs()
                                .text_color(p.amber)
                                .child("DEV"),
                        )
                    }),
            );

        let minimize = window_control_button(
            cx,
            "window-minimize",
            AppIcon::Minus,
            p.console_hi,
            p.console_line,
            "Minimize",
            WindowControlAction::Minimize,
        );

        let maximize = window_control_button(
            cx,
            "window-maximize",
            if expanded {
                AppIcon::Minimize
            } else {
                AppIcon::Maximize
            },
            p.console_hi,
            p.console_line,
            if expanded { "Restore" } else { "Maximize" },
            WindowControlAction::Maximize,
        );

        let close = window_control_button(
            cx,
            "window-close",
            AppIcon::X,
            p.signal,
            p.signal,
            "Close",
            WindowControlAction::Close,
        );

        let controls = h_flex()
            .h_full()
            .flex_shrink_0()
            .child(minimize)
            .child(maximize)
            .child(close);

        h_flex()
            .h_16()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .bg(p.console)
            .border_b_1()
            .border_color(p.console_line)
            .child(drag_zone)
            .child(controls)
    }

    fn render_library(
        &mut self,
        window: &Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        let p = palette();
        let trim_open = self.trim_target.is_some();

        let body = if self.sounds.is_empty() {
            self.render_empty_state(cx).into_any_element()
        } else {
            let metrics = super::LibraryMetrics::for_window(window);
            let per_page = self.per_page(window).max(1);
            let filtered = self.filtered_sound_indices();
            let total_pages = filtered.len().div_ceil(per_page).max(1);
            let page = self.page.min(total_pages - 1);
            self.page = page;
            let start = page * per_page;
            let end = (start + per_page).min(filtered.len());
            let page_indices = filtered[start..end].to_vec();
            let list = if filtered.is_empty() {
                self.render_no_results(cx).into_any_element()
            } else {
                let tile = metrics.tile_size_for_page(page_indices.len(), per_page);
                self.render_grid(&page_indices, tile.width, tile.height, cx)
                    .into_any_element()
            };
            let count = filtered.len();

            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.render_library_toolbar(count, cx))
                .child(list)
                .when(count > 0, |this| {
                    this.child(self.render_pagination(count, per_page, cx))
                })
                .into_any_element()
        };
        let editor = if trim_open {
            Some(self.render_inline_editor(cx))
        } else {
            None
        };

        let mut root = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(p.paper);
        if let Some(editor) = editor {
            root = root.child(editor);
        }
        root.child(body)
    }

    fn render_library_toolbar(
        &mut self,
        count: usize,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        let p = palette();
        let count_label = match count {
            0 => "No sounds".to_string(),
            1 => "1 sound".to_string(),
            count => format!("{count} sounds"),
        };

        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .px_5()
            .pt_5()
            .pb_2()
            .child(
                div().w(px(320.0)).child(
                    Input::new(&self.search_input)
                        .prefix(Icon::new(AppIcon::Search).size_4().text_color(p.ink_muted))
                        .cleanable(true),
                ),
            )
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_xs()
                    .text_color(p.ink_muted)
                    .child(count_label),
            )
            .child(div().flex_1())
            .child(
                Button::new("add-sounds-toolbar")
                    .label("Add sounds")
                    .icon(Icon::new(AppIcon::Plus))
                    .primary()
                    .small()
                    .tooltip("Add sounds · Ctrl+O")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_file_dialog(window, cx);
                    })),
            )
    }

    fn render_no_results(&mut self, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let p = palette();
        let query = self.search_query.trim().to_string();

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p_8()
            .child(
                v_flex()
                    .max_w_96()
                    .items_center()
                    .gap_3()
                    .child(Icon::new(AppIcon::Search).size_8().text_color(p.ink_muted))
                    .child(
                        div()
                            .font_family(DISPLAY_FONT)
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.cream)
                            .child("No sounds found"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .line_height(relative(1.5))
                            .text_color(p.ink_muted)
                            .child(format!("No titles match “{query}”.")),
                    )
                    .child(
                        Button::new("clear-search")
                            .label("Clear search")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.clear_search(window, cx);
                            })),
                    ),
            )
    }

    fn render_pagination(
        &mut self,
        count: usize,
        per_page: usize,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        let p = palette();
        let total_pages = count.div_ceil(per_page.max(1)).max(1);
        let page = self.page.min(total_pages - 1);
        let first = page * per_page + 1;
        let last = ((page + 1) * per_page).min(count);

        let previous = Button::new("page-previous")
            .icon(Icon::new(AppIcon::ChevronLeft))
            .small()
            .ghost()
            .accessibility_label("Previous page")
            .tooltip("Previous page")
            .disabled(page == 0)
            .on_click(cx.listener(|this, _, _, cx| this.previous_page(cx)));

        let next = Button::new("page-next")
            .icon(Icon::new(AppIcon::ChevronRight))
            .small()
            .ghost()
            .accessibility_label("Next page")
            .tooltip("Next page")
            .disabled(page + 1 >= total_pages)
            .on_click(cx.listener(move |this, _, _, cx| this.next_page(per_page, cx)));

        let page_size_select = Select::new(&self.page_size_select)
            .small()
            .accessibility_label("Sounds per page");

        // `auto_page_size` in app.rs assumes this footer is exactly 3rem tall:
        // `py_3` around small controls. Keep the two in sync.
        h_flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_3()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(p.line)
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_xs()
                    .text_color(p.ink_muted)
                    .child(format!("SHOWING {first}–{last} OF {count}")),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(previous)
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(p.ink_muted)
                            .child(format!("PAGE {} OF {}", page + 1, total_pages)),
                    )
                    .child(next),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(field_label("PER PAGE", p.ink_muted))
                    .child(div().w(px(104.0)).child(page_size_select)),
            )
    }

    fn render_inline_editor(&mut self, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let p = palette();
        let Some(id) = self.trim_target else {
            return div().into_any_element();
        };
        let Some(sound) = self.sounds.iter().find(|sound| sound.id == id) else {
            return div().into_any_element();
        };
        let duration = sound.full_duration();
        let start_seconds = duration * self.trim_start_pct / 100.0;
        let end_seconds = duration * self.trim_end_pct / 100.0;
        let selected_duration = (end_seconds - start_seconds).max(0.0);
        let waveform = sound
            .source
            .as_ref()
            .map(|source| source.samples.as_ref())
            .unwrap_or(&[]);
        let view_start_pct = self.trim_view_start_pct;
        let view_end_pct = self.trim_view_end_pct;
        let view_span_pct = self.trim_view_span_pct();
        let view_start_seconds = duration * view_start_pct / 100.0;
        let view_end_seconds = duration * view_end_pct / 100.0;
        let view_zoomed = view_span_pct < 100.0 - FULL_TRIM_VIEW_TOLERANCE_PCT;
        let peaks = peak_bars(waveform, 260, view_start_pct / 100.0, view_end_pct / 100.0);
        let title = sound.title.clone();
        let start_fraction =
            trim_pct_to_fraction(self.trim_start_pct, view_start_pct, view_end_pct);
        let end_fraction = trim_pct_to_fraction(self.trim_end_pct, view_start_pct, view_end_pct);
        let start_visible =
            self.trim_start_pct >= view_start_pct && self.trim_start_pct <= view_end_pct;
        let end_visible = self.trim_end_pct >= view_start_pct && self.trim_end_pct <= view_end_pct;
        let dragging = self.trim_drag.is_some();
        let panning = self.trim_pan.is_some();
        let preview_active = self.trim_preview_active;
        let cursor_fraction =
            trim_pct_to_fraction(self.trim_cursor_pct, view_start_pct, view_end_pct);
        let cursor_visible =
            self.trim_cursor_pct >= view_start_pct && self.trim_cursor_pct <= view_end_pct;
        let cursor_seconds = duration * self.trim_cursor_pct / 100.0;
        let cursor_lock = self.trim_cursor_lock;
        let cursor_differs = (self.trim_cursor_pct - self.trim_start_pct).abs() > 0.05;
        let cursor_dragging = matches!(self.trim_drag, Some(TrimDrag::Cursor));
        let show_cursor = cursor_differs || preview_active || cursor_dragging;
        let can_zoom_out = view_span_pct < 100.0 - 0.001;
        let can_zoom_in = view_span_pct > MIN_TRIM_VIEW_SPAN_PCT + 0.001;
        let can_fit_selection =
            (self.trim_end_pct - self.trim_start_pct) < 100.0 - MIN_TRIM_VIEW_SPAN_PCT;
        let app = cx.entity().downgrade();
        let bounds_store: Rc<Cell<Option<Bounds<gpui_kit::Pixels>>>> = Rc::new(Cell::new(None));

        let track = div()
            .id("trim-overlay")
            .relative()
            .h_16()
            .w_full()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(p.line_strong)
            .bg(p.console)
            .overflow_hidden()
            .cursor(if panning {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::ResizeLeftRight
            })
            .on_mouse_down(MouseButton::Left, {
                let bounds_store = bounds_store.clone();
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let Some(bounds) = bounds_store.get() else {
                        return;
                    };
                    let width = f32::from(bounds.size.width).max(1.0);
                    let inset = 6.0f32;
                    let usable = (width - inset * 2.0).max(1.0);
                    let x = (f32::from(event.position.x) - f32::from(bounds.origin.x) - inset)
                        .clamp(0.0, usable);
                    let view_start = this.trim_view_start_pct;
                    let view_end = this.trim_view_end_pct;
                    let pointer_pct = trim_fraction_to_pct(x / usable, view_start, view_end);
                    let start_x =
                        usable * trim_pct_to_fraction(this.trim_start_pct, view_start, view_end);
                    let end_x =
                        usable * trim_pct_to_fraction(this.trim_end_pct, view_start, view_end);
                    let tolerance = 14.0;
                    let snap_pct = 12.0 / usable * this.trim_view_span_pct();
                    // The cursor's knob sits in a dedicated top strip: a click in
                    // it always grabs the cursor, even where a handle lies below.
                    let knob_zone =
                        f32::from(event.position.y) - f32::from(bounds.origin.y) <= 18.0;
                    let cursor_x =
                        usable * trim_pct_to_fraction(this.trim_cursor_pct, view_start, view_end);
                    let cursor_visible =
                        this.trim_cursor_pct >= view_start && this.trim_cursor_pct <= view_end;
                    let cursor_dist = (x - cursor_x).abs();
                    let start_dist =
                        if this.trim_start_pct >= view_start && this.trim_start_pct <= view_end {
                            (x - start_x).abs()
                        } else {
                            f32::INFINITY
                        };
                    let end_dist =
                        if this.trim_end_pct >= view_start && this.trim_end_pct <= view_end {
                            (x - end_x).abs()
                        } else {
                            f32::INFINITY
                        };
                    let handle_dist = start_dist.min(end_dist);
                    let kind = if cursor_visible
                        && cursor_dist <= tolerance
                        && (cursor_dist < handle_dist || knob_zone)
                    {
                        TrimDrag::Cursor
                    } else if start_dist <= tolerance {
                        TrimDrag::Start
                    } else if end_dist <= tolerance {
                        TrimDrag::End
                    } else if pointer_pct > this.trim_start_pct && pointer_pct < this.trim_end_pct {
                        TrimDrag::Window {
                            grab: pointer_pct - this.trim_start_pct,
                            click_pct: Some(pointer_pct),
                            click_slop_pct: 3.0 / usable * this.trim_view_span_pct(),
                        }
                    } else if start_dist.is_finite() && start_dist <= end_dist {
                        TrimDrag::Start
                    } else if end_dist.is_finite() {
                        TrimDrag::End
                    } else {
                        // Away from every handle: the click places the cursor,
                        // even when both handles sit outside the visible slice.
                        TrimDrag::Cursor
                    };
                    this.begin_trim_drag(kind, pointer_pct, snap_pct, window, cx);
                })
            })
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.end_trim_drag(cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    this.end_trim_pan(cx);
                }),
            )
            .on_mouse_down(MouseButton::Middle, {
                let bounds_store = bounds_store.clone();
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    let Some(bounds) = bounds_store.get() else {
                        return;
                    };
                    if this.trim_drag.is_some() {
                        return;
                    }
                    let inset = 6.0f32;
                    let x = f32::from(event.position.x) - f32::from(bounds.origin.x) - inset;
                    this.begin_trim_pan(x, cx);
                })
            })
            .on_scroll({
                let bounds_store = bounds_store.clone();
                cx.listener(move |this, event: &ScrollEvent, _window, cx| {
                    let Some(bounds) = bounds_store.get() else {
                        return;
                    };
                    let width = f32::from(bounds.size.width).max(1.0);
                    let inset = 6.0f32;
                    let usable = (width - inset * 2.0).max(1.0);
                    let x = (f32::from(event.position.x) - f32::from(bounds.origin.x) - inset)
                        .clamp(0.0, usable);
                    let pointer_pct = trim_fraction_to_pct(
                        x / usable,
                        this.trim_view_start_pct,
                        this.trim_view_end_pct,
                    );
                    let delta = match event.delta {
                        ScrollDelta::Pixels(delta) => f32::from(delta.x) + f32::from(delta.y),
                        ScrollDelta::Lines(delta) => delta.x + delta.y,
                    };
                    if delta.abs() < f32::EPSILON {
                        return;
                    }
                    if event.modifiers.control {
                        let factor = if delta > 0.0 { 0.75 } else { 1.0 / 0.75 };
                        this.zoom_trim_view(pointer_pct, factor, cx);
                    } else {
                        let span = this.trim_view_span_pct();
                        this.pan_trim_view(-delta * span * 0.08, cx);
                    }
                })
            })
            .child(
                canvas(|bounds, _, _| bounds, {
                    let bounds_store = bounds_store.clone();
                    let app = app.clone();
                    let peaks = peaks.clone();
                    move |bounds, _, window, _cx| {
                        bounds_store.set(Some(bounds));
                        let width = f32::from(bounds.size.width);
                        let height = f32::from(bounds.size.height);
                        let origin_x = f32::from(bounds.origin.x);
                        let origin_y = f32::from(bounds.origin.y);
                        if width <= 0.0 || height <= 0.0 || peaks.is_empty() {
                            return;
                        }
                        let inset = 6.0f32;
                        let usable = (width - inset * 2.0).max(1.0);
                        let center = origin_y + height * 0.5;
                        let start_x = origin_x + inset + usable * start_fraction;
                        let end_x = origin_x + inset + usable * end_fraction;

                        window.paint_quad(quad(
                            Bounds {
                                origin: point(px(start_x), px(origin_y)),
                                size: size(px((end_x - start_x).max(1.0)), px(height)),
                            },
                            px(0.0),
                            p.blue.opacity(0.10),
                            px(0.0),
                            transparent_black(),
                            Default::default(),
                        ));

                        let mut outside = PathBuilder::stroke(px(1.7));
                        let mut inside = PathBuilder::stroke(px(1.7));
                        for (index, peak) in peaks.iter().enumerate() {
                            let position = (index as f32 + 0.5) / peaks.len().max(1) as f32;
                            let x = origin_x + inset + usable * position;
                            let amplitude = (peak.clamp(0.0, 1.0).sqrt() * height * 0.38).max(1.0);
                            let path = if position >= start_fraction && position <= end_fraction {
                                &mut inside
                            } else {
                                &mut outside
                            };
                            path.move_to(point(px(x), px(center - amplitude)));
                            path.line_to(point(px(x), px(center + amplitude)));
                        }
                        if let Ok(path) = outside.build() {
                            window.paint_path(path, p.ink_muted.opacity(0.45));
                        }
                        if let Ok(path) = inside.build() {
                            window.paint_path(path, p.blue);
                        }

                        for (boundary, visible) in
                            [(start_fraction, start_visible), (end_fraction, end_visible)]
                        {
                            if !visible {
                                continue;
                            }
                            let x = origin_x + inset + usable * boundary;
                            window.paint_quad(quad(
                                Bounds {
                                    origin: point(px(x - 0.75), px(origin_y)),
                                    size: size(px(1.5), px(height)),
                                },
                                px(0.0),
                                p.blue.opacity(0.5),
                                px(0.0),
                                transparent_black(),
                                Default::default(),
                            ));
                            let cap = Bounds {
                                origin: point(px(x - 5.0), px(center - 12.0)),
                                size: size(px(10.0), px(24.0)),
                            };
                            window.paint_quad(quad(
                                cap,
                                px(4.0),
                                p.cream,
                                px(1.5),
                                p.blue,
                                Default::default(),
                            ));
                            for offset in [-4.0f32, 0.0, 4.0] {
                                window.paint_quad(quad(
                                    Bounds {
                                        origin: point(px(x - 0.75), px(center + offset - 1.5)),
                                        size: size(px(1.5), px(3.0)),
                                    },
                                    px(0.75),
                                    p.blue,
                                    px(0.0),
                                    transparent_black(),
                                    Default::default(),
                                ));
                            }
                        }

                        // Amber scrub cursor, painted last so it stays on top.
                        if cursor_visible {
                            let cursor_x = origin_x + inset + usable * cursor_fraction;
                            window.paint_quad(quad(
                                Bounds {
                                    origin: point(px(cursor_x - 1.0), px(origin_y + 2.0)),
                                    size: size(px(2.0), px((height - 4.0).max(1.0))),
                                },
                                px(0.0),
                                p.amber,
                                px(0.0),
                                transparent_black(),
                                Default::default(),
                            ));
                            window.paint_quad(quad(
                                Bounds {
                                    origin: point(px(cursor_x - 5.0), px(origin_y + 2.0)),
                                    size: size(px(10.0), px(10.0)),
                                },
                                px(5.0),
                                p.amber,
                                px(1.5),
                                p.console,
                                Default::default(),
                            ));
                        }

                        if dragging {
                            let app_move = app.clone();
                            let app_up = app.clone();
                            let track_bounds = bounds;
                            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                if phase.bubble() && event.dragging() {
                                    let width = f32::from(track_bounds.size.width).max(1.0);
                                    let inset = 6.0f32;
                                    let usable = (width - inset * 2.0).max(1.0);
                                    let x = (f32::from(event.position.x)
                                        - f32::from(track_bounds.origin.x)
                                        - inset)
                                        .clamp(0.0, usable);
                                    let pointer_pct = trim_fraction_to_pct(
                                        x / usable,
                                        view_start_pct,
                                        view_end_pct,
                                    );
                                    let snap_pct = 12.0 / usable
                                        * (view_end_pct - view_start_pct)
                                            .max(MIN_TRIM_VIEW_SPAN_PCT);
                                    let _ = app_move.update(cx, |this, cx| {
                                        this.update_trim_drag(pointer_pct, snap_pct, cx);
                                    });
                                }
                            });
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase.bubble() && event.button == MouseButton::Left {
                                    let _ = app_up.update(cx, |this, cx| {
                                        this.end_trim_drag(cx);
                                    });
                                }
                            });
                        }
                        if panning {
                            let app_move = app.clone();
                            let app_up = app.clone();
                            let track_bounds = bounds;
                            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                if phase.bubble()
                                    && event.pressed_button == Some(MouseButton::Middle)
                                {
                                    let width = f32::from(track_bounds.size.width).max(1.0);
                                    let inset = 6.0f32;
                                    let usable = (width - inset * 2.0).max(1.0);
                                    let x = f32::from(event.position.x)
                                        - f32::from(track_bounds.origin.x)
                                        - inset;
                                    let _ = app_move.update(cx, |this, cx| {
                                        this.update_trim_pan(x, usable, cx);
                                    });
                                }
                            });
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase.bubble() && event.button == MouseButton::Middle {
                                    let _ = app_up.update(cx, |this, cx| {
                                        this.end_trim_pan(cx);
                                    });
                                }
                            });
                        }
                    }
                })
                .absolute()
                .inset_0(),
            );

        // Keep the margins on an outer stretch container so the panel always
        // fits the parent width instead of adding side margins to it.
        div()
            .w_full()
            .px_6()
            .mt_3()
            .child(
                h_flex()
                    .w_full()
                    .p_3()
                    .gap_3()
                    .items_center()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(p.blue.opacity(0.45))
            .bg(p.paper_hi)
            .child(Icon::new(AppIcon::Scissors).size_4().text_color(p.blue))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .v_flex()
                                    .gap_0()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_xs()
                                            .text_color(p.ink_muted)
                                            .child("TRIM"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(DISPLAY_FONT)
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.ink)
                                            .child(format!("Trim “{title}”")),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_3()
                                    .items_center()
                                    .min_w_0()
                                    .child(
                                        Button::new("audition-trim")
                                            .label(if preview_active { "Stop" } else { "Audition" })
                                            .icon(Icon::new(if preview_active {
                                                AppIcon::Square
                                            } else {
                                                AppIcon::Play
                                            }))
                                            .small()
                                            .ghost()
                                            .tooltip(if preview_active {
                                                "Stop the audition"
                                            } else {
                                                "Play from the cursor to the end of the selection"
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_trim_preview(window, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .min_w_0()
                                            .font_family(MONO_FONT)
                                            .text_xs()
                                            .text_color(p.ink_muted)
                                            .child(format!(
                                                "{} → {} · {}",
                                                format_time_precise(start_seconds),
                                                format_time_precise(end_seconds),
                                                format_time_precise(selected_duration)
                                            )),
                                    ),
                            ),
                    )
                    .child(track)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(p.ink_muted)
                                    .child("CLICK TO PLACE THE CURSOR · DRAG HANDLES OR SELECTION · MIDDLE-DRAG TO PAN · CTRL+SCROLL TO ZOOM"),
                            )
                            .when(view_zoomed, |this| {
                                this.child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_xs()
                                        .text_color(p.ink_muted)
                                        .child(format!(
                                            "VIEW {} – {}",
                                            format_time_precise(view_start_seconds),
                                            format_time_precise(view_end_seconds)
                                        )),
                                )
                            })
                            .when(show_cursor, |this| {
                                this.child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_xs()
                                        .text_color(p.amber)
                                        .child(format!("CURSOR {}", format_time_precise(cursor_seconds))),
                                )
                            })
                            .child(
                                Button::new("trim-zoom-out")
                                    .small()
                                    .ghost()
                                    .icon(Icon::new(AppIcon::ZoomOut).size_3p5())
                                    .tooltip("Zoom out")
                                    .accessibility_label("Zoom the trim waveform out")
                                    .disabled(!can_zoom_out)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let center = (this.trim_view_start_pct
                                            + this.trim_view_end_pct)
                                            * 0.5;
                                        this.zoom_trim_view(center, 1.5, cx);
                                    })),
                            )
                            .child(
                                Button::new("trim-zoom-in")
                                    .small()
                                    .ghost()
                                    .icon(Icon::new(AppIcon::ZoomIn).size_3p5())
                                    .tooltip("Zoom in")
                                    .accessibility_label("Zoom the trim waveform in")
                                    .disabled(!can_zoom_in)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let center = (this.trim_view_start_pct
                                            + this.trim_view_end_pct)
                                            * 0.5;
                                        this.zoom_trim_view(center, 0.65, cx);
                                    })),
                            )
                            .child(
                                Button::new("trim-fit-clip")
                                    .small()
                                    .ghost()
                                    .icon(Icon::new(AppIcon::Scan).size_3p5())
                                    .tooltip("Fit the whole clip")
                                    .accessibility_label("Show the whole clip")
                                    .disabled(!can_zoom_out)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fit_trim_view_to_clip(cx);
                                    })),
                            )
                            .child(
                                Button::new("trim-fit-selection")
                                    .small()
                                    .ghost()
                                    .icon(Icon::new(AppIcon::ScanSearch).size_3p5())
                                    .tooltip("Zoom onto the valid portion")
                                    .accessibility_label("Zoom onto the valid portion")
                                    .disabled(!can_fit_selection)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fit_trim_view_to_selection(cx);
                                    })),
                            )
                            .child(
                                Button::new("trim-cursor-lock")
                                    .small()
                                    .ghost()
                                    .icon(Icon::new(AppIcon::Magnet).size_3p5().text_color(
                                        if cursor_lock { p.amber } else { p.ink_muted },
                                    ))
                                    .tooltip(if cursor_lock {
                                        "Cursor snap is locked — the trim handles snap onto the cursor"
                                    } else {
                                        "Cursor snap is unlocked — the trim handles drag freely"
                                    })
                                    .accessibility_label(if cursor_lock {
                                        "Unlock cursor snap"
                                    } else {
                                        "Lock cursor snap"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_trim_cursor_lock(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        Button::new("cancel-trim")
                            .label("Cancel")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cancel_trim(window, cx);
                            })),
                    )
                    .child(
                        Button::new("apply-trim")
                            .label("Apply")
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.apply_trim(window, cx);
                            })),
                    ),
            ),
        )
        .into_any_element()
    }

    fn render_empty_state(&mut self, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let p = palette();
        let add = Button::new("add-first-sound")
            .label("Add your first sound…")
            .icon(Icon::new(AppIcon::Plus))
            .primary()
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_file_dialog(window, cx);
            }));

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p_8()
            .child(
                h_flex()
                    .w(relative(0.8))
                    .min_w_0()
                    .rounded(cx.theme().radius_lg)
                    .border_1()
                    .border_color(p.line)
                    .bg(p.paper_hi)
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p_6()
                            .v_flex()
                            .items_start()
                            .gap_4()
                            .child(section_label("EMPTY BANK", p.signal))
                            .child(
                                div()
                                    .font_family(DISPLAY_FONT)
                                    .text_3xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .line_height(relative(1.05))
                                    .child("Put your first\nsound on air."),
                            )
                            .child(
                                div()
                                    .max_w_96()
                                    .text_sm()
                                    .line_height(relative(1.55))
                                    .text_color(p.ink_muted)
                                    .child(
                                        "Add an audio file and turn it into a pad on your console. You can also drop it here.",
                                    ),
                            )
                            .child(add.primary())
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .text_color(p.ink_muted)
                                    .child(Icon::new(AppIcon::FileMusic).size_3p5())
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_xs()
                                            .child("MP3 · WAV · OGG · FLAC"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_48()
                            .self_stretch()
                            .p_5()
                            .bg(p.console)
                            .rounded_tr(cx.theme().radius_lg)
                            .rounded_br(cx.theme().radius_lg)
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_xs()
                                            .text_color(p.cream_muted)
                                            .child("SLOT 01"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded(cx.theme().radius)
                                            .border_1()
                                            .border_color(p.console_line)
                                            .font_family(MONO_FONT)
                                            .text_xs()
                                            .text_color(p.cream_muted)
                                            .child("EMPTY"),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(DISPLAY_FONT)
                                    .text_2xl()
                                    .text_color(p.cream)
                                    .line_height(relative(1.1))
                                    .child("Waiting for\nthe first file."),
                            )
                            .child(
                                h_flex()
                                    .h_8()
                                    .items_end()
                                    .gap_1()
                                    .children((0..24).map(|index| {
                                        let height = 4.0
                                            + ((index as f32 * 0.73).sin().abs() * 22.0)
                                            + ((index as f32 * 0.21).cos().abs() * 8.0);
                                        div()
                                            .flex_1()
                                            .h(px(height))
                                            .rounded_full()
                                            .bg(if index % 7 == 0 {
                                                p.cream_muted.opacity(0.4)
                                            } else {
                                                p.console_line
                                            })
                                    })),
                            ),
                    ),
            )
    }

    fn render_grid(
        &mut self,
        indices: &[usize],
        tile_width: f32,
        tile_height: f32,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        let p = palette();
        let sounds: Vec<(usize, Sound)> = indices
            .iter()
            .filter_map(|&index| self.sounds.get(index).map(|sound| (index, sound.clone())))
            .collect();
        let mut tiles = Vec::with_capacity(sounds.len());
        for (index, sound) in sounds.iter() {
            tiles.push(
                self.render_sound_tile(*index, sound, tile_width, tile_height, cx)
                    .into_any_element(),
            );
        }

        div()
            .id(("sound-grid", self.page))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .bg(p.paper)
            .child(
                div()
                    .w_full()
                    .px_5()
                    .pt_3()
                    .pb_5()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap_3()
                    .children(tiles),
            )
    }

    fn render_sound_tile(
        &mut self,
        index: usize,
        sound: &Sound,
        tile_width: f32,
        tile_height: f32,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        let p = palette();
        let id = sound.id;
        let app = cx.entity().downgrade();
        let selected = self.selected_id == Some(id);
        let hovered = self.hovered_sound == Some(id);
        let tile_bg = if selected {
            p.tile_active
        } else if hovered {
            p.tile_hover
        } else {
            p.tile
        };
        let playing = self.is_sound_playing(id);
        let progress = self
            .transport
            .as_ref()
            .filter(|transport| transport.sound_id == id)
            .map(|transport| {
                if transport.duration > 0.0 {
                    (transport.position / transport.duration).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            })
            .unwrap_or(0.0);
        let loading = matches!(sound.status, SoundStatus::Loading);
        let failed = matches!(sound.status, SoundStatus::Failed(_));
        let title = sound.title.clone();
        let shortcut = sound.shortcut.clone();
        let capturing_shortcut = self.shortcut_target == Some(id);
        let duration = if sound.is_ready() {
            format_duration(sound.duration())
        } else if loading {
            "···".to_string()
        } else {
            "--:--".to_string()
        };
        let format = sound.format_label();
        let waveform = if sound.waveform().is_empty() {
            placeholder_waveform()
        } else {
            sound.waveform().to_vec()
        };
        let waveform = fit_peaks(&waveform, waveform_bar_capacity(tile_width));

        let renaming = self.rename_target == Some(id);
        let volume_slider = self.volume_sliders.get(&id).cloned();
        let speed_slider = self.speed_sliders.get(&id).cloned();
        let speed_changed = (sound.playback_speed - 1.0).abs() > f32::EPSILON;
        let speed_label = format_playback_speed(sound.playback_speed);
        let boosted = sound.volume > 1.0;
        // The pad overlay owns every click above the volume row. It needs the
        // waveform bounds so a click there can seek instead of toggling.
        let waveform_seek = sound.is_ready() && !renaming;
        let waveform_bounds: Rc<Cell<Option<Bounds<gpui_kit::Pixels>>>> = Rc::new(Cell::new(None));
        // The point under the pointer previews the seek: the row grows and the
        // bars up to the pointer light up.
        let waveform_hover = if waveform_seek {
            self.waveform_hover
                .filter(|hover| hover.sound_id == id)
                .map(|hover| hover.ratio)
        } else {
            None
        };
        let duration_seconds = sound.duration();
        let hover_time = waveform_hover.map(|ratio| format_time_precise(duration_seconds * ratio));
        let speed_control = if renaming {
            div().into_any_element()
        } else if let Some(slider) = speed_slider {
            let label = speed_label.clone();
            let trigger = Button::new(("pad-speed", id))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(if speed_changed { p.console_hi } else { p.tile })
                        .foreground(if speed_changed {
                            p.amber
                        } else {
                            p.cream_muted
                        })
                        .hover(p.tile_hover)
                        .active(p.tile_active),
                )
                .small()
                .px_1()
                // Fixed width: the widest value ("0.25×") must never change the
                // button's size between speed steps.
                .w(px(44.0))
                .rounded(cx.theme().radius)
                .tab_stop(false)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .font_family(MONO_FONT)
                        .text_xs()
                        .text_color(if speed_changed {
                            p.amber
                        } else {
                            p.cream_muted
                        })
                        .child(speed_label.clone()),
                )
                .accessibility_label(format!("Playback speed {speed_label}"))
                .tooltip(format!("Pad speed · {speed_label}"));
            Popover::new(("pad-speed-popover", id))
                .anchor(Anchor::BottomCenter)
                .arrow(true)
                .trigger(trigger)
                .content(move |_, _, _| {
                    let label = label.clone();
                    v_flex()
                        .w_56()
                        .gap_3()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_xs()
                                        .text_color(p.cream_muted)
                                        .child("PAD SPEED"),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_xs()
                                        .text_color(if speed_changed { p.amber } else { p.cream })
                                        .child(label),
                                ),
                        )
                        .child(
                            Slider::new(&slider)
                                .bg(p.amber)
                                .text_color(p.cream)
                                .accessibility_label("Pad playback speed"),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .font_family(MONO_FONT)
                                .text_xs()
                                .text_color(p.cream_muted)
                                .child("0.25×")
                                .child("2×"),
                        )
                })
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let eq_active = sound.eq_is_active();
        let eq_control = if renaming {
            div().into_any_element()
        } else {
            let eq_trigger = Button::new(("pad-eq", id))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(if eq_active { p.console_hi } else { p.tile })
                        .foreground(if eq_active { p.amber } else { p.cream_muted })
                        .hover(p.tile_hover)
                        .active(p.tile_active),
                )
                .small()
                .px_1()
                .w(px(32.0))
                .rounded(cx.theme().radius)
                .tab_stop(false)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .font_family(MONO_FONT)
                        .text_xs()
                        .text_color(if eq_active { p.amber } else { p.cream_muted })
                        .child("EQ"),
                )
                .accessibility_label(if eq_active {
                    "Pad equalizer, shaping the sound"
                } else {
                    "Pad equalizer"
                })
                .tooltip("Pad EQ");
            let eq_bounds: Rc<Cell<Option<Bounds<gpui_kit::Pixels>>>> = Rc::new(Cell::new(None));
            let app = app.clone();
            let eq_bands = sound.eq;
            let eq_focus = self
                .eq_drag
                .filter(|drag| drag.sound_id == id)
                .map(|drag| drag.band)
                .or(self.eq_hover);
            let eq_dragging = self.eq_drag.is_some_and(|drag| drag.sound_id == id);
            Popover::new(("pad-eq-popover", id))
                .anchor(Anchor::BottomCenter)
                .arrow(true)
                .trigger(eq_trigger)
                .content(move |_, _, _| {
                    render_eq_panel(
                        id,
                        eq_bands,
                        app.clone(),
                        eq_bounds.clone(),
                        eq_focus,
                        eq_dragging,
                    )
                })
                .into_any_element()
        };
        let content = div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                // Fixed height: the drag handle in the top-right corner is
                // positioned absolutely, so both are anchored to the same
                // 28px band (content `p_4` + this row) to stay vertically
                // centered together.
                h_flex()
                    .h_7()
                    .flex_shrink_0()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .pr(px(36.0))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(cx.theme().radius)
                                    .border_1()
                                    .border_color(if selected { p.blue } else { p.console_line })
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(if selected { p.cream } else { p.cream_muted })
                                    .child(format!("{:02}", index + 1)),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(p.cream_muted)
                                    .child(format),
                            ),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(if hover_time.is_some() {
                                p.cream
                            } else {
                                p.cream_muted
                            })
                            .child(hover_time.clone().unwrap_or_else(|| duration.clone())),
                    ),
            )
            .child(if renaming {
                div()
                    .w_full()
                    .min_w_0()
                    .child(Input::new(&self.rename_input).w_full())
                    .into_any_element()
            } else {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(DISPLAY_FONT)
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if failed { p.signal } else { p.cream })
                            .truncate()
                            .child(title.clone()),
                    )
                    .when_some(shortcut.clone(), |this, shortcut| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(108.0))
                                .truncate()
                                .px_1()
                                .py_0p5()
                                .rounded(cx.theme().radius)
                                .border_1()
                                .border_color(if capturing_shortcut {
                                    p.amber
                                } else {
                                    p.console_line
                                })
                                .font_family(MONO_FONT)
                                .text_xs()
                                .text_color(if capturing_shortcut {
                                    p.amber
                                } else {
                                    p.cream_muted
                                })
                                .child(shortcut.label()),
                        )
                    })
                    .into_any_element()
            })
            .child({
                if failed {
                    let error = match &sound.status {
                        SoundStatus::Failed(error) => error.clone(),
                        _ => SharedString::from("Read error"),
                    };
                    div()
                        .relative()
                        .flex_shrink_0()
                        .h_6()
                        .w_full()
                        .child(
                            h_flex().size_full().items_end().gap_1().child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(p.signal)
                                    .child(error),
                            ),
                        )
                        .into_any_element()
                } else {
                    let peaks = waveform.clone();
                    let grow_target = if waveform_hover.is_some() {
                        px(1.0)
                    } else {
                        px(0.0)
                    };
                    let seek_bounds = waveform_seek.then(|| waveform_bounds.clone());
                    div()
                        .relative()
                        .flex_shrink_0()
                        .w_full()
                        // The spring keeps the zoom smooth even when the pointer
                        // leaves before the row has finished growing.
                        .with_spring(
                            ("waveform-grow", id),
                            SpringAnimation::new(WAVEFORM_GROW_SPRING)
                                .to(grow_target)
                                .with_epsilon(0.004),
                            move |row, grow: gpui_kit::Pixels| {
                                let grow = f32::from(grow).clamp(0.0, 1.0);
                                let row = row
                                    .h(rems(WAVEFORM_ROW_REMS + WAVEFORM_GROW_REMS * grow))
                                    .child(waveform_band(
                                        &peaks,
                                        playing,
                                        progress,
                                        waveform_hover,
                                        grow,
                                        p,
                                    ));
                                if let Some(bounds_store) = seek_bounds.clone() {
                                    row.child(
                                        // The canvas only reports the row bounds
                                        // so a click can be turned into a clip
                                        // position.
                                        canvas(
                                            |bounds, _, _| bounds,
                                            move |bounds, _, _, _| {
                                                bounds_store.set(Some(bounds));
                                            },
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                } else {
                                    row
                                }
                            },
                        )
                        .into_any_element()
                }
            })
            .child(div().flex_1())
            .child(
                h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                Icon::new(if sound.volume <= 0.0 {
                                    AppIcon::VolumeX
                                } else {
                                    AppIcon::Volume2
                                })
                                .size_3()
                                .text_color(p.cream_muted),
                            )
                            .child(
                                // Padding keeps the round thumb, which is wider than
                                // the track, clear of both the speaker icon and the
                                // percentage label at the ends of its travel.
                                div().flex_1().min_w_0().px_2().when_some(
                                    volume_slider.clone(),
                                    |this, slider| {
                                        this.child(
                                            Slider::new(&slider)
                                                .bg(if boosted { p.amber } else { p.blue })
                                                .text_color(p.cream),
                                        )
                                    },
                                ),
                            )
                            .child(if self.volume_target == Some(id) {
                                // Clicked: the percentage becomes a text
                                // input. Enter commits, Escape cancels.
                                div()
                                    .w_16()
                                    .flex_shrink_0()
                                    .child(
                                        Input::new(&self.volume_input)
                                            .w_full()
                                            .font_family(MONO_FONT)
                                            .text_xs(),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .id(("pad-volume-value", id))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .rounded(cx.theme().radius)
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(if boosted { p.amber } else { p.cream_muted })
                                    .hover(|this| {
                                        this.bg(p.cream.opacity(0.06)).text_color(p.cream)
                                    })
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Click to type a value").build(window, cx)
                                    })
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.begin_volume_edit(id, window, cx);
                                        },
                                    ))
                                    .child(format_percent(sound.volume))
                                    .into_any_element()
                            }),
                    )
                    .child(speed_control)
                    .child(eq_control)
                    .child(if renaming {
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                Button::new(("rename-save", id))
                                    .custom(
                                        ButtonCustomVariant::new(cx)
                                            .color(p.blue)
                                            .foreground(p.cream)
                                            .hover(p.blue_hover)
                                            .active(p.blue_active),
                                    )
                                    .small()
                                    .icon(Icon::new(AppIcon::Check))
                                    .accessibility_label("Save name")
                                    .tooltip("Save name")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.commit_rename(window, cx);
                                    })),
                            )
                            .child(
                                Button::new(("rename-cancel", id))
                                    .custom(
                                        ButtonCustomVariant::new(cx)
                                            .color(p.console_hi)
                                            .foreground(p.cream)
                                            .hover(p.tile_hover)
                                            .active(p.tile_active),
                                    )
                                    .small()
                                    .icon(Icon::new(AppIcon::X))
                                    .accessibility_label("Cancel rename")
                                    .tooltip("Cancel rename")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_rename(window, cx);
                                    })),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .id(("tile-toggle", id))
                            .size_6()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_sound(id, window, cx);
                            }))
                            .rounded_full()
                            .border_1()
                            .border_color(if playing { p.signal } else { p.console_line })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if playing {
                                // A plain rounded square centers the stop glyph
                                // inside the circular hit target.
                                div()
                                    .w(px(10.0))
                                    .h(px(10.0))
                                    .rounded(px(1.5))
                                    .border_1()
                                    .border_color(p.signal)
                                    .into_any_element()
                            } else {
                                Icon::new(AppIcon::Play)
                                    .size_3()
                                    .text_color(p.cream)
                                    .into_any_element()
                            })
                            .into_any_element()
                    }),
            );

        let interaction_layer = if renaming {
            div().into_any_element()
        } else {
            let waveform_bounds = waveform_bounds.clone();
            let cursor = if waveform_hover.is_some() {
                CursorStyle::ResizeLeftRight
            } else {
                CursorStyle::PointingHand
            };
            div()
                .id(("sound-interaction", id))
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom(px(38.0))
                .cursor(cursor)
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    let position = match event {
                        ClickEvent::Mouse(event) => Some(event.down.position),
                        ClickEvent::Touch(event) => Some(event.position),
                        ClickEvent::Keyboard(_) => None,
                    };
                    if let (Some(position), Some(bounds)) = (position, waveform_bounds.get())
                        && let Some(ratio) = super::waveform_seek_ratio(&bounds, position)
                    {
                        this.seek_from_waveform(id, ratio, window, cx);
                        return;
                    }
                    this.activate_sound(id, window, cx);
                }))
                .on_drag(TileDrag { id }, {
                    let title = title.clone();
                    move |_, _, _, cx| {
                        cx.new(|_| SoundDragPreview {
                            title: title.clone(),
                        })
                    }
                })
                .into_any_element()
        };

        // A dedicated 9x9 handle owns the top-right corner: it is the only
        // spot that shows the hand cursor, so a plain hover still reads as a
        // playable pad. `top_3` centers it on the header row (content `p_4`
        // padding + the row's fixed `h_7`), keeping number, format, duration
        // and this handle on the same line.
        let drag_handle = if renaming {
            div().into_any_element()
        } else {
            div()
                .id(("sound-drag", id))
                .absolute()
                .top_3()
                .right_1()
                .size_9()
                .rounded(cx.theme().radius)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|this| this.bg(p.cream.opacity(0.06)))
                .on_drag(TileDrag { id }, {
                    let title = title.clone();
                    move |_, _, _, cx| {
                        cx.new(|_| SoundDragPreview {
                            title: title.clone(),
                        })
                    }
                })
                .child(
                    Icon::new(AppIcon::Grip)
                        .size_3p5()
                        .text_color(p.cream_muted.opacity(0.7)),
                )
                .into_any_element()
        };

        let tile_body = div()
            .id(("sound-tile", id))
            .relative()
            .w_full()
            .h_full()
            .rounded(cx.theme().radius_lg)
            .bg(tile_bg)
            .border_1()
            .border_color(if selected || renaming {
                p.blue
            } else if capturing_shortcut {
                p.amber
            } else if hovered {
                p.cream_muted.opacity(0.45)
            } else {
                p.console_line
            })
            .child(content)
            .child(interaction_layer)
            .child(drag_handle);

        // Only the tile hosting the inline volume editor reports its bounds,
        // so a click anywhere else can dismiss the editor.
        let tile_body = if self.volume_target == Some(id) {
            tile_body.child(
                canvas(|bounds, _, _| bounds, {
                    let bounds_store = self.volume_edit_bounds.clone();
                    move |bounds, _, _, _| {
                        bounds_store.set(Some(bounds));
                    }
                })
                .absolute()
                .inset_0(),
            )
        } else {
            tile_body
        };

        let rename_disabled = self.trim_target.is_some();
        let trim_disabled = loading || failed || self.rename_target.is_some();
        let shortcut_disabled = self.trim_target.is_some() || self.rename_target.is_some();

        let wrapper = div()
            .id(("sound-wrap", id))
            .w(px(tile_width))
            .h(px(tile_height))
            .flex_shrink_0()
            .on_hover(cx.listener(move |this, is_hovered, _, cx| {
                let next = if *is_hovered {
                    Some(id)
                } else if this.hovered_sound == Some(id) {
                    None
                } else {
                    this.hovered_sound
                };
                if this.hovered_sound != next {
                    this.hovered_sound = next;
                    cx.notify();
                }
                // Leaving the pad ends the preview even when the pointer exits
                // through a gap that produces no further move events.
                if !*is_hovered
                    && this
                        .waveform_hover
                        .is_some_and(|hover| hover.sound_id == id)
                {
                    this.clear_waveform_hover(cx);
                }
            }))
            .on_mouse_move(cx.listener({
                let waveform_bounds = waveform_bounds.clone();
                move |this, event: &MouseMoveEvent, _, cx| {
                    // While a button is held the pad is being dragged, not
                    // scrubbed: leave the preview where the press landed.
                    if !waveform_seek || event.pressed_button.is_some() {
                        return;
                    }
                    let ratio = waveform_bounds
                        .get()
                        .and_then(|bounds| super::waveform_seek_ratio(&bounds, event.position));
                    this.preview_waveform_hover(id, ratio, cx);
                }
            }));

        if renaming {
            return wrapper.child(tile_body).into_any_element();
        }

        wrapper
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    if this.selected_id != Some(id) {
                        this.selected_id = Some(id);
                        this.save_state();
                        cx.notify();
                    }
                }),
            )
            .drag_over::<TileDrag>(|this, _, _, _| this.opacity(0.55))
            .on_drop::<TileDrag>({
                let app = app.clone();
                move |drag, _window, cx| {
                    let _ = app.update(cx, |this, cx| {
                        this.move_sound(drag.id, id, cx);
                    });
                }
            })
            .child(tile_body)
            .context_menu({
                let app = app.clone();
                move |menu, _, _| {
                    let rename = app.clone();
                    let trim = app.clone();
                    let remove = app.clone();
                    let set_shortcut = app.clone();
                    let clear_shortcut = app.clone();
                    menu.item(
                        PopupMenuItem::new(if shortcut.is_some() {
                            "Change shortcut…"
                        } else {
                            "Set shortcut…"
                        })
                        .icon(Icon::new(AppIcon::Keyboard))
                        .disabled(shortcut_disabled)
                        .on_click(move |_, window, cx| {
                            let _ = set_shortcut.update(cx, |this, cx| {
                                this.begin_shortcut_capture(id, window, cx);
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new("Clear shortcut")
                            .icon(Icon::new(AppIcon::KeyboardOff))
                            .disabled(shortcut.is_none() || shortcut_disabled)
                            .on_click(move |_, _, cx| {
                                let _ = clear_shortcut.update(cx, |this, cx| {
                                    this.clear_shortcut(id, cx);
                                });
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("Rename")
                            .icon(Icon::new(AppIcon::Pencil))
                            .disabled(rename_disabled)
                            .on_click(move |_, window, cx| {
                                let _ = rename.update(cx, |this, cx| {
                                    this.begin_rename(id, window, cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Trim")
                            .icon(Icon::new(AppIcon::Scissors))
                            .disabled(trim_disabled)
                            .on_click(move |_, window, cx| {
                                let _ = trim.update(cx, |this, cx| {
                                    this.open_trim_for(id, window, cx);
                                });
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("Delete")
                            .icon(Icon::new(AppIcon::Trash))
                            .on_click(move |_, window, cx| {
                                let _ = remove.update(cx, |this, cx| {
                                    this.remove_sound(id, window, cx);
                                });
                            }),
                    )
                }
            })
            .into_any_element()
    }

    fn render_routing(&mut self, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let p = palette();
        let output_ready = self.output_device.is_some();
        let output_virtual = self.output_is_virtual();
        let input_ready = self.input_device.is_some();
        let mic_level = normalize_peak(self.mic_level);
        let peak_db = peak_to_db(self.output_level_l.max(self.output_level_r));
        let peak_label = peak_db
            .map(|db| format!("{db:>5.1}"))
            .unwrap_or_else(|| "  −∞  ".to_string());

        let refresh = Button::new("refresh-devices")
            .icon(Icon::new(AppIcon::RefreshCw))
            .small()
            .ghost()
            .accessibility_label("Refresh audio devices")
            .tooltip("Refresh audio devices")
            .on_click(cx.listener(|this, _, window, cx| {
                this.refresh_devices(window, cx);
            }));

        let output_select = Select::new(&self.output_select)
            .w_full()
            .accessibility_label("Audio output")
            .icon(Icon::new(AppIcon::Cable))
            .placeholder("No output")
            .disabled(self.output_devices.is_empty());

        let input_select = Select::new(&self.input_select)
            .w_full()
            .accessibility_label("Input microphone")
            .icon(Icon::new(AppIcon::Mic))
            .placeholder("No microphone")
            .disabled(self.input_devices.is_empty());

        let monitor_select = Select::new(&self.monitor_select)
            .w_full()
            .accessibility_label("Headphone monitor")
            .icon(Icon::new(AppIcon::Headphones))
            .placeholder("No monitor")
            .disabled(self.output_device.is_none());

        let (route_label, route_color, route_hint) = if !output_ready {
            ("NO OUTPUT", p.signal, "Connect a device and press refresh.")
        } else if output_virtual {
            (
                "VIRTUAL MICROPHONE",
                p.green,
                "In Discord, select the cable's Output side as your microphone.",
            )
        } else {
            (
                "DIRECT OUTPUT",
                p.amber,
                "Choose a virtual cable to send sounds to the microphone.",
            )
        };

        let output_block = div()
            .v_flex()
            .gap_1()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(field_label("SOUND OUTPUT", p.ink_muted))
                    .child(refresh),
            )
            .child(output_select)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().size_1p5().rounded_full().bg(route_color))
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(route_color)
                            .child(route_label),
                    ),
            )
            .when(!output_virtual, |this| {
                this.child(
                    div()
                        .text_xs()
                        .line_height(relative(1.35))
                        .text_color(p.ink_muted)
                        .child(route_hint),
                )
            });

        let input_block = div()
            .v_flex()
            .gap_1()
            .child(field_label("VOICE INPUT", p.ink_muted))
            .child(input_select)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(if input_ready { p.ink_muted } else { p.signal })
                            .child(if input_ready {
                                self.input_summary()
                            } else {
                                SharedString::from("No input")
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(p.ink_muted)
                                    .child("SIGNAL"),
                            )
                            .child(
                                div().w_16().h_1().rounded_full().bg(p.line).child(
                                    div()
                                        .h_full()
                                        .w(relative(mic_level.clamp(0.0, 1.0)))
                                        .rounded_full()
                                        .bg(p.green),
                                ),
                            ),
                    ),
            );

        let monitor_active = self.monitor_device.is_some();
        let monitor_block = div()
            .v_flex()
            .gap_1()
            .child(field_label("HEADPHONE MONITOR", p.ink_muted))
            .child(monitor_select)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(p.ink_muted)
                            .child("HEAR THE MIX IN HEADPHONES"),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(div().size_1p5().rounded_full().bg(if monitor_active {
                                p.green
                            } else {
                                p.line_strong
                            }))
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(if monitor_active { p.green } else { p.ink_muted })
                                    .child(if monitor_active { "ON" } else { "OFF" }),
                            ),
                    ),
            );

        let headphones_only = h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(p.line)
            .pt_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap_0()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.ink)
                            .child("Headphones only"),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .line_height(relative(1.25))
                            .text_color(if self.headphones_only {
                                p.green
                            } else {
                                p.ink_muted
                            })
                            .child(if self.headphones_only {
                                "SOUNDS SKIP THE VIRTUAL MIC"
                            } else {
                                "Sounds also go to the virtual mic"
                            }),
                    ),
            )
            .child(
                div().flex_shrink_0().child(
                    Switch::new("headphones-only")
                        .checked(self.headphones_only)
                        .disabled(!monitor_active)
                        .accessibility_label("Play the sounds on the headphones only")
                        .on_change(cx.listener(|this, checked, window, cx| {
                            this.toggle_headphones_only(*checked, window, cx);
                        })),
                ),
            );

        let voice_mix = h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(p.line)
            .pt_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap_0()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.ink)
                            .child("Mix my voice"),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .line_height(relative(1.25))
                            .text_color(p.ink_muted)
                            .child("Voice + sounds on one channel"),
                    ),
            )
            .child(
                div().flex_shrink_0().child(
                    Switch::new("voice-mix")
                        .checked(self.mic_monitor)
                        .disabled(!input_ready)
                        .accessibility_label("Mix the microphone with the sounds")
                        .on_change(cx.listener(|this, checked, _, cx| {
                            this.toggle_mic_monitor(*checked, cx);
                        })),
                ),
            );

        let plate = div()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(p.line)
            .bg(p.paper_hi)
            .p_3()
            .v_flex()
            .gap_2()
            .child(output_block)
            .child(div().h(px(1.0)).w_full().bg(p.line))
            .child(input_block)
            .child(monitor_block)
            .child(headphones_only)
            .child(voice_mix);

        let error_note = self.audio_error.as_ref().map(|error| {
            div()
                .rounded(cx.theme().radius)
                .bg(p.signal_soft)
                .border_1()
                .border_color(p.signal.opacity(0.35))
                .px_3()
                .py_2()
                .text_xs()
                .line_height(relative(1.4))
                .text_color(p.ink)
                .child(error.clone())
        });

        let meter_card = div()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(p.console_line)
            .bg(p.meter_face)
            .p_3()
            .v_flex()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(p.cream_muted)
                            .child("OUTPUT LEVEL"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(p.amber)
                                    .child(peak_label),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(p.cream_muted)
                                    .child("dB"),
                            ),
                    ),
            )
            .child(vu_meter(self.output_level_l, self.output_level_r))
            .child(
                h_flex()
                    .justify_between()
                    .px_1()
                    .font_family(MONO_FONT)
                    .text_xs()
                    .text_color(p.cream_muted.opacity(0.55))
                    .children(["-48", "-24", "-12", "-6", "0"].map(|label| div().child(label))),
            )
            .child(
                h_flex()
                    .gap_3()
                    .border_t_1()
                    .border_color(p.console_line)
                    .pt_2()
                    .child(legend_dot(p.amber, "L"))
                    .child(legend_dot(p.green, "R"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(p.cream_muted)
                            .child(if self.headphones_only {
                                "HEADPHONES ONLY"
                            } else if output_virtual {
                                "ROUTING ACTIVE"
                            } else {
                                "MONITOR ONLY"
                            }),
                    ),
            );

        div()
            .w(rems(ROUTING_PANEL_WIDTH_REM))
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .bg(p.console)
            .border_l_1()
            .border_color(p.console_line)
            .child(
                div()
                    .id("routing-scroll")
                    .h_full()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .p_4()
                            .flex()
                            .flex_col()
                            .min_h_full()
                            .gap_3()
                            .when_some(error_note, |this, note| this.child(note))
                            .child(plate)
                            .child(meter_card),
                    ),
            )
    }

    fn render_settings(&mut self, cx: &mut gpui_kit::Context<Self>) -> AnyElement {
        let p = palette();

        let header = h_flex()
            .justify_between()
            .items_end()
            .w_full()
            .gap_3()
            .child(
                div()
                    .font_family(DISPLAY_FONT)
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.cream)
                    .child("Settings"),
            )
            .child(
                Button::new("close-settings")
                    .label("Back to the board")
                    .icon(Icon::new(AppIcon::ArrowLeft))
                    .small()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
            );

        let nav = self.render_settings_nav(cx);
        let body = match self.settings_section {
            SettingsSection::Preferences => self.render_settings_preferences(cx),
            SettingsSection::About => self.render_settings_about(cx),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .bg(p.paper)
            .px_5()
            .py_4()
            .child(header)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .gap_4()
                    .child(nav)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .v_flex()
                            .gap_3()
                            .rounded(cx.theme().radius_lg)
                            .border_1()
                            .border_color(p.line)
                            .bg(p.paper_hi)
                            .p_4()
                            .child(body),
                    ),
            )
            .into_any_element()
    }

    /// The category list: one row per settings section.
    fn render_settings_nav(&mut self, cx: &mut gpui_kit::Context<Self>) -> AnyElement {
        let p = palette();
        let mut rows: Vec<AnyElement> = Vec::new();
        for section in SettingsSection::ALL {
            let selected = self.settings_section == section;
            rows.push(
                div()
                    .id(("settings-section", section as usize))
                    .w_full()
                    .h_9()
                    .px_3()
                    .rounded(cx.theme().radius)
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .bg(if selected { p.paper_lo } else { p.paper_hi })
                    .hover(|this| this.bg(p.paper_lo))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_settings_section(section, cx);
                    }))
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(if selected { p.cream } else { p.ink_muted })
                            .child(section.label()),
                    )
                    .child(
                        Icon::new(AppIcon::ChevronRight)
                            .size_3()
                            .text_color(if selected {
                                p.blue
                            } else {
                                p.ink_muted.opacity(0.35)
                            }),
                    )
                    .into_any_element(),
            );
        }

        v_flex()
            .w(px(232.0))
            .flex_shrink_0()
            .gap_1()
            .children(rows)
            .into_any_element()
    }

    fn render_settings_preferences(&mut self, cx: &mut gpui_kit::Context<Self>) -> AnyElement {
        let p = palette();

        v_flex()
            .w_full()
            .gap_5()
            .child(settings_heading(
                "Preferences",
                "How the board behaves while you play.",
                p.ink_muted,
                None,
            ))
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_6()
                    .border_t_1()
                    .border_color(p.line)
                    .pt_4()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.ink)
                                    .child("Overlapping sounds"),
                            )
                            .child(
                                div()
                                    .max_w(px(640.0))
                                    .text_sm()
                                    .line_height(relative(1.45))
                                    .text_color(p.ink_muted)
                                    .child(
                                        "A new pad plays on top of the one already on air instead of \
                                         interrupting it, so a sting can sit under a voice or two \
                                         clips can run together. Triggering the same pad again \
                                         restarts it; stop or Esc still silences everything.",
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(if self.polyphonic {
                                        p.green
                                    } else {
                                        p.ink_muted
                                    })
                                    .child(if self.polyphonic { "ON" } else { "OFF" }),
                            )
                            .child(
                                Switch::new("polyphonic")
                                    .checked(self.polyphonic)
                                    .accessibility_label("Play pads on top of each other")
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.toggle_polyphonic(*checked, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Version, update check, release notes and where the bank lives, in one
    /// category: they are all answers to "what am I running?".
    fn render_settings_about(&mut self, cx: &mut gpui_kit::Context<Self>) -> AnyElement {
        let p = palette();
        let release = self.latest_release.clone();
        let newer = release.as_ref().is_some_and(|release| release.is_newer());
        let downloading = self.update_downloading;
        let installable = self.available_update.is_some() && !downloading;

        let (status, status_color) = if self.checking_updates {
            (
                "Checking GitHub for the latest release…".to_string(),
                p.ink_muted,
            )
        } else if let Some(error) = &self.update_check_error {
            (error.to_string(), p.signal)
        } else if let Some(release) = &release {
            if newer {
                if release.setup.is_some() {
                    (
                        format!(
                            "v{} is ready: download it and the setup does the rest.",
                            release.version
                        ),
                        p.green,
                    )
                } else {
                    (
                        format!("v{} is published without a Windows setup.", release.version),
                        p.amber,
                    )
                }
            } else {
                (
                    format!(
                        "You are on the latest release, v{}.",
                        update::CURRENT_VERSION
                    ),
                    p.ink_muted,
                )
            }
        } else {
            ("No release found on GitHub yet.".to_string(), p.ink_muted)
        };

        let latest_row = v_flex()
            .gap_0p5()
            .child(field_label("LATEST", p.ink_muted))
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_sm()
                    .text_color(if newer { p.green } else { p.ink })
                    .child(match &release {
                        Some(release) => format!("v{}", release.version),
                        None => "—".to_string(),
                    }),
            );

        let build_row = v_flex()
            .gap_0p5()
            .child(field_label("BUILD", p.ink_muted))
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_sm()
                    .text_color(if cfg!(debug_assertions) {
                        p.amber
                    } else {
                        p.ink
                    })
                    .child(if cfg!(debug_assertions) {
                        "Development"
                    } else {
                        "Release"
                    }),
            );

        let check_button = Button::new("check-updates")
            .label(if self.checking_updates {
                "Checking…"
            } else {
                "Check for updates"
            })
            .icon(Icon::new(AppIcon::RefreshCw))
            .small()
            .ghost()
            .disabled(self.checking_updates || downloading)
            .on_click(cx.listener(|this, _, window, cx| this.check_updates(window, cx)));

        let install_button = Button::new("install-update")
            .label(if downloading {
                "Downloading…"
            } else {
                "Install update"
            })
            .icon(Icon::new(AppIcon::CircleCheck))
            .primary()
            .small()
            .disabled(!installable)
            .on_click(cx.listener(|this, _, window, cx| this.install_update(window, cx)));

        let release_meta = match &release {
            Some(release) => match release
                .published_at
                .as_deref()
                .and_then(|stamp| stamp.get(..10))
            {
                Some(date) => format!("v{} · published {date}", release.version),
                None => format!("v{}", release.version),
            },
            None => "Nothing to show yet".to_string(),
        };

        let open_on_github = Button::new("open-release")
            .label("Open on GitHub")
            .icon(Icon::new(AppIcon::ExternalLink))
            .small()
            .ghost()
            .disabled(release.is_none())
            .on_click(cx.listener(|this, _, _, cx| this.open_release_page(cx)));

        let notes: AnyElement = if self.checking_updates && release.is_none() {
            settings_placeholder("Checking GitHub…", p.ink_muted)
        } else if let Some(error) = &self.update_check_error {
            settings_placeholder(error.to_string(), p.signal)
        } else if let Some(release) = &release {
            if release.notes.trim().is_empty() {
                settings_placeholder("This release has no notes.", p.ink_muted)
            } else {
                release_notes_body(&release.notes)
            }
        } else {
            settings_placeholder(
                "No published release to read. Publish one on GitHub and press Check for updates.",
                p.ink_muted,
            )
        };

        let profile = super::state_path()
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_else(|| "Not available".to_string());

        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .gap_4()
            .child(settings_heading(
                format!("SimpleSoundboard {}", update::CURRENT_TAG),
                "Version, updates, release notes and where the bank is saved.",
                p.ink_muted,
                None,
            ))
            .child(
                v_flex()
                    .gap_3()
                    .pt_1()
                    .child(h_flex().gap_8().child(latest_row).child(build_row))
                    .child(
                        div()
                            .text_sm()
                            .line_height(relative(1.4))
                            .text_color(status_color)
                            .child(status),
                    )
                    .when_some(self.update_error.as_ref(), |this, error| {
                        this.child(
                            div()
                                .rounded(cx.theme().radius)
                                .border_1()
                                .border_color(p.signal.opacity(0.4))
                                .bg(p.signal_soft)
                                .px_3()
                                .py_2()
                                .text_xs()
                                .line_height(relative(1.4))
                                .text_color(p.cream)
                                .child(error.clone()),
                        )
                    })
                    .child(h_flex().gap_2().child(check_button).child(install_button)),
            )
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .v_flex()
                    .gap_3()
                    .border_t_1()
                    .border_color(p.line)
                    .pt_4()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_start()
                            .gap_3()
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .gap_1()
                                    .child(section_label("RELEASE NOTES", p.ink_muted))
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_xs()
                                            .text_color(p.ink_muted)
                                            .child(release_meta),
                                    ),
                            )
                            .child(open_on_github),
                    )
                    .child(
                        div()
                            .id("release-notes")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scrollbar()
                            .child(notes),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(field_label("SETTINGS FILE", p.ink_muted)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(p.ink_muted)
                            .child(profile),
                    ),
            )
            .into_any_element()
    }

    fn render_transport(&mut self, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let p = palette();
        let selected = self.selected_sound();
        let title = selected
            .map(|sound| sound.title.clone())
            .unwrap_or_else(|| SharedString::from("No sound selected"));
        let subtitle = selected
            .map(|sound| {
                format!(
                    "{} · {} · {}",
                    sound.format_label(),
                    format_duration(sound.duration()),
                    sound.location_label()
                )
            })
            .unwrap_or_else(|| "Choose a pad from the bank to start".to_string());

        let current_dot = if self.is_playing() {
            p.signal
        } else if self.transport.is_some() {
            p.amber
        } else {
            p.cream_muted.opacity(0.45)
        };

        let prev = console_icon_button(
            cx,
            "transport-prev",
            AppIcon::SkipBack,
            "Previous track",
            !self.sounds.is_empty(),
        )
        .on_click(cx.listener(|this, _, window, cx| this.previous(window, cx)));

        let next = console_icon_button(
            cx,
            "transport-next",
            AppIcon::SkipForward,
            "Next track",
            !self.sounds.is_empty(),
        )
        .on_click(cx.listener(|this, _, window, cx| this.skip(1, window, cx)));

        let stop = console_icon_button(
            cx,
            "transport-stop",
            AppIcon::Square,
            "Stop · Esc",
            self.transport.is_some(),
        )
        .on_click(cx.listener(|this, _, window, cx| this.stop_playback(window, cx)));

        let play_icon = if self.is_playing() {
            AppIcon::Pause
        } else {
            AppIcon::Play
        };
        let play_label = if self.is_playing() { "Pause" } else { "Play" };
        let play = Button::new("transport-play")
            .primary()
            .size_10()
            .p_0()
            .rounded_full()
            .accessibility_label(format!("{play_label} the selected track"))
            .tooltip(format!("{play_label} · Ctrl+P"))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_playback(window, cx)))
            .child(Icon::new(play_icon).size_4().text_color(p.cream));

        let loop_color = if self.looping { p.amber } else { p.cream_muted };
        let loop_button = Button::new("transport-loop")
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(if self.looping {
                        p.console_hi
                    } else {
                        p.console
                    })
                    .foreground(loop_color)
                    .hover(p.console_hi)
                    .active(p.console_line),
            )
            .size_8()
            .p_0()
            .rounded(cx.theme().radius)
            .icon(Icon::new(AppIcon::Repeat2).size_4().text_color(loop_color))
            .accessibility_label("Loop the selected track")
            .tooltip("Loop the track · Ctrl+L")
            .on_click(cx.listener(|this, _, _, cx| this.toggle_loop(cx)));

        let mute_icon = if self.muted || self.master_volume <= 0.001 {
            AppIcon::VolumeX
        } else {
            AppIcon::Volume2
        };
        let mute = console_icon_button(
            cx,
            "transport-mute",
            mute_icon,
            if self.muted { "Unmute" } else { "Mute" },
            true,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx)));

        let volume_slider = Slider::new(&self.master_slider)
            .bg(p.amber)
            .text_color(p.cream)
            .accessibility_label("Master volume");
        let seek_slider = Slider::new(&self.seek_slider)
            .bg(p.blue)
            .text_color(p.cream)
            .accessibility_label("Track position")
            .disabled(self.selected_duration() <= 0.0);

        let controls = h_flex()
            .justify_center()
            .items_center()
            .gap_2()
            .child(prev)
            .child(play)
            .child(stop)
            .child(next)
            .child(div().w_2())
            .child(loop_button);

        let timeline = h_flex()
            .w_full()
            .max_w_128()
            .items_center()
            .gap_3()
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_xs()
                    .text_color(p.cream_muted)
                    .child(self.playhead_time()),
            )
            .child(div().flex_1().min_w_0().child(seek_slider))
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_xs()
                    .text_color(p.cream_muted)
                    .child(format_duration(self.selected_duration())),
            );

        let volume = h_flex()
            .w_56()
            .flex_shrink_0()
            .items_center()
            .justify_end()
            .gap_3()
            .child(mute)
            .child(
                div()
                    .v_flex()
                    .gap_0()
                    .flex_1()
                    .min_w_0()
                    .max_w_32()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(p.cream_muted)
                                    .child("MASTER"),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(if self.muted { p.amber } else { p.cream_muted })
                                    .child(self.volume_summary()),
                            ),
                    )
                    .child(volume_slider),
            );

        h_flex()
            .h_24()
            .flex_shrink_0()
            .w_full()
            .px_5()
            .gap_5()
            .items_center()
            .bg(p.console)
            .border_t_1()
            .border_color(p.console_line)
            .child(
                div()
                    .w_64()
                    .flex_shrink_0()
                    .min_w_0()
                    .v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().size_1p5().rounded_full().bg(current_dot))
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(p.cream_muted)
                                    .child(if self.is_playing() {
                                        "ON AIR"
                                    } else if self.transport.is_some() {
                                        "PAUSED"
                                    } else {
                                        "READY"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(DISPLAY_FONT)
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.cream)
                            .child(title),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(p.cream_muted)
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .child(controls)
                    .child(timeline),
            )
            .child(volume)
    }
}

#[derive(Clone, Copy)]
enum WindowControlAction {
    Minimize,
    Maximize,
    Close,
}

fn window_control_button(
    cx: &mut gpui_kit::Context<SoundboardApp>,
    id: &'static str,
    icon: AppIcon,
    hover_bg: Hsla,
    active_bg: Hsla,
    accessibility_label: &'static str,
    action: WindowControlAction,
) -> Button {
    let p = palette();
    Button::new(id)
        .icon(Icon::new(icon).size_3p5().text_color(p.cream))
        .custom(
            ButtonCustomVariant::new(cx)
                .color(p.console)
                .foreground(p.cream)
                .hover(hover_bg)
                .active(active_bg),
        )
        .w_12()
        .h_full()
        .p_0()
        .rounded(px(0.0))
        .tab_stop(false)
        .accessibility_label(accessibility_label)
        .on_click(move |_, window, _| match action {
            WindowControlAction::Minimize => window.minimize_window(),
            WindowControlAction::Maximize => toggle_window_expanded(window),
            WindowControlAction::Close => window.remove_window(),
        })
}

fn toggle_window_expanded(window: &Window) {
    if window.is_fullscreen() {
        window.toggle_fullscreen();
    } else if window.is_maximized() {
        restore_window(window);
    } else {
        window.zoom_window();
    }
}

#[cfg(windows)]
fn restore_window(window: &Window) {
    use raw_window_handle::RawWindowHandle;

    const SW_RESTORE: i32 = 9;
    const WM_SIZE: u32 = 0x0005;

    #[repr(C)]
    struct ClientRect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn ShowWindow(hwnd: *mut std::ffi::c_void, command: i32) -> i32;
        fn GetClientRect(hwnd: *mut std::ffi::c_void, rect: *mut ClientRect) -> i32;
        fn PostMessageW(
            hwnd: *mut std::ffi::c_void,
            message: u32,
            wparam: usize,
            lparam: isize,
        ) -> i32;
    }

    if let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(win32) = handle.as_raw()
    {
        let hwnd = win32.hwnd.get() as *mut std::ffi::c_void;
        unsafe {
            ShowWindow(hwnd, SW_RESTORE);
            let mut rect = ClientRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetClientRect(hwnd, &mut rect) != 0 {
                let width = (rect.right - rect.left).max(1);
                let height = (rect.bottom - rect.top).max(1);
                let lparam = ((height as isize) << 16) | (width as isize & 0xFFFF);
                // GPUI ignores the resize produced while the window is being
                // restored from the click handler, so ask for one more pass
                // after the current event has been processed.
                PostMessageW(hwnd, WM_SIZE, 0, lparam);
            }
        }
    }
}

#[cfg(not(windows))]
fn restore_window(_: &Window) {}

#[derive(Clone)]
struct TileDrag {
    id: SoundId,
}

struct SoundDragPreview {
    title: SharedString,
}

impl Render for SoundDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let p = palette();
        h_flex()
            .w_56()
            .gap_2()
            .items_center()
            .px_3()
            .py_2()
            .rounded(px(10.0))
            .bg(p.console_hi)
            .border_1()
            .border_color(p.blue)
            .shadow_md()
            .child(
                Icon::new(AppIcon::GripVertical)
                    .size_4()
                    .text_color(p.cream_muted),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(DISPLAY_FONT)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.cream)
                    .child(self.title.clone()),
            )
    }
}

/// Peak envelope for the `start_fraction..end_fraction` slice of the clip.
fn peak_bars(samples: &[f32], bars: usize, start_fraction: f32, end_fraction: f32) -> Vec<f32> {
    let frames = samples.len() / 2;
    if frames == 0 || bars == 0 {
        return Vec::new();
    }
    let from = (start_fraction.clamp(0.0, 1.0) * frames as f32).floor() as usize;
    let to = (end_fraction.clamp(0.0, 1.0) * frames as f32)
        .ceil()
        .max(from as f32 + 1.0)
        .min(frames as f32) as usize;
    if to <= from {
        return Vec::new();
    }
    let span = to - from;
    let mut peaks = Vec::with_capacity(bars);
    for bar in 0..bars {
        let start = from + bar * span / bars;
        let end = (from + (bar + 1) * span / bars).max(start + 1).min(to);
        let stride = ((end - start) / 64).max(1);
        let mut peak = 0.0f32;
        for frame in (start..end).step_by(stride) {
            peak = peak
                .max(samples[frame * 2].abs())
                .max(samples[frame * 2 + 1].abs());
        }
        peaks.push(peak.sqrt().clamp(0.0, 1.0));
    }
    peaks
}

fn section_label(label: &'static str, color: Hsla) -> impl IntoElement {
    div()
        .font_family(MONO_FONT)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(label)
}

fn field_label(label: &'static str, color: Hsla) -> impl IntoElement {
    div()
        .font_family(MONO_FONT)
        .text_xs()
        .text_color(color)
        .child(label)
}

/// The title block at the top of a settings category: a heading, a line of
/// context and an optional action on the right.
fn settings_heading(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    subtitle_color: Hsla,
    action: Option<AnyElement>,
) -> AnyElement {
    let p = palette();
    h_flex()
        .justify_between()
        .items_start()
        .gap_3()
        .w_full()
        .child(
            v_flex()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .truncate()
                        .font_family(DISPLAY_FONT)
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink)
                        .child(title.into()),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_xs()
                        .line_height(relative(1.3))
                        .text_color(subtitle_color)
                        .child(subtitle.into()),
                ),
        )
        .child(match action {
            Some(action) => action,
            None => div().into_any_element(),
        })
        .into_any_element()
}

fn settings_placeholder(message: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .w_full()
        .text_sm()
        .line_height(relative(1.4))
        .text_color(color)
        .child(message.into())
        .into_any_element()
}

/// A line of release notes, after the light markdown GitHub lets authors use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ReleaseNote {
    Heading(String),
    Bullet(String),
    Text(String),
}

/// Split a release body into the pieces the settings page renders.
pub(super) fn release_note_lines(body: &str) -> Vec<ReleaseNote> {
    let mut notes = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed == "***" {
            continue;
        }
        if trimmed.starts_with('#') {
            let heading = strip_note_markup(trimmed.trim_start_matches('#').trim());
            if !heading.is_empty() {
                notes.push(ReleaseNote::Heading(heading));
            }
            continue;
        }
        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let item = strip_note_markup(item);
            if !item.is_empty() {
                notes.push(ReleaseNote::Bullet(item));
            }
            continue;
        }
        notes.push(ReleaseNote::Text(strip_note_markup(trimmed)));
    }
    notes
}

/// Drop the emphasis markers that would otherwise show up as punctuation.
fn strip_note_markup(text: &str) -> String {
    text.replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn release_notes_body(body: &str) -> AnyElement {
    let p = palette();
    let mut rows: Vec<AnyElement> = Vec::new();
    for note in release_note_lines(body) {
        rows.push(match note {
            ReleaseNote::Heading(text) => div()
                .pt_1()
                .font_family(MONO_FONT)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.ink_muted)
                .child(text)
                .into_any_element(),
            ReleaseNote::Bullet(text) => h_flex()
                .items_start()
                .gap_2()
                .child(div().text_sm().text_color(p.ink_muted).child("•"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .line_height(relative(1.45))
                        .text_color(p.ink)
                        .child(text),
                )
                .into_any_element(),
            ReleaseNote::Text(text) => div()
                .text_sm()
                .line_height(relative(1.45))
                .text_color(p.ink)
                .child(text)
                .into_any_element(),
        });
    }

    div()
        .w_full()
        .v_flex()
        .gap_2()
        .pb_2()
        .children(rows)
        .into_any_element()
}

fn sidebar_nav_button(
    cx: &App,
    id: &'static str,
    icon: AppIcon,
    label: &'static str,
    active: bool,
    alert: bool,
) -> Button {
    let p = palette();
    let color = if active { p.cream } else { p.cream_muted };
    let icon_color = if active { p.amber } else { color };
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(if active { p.console_hi } else { p.console })
                .foreground(color)
                .hover(p.console_hi)
                .active(p.console_line),
        )
        .w(px(64.0))
        .h(px(54.0))
        .p_0()
        .rounded(cx.theme().radius_lg)
        .tab_stop(false)
        .accessibility_label(label)
        .tooltip(label)
        .child(
            v_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .relative()
                        .child(Icon::new(icon).size_5().text_color(icon_color))
                        .when(alert, |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .top(px(-2.0))
                                    .right(px(-4.0))
                                    .size_1p5()
                                    .rounded_full()
                                    .bg(p.signal),
                            )
                        }),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_xs()
                        .text_color(color)
                        .child(label),
                ),
        )
}

fn console_icon_button(
    cx: &App,
    id: &'static str,
    icon: AppIcon,
    tooltip: &'static str,
    enabled: bool,
) -> Button {
    let p = palette();
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(p.console)
                .foreground(if enabled {
                    p.cream
                } else {
                    p.cream_muted.opacity(0.45)
                })
                .hover(p.console_hi)
                .active(p.console_line),
        )
        .size_8()
        .p_0()
        .rounded(cx.theme().radius)
        .icon(Icon::new(icon).size_4().text_color(if enabled {
            p.cream
        } else {
            p.cream_muted.opacity(0.45)
        }))
        .accessibility_label(tooltip)
        .tooltip(tooltip)
        .disabled(!enabled)
}

fn legend_dot(color: Hsla, label: &'static str) -> impl IntoElement {
    h_flex()
        .gap_1()
        .items_center()
        .child(div().size_1p5().rounded_full().bg(color))
        .child(
            div()
                .font_family(MONO_FONT)
                .text_xs()
                .text_color(color)
                .child(label),
        )
}

fn placeholder_waveform() -> Vec<f32> {
    (0..28)
        .map(|index| 0.2 + ((index as f32 * 0.7).sin().abs() * 0.5))
        .collect()
}

/// Horizontal space the pad waveform has to itself: `p_4` on both sides plus
/// the 1px tile border.
const WAVEFORM_INSET_X: f32 = 34.0;

/// Gap between two waveform bars (`gap_1`) and the thinnest a bar may get.
const WAVEFORM_BAR_GAP: f32 = 4.0;
const WAVEFORM_BAR_MIN_WIDTH: f32 = 1.0;

/// Bars the pad waveform can show without spilling out of a pad that is
/// `tile_width` wide.
///
/// Bars sit in a row with a fixed gap, so their minimum footprint is wider
/// than a narrow pad's content box. Dropping bars there keeps the envelope
/// inside the tile instead of letting the last ones overflow it.
fn waveform_bar_capacity(tile_width: f32) -> usize {
    let inner = (tile_width - WAVEFORM_INSET_X).max(1.0);
    ((inner + WAVEFORM_BAR_GAP) / (WAVEFORM_BAR_MIN_WIDTH + WAVEFORM_BAR_GAP))
        .floor()
        .max(1.0) as usize
}

/// Max-pool a peak envelope down to at most `bars` values, keeping the
/// loudest sample of each span so transients survive the reduction.
fn fit_peaks(peaks: &[f32], bars: usize) -> Vec<f32> {
    if bars == 0 || peaks.is_empty() {
        return Vec::new();
    }
    if peaks.len() <= bars {
        return peaks.to_vec();
    }
    (0..bars)
        .map(|bar| {
            let start = bar * peaks.len() / bars;
            let end = ((bar + 1) * peaks.len() / bars).max(start + 1);
            peaks[start..end].iter().copied().fold(0.0f32, f32::max)
        })
        .collect()
}

/// Height of the pad waveform band at rest (`h_6`) and the extra height the
/// hover zoom adds to it.
const WAVEFORM_ROW_REMS: f32 = 1.5;
const WAVEFORM_GROW_REMS: f32 = 1.1;

/// Critically damped spring behind the hover zoom: about a fifth of a second
/// to settle, without a bounce that would outgrow the free space in the pad.
const WAVEFORM_GROW_SPRING: SpringConfig = SpringConfig::new(900.0, 60.0, 1.0);

/// The pad waveform band.
///
/// `grow` scales the band from its resting size (0) to the hovered size (1),
/// and `hover` is the position under the pointer: the bars up to it light up
/// in the seek colour and a playhead marks the exact point a click would hit.
fn waveform_band(
    peaks: &[f32],
    playing: bool,
    progress: f32,
    hover: Option<f32>,
    grow: f32,
    p: &'static Palette,
) -> impl IntoElement {
    let count = peaks.len();
    let idle_alpha = if playing {
        0.28 - 0.06 * grow
    } else {
        0.45 - 0.12 * grow
    };
    let preview_alpha = 0.55 + 0.45 * grow;
    let height_scale = 1.0 + 0.62 * grow;
    h_flex()
        .relative()
        .size_full()
        .items_end()
        .gap_1()
        // Belt and braces: if the fitted count is ever off, clip instead of
        // painting bars over the tile border and the next pad.
        .overflow_x_hidden()
        .children(peaks.iter().enumerate().map(move |(bar, peak)| {
            let played = super::waveform_bar_filled(bar, count, progress);
            let previewed =
                hover.is_some_and(|ratio| super::waveform_bar_filled(bar, count, ratio));
            let color = if playing && played {
                p.signal
            } else if previewed {
                p.blue.opacity(preview_alpha)
            } else {
                p.cream_muted.opacity(idle_alpha)
            };
            div()
                .flex_1()
                .min_w(px(1.0))
                .h(rems((0.2 + peak.clamp(0.0, 1.0) * 1.4) * height_scale))
                .rounded_full()
                .bg(color)
        }))
        .when_some(hover, move |this, ratio| {
            this.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(ratio))
                    .ml(px(-1.0))
                    .w(px(2.0))
                    .rounded_full()
                    .bg(p.cream.opacity(0.45 + 0.55 * grow)),
            )
        })
}

/// A compact analog VU face. The scale, tick rails and both needles are painted
/// as vectors so the visual stays crisp at every display scale.
fn vu_meter(level_l: f32, level_r: f32) -> impl IntoElement {
    let p = palette();
    let l = normalize_peak(level_l);
    let r = normalize_peak(level_r);
    let tick_major = p.cream_muted.opacity(0.58);
    let tick_minor = p.cream_muted.opacity(0.25);
    let tick_hot = p.signal.opacity(0.75);
    let arc = p.cream_muted.opacity(0.28);
    let center_color = p.cream;
    let needle_l = p.amber;
    let needle_r = p.green;

    canvas(
        move |bounds, _, _| bounds,
        move |bounds, _, window, cx| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            let origin_x = f32::from(bounds.origin.x);
            let origin_y = f32::from(bounds.origin.y);

            // A shallow instrument arc with its pivot just below the visible face.
            let pivot = point(px(origin_x + width * 0.5), px(origin_y + height * 0.91));
            let radius = width.min(height * 1.6) * 0.43;
            let start = 200.0_f32.to_radians();
            let sweep = 140.0_f32.to_radians();
            let at = |t: f32| {
                let angle = start + sweep * t.clamp(0.0, 1.0);
                point(
                    px(origin_x + width * 0.5 + radius * angle.cos()),
                    px(origin_y + height * 0.91 + radius * angle.sin()),
                )
            };

            let mut arc_builder = PathBuilder::stroke(px(1.0));
            for step in 0..=48 {
                let point = at(step as f32 / 48.0);
                if step == 0 {
                    arc_builder.move_to(point);
                } else {
                    arc_builder.line_to(point);
                }
            }
            if let Ok(path) = arc_builder.build() {
                window.paint_path(path, arc);
            }

            let ticks = 41;
            for index in 0..=ticks {
                let t = index as f32 / ticks as f32;
                let angle = start + sweep * t;
                let outer = radius;
                let inner = radius
                    - if index % 5 == 0 { 10.0 } else { 5.0 }
                    - if t > 0.88 { 2.0 } else { 0.0 };
                let outer_point = point(
                    px(origin_x + width * 0.5 + outer * angle.cos()),
                    px(origin_y + height * 0.91 + outer * angle.sin()),
                );
                let inner_point = point(
                    px(origin_x + width * 0.5 + inner * angle.cos()),
                    px(origin_y + height * 0.91 + inner * angle.sin()),
                );
                let mut tick = PathBuilder::stroke(px(if index % 5 == 0 { 1.4 } else { 1.0 }));
                tick.move_to(outer_point);
                tick.line_to(inner_point);
                if let Ok(path) = tick.build() {
                    window.paint_path(
                        path,
                        if t > 0.88 {
                            tick_hot
                        } else if index % 5 == 0 {
                            tick_major
                        } else {
                            tick_minor
                        },
                    );
                }
            }

            let mut needle = |level: f32, color: Hsla, length: f32, width_px: f32| {
                let angle = start + sweep * level.clamp(0.0, 1.0);
                let end = point(
                    px(origin_x + width * 0.5 + radius * length * angle.cos()),
                    px(origin_y + height * 0.91 + radius * length * angle.sin()),
                );
                let mut path = PathBuilder::stroke(px(width_px));
                path.move_to(pivot);
                path.line_to(end);
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            needle(r, needle_r, 0.84, 1.4);
            needle(l, needle_l, 0.94, 2.0);

            window.paint_quad(quad(
                gpui_kit::Bounds {
                    origin: point(
                        px(origin_x + width * 0.5 - 4.0),
                        px(origin_y + height * 0.91 - 4.0),
                    ),
                    size: gpui_kit::size(px(8.0), px(8.0)),
                },
                cx.theme().radius_full(),
                center_color,
                px(0.0),
                transparent_black(),
                Default::default(),
            ));
        },
    )
    .w_full()
    .h_32()
}

/// Diameter of the pointer reach around an EQ node, in px.
const EQ_NODE_REACH: f32 = 18.0;

/// Height of the pad EQ graph, in px.
const EQ_GRAPH_HEIGHT: f32 = 116.0;

/// Length of the sample window the EQ panel's live spectrum is computed
/// from, in samples: about 43 ms at 48 kHz.
const SPECTRUM_SIZE: usize = 2048;

/// A spectrum bar at or below this decibel count reads as silence.
const SPECTRUM_FLOOR_DB: f32 = -54.0;

/// The pad equalizer panel shown under the pad's EQ button.
///
/// Five bell nodes sit on a log frequency axis. Dragging a node up or down
/// raises or cuts that portion of the sound, dragging sideways moves the bell
/// along the axis, and the scroll wheel sets how wide the bell is, the way a
/// music editor's parametric EQ does.
fn render_eq_panel(
    id: SoundId,
    bands: EqBands,
    app: WeakEntity<SoundboardApp>,
    bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus: Option<usize>,
    dragging: bool,
) -> AnyElement {
    let p = palette();
    let focus_band = focus
        .and_then(|band| bands.get(band).copied())
        .unwrap_or_else(|| default_eq_bands()[2]);

    let graph = div()
        .relative()
        .w_full()
        .h(px(EQ_GRAPH_HEIGHT))
        .rounded(px(6.0))
        .bg(p.meter_face)
        .border_1()
        .border_color(p.console_line)
        .cursor(if dragging {
            CursorStyle::ClosedHand
        } else {
            CursorStyle::PointingHand
        })
        .on_mouse_down(MouseButton::Left, {
            let app = app.clone();
            let bounds_cell = bounds_cell.clone();
            move |event: &MouseDownEvent, _, cx| {
                let Some(bounds) = bounds_cell.get() else {
                    return;
                };
                let x = f32::from(event.position.x) - f32::from(bounds.origin.x);
                let Some(band) = eq_node_at(&bands, x, f32::from(bounds.size.width)) else {
                    return;
                };
                let _ = app.update(cx, |this, cx| this.begin_eq_drag(id, band, cx));
            }
        })
        .on_mouse_move({
            let app = app.clone();
            let bounds_cell = bounds_cell.clone();
            move |event: &MouseMoveEvent, _, cx| {
                let Some(bounds) = bounds_cell.get() else {
                    return;
                };
                let width = f32::from(bounds.size.width);
                let height = f32::from(bounds.size.height);
                let dragging = app
                    .upgrade()
                    .is_some_and(|view| view.read(cx).eq_drag.is_some_and(|d| d.sound_id == id));
                if dragging && event.pressed_button == Some(MouseButton::Left) {
                    let x = (f32::from(event.position.x) - f32::from(bounds.origin.x))
                        .clamp(0.0, width);
                    let y = (f32::from(event.position.y) - f32::from(bounds.origin.y))
                        .clamp(0.0, height);
                    let _ = app.update(cx, |this, cx| {
                        this.update_sound_eq_drag(
                            eq_x_to_freq(x, width),
                            eq_y_to_gain(y, height),
                            cx,
                        )
                    });
                } else {
                    let x = f32::from(event.position.x) - f32::from(bounds.origin.x);
                    let _ = app.update(cx, |this, cx| {
                        this.set_eq_hover(eq_node_at(&bands, x, width), cx)
                    });
                }
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let app = app.clone();
            move |_, _, cx| {
                let _ = app.update(cx, |this, cx| this.end_eq_drag(cx));
            }
        })
        .on_scroll({
            let app = app.clone();
            let bounds_cell = bounds_cell.clone();
            move |event: &ScrollEvent, _, cx| {
                let Some(bounds) = bounds_cell.get() else {
                    return;
                };
                // A wheel notch reports ~3 lines or ~40 px: both should widen
                // the bell by a clearly audible step, not a crawl.
                let steps = match event.delta {
                    ScrollDelta::Lines(delta) => delta.x + delta.y,
                    ScrollDelta::Pixels(delta) => (f32::from(delta.x) + f32::from(delta.y)) / 40.0,
                };
                if steps.abs() < f32::EPSILON {
                    return;
                }
                let x = f32::from(event.position.x) - f32::from(bounds.origin.x);
                let Some(band) = eq_node_at(&bands, x, f32::from(bounds.size.width)) else {
                    return;
                };
                let _ = app.update(cx, |this, cx| {
                    this.adjust_sound_eq_width(id, band, steps, cx)
                });
            }
        })
        .child(
            canvas(
                move |_, _, _| {},
                {
                    let app = app.clone();
                    move |bounds, _, window, cx| {
                        bounds_cell.set(Some(bounds));
                        paint_eq_graph(
                            id, &bands, bounds, focus, dragging, &app, window, cx, p,
                        );
                    }
                },
            )
            .absolute()
            .inset_0(),
        );

    let readout_color = if focus_band.is_active() { p.amber } else { p.cream_muted };
    v_flex()
        .w(px(300.0))
        .gap_2()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_xs()
                        .text_color(p.cream_muted)
                        .child("PAD EQ"),
                )
                .child(
                    Button::new(("pad-eq-reset", id))
                        .ghost()
                        .small()
                        .px_1()
                        .tab_stop(false)
                        .icon(Icon::new(AppIcon::RotateCcw).size_3())
                        .accessibility_label("Reset the equalizer")
                        .tooltip("Reset")
                        .on_click({
                            let app = app.clone();
                            move |_, _, cx| {
                                let _ =
                                    app.update(cx, |this, cx| this.reset_sound_eq(id, cx));
                            }
                        }),
                ),
        )
        .child(graph)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .font_family(MONO_FONT)
                .text_xs()
                .child(
                    div().text_color(readout_color).child(format!(
                        "{} · {} · Q {:.1}",
                        format_eq_frequency(focus_band.freq),
                        format_eq_gain(focus_band.gain_db),
                        focus_band.q
                    )),
                )
                .child(div().text_color(p.cream_muted.opacity(0.8)).child("drag · scroll")),
        )
        .into_any_element()
}

/// Draw the EQ graph: the grid, the response curve of the bells in series and
/// the draggable nodes. While a node is being dragged the graph also listens
/// window-wide, so the drag keeps working when the pointer leaves the panel.
fn paint_eq_graph(
    id: SoundId,
    bands: &EqBands,
    bounds: Bounds<Pixels>,
    focus: Option<usize>,
    dragging: bool,
    app: &WeakEntity<SoundboardApp>,
    window: &mut Window,
    cx: &mut App,
    p: &Palette,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);

    paint_eq_spectrum(id, app, cx, bounds, window, p);

    if dragging {
        let app_move = app.clone();
        let app_up = app.clone();
        let graph_bounds = bounds;
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase.bubble() && event.pressed_button == Some(MouseButton::Left) {
                let width = f32::from(graph_bounds.size.width);
                let height = f32::from(graph_bounds.size.height);
                let x = (f32::from(event.position.x) - f32::from(graph_bounds.origin.x))
                    .clamp(0.0, width);
                let y = (f32::from(event.position.y) - f32::from(graph_bounds.origin.y))
                    .clamp(0.0, height);
                let _ = app_move.update(cx, |this, cx| {
                    this.update_sound_eq_drag(eq_x_to_freq(x, width), eq_y_to_gain(y, height), cx)
                });
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase.bubble() && event.button == MouseButton::Left {
                let _ = app_up.update(cx, |this, cx| this.end_eq_drag(cx));
            }
        });
    }

    // ±6 dB guides, then the 0 dB line they sit around.
    for gain in [6.0, -6.0] {
        let y = origin_y + eq_gain_to_y(gain, height);
        window.paint_quad(quad(
            Bounds::new(point(px(origin_x), px(y - 0.5)), size(px(width), px(1.0))),
            px(0.0),
            p.cream_muted.opacity(0.10),
            px(0.0),
            transparent_black(),
            Default::default(),
        ));
    }
    let mid_y = origin_y + eq_gain_to_y(0.0, height);
    window.paint_quad(quad(
        Bounds::new(point(px(origin_x), px(mid_y - 0.5)), size(px(width), px(1.0))),
        px(0.0),
        p.cream_muted.opacity(0.30),
        px(0.0),
        transparent_black(),
        Default::default(),
    ));

    // A faint guide under every node shows where its bell sits.
    for band in bands {
        let x = origin_x + eq_freq_to_x(band.freq, width);
        window.paint_quad(quad(
            Bounds::new(point(px(x - 0.5), px(origin_y)), size(px(1.0), px(height))),
            px(0.0),
            p.cream_muted.opacity(0.10),
            px(0.0),
            transparent_black(),
            Default::default(),
        ));
    }

    // The combined response of the bells, sampled twice per pixel.
    let mut curve = PathBuilder::stroke(px(1.6));
    let mut step = 0.0f32;
    while step <= width {
        let freq = eq_x_to_freq(step, width);
        let db = eq_response_db(bands, freq);
        let y = eq_gain_to_y(db, height).clamp(1.0, height - 1.0);
        let sample = point(px(origin_x + step), px(origin_y + y));
        if step == 0.0 {
            curve.move_to(sample);
        } else {
            curve.line_to(sample);
        }
        step += 2.0;
    }
    let flat = bands.iter().all(|band| !band.is_active());
    if let Ok(path) = curve.build() {
        window.paint_path(path, if flat { p.cream_muted.opacity(0.6) } else { p.blue });
    }

    for (index, band) in bands.iter().enumerate() {
        let x = origin_x + eq_freq_to_x(band.freq, width);
        let y = origin_y + eq_gain_to_y(band.gain_db, height);
        let focused = focus == Some(index);
        let diameter = if focused { 14.0 } else { 10.0 };
        if focused {
            let ring = diameter + 8.0;
            window.paint_quad(quad(
                Bounds::new(
                    point(px(x - ring / 2.0), px(y - ring / 2.0)),
                    size(px(ring), px(ring)),
                ),
                px(ring / 2.0),
                if dragging { p.blue.opacity(0.25) } else { p.blue.opacity(0.15) },
                px(0.0),
                transparent_black(),
                Default::default(),
            ));
        }
        window.paint_quad(quad(
            Bounds::new(
                point(px(x - diameter / 2.0), px(y - diameter / 2.0)),
                size(px(diameter), px(diameter)),
            ),
            px(diameter / 2.0),
            if band.is_active() { p.amber } else { p.cream.opacity(0.85) },
            px(1.5),
            p.meter_face,
            Default::default(),
        ));
    }
}

/// Draw the pad's live spectrum behind the EQ nodes.
///
/// The mixer keeps a rolling window of each pad's rendered samples, post-EQ:
/// a short FFT turns it into magnitudes and one translucent bar is painted
/// for every few pixels of the log frequency axis, so the bells are aimed at
/// what is actually sounding.
fn paint_eq_spectrum(
    id: SoundId,
    app: &WeakEntity<SoundboardApp>,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    p: &Palette,
) {
    let Some((samples, rate)) = app
        .upgrade()
        .and_then(|view| view.read(cx).audio.spectrum_capture(id))
        .filter(|(samples, _)| samples.len() >= SPECTRUM_SIZE)
    else {
        return;
    };
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let start = samples.len() - SPECTRUM_SIZE;
    let mags = spectrum_magnitudes(&samples[start..]);
    let bin_hz = rate as f32 / SPECTRUM_SIZE as f32;
    let last_bin = mags.len().saturating_sub(1);

    let bar_px = 4.0;
    let mut x = 0.0f32;
    while x < width {
        let hi_x = (x + bar_px).min(width);
        let lo = eq_x_to_freq(x, width);
        let hi = eq_x_to_freq(hi_x, width);
        let first = (lo / bin_hz).floor().max(1.0) as usize;
        let last = ((hi / bin_hz).ceil() as usize).min(last_bin);
        let mut db = SPECTRUM_FLOOR_DB;
        for bin in first..=last {
            db = db.max(mags[bin]);
        }
        if db > SPECTRUM_FLOOR_DB + 0.5 {
            let t = ((db - SPECTRUM_FLOOR_DB) / -SPECTRUM_FLOOR_DB).clamp(0.0, 1.0);
            let bar_h = t * height;
            window.paint_quad(quad(
                Bounds::new(
                    point(px(origin_x + x), px(origin_y + height - bar_h)),
                    size(px(bar_px - 1.0), px(bar_h)),
                ),
                px(0.0),
                p.blue.opacity(0.16),
                px(0.0),
                transparent_black(),
                Default::default(),
            ));
        }
        x += bar_px;
    }
}

/// Magnitudes of a short window in dB per FFT bin, normalized so a
/// full-scale sine peaks at 0 dB. A Hann window limits the leakage between
/// neighbouring bins.
fn spectrum_magnitudes(samples: &[f32]) -> Vec<f32> {
    let n = samples.len();
    if n < 2 {
        return Vec::new();
    }
    let mut real: Vec<f32> = samples
        .iter()
        .enumerate()
        .map(|(index, sample)| {
            let w = 0.5 - 0.5 * (std::f32::consts::TAU * index as f32 / n as f32).cos();
            sample * w
        })
        .collect();
    let mut imag = vec![0.0f32; n];
    fft_in_place(&mut real, &mut imag);
    // A Hann window halves the amplitude: a full-scale sine lands on n/4.
    let scale = n as f32 / 4.0;
    real.iter()
        .zip(imag)
        .map(|(re, im)| {
            let mag = (re * re + im * im).sqrt() / scale;
            20.0 * mag.max(1e-6).log10()
        })
        .collect()
}

/// In-place radix-2 FFT over separate real and imaginary parts.
fn fft_in_place(real: &mut [f32], imag: &mut [f32]) {
    let n = real.len();
    debug_assert!(n.is_power_of_two());
    if n < 2 {
        return;
    }
    // Bit-reversal permutation first, then the butterfly stages.
    let mut rev = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while rev & bit != 0 {
            rev ^= bit;
            bit >>= 1;
        }
        rev |= bit;
        if i < rev {
            real.swap(i, rev);
            imag.swap(i, rev);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -std::f32::consts::TAU / len as f32;
        let twiddle = (angle.cos(), angle.sin());
        for start in (0..n).step_by(len) {
            let mut weight = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let even = start + k;
                let odd = even + len / 2;
                let (wr, wi) = weight;
                let tr = real[odd] * wr - imag[odd] * wi;
                let ti = real[odd] * wi + imag[odd] * wr;
                real[odd] = real[even] - tr;
                imag[odd] = imag[even] - ti;
                real[even] += tr;
                imag[even] += ti;
                weight = (
                    weight.0 * twiddle.0 - weight.1 * twiddle.1,
                    weight.0 * twiddle.1 + weight.1 * twiddle.0,
                );
            }
        }
        len <<= 1;
    }
}

/// Horizontal position of a node on the log frequency axis.
fn eq_freq_to_x(freq: f32, width: f32) -> f32 {
    let lo = EQ_MIN_FREQ.log10();
    let hi = EQ_MAX_FREQ.log10();
    let span = (hi - lo).max(f32::EPSILON);
    let t = (freq.clamp(EQ_MIN_FREQ, EQ_MAX_FREQ).log10() - lo) / span;
    t * width.max(1.0)
}

/// Frequency under a horizontal position, the inverse of [`eq_freq_to_x`].
fn eq_x_to_freq(x: f32, width: f32) -> f32 {
    let span = (EQ_MAX_FREQ.log10() - EQ_MIN_FREQ.log10()).max(f32::EPSILON);
    let t = (x / width.max(1.0)).clamp(0.0, 1.0);
    10f32.powf(EQ_MIN_FREQ.log10() + span * t)
}

/// Vertical position of a gain: the top of the graph is the full boost.
fn eq_gain_to_y(gain_db: f32, height: f32) -> f32 {
    let span = EQ_MAX_GAIN_DB - EQ_MIN_GAIN_DB;
    let t = (gain_db.clamp(EQ_MIN_GAIN_DB, EQ_MAX_GAIN_DB) - EQ_MIN_GAIN_DB) / span.max(f32::EPSILON);
    (1.0 - t) * height.max(1.0)
}

/// Gain under a vertical position, the inverse of [`eq_gain_to_y`].
fn eq_y_to_gain(y: f32, height: f32) -> f32 {
    let span = EQ_MAX_GAIN_DB - EQ_MIN_GAIN_DB;
    let t = (y / height.max(1.0)).clamp(0.0, 1.0);
    EQ_MAX_GAIN_DB - span * t
}

/// The node whose handle sits within [`EQ_NODE_REACH`] of `x`, nearest first.
fn eq_node_at(bands: &EqBands, x: f32, width: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (index, band) in bands.iter().enumerate() {
        let distance = (x - eq_freq_to_x(band.freq, width)).abs();
        if distance <= EQ_NODE_REACH && best.is_none_or(|(_, closest)| distance < closest) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

/// Combined magnitude of the bells at `freq`, in dB, for the panel curve.
///
/// The graph is a picture, not the mixer: a nominal 48 kHz rate keeps the
/// biquad maths deterministic across output devices.
fn eq_response_db(bands: &EqBands, freq: f32) -> f32 {
    const NOMINAL_RATE: f32 = 48_000.0;
    let mut total = 0.0f32;
    for band in bands {
        if band.is_active() {
            total += peaking_response_db(band, freq, NOMINAL_RATE);
        }
    }
    total.clamp(EQ_MIN_GAIN_DB - 6.0, EQ_MAX_GAIN_DB + 6.0)
}

/// Magnitude of one peaking biquad at `freq`, in dB.
fn peaking_response_db(band: &EqBand, freq: f32, sample_rate: f32) -> f32 {
    let omega0 = std::f32::consts::TAU * band.freq / sample_rate;
    let alpha = omega0.sin() / (2.0 * band.q);
    let a = 10f32.powf(band.gain_db / 40.0);
    let cos0 = omega0.cos();
    let a0 = 1.0 + alpha / a;
    let b0 = (1.0 + alpha * a) / a0;
    let b1 = (-2.0 * cos0) / a0;
    let b2 = (1.0 - alpha * a) / a0;
    let a1 = (-2.0 * cos0) / a0;
    let a2 = (1.0 - alpha / a) / a0;

    let omega = std::f32::consts::TAU * freq / sample_rate;
    let cos = omega.cos();
    let sin = -omega.sin();
    let cos2 = cos * cos - sin * sin;
    let sin2 = 2.0 * cos * sin;
    let num_r = b0 + b1 * cos + b2 * cos2;
    let num_i = b1 * sin + b2 * sin2;
    let den_r = 1.0 + a1 * cos + a2 * cos2;
    let den_i = a1 * sin + a2 * sin2;
    10.0 * ((num_r * num_r + num_i * num_i) / (den_r * den_r + den_i * den_i)).log10()
}

#[cfg(test)]
mod tests {
    use super::{
        SPECTRUM_FLOOR_DB, SPECTRUM_SIZE, WAVEFORM_BAR_GAP, WAVEFORM_BAR_MIN_WIDTH,
        WAVEFORM_INSET_X, fit_peaks, peak_bars, spectrum_magnitudes, waveform_bar_capacity,
    };

    #[test]
    fn the_spectrum_finds_the_bin_of_a_sine_tone() {
        let rate = 48_000.0f32;
        let samples: Vec<f32> = (0..SPECTRUM_SIZE)
            .map(|index| (std::f32::consts::TAU * 1_000.0 * index as f32 / rate).sin())
            .collect();
        let mags = spectrum_magnitudes(&samples);
        let expected = 1_000.0 / (rate / SPECTRUM_SIZE as f32);
        let (bin, db) = mags[..SPECTRUM_SIZE / 2]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(bin, db)| (bin, *db))
            .expect("half the bins always exist");
        assert!(
            (bin as f32 - expected).abs() < 2.0,
            "the peak bin {bin} should sit near {expected}"
        );
        assert!(
            (-2.0..=0.5).contains(&db),
            "a full-scale sine reads near 0 dB, got {db}"
        );
    }

    #[test]
    fn silence_reads_below_the_spectrum_floor() {
        let mags = spectrum_magnitudes(&vec![0.0f32; SPECTRUM_SIZE]);
        assert!(
            mags.iter().all(|db| *db < SPECTRUM_FLOOR_DB + 0.5),
            "silence must not paint spectrum bars"
        );
    }

    #[test]
    fn narrow_pads_fit_the_waveform_inside_the_tile() {
        // 16rem is the narrowest pad the library lays out.
        let tile_width = 16.0 * 16.0;
        let bars = waveform_bar_capacity(tile_width);
        let used = bars as f32 * WAVEFORM_BAR_MIN_WIDTH + (bars - 1) as f32 * WAVEFORM_BAR_GAP;
        let available = tile_width - WAVEFORM_INSET_X;
        assert!(bars > 0);
        assert!(used <= available, "{used} > {available} with {bars} bars");
    }

    #[test]
    fn wide_pads_have_room_for_every_bar() {
        assert!(waveform_bar_capacity(600.0) >= 48);
    }

    #[test]
    fn fit_peaks_pools_neighbours_and_keeps_the_loudest() {
        let fitted = fit_peaks(&[0.1, 0.9, 0.2, 0.8], 2);
        assert_eq!(fitted.len(), 2);
        assert!((fitted[0] - 0.9).abs() < 1e-6);
        assert!((fitted[1] - 0.8).abs() < 1e-6);

        // Nothing to reduce: the envelope is returned untouched.
        assert_eq!(fit_peaks(&[0.1, 0.2], 8), vec![0.1, 0.2]);
        assert!(fit_peaks(&[], 8).is_empty());
    }

    #[test]
    fn trim_peaks_only_read_the_visible_slice() {
        let mut samples = Vec::new();
        for frame in 0..100 {
            let value = if frame < 50 { 0.8 } else { 0.0 };
            samples.push(value);
            samples.push(value);
        }

        let loud = peak_bars(&samples, 16, 0.0, 0.5);
        let silent = peak_bars(&samples, 16, 0.5, 1.0);
        assert_eq!(loud.len(), 16);
        assert_eq!(silent.len(), 16);
        assert!(loud.iter().all(|peak| *peak > 0.0));
        assert!(silent.iter().all(|peak| *peak == 0.0));

        // A slice at the extreme end never panics.
        assert_eq!(peak_bars(&samples, 16, 1.0, 1.0).len(), 0);
    }
}
