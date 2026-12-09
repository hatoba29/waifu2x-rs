//! error.log for one conversion batch.
//!
//! Failures are appended to a temporary file as they happen (so a large batch does
//! not keep every backend output in memory). When the batch ends the file replaces
//! error.log, and the caller gets the [`ErrorNotice`] to show.

use std::fs::{self, File, OpenOptions};
use std::io::Write;

use snowshell_core::failure::{ConversionFailure, ErrorNotice, SystemReport, TailBuffer, log_entry, log_header};

use crate::win::{error_text, os_error};

pub struct ErrorLog {
    log_path: String,
    batch: Option<Batch>,
}

struct Batch {
    notice: ErrorNotice,
    temp_path: String,
    file: Option<File>,
    /// First error while writing the log.
    error: Option<u32>,
}

impl ErrorLog {
    pub fn new(log_path: impl Into<String>) -> Self {
        Self {
            log_path: log_path.into(),
            batch: None,
        }
    }

    /// Records a failure. `report` is called for the first failure of a batch.
    pub fn add(&mut self, failure: &ConversionFailure, report: impl FnOnce() -> SystemReport) {
        let batch = self
            .batch
            .get_or_insert_with(|| Batch::start(&self.log_path, failure, report()));
        batch.notice.failed_count += 1;
        let entry = log_entry(batch.notice.failed_count, failure, &error_text);
        batch.write(&entry);
    }

    /// Ends the batch: publishes error.log and returns the notice, if anything failed.
    pub fn finish(&mut self) -> Option<ErrorNotice> {
        let mut batch = self.batch.take()?;
        if let Some(file) = batch.file.take() {
            if let Err(error) = file.sync_all() {
                batch.error.get_or_insert(os_error(&error));
            }
        }
        batch.notice.log_result = match batch.error {
            Some(error) => Err(error),
            None => fs::rename(&batch.temp_path, &self.log_path).map_err(|error| os_error(&error)),
        };
        let _ = fs::remove_file(&batch.temp_path);
        Some(batch.notice)
    }

    /// Drops the batch without writing error.log (the user cancelled).
    pub fn reset(&mut self) {
        if let Some(mut batch) = self.batch.take() {
            batch.file = None;
            let _ = fs::remove_file(&batch.temp_path);
        }
    }
}

impl Batch {
    fn start(log_path: &str, failure: &ConversionFailure, report: SystemReport) -> Self {
        // The dialog only needs the last stderr line; drop the rest of the output.
        let mut first_failure = failure.clone();
        first_failure.stdout = TailBuffer::default();
        let notice = ErrorNotice {
            failed_count: 0,
            log_path: log_path.to_owned(),
            log_result: Ok(()),
            first_failure,
        };

        let temp_path = format!("{log_path}.{:x}.tmp", std::process::id());
        let (file, error) = match OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp_path)
        {
            Ok(file) => (Some(file), None),
            Err(error) => (None, Some(os_error(&error))),
        };
        let mut batch = Self {
            notice,
            temp_path,
            file,
            error,
        };
        batch.write(&log_header(&report));
        batch
    }

    fn write(&mut self, text: &str) {
        if let Some(file) = &mut self.file {
            if let Err(error) = file.write_all(text.as_bytes()) {
                self.error.get_or_insert(os_error(&error));
                self.file = None;
            }
        }
    }
}
