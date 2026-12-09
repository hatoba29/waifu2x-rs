//! Platform-independent Snowshell logic.
//!
//! Everything here builds and is tested on any OS (including WSL/Linux); the Windows
//! executable in `crates/snowshell` supplies the Win32 UI and process handling.
//! Modules are added during phase 1 of the Rust rewrite: settings, converter
//! arguments, command-line splitting, output naming, locale and failure reporting.
