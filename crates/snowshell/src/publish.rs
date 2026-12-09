//! Output files: the backend writes to a temporary file next to the final output,
//! which is moved into place only after the conversion succeeded. A failed or
//! cancelled conversion therefore never leaves a partial image under the real name.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use snowshell_core::failure::Stage;
use snowshell_core::naming;
use windows::Win32::Storage::FileSystem::{
    MOVE_FILE_FLAGS, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use windows::core::HSTRING;

use crate::win::os_error;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_FILE_EXISTS: u32 = 80;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_ALREADY_EXISTS: u32 = 183;

/// A failing step and its Windows error code.
pub type StepError = (Stage, Option<u32>);

/// Temporary output file, deleted on drop unless it was published.
#[derive(Debug)]
pub struct TempOutput {
    path: String,
}

impl TempOutput {
    /// Creates the output folder and an empty temporary file in it. The temporary
    /// name keeps the output extension, from which backends pick the image format.
    pub fn create(output: &str) -> Result<Self, StepError> {
        let folder = naming::parent(output).ok_or((Stage::PrepareOutput, Some(ERROR_INVALID_NAME)))?;
        fs::create_dir_all(folder).map_err(|error| (Stage::CreateOutputDirectory, Some(os_error(&error))))?;
        let extension = match naming::without_extension(output).len() {
            stem if stem < output.len() => &output[stem..],
            _ => ".tmp",
        };
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let mut last_error = io::Error::from(io::ErrorKind::AlreadyExists);
        for _ in 0..1000 {
            let number = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = format!("{folder}\\snw{:x}_{number:x}.tmp{extension}", std::process::id());
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Ok(Self { path }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => last_error = error,
                Err(error) => return Err((Stage::CreateTemporaryFile, Some(os_error(&error)))),
            }
        }
        Err((Stage::CreateTemporaryFile, Some(os_error(&last_error))))
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Checks that the backend wrote a non-empty file.
    pub fn validate(&self) -> Result<(), StepError> {
        match fs::metadata(&self.path) {
            Ok(metadata) if metadata.is_file() && metadata.len() > 0 => Ok(()),
            Ok(_) => Err((Stage::EmptyOutput, None)),
            Err(error) => Err((Stage::ValidateOutput, Some(os_error(&error)))),
        }
    }

    /// Moves the file to `output` and returns the final path. With `preserve_existing`
    /// an existing file is kept and `_1`, `_2`, ... is appended instead.
    pub fn publish(self, output: &str, preserve_existing: bool) -> Result<String, StepError> {
        let failed = |code| (Stage::PublishOutput, Some(code));
        if !preserve_existing {
            move_file(&self.path, output, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH).map_err(failed)?;
            return Ok(output.to_owned());
        }
        for number in 0..=u64::MAX {
            let candidate = naming::collision_candidate(output, number);
            // A move without REPLACE_EXISTING is the collision check, so concurrent
            // Snowshell processes cannot overwrite each other's outputs.
            match move_file(&self.path, &candidate, MOVEFILE_WRITE_THROUGH) {
                Ok(()) => return Ok(candidate),
                Err(ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS) => {}
                // Access is also denied for existing folders or files being deleted.
                Err(ERROR_ACCESS_DENIED) if Path::new(&candidate).exists() => {}
                Err(code) => return Err(failed(code)),
            }
        }
        Err(failed(ERROR_FILE_EXISTS))
    }
}

impl Drop for TempOutput {
    fn drop(&mut self) {
        // Already gone after a successful publish.
        let _ = fs::remove_file(&self.path);
    }
}

fn move_file(from: &str, to: &str, flags: MOVE_FILE_FLAGS) -> Result<(), u32> {
    // SAFETY: both paths are valid NUL-terminated strings.
    unsafe { MoveFileExW(&HSTRING::from(from), &HSTRING::from(to), flags) }
        .map_err(|error| error.code().0 as u32 & 0xFFFF)
}
