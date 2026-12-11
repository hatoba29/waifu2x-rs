//! Output file and folder naming rules.
//!
//! Paths are Windows paths held as strings (the converter command line is built
//! from them as text). Separators are `\` or `/`.

const SEPARATORS: [char; 2] = ['\\', '/'];

/// Byte index of the `.` that starts the extension of the last path component.
fn extension_dot(path: &str) -> Option<usize> {
    let dot = path.rfind('.')?;
    match path.rfind(SEPARATORS) {
        Some(separator) if dot < separator => None,
        _ => Some(dot),
    }
}

/// `C:\a\b.png` -> `C:\a\b`. Paths without an extension are returned unchanged.
pub fn without_extension(path: &str) -> &str {
    extension_dot(path).map_or(path, |dot| &path[..dot])
}

/// `C:\a\b.PNG` -> `C:\a\b_png`; without an extension: `C:\a\b_noext`.
///
/// Keeping the source extension in the name stops `a.png` and `a.jpg` in one
/// folder from producing the same output file.
pub fn with_source_extension(path: &str) -> String {
    let identifier = match extension_dot(path) {
        Some(dot) if dot + 1 < path.len() => path[dot + 1..].to_lowercase(),
        _ => "noext".to_owned(),
    };
    format!("{}_{identifier}", without_extension(path))
}

/// `C:\a\b.png` with `c` -> `C:\a\c.png`: replaces the file name, keeping the
/// folder and the extension.
pub fn with_stem(path: &str, stem: &str) -> String {
    let start = path.rfind(SEPARATORS).map_or(0, |separator| separator + 1);
    let end = extension_dot(path).unwrap_or(path.len());
    format!("{}{stem}{}", &path[..start], &path[end..])
}

/// Lowercase hexadecimal MD5 digest of everything `reader` yields.
pub fn md5_hex(mut reader: impl std::io::Read) -> std::io::Result<String> {
    use md5::{Digest, Md5};
    let mut hasher = Md5::new();
    std::io::copy(&mut reader, &mut hasher)?;
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Folder part of a path (everything before the last separator).
pub fn parent(path: &str) -> Option<&str> {
    path.rfind(SEPARATORS).map(|separator| &path[..separator])
}

/// Last path component, including its extension.
pub fn file_name(path: &str) -> &str {
    path.rfind(SEPARATORS).map_or(path, |separator| &path[separator + 1..])
}

/// `2.0` -> `2_0`, used in `_scale_x2_0` labels (only the last `.` is replaced).
pub fn scale_label(scale_ratio: &str) -> String {
    match scale_ratio.rfind('.') {
        Some(dot) => format!("{}_{}", &scale_ratio[..dot], &scale_ratio[dot + 1..]),
        None => scale_ratio.to_owned(),
    }
}

/// Name tried for the `number`-th collision when an output must not overwrite an
/// existing file: `out.png`, `out_1.png`, `out_2.png`, ...
pub fn collision_candidate(output: &str, number: u64) -> String {
    if number == 0 {
        return output.to_owned();
    }
    let (stem, suffix) = output.split_at(extension_dot(output).unwrap_or(output.len()));
    format!("{stem}_{number}{suffix}")
}

/// Output folder for a dropped folder:
/// `C:\pics` -> `C:\pics_waifu2x_noise1_scale_x2_0_tta_1` (labels omitted when `no_label`).
///
/// `noise_level` is the converter value (-1 = no noise reduction). The `_waifu2x`
/// suffix is used for every converter, as in the C++ version.
pub fn directory_output_folder(
    input_dir: &str,
    noise_level: i32,
    scale_ratio: &str,
    tta: bool,
    no_label: bool,
) -> String {
    let mut name = format!("{input_dir}_waifu2x");
    if !no_label {
        if noise_level != -1 {
            name += &format!("_noise{noise_level}");
        }
        if scale_ratio != "1.0" {
            name += &format!("_scale_x{}", scale_label(scale_ratio));
        }
        if tta {
            name += "_tta_1";
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_extension_of_last_component_only() {
        assert_eq!(without_extension(r"C:\a\b.png"), r"C:\a\b");
        assert_eq!(without_extension(r"C:\a.d\b"), r"C:\a.d\b");
        assert_eq!(without_extension(r"C:\a\b.tar.gz"), r"C:\a\b.tar");
        assert_eq!(without_extension(r"C:\a\b."), r"C:\a\b");
        assert_eq!(without_extension("C:/a.d/b"), "C:/a.d/b");
    }

    #[test]
    fn appends_source_extension() {
        assert_eq!(with_source_extension(r"C:\a\b.PNG"), r"C:\a\b_png");
        assert_eq!(with_source_extension(r"C:\a\b.jpeg"), r"C:\a\b_jpeg");
        assert_eq!(with_source_extension(r"C:\a.d\b"), r"C:\a.d\b_noext");
        assert_eq!(with_source_extension(r"C:\a\b."), r"C:\a\b_noext");
    }

    #[test]
    fn splits_paths() {
        assert_eq!(parent(r"C:\a\b.png"), Some(r"C:\a"));
        assert_eq!(parent("b.png"), None);
        assert_eq!(file_name(r"C:\a\b.png"), "b.png");
        assert_eq!(file_name("b.png"), "b.png");
    }

    #[test]
    fn replaces_stem() {
        assert_eq!(with_stem(r"C:\o\cat.png", "abc"), r"C:\o\abc.png");
        assert_eq!(with_stem(r"C:\o.d\cat", "abc"), r"C:\o.d\abc");
        assert_eq!(with_stem("cat.tar.gz", "abc"), "abc.gz");
    }

    #[test]
    fn hashes_md5() {
        assert_eq!(md5_hex(&b""[..]).unwrap(), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(
            md5_hex(&b"The quick brown fox jumps over the lazy dog"[..]).unwrap(),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
    }

    #[test]
    fn labels_scale() {
        assert_eq!(scale_label("2.0"), "2_0");
        assert_eq!(scale_label("1.25"), "1_25");
        assert_eq!(scale_label("2"), "2");
    }

    #[test]
    fn numbers_collisions() {
        assert_eq!(collision_candidate(r"C:\o\a.png", 0), r"C:\o\a.png");
        assert_eq!(collision_candidate(r"C:\o\a.png", 1), r"C:\o\a_1.png");
        assert_eq!(collision_candidate(r"C:\o.d\a", 2), r"C:\o.d\a_2");
    }

    #[test]
    fn names_directory_output() {
        assert_eq!(
            directory_output_folder(r"C:\pics", 1, "2.0", true, false),
            r"C:\pics_waifu2x_noise1_scale_x2_0_tta_1"
        );
        assert_eq!(
            directory_output_folder(r"C:\pics", -1, "1.0", false, false),
            r"C:\pics_waifu2x"
        );
        assert_eq!(
            directory_output_folder(r"C:\pics", 1, "2.0", true, true),
            r"C:\pics_waifu2x"
        );
    }
}
