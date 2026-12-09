//! Snowshell: Win32 GUI shell for waifu2x-style image upscalers.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    let mut args = std::env::args_os().skip(1);
    let code = match (args.next(), args.next()) {
        // Child process showing the conversion log (see snowshell::console).
        (Some(arg), None) if arg == snowshell::console::CONSOLE_ARG => snowshell::console::run_console(),
        _ => ui::window::run(),
    };
    std::process::exit(code);
}

/// Lets `cargo build/test --workspace` succeed on non-Windows hosts, where only
/// `snowshell-core` is meaningful.
#[cfg(not(windows))]
fn main() {
    eprintln!("Snowshell is a Windows application; build it for a Windows target.");
    std::process::exit(1);
}
