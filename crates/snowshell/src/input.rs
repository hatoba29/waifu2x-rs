//! Turning dropped or selected paths into jobs (C++ `Execute`).
//!
//! A file becomes one job. A folder becomes one job per file inside it (recursively),
//! written to a sibling `<folder>_waifu2x...` folder with the same structure.

use std::collections::VecDeque;
use std::fs;
use std::path::Path;

use snowshell_core::converter::JobOption;
use snowshell_core::naming;
use snowshell_core::settings::{Export, NameMode, Settings};

use crate::win::os_error;

/// Longest input path (UTF-16 units) accepted. Converters use `MAX_PATH` (260)
/// buffers and the output name adds suffixes such as `_waifu2x_noise1_scale_x2_0`.
pub const MAX_INPUT_PATH: usize = 220;
/// With an output folder, the output path is the input folder plus the folder name.
const MAX_PATH_WITH_OUTPUT_FOLDER: usize = 255;
/// Length of an MD5 output name (hexadecimal digest).
const MD5_NAME_LENGTH: usize = 32;
const ERROR_NO_UNICODE_TRANSLATION: u32 = 1113;

/// A path skipped because converters could not handle its length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooLongPath {
    pub path: String,
    pub length: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputError {
    pub path: String,
    /// Windows error code.
    pub error: u32,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Collected {
    pub jobs: Vec<JobOption>,
    pub too_long: Vec<TooLongPath>,
}

/// Collects the jobs for one dropped or selected path. `cuda` tells whether
/// waifu2x-caffe can use the GPU.
pub fn collect(input: &str, settings: &Settings, cuda: bool) -> Result<Collected, InputError> {
    let error = |path: &str, error: u32| InputError {
        path: path.to_owned(),
        error,
    };
    let absolute = std::path::absolute(input).map_err(|e| error(input, os_error(&e)))?;
    let path = absolute
        .to_str()
        .ok_or_else(|| error(input, ERROR_NO_UNICODE_TRANSLATION))?
        .to_owned();
    let metadata = fs::metadata(&path).map_err(|e| error(&path, os_error(&e)))?;

    let mut collected = Collected::default();
    // Text added to output names, or an MD5 name longer than the input's, makes
    // the output path longer than the input path.
    let name_length = match settings.name_mode() {
        NameMode::Default => 0,
        NameMode::Md5 => naming::MD5_BASE64_LENGTH,
        NameMode::Affix => utf16_len(settings.affix_text()),
    };
    let name_limit = MAX_PATH_WITH_OUTPUT_FOLDER.saturating_sub(name_length);
    let child_limit = MAX_INPUT_PATH.min(name_limit);
    let limit = match settings.export() {
        Export::OutputFolder => name_limit.saturating_sub(utf16_len(settings.output_dir_name())),
        Export::SameFolder => child_limit,
    };
    if !check_length(&path, limit, &mut collected) {
        return Ok(collected);
    }

    let template = settings.job_for_input(&path, cuda);
    if !metadata.is_dir() {
        collected.jobs.push(template);
        return Ok(collected);
    }

    let output_root =
        naming::directory_output_folder(&path, template.noise_level, &template.scale_ratio, template.tta, false);
    let mut folders = VecDeque::from([(path, output_root)]);
    while let Some((folder, output_folder)) = folders.pop_front() {
        let mut entries = Vec::new();
        for entry in fs::read_dir(&folder).map_err(|e| error(&folder, os_error(&e)))? {
            let entry = entry.map_err(|e| error(&folder, os_error(&e)))?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| error(&folder, ERROR_NO_UNICODE_TRANSLATION))?
                .to_owned();
            // Follows links like the C++ version (FindFirstFile reports the target type).
            let is_dir = Path::new(&entry.path()).is_dir();
            entries.push((name, is_dir));
        }
        entries.sort_by_cached_key(|(name, _)| name.to_lowercase());

        for (name, is_dir) in entries {
            // Skips ".", ".." and hidden dot files.
            if name.starts_with('.') {
                continue;
            }
            let child = format!("{folder}\\{name}");
            if !check_length(&child, child_limit, &mut collected) {
                continue;
            }
            if is_dir {
                folders.push_back((child, format!("{output_folder}\\{name}")));
            } else {
                collected.jobs.push(JobOption {
                    input: child,
                    output_folder: Some(output_folder.clone()),
                    no_label: true,
                    preserve_existing_output: true,
                    ..template.clone()
                });
            }
        }
    }
    Ok(collected)
}

fn check_length(path: &str, limit: usize, collected: &mut Collected) -> bool {
    let length = utf16_len(path);
    if length < limit {
        return true;
    }
    collected.too_long.push(TooLongPath {
        path: path.to_owned(),
        length,
        limit,
    });
    false
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}
