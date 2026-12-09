//! Windows platform layer of Snowshell: config.ini access, machine probing, backend
//! processes, the conversion queue and error logging. The UI lives in the binary.
//!
//! Everything is Windows-only; on other hosts the library is empty so that
//! `cargo test --workspace` still builds.
#![cfg(windows)]

pub mod console;
pub mod errorlog;
pub mod ini_store;
pub mod input;
pub mod probe;
pub mod process;
pub mod publish;
pub mod win;
pub mod worker;
