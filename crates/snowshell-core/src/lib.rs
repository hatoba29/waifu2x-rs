//! Platform-independent Snowshell logic.
//!
//! Everything here builds and is tested on any OS (including WSL/Linux); the Windows
//! executable in `crates/snowshell` supplies the Win32 UI and process handling.

pub mod cmdline;
pub mod converter;
pub mod encode;
pub mod failure;
pub mod locale;
pub mod naming;
pub mod panel;
pub mod placement;
pub mod settings;
