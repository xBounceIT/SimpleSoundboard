#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod model;
mod theme;
mod update;

use rune::{App, AppSpec, Titlebar};

fn main() {
    rune::set_app_id("SimpleSoundboard");
    let spec = AppSpec::<app::SoundboardApp> {
        scenes: app::SCENES,
        min_size: Some((1120.0, 760.0)),
        families: theme::FAMILIES,
        setup: Some(app::setup),
        poll: Some(app::poll),
        ..AppSpec::new(
            "SimpleSoundboard",
            (1280.0, 860.0),
            app::SoundboardApp::new,
            app::view,
        )
    };
    App::new(spec)
        .titlebar(Titlebar::new(64.0))
        .on_window_event(app::on_window_event)
        .on_key_capture(app::on_key_capture)
        .on_close(app::on_close)
        .on_quit(app::on_quit)
        .media_keys()
        .run();
}
