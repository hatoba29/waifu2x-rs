//! config.ini access through the Win32 profile API.
//!
//! Using `GetPrivateProfileStringW` / `WritePrivateProfileStringW`, like the C++
//! version, keeps existing files readable whatever their encoding: older versions
//! created them as ANSI (system code page); new files are created as UTF-16.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use snowshell_core::settings::{ConfigEntry, ConfigSource};
use windows::Win32::System::WindowsProgramming::{GetPrivateProfileStringW, WritePrivateProfileStringW};
use windows::core::HSTRING;

use crate::win::os_error;

/// Returned for absent keys; cannot occur in a real value (control characters).
const ABSENT: &str = "\u{1}\u{2}snowshell-absent";
/// Profile values are limited to 32767 characters by the API.
const MAX_VALUE: usize = 32_768;

/// A config.ini file.
pub struct IniFile {
    path: PathBuf,
}

impl IniFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes all entries. Returns the Windows error code of the first failure.
    ///
    /// A new file is created as UTF-16 (the profile API writes existing files in their
    /// own encoding), so paths outside the ANSI code page survive.
    pub fn write_all(&self, entries: &[ConfigEntry]) -> Result<(), u32> {
        match OpenOptions::new().write(true).create_new(true).open(&self.path) {
            Ok(mut new_file) => new_file.write_all(&[0xFF, 0xFE]).map_err(|error| os_error(&error))?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(os_error(&error)),
        }
        let file = HSTRING::from(self.path.as_os_str());
        for (section, key, value) in entries {
            // SAFETY: every argument is a valid NUL-terminated string.
            unsafe {
                WritePrivateProfileStringW(
                    &HSTRING::from(*section),
                    &HSTRING::from(*key),
                    &HSTRING::from(value.as_str()),
                    &file,
                )
            }
            .map_err(|error| error.code().0 as u32 & 0xFFFF)?;
        }
        Ok(())
    }
}

impl ConfigSource for IniFile {
    fn get(&self, section: &str, key: &str) -> Option<String> {
        let (section, key, default) = (HSTRING::from(section), HSTRING::from(key), HSTRING::from(ABSENT));
        let file = HSTRING::from(self.path.as_os_str());
        let mut buffer = vec![0u16; 512];
        loop {
            // SAFETY: the buffer is writable for its whole length.
            let length = unsafe { GetPrivateProfileStringW(&section, &key, &default, Some(&mut buffer), &file) };
            let length = length as usize;
            // A full buffer (length == size - 1) means the value may be truncated.
            if length + 1 < buffer.len() || buffer.len() >= MAX_VALUE {
                let value = String::from_utf16_lossy(&buffer[..length]);
                return (value != ABSENT).then_some(value);
            }
            buffer.resize((buffer.len() * 2).min(MAX_VALUE), 0);
        }
    }
}
