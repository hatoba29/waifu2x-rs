//! Snowshell: Win32 GUI shell for waifu2x-style image upscalers.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    std::process::exit(ui::window::run());
}

/// Lets `cargo build/test --workspace` succeed on non-Windows hosts, where only
/// `snowshell-core` is meaningful.
#[cfg(not(windows))]
fn main() {
    eprintln!("Snowshell is a Windows application; build it for a Windows target.");
    std::process::exit(1);
}
