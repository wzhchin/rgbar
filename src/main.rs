#![cfg_attr(not(test), no_main)]

mod application;
mod blocks;
pub mod config;
mod datahodler;
mod prelude;
mod util;
mod widgets;
mod window;
use crate::prelude::*;

use std::path::PathBuf;

use crate::application::RGBApplication;
use config::set_config;
use log::info;
use tracing_subscriber::EnvFilter;

const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), ".r", env!("RGBAR_GIT_REV"));

/// `no_main` skips the Rust start routine, so `std::env::args()` is unset.
fn version_requested() -> bool {
    let Ok(bytes) = std::fs::read("/proc/self/cmdline") else {
        return false;
    };
    bytes
        .split(|byte| *byte == 0)
        .skip(1)
        .any(|arg| arg == b"--version" || arg == b"-V")
}

/// Called upon application startup.
#[cfg_attr(not(test), no_mangle)]
fn main() -> EResult {
    if version_requested() {
        println!("rgbar {VERSION}");
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_line_number(true)
        .with_target(true)
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    set_config()?;

    info!("rgbar {VERSION}");
    info!("Building application...");

    let application = gtk::Application::new(None, ApplicationFlags::default());

    info!("Loading CSS...");
    let _style_path = PathBuf::new();

    application.connect_activate(|app| {
        info!("Activating application.");
        let screen = Screen::default().expect("Failed to get the default screen.");
        load_css(&screen);

        RGBApplication::monitor_monitors(&screen, app).unwrap();
    });
    info!("hold on.");
    let _holder = application.hold();

    info!("Start GTK Application.");
    let _args: Vec<String> = vec![];
    application.run_with_args(&_args);

    Ok(())
}

pub fn load_css(screen: &Screen) {
    let provider = CssProvider::new();
    provider
        .load_from_data(include_bytes!("../res/style.css"))
        .unwrap();

    // Add the provider to the screen
    StyleContext::add_provider_for_screen(screen, &provider, STYLE_PROVIDER_PRIORITY_APPLICATION);
}
