#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use streamflow::app;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn main() {
    env_logger::init();
    rune::prewarm_gpu();
    if let Err(err) = rune::set_app_icon(APP_ICON_PNG) {
        log::warn!("failed to set app icon: {err}");
    }
    app::build_app().run();
}
