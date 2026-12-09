//! Windows command-line splitting and inspection of converter arguments.
//!
//! The C++ code used `CommandLineToArgvW` to look inside the raw argument string it
//! built (user custom options included). This is a portable implementation of the
//! same rules, so the inspection can be unit-tested on any host.

/// Splits an argument string (without the program name) the way Windows C/C++
/// programs parse their command line:
///
/// - spaces and tabs separate arguments outside double quotes;
/// - `2n` backslashes followed by `"` produce `n` backslashes and toggle quoting;
/// - `2n + 1` backslashes followed by `"` produce `n` backslashes and a literal `"`;
/// - backslashes not followed by `"` are literal;
/// - inside quotes, `""` produces a literal `"` (UCRT behaviour).
pub fn split_args(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut chars = line.chars().peekable();
    loop {
        while chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
        if chars.peek().is_none() {
            return args;
        }
        let mut arg = String::new();
        let mut quoted = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    let mut backslashes = 1;
                    while chars.next_if_eq(&'\\').is_some() {
                        backslashes += 1;
                    }
                    if chars.peek() == Some(&'"') {
                        arg.extend(std::iter::repeat_n('\\', backslashes / 2));
                        if backslashes % 2 == 1 {
                            arg.push('"');
                            chars.next();
                        }
                    } else {
                        arg.extend(std::iter::repeat_n('\\', backslashes));
                    }
                }
                '"' if quoted && chars.peek() == Some(&'"') => {
                    arg.push('"');
                    chars.next();
                }
                '"' => quoted = !quoted,
                ' ' | '\t' if !quoted => break,
                _ => arg.push(c),
            }
        }
        args.push(arg);
    }
}

/// Short options (`-x`) of the ncnn-vulkan converters whose value must be skipped
/// when scanning, so a value such as a path containing `-n` is not mistaken for an option.
const VALUE_OPTIONS: &str = "iostmgjf";

/// Whether a Real-ESRGAN custom option string selects a model itself (`-n ...`).
/// Scanning stops at `--`, after which the backend ignores options.
pub fn has_esrgan_model_option(custom_option: &str) -> bool {
    let args = split_args(custom_option);
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            break;
        }
        if arg.starts_with("-n") {
            return true;
        }
        if is_short_option(arg, VALUE_OPTIONS) && i + 1 < args.len() {
            i += 1;
        }
        i += 1;
    }
    false
}

/// Values found in a converter argument string, for error reports.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DescribedArgs {
    /// First `-i` value.
    pub input: Option<String>,
    /// First `-s` value.
    pub scale: Option<String>,
    /// Last `-n` value (Real-ESRGAN model name).
    pub model_name: Option<String>,
    /// Last `-m` value (model directory argument).
    pub model_argument: Option<String>,
}

/// Collects `-i`, `-s`, `-n` and `-m` values from a converter argument string
/// (C++ `DescribeConversion`). Scanning stops at `--`.
pub fn describe_args(arguments: &str) -> DescribedArgs {
    let args = split_args(arguments);
    let mut described = DescribedArgs::default();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            break;
        }
        if is_short_option(arg, "iostmgjfn") && i + 1 < args.len() {
            let value = args[i + 1].clone();
            match arg.as_str() {
                "-i" => {
                    described.input.get_or_insert(value);
                }
                "-s" => {
                    described.scale.get_or_insert(value);
                }
                "-n" => described.model_name = Some(value),
                "-m" => described.model_argument = Some(value),
                _ => {}
            }
            i += 1;
        }
        i += 1;
    }
    described
}

/// `-c` where `c` is one of `letters`.
fn is_short_option(arg: &str, letters: &str) -> bool {
    let mut chars = arg.chars();
    matches!((chars.next(), chars.next(), chars.next()), (Some('-'), Some(c), None) if letters.contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_like_windows() {
        let cases: &[(&str, &[&str])] = &[
            ("", &[]),
            ("   ", &[]),
            ("a b\tc", &["a", "b", "c"]),
            (r#""a b" c"#, &["a b", "c"]),
            (
                r#"-i "C:\My Pictures\a.png" -o x"#,
                &["-i", r"C:\My Pictures\a.png", "-o", "x"],
            ),
            (r"a\\b", &[r"a\\b"]),
            (r#"a\"b"#, &[r#"a"b"#]),
            (r#"a\\"b c""#, &[r"a\b c"]),
            (r#""C:\dir\\" next"#, &[r"C:\dir\", "next"]),
            (r#""a""b""#, &[r#"a"b"#]),
            (r#""""#, &[""]),
            (r#"a"b c"d e"#, &["ab cd", "e"]),
        ];
        for (line, expected) in cases {
            assert_eq!(split_args(line), *expected, "input: {line}");
        }
    }

    #[test]
    fn detects_esrgan_model_option() {
        assert!(has_esrgan_model_option("-n realesrgan-x4plus"));
        assert!(has_esrgan_model_option("-g 0 -nfoo"));
        assert!(!has_esrgan_model_option(""));
        assert!(!has_esrgan_model_option("-g 0 -j 1:2:2"));
        // The value of -m is skipped even if it looks like -n.
        assert!(!has_esrgan_model_option("-m -n"));
        assert!(!has_esrgan_model_option(r#"-m "models -n""#));
        // Options after -- are ignored by the backend.
        assert!(!has_esrgan_model_option("-- -n x"));
        // A trailing value option without a value does not hide anything.
        assert!(!has_esrgan_model_option("-m"));
    }

    #[test]
    fn describes_arguments() {
        let described = describe_args(
            r#"-i "C:\in\a b.png" -n realesr-animevideov3 -x -s 2.0 -m "models" -o "C:\in\a b_png_esrgan.png""#,
        );
        assert_eq!(
            described,
            DescribedArgs {
                input: Some(r"C:\in\a b.png".into()),
                scale: Some("2.0".into()),
                model_name: Some("realesr-animevideov3".into()),
                model_argument: Some("models".into()),
            }
        );
        // First -i/-s win, scanning stops at --.
        let described = describe_args("-i a -i b -s 2 -s 4 -- -n x");
        assert_eq!(described.input.as_deref(), Some("a"));
        assert_eq!(described.scale.as_deref(), Some("2"));
        assert_eq!(described.model_name, None);
    }
}
