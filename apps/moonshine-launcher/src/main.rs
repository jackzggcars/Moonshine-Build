//! Moonshine Launcher: a desktop window to start the game through
//! `moonshine.exe` (game folder and executable, performance and control
//! settings, auto settings for the PC), in the F10 menu's look.
//!
//! Put `MoonshineLauncher.exe` in the Moonshine folder (beside `bin\`), or
//! anywhere and pick `moonshine.exe` in its Settings tab. Its choices are
//! kept in `launcher.json` beside it; each start writes a log to `logs\`.

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod auto;
mod config;
mod icon;
mod launch;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod specs;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Moonshine Launcher runs on Windows; on Linux use the launch scripts in linux/.");
    std::process::exit(1);
}
