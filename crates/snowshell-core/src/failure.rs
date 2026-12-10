//! Conversion failure records and how they are reported (error dialog, error.log).
//!
//! The Windows side fills in a [`ConversionFailure`] while running a backend; this
//! module holds the platform-independent parts: bounded output capture, detection
//! of Vulkan errors that backends report while still exiting with code 0, and the
//! text of the dialog and the log.

use std::fmt::Write as _;

use crate::cmdline::describe_args;
use crate::encode::EncodeError;
use crate::locale::Strings;

/// Bytes kept from the end of each backend output stream.
pub const OUTPUT_LIMIT: usize = 64 * 1024;

/// Keeps the last [`OUTPUT_LIMIT`] bytes written to it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TailBuffer {
    bytes: Vec<u8>,
    truncated: bool,
}

impl TailBuffer {
    pub fn push(&mut self, data: &[u8]) {
        self.bytes.extend_from_slice(data);
        if self.bytes.len() > OUTPUT_LIMIT {
            let excess = self.bytes.len() - OUTPUT_LIMIT;
            self.bytes.drain(..excess);
            self.truncated = true;
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Whether earlier output was dropped.
    pub fn truncated(&self) -> bool {
        self.truncated
    }
}

/// ncnn-vulkan backends print these (followed by a negative `VkResult`) and may
/// still exit with code 0 after writing no usable image.
const VULKAN_ERROR_PREFIXES: [&str; 3] = [
    "vkQueueSubmit failed ",
    "vkWaitForFences failed ",
    "vkAllocateMemory failed ",
];
/// Longer lines are not inspected (they cannot be one of the errors above).
const MAX_INSPECTED_LINE: usize = 512;

/// Finds the first Vulkan error line in a stream fed in arbitrary chunks.
#[derive(Debug, Clone, Default)]
pub struct BackendErrorDetector {
    line: Vec<u8>,
    overflow: bool,
    found: Option<String>,
}

impl BackendErrorDetector {
    pub fn feed(&mut self, data: &[u8]) {
        for &byte in data {
            if self.found.is_some() {
                return;
            }
            if byte == b'\r' || byte == b'\n' {
                if !self.overflow && is_vulkan_error(&self.line) {
                    self.found = Some(String::from_utf8_lossy(&self.line).into_owned());
                }
                self.line.clear();
                self.overflow = false;
            } else if self.line.len() < MAX_INSPECTED_LINE {
                self.line.push(byte);
            } else {
                self.overflow = true;
            }
        }
    }

    /// Inspects an unterminated last line and returns the error line, if any.
    pub fn finish(mut self) -> Option<String> {
        self.feed(b"\n");
        self.found
    }
}

/// `<prefix>-<digits>`, e.g. `vkQueueSubmit failed -4`.
fn is_vulkan_error(line: &[u8]) -> bool {
    VULKAN_ERROR_PREFIXES.iter().any(|prefix| {
        line.strip_prefix(prefix.as_bytes())
            .and_then(|rest| rest.strip_prefix(b"-"))
            .is_some_and(|digits| !digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
    })
}

/// Where in the conversion a job failed (written to error.log).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    PrepareArguments,
    PrepareOutput,
    CreateOutputDirectory,
    CreateTemporaryFile,
    LaunchProcess,
    DebugConsoleClosed,
    WaitProcess,
    ReadExitCode,
    ExitCode,
    BackendError,
    ValidateOutput,
    EmptyOutput,
    ReadOutput,
    EncodeOutput,
    WriteOutput,
    PublishOutput,
    Cancelled,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PrepareArguments => "prepare_arguments",
            Self::PrepareOutput => "prepare_output",
            Self::CreateOutputDirectory => "create_output_directory",
            Self::CreateTemporaryFile => "create_temporary_file",
            Self::LaunchProcess => "launch_process",
            Self::DebugConsoleClosed => "debug_console_closed",
            Self::WaitProcess => "wait_process",
            Self::ReadExitCode => "read_exit_code",
            Self::ExitCode => "exit_code",
            Self::BackendError => "backend_error",
            Self::ValidateOutput => "validate_output",
            Self::EmptyOutput => "empty_output",
            Self::ReadOutput => "read_output",
            Self::EncodeOutput => "encode_output",
            Self::WriteOutput => "write_output",
            Self::PublishOutput => "publish_output",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Local wall-clock time of a failure.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

/// Everything known about one failed job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversionFailure {
    pub time: LocalTime,
    pub stage: Stage,
    pub input: String,
    pub output: String,
    pub scale: String,
    pub executable: String,
    pub work_dir: String,
    /// Real-ESRGAN `-n` value.
    pub model_name: Option<String>,
    pub model_directory: String,
    /// Real-ESRGAN `-m` value.
    pub model_argument: String,
    /// Full command line, executable included.
    pub command: String,
    /// Windows error code of the failing step.
    pub windows_error: Option<u32>,
    pub exit_code: Option<u32>,
    /// Error while reading backend output (the job itself may be fine).
    pub capture_error: Option<u32>,
    /// Error while starting the debug console.
    pub debug_console_error: Option<u32>,
    pub stdout: TailBuffer,
    pub stderr: TailBuffer,
    /// Vulkan error line found in stderr.
    pub backend_error: Option<String>,
    /// Why Snowshell could not encode the converter output.
    pub encode_error: Option<EncodeError>,
}

impl ConversionFailure {
    pub fn new(stage: Stage) -> Self {
        Self {
            time: LocalTime::default(),
            stage,
            input: String::new(),
            output: String::new(),
            scale: String::new(),
            executable: String::new(),
            work_dir: String::new(),
            model_name: None,
            model_directory: String::new(),
            model_argument: String::new(),
            command: String::new(),
            windows_error: None,
            exit_code: None,
            capture_error: None,
            debug_console_error: None,
            stdout: TailBuffer::default(),
            stderr: TailBuffer::default(),
            backend_error: None,
            encode_error: None,
        }
    }

    /// Fills input, scale and (for Real-ESRGAN) the model fields from the argument
    /// string (C++ `DescribeConversion`). The model directory is `work_dir\<-m value>`
    /// because the bundled backend resolves `-m` against its own folder; the caller
    /// may still normalize it to a full path.
    pub fn describe(&mut self, arguments: &str, esrgan: bool) {
        let described = describe_args(arguments);
        if self.input.is_empty() {
            self.input = described.input.unwrap_or_default();
        }
        if self.scale.is_empty() {
            self.scale = described.scale.unwrap_or_default();
        }
        if esrgan {
            self.model_name = described.model_name;
            self.model_argument = described.model_argument.unwrap_or_else(|| "models".to_owned());
            self.model_directory = format!("{}\\{}", self.work_dir, self.model_argument);
        }
    }

    /// One-line reason for the error dialog.
    fn reason(&self, strings: &Strings, describe_error: &dyn Fn(u32) -> String) -> String {
        let reason = if let Some(error) = &self.encode_error {
            match error {
                EncodeError::TooLarge { limit, .. } => format!("{} ({limit} px)", strings.convert_image_too_large),
                EncodeError::Decode(_) | EncodeError::Encode(_) => strings.convert_encode_failed.clone(),
            }
        } else if let Some(error) = self.windows_error {
            describe_error(error)
        } else if let Some(line) = &self.backend_error {
            line.clone()
        } else {
            last_line(self.stderr.bytes())
        };
        if !reason.is_empty() {
            reason
        } else if self.exit_code.is_some_and(|code| code != 0) {
            strings.convert_process_failed.clone()
        } else {
            strings.convert_output_failed.clone()
        }
    }
}

/// Summary shown after a batch in which jobs failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorNotice {
    pub failed_count: usize,
    pub log_path: String,
    /// `Ok` when error.log was written, otherwise the Windows error code.
    pub log_result: Result<(), u32>,
    pub first_failure: ConversionFailure,
}

impl ErrorNotice {
    /// Text of the error dialog. `describe_error` turns a Windows error code into text.
    pub fn message(&self, strings: &Strings, describe_error: &dyn Fn(u32) -> String) -> String {
        let failure = &self.first_failure;
        let mut text = format!(
            "{} {}\n\n{}: {}",
            self.failed_count, strings.convert_error_message, strings.convert_error_input, failure.input
        );
        if let Some(model) = &failure.model_name {
            write!(text, "\n{}: {model}", strings.convert_error_model).unwrap();
        }
        if !failure.scale.is_empty() {
            write!(text, "\n{}: x{}", strings.text_scale, failure.scale).unwrap();
        }
        write!(
            text,
            "\n{}: {}",
            strings.convert_error_reason,
            failure.reason(strings, describe_error)
        )
        .unwrap();
        match self.log_result {
            Ok(()) => write!(text, "\n\n{}:\n{}", strings.convert_error_log, self.log_path).unwrap(),
            Err(error) => write!(
                text,
                "\n\n{}:\n{}\n{}",
                strings.convert_error_log_failed,
                self.log_path,
                describe_error(error)
            )
            .unwrap(),
        }
        text
    }
}

/// Machine information written once at the top of error.log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemReport {
    pub version: String,
    pub cuda: bool,
    pub vulkan: bool,
    /// `(executable, present)` for every converter.
    pub converters: Vec<(String, bool)>,
    /// Output of `waifu2x-converter-cpp --list-processor`, if it ran.
    pub processor_listing: Option<String>,
}

/// Start of error.log.
pub fn log_header(report: &SystemReport) -> String {
    let status = |ok: bool, yes: &'static str| if ok { yes } else { "Unavailable" };
    let mut text = format!(
        "Snowshell conversion error log\n[System]\nSnowshell: {}\nCuda: {}\nVulkan: {}\n\
         Converter executable availability (does not validate models):\n",
        report.version,
        status(report.cuda, "OK"),
        status(report.vulkan, "OK"),
    );
    for (exe, present) in &report.converters {
        writeln!(text, "{exe}: {}", status(*present, "Present")).unwrap();
    }
    text += "\n[Processor listing]\n";
    match &report.processor_listing {
        Some(listing) => writeln!(text, "{}", decode_output(listing.as_bytes())).unwrap(),
        None => text += "Processor listing unavailable\n",
    }
    text
}

/// One `[Failure n]` section of error.log.
pub fn log_entry(number: usize, failure: &ConversionFailure, describe_error: &dyn Fn(u32) -> String) -> String {
    let t = failure.time;
    let mut text = format!(
        "\n[Failure {number}]\nLocal time: {:04}-{:02}-{:02} {:02}:{:02}:{:02}\nStage: {}\n",
        t.year,
        t.month,
        t.day,
        t.hour,
        t.minute,
        t.second,
        failure.stage.as_str()
    );
    let model_name = failure
        .model_name
        .as_deref()
        .unwrap_or("(converter default / not specified)");
    for (label, value) in [
        ("Input", failure.input.as_str()),
        ("Output", failure.output.as_str()),
        ("Scale", failure.scale.as_str()),
        ("Executable", failure.executable.as_str()),
        ("WorkDir", failure.work_dir.as_str()),
        ("Model name", model_name),
        ("Model directory", failure.model_directory.as_str()),
        ("Model argument", failure.model_argument.as_str()),
        ("Command", failure.command.as_str()),
    ] {
        writeln!(text, "{label}: {value}").unwrap();
    }
    if let Some(error) = failure.windows_error {
        writeln!(text, "Windows error: {error} (0x{error:08X}) {}", describe_error(error)).unwrap();
    }
    if let Some(error) = failure.capture_error {
        writeln!(text, "Output capture warning: {error} {}", describe_error(error)).unwrap();
    }
    if let Some(error) = failure.debug_console_error {
        writeln!(text, "Debug console warning: {error} {}", describe_error(error)).unwrap();
    }
    match failure.exit_code {
        Some(code) => writeln!(text, "Exit code: {code} (0x{code:08X})").unwrap(),
        None => text += "Exit code: (process not completed)\n",
    }
    if let Some(line) = &failure.backend_error {
        writeln!(text, "Backend error: {line}").unwrap();
    }
    if let Some(error) = &failure.encode_error {
        writeln!(text, "Encode error: {error}").unwrap();
    }
    for (name, stream) in [("stdout", &failure.stdout), ("stderr", &failure.stderr)] {
        let note = if stream.truncated() {
            "; truncated, last 64 KiB retained"
        } else {
            ""
        };
        writeln!(text, "[{name}{note}]\n{}", decode_output(stream.bytes())).unwrap();
    }
    text
}

/// Backend output as text: UTF-8 with CRLF normalized to LF, or a hex dump when the
/// bytes are not valid UTF-8 (or contain NUL, e.g. UTF-16 output).
pub fn decode_output(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => text.replace("\r\n", "\n"),
        _ => {
            let mut text = String::from("[Not valid UTF-8; original bytes in hexadecimal]\n");
            for byte in bytes {
                write!(text, "{byte:02X} ").unwrap();
            }
            text
        }
    }
}

/// Last non-blank line of the output, at most 600 characters.
pub fn last_line(bytes: &[u8]) -> String {
    let text = decode_output(bytes);
    let trimmed = text.trim_end_matches(['\r', '\n', ' ', '\t']);
    let start = trimmed.rfind(['\r', '\n']).map_or(0, |i| i + 1);
    trimmed[start..].chars().take(600).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locale::Language;

    fn describe_error(code: u32) -> String {
        format!("error text {code}")
    }

    #[test]
    fn tail_buffer_keeps_last_bytes() {
        let mut buffer = TailBuffer::default();
        buffer.push(&[1; 10]);
        assert!(!buffer.truncated());
        buffer.push(&vec![2; OUTPUT_LIMIT]);
        assert!(buffer.truncated());
        assert_eq!(buffer.bytes().len(), OUTPUT_LIMIT);
        assert!(buffer.bytes().iter().all(|&b| b == 2));
    }

    #[test]
    fn detects_vulkan_errors_across_chunks() {
        let mut detector = BackendErrorDetector::default();
        detector.feed(b"[0 NVIDIA]  queueC=2\nvkQueueSub");
        detector.feed(b"mit failed -4\r\nvkWaitForFences failed -3\n");
        assert_eq!(detector.finish().as_deref(), Some("vkQueueSubmit failed -4"));
    }

    #[test]
    fn detects_unterminated_last_line() {
        let mut detector = BackendErrorDetector::default();
        detector.feed(b"vkAllocateMemory failed -2");
        assert_eq!(detector.finish().as_deref(), Some("vkAllocateMemory failed -2"));
    }

    #[test]
    fn ignores_similar_lines() {
        for line in [
            &b"vkQueueSubmit failed 4"[..],
            b"vkQueueSubmit failed -",
            b"vkQueueSubmit failed -4 extra",
            b"xvkQueueSubmit failed -4",
        ] {
            let mut detector = BackendErrorDetector::default();
            detector.feed(line);
            assert_eq!(detector.finish(), None, "{}", String::from_utf8_lossy(line));
        }
        let mut long = vec![b'x'; MAX_INSPECTED_LINE];
        long.extend_from_slice(b"vkQueueSubmit failed -4");
        let mut detector = BackendErrorDetector::default();
        detector.feed(&long);
        assert_eq!(detector.finish(), None);
    }

    #[test]
    fn decodes_output() {
        assert_eq!(decode_output(b"a\r\nb\n"), "a\nb\n");
        assert_eq!(
            decode_output(b"\xff\x00"),
            "[Not valid UTF-8; original bytes in hexadecimal]\nFF 00 "
        );
        assert_eq!(last_line(b"first\r\nsecond line \r\n\n"), "second line");
        assert_eq!(last_line(b""), "");
        assert_eq!(last_line(&[b'a'; 700]).len(), 600);
    }

    #[test]
    fn describes_esrgan_model() {
        let mut failure = ConversionFailure::new(Stage::ExitCode);
        failure.work_dir = r"C:\S\realesrgan-vulkan".to_owned();
        failure.describe(
            r#"-i "C:\a.png" -n realesr-animevideov3 -x -s 2.0 -o "C:\a_out.png""#,
            true,
        );
        assert_eq!(failure.input, r"C:\a.png");
        assert_eq!(failure.scale, "2.0");
        assert_eq!(failure.model_name.as_deref(), Some("realesr-animevideov3"));
        assert_eq!(failure.model_argument, "models");
        assert_eq!(failure.model_directory, r"C:\S\realesrgan-vulkan\models");

        let mut failure = ConversionFailure::new(Stage::ExitCode);
        failure.input = "kept".to_owned();
        failure.describe(r#"-i "C:\a.png" -n 2 -s 2.0"#, false);
        assert_eq!(failure.input, "kept");
        assert_eq!(failure.model_name, None);
    }

    fn notice(failure: ConversionFailure, log_result: Result<(), u32>) -> ErrorNotice {
        ErrorNotice {
            failed_count: 3,
            log_path: r"C:\S\error.log".to_owned(),
            log_result,
            first_failure: failure,
        }
    }

    #[test]
    fn dialog_message() {
        let strings = Language::ENGLISH.strings();
        let mut failure = ConversionFailure::new(Stage::BackendError);
        failure.input = r"C:\a.png".to_owned();
        failure.scale = "2.0".to_owned();
        failure.model_name = Some("realesr-animevideov3".to_owned());
        failure.exit_code = Some(0);
        failure.backend_error = Some("vkQueueSubmit failed -4".to_owned());
        assert_eq!(
            notice(failure, Ok(())).message(&strings, &describe_error),
            "3 file(s) could not be converted.\n\nFirst failed file: C:\\a.png\nModel: realesr-animevideov3\n\
             Zoom Scale: x2.0\nReason: vkQueueSubmit failed -4\n\nDetails saved to:\nC:\\S\\error.log"
        );
    }

    #[test]
    fn dialog_reason_fallbacks() {
        let strings = Language::ENGLISH.strings();
        let message = |failure: ConversionFailure| notice(failure, Err(5)).message(&strings, &describe_error);

        let mut failure = ConversionFailure::new(Stage::LaunchProcess);
        failure.windows_error = Some(2);
        assert!(
            message(failure)
                .contains("Reason: error text 2\n\nCould not save the error log:\nC:\\S\\error.log\nerror text 5")
        );

        let mut failure = ConversionFailure::new(Stage::ExitCode);
        failure.exit_code = Some(1);
        failure.stderr.push(b"loading\nmodel not found\n");
        assert!(message(failure).contains("Reason: model not found"));

        let mut failure = ConversionFailure::new(Stage::ExitCode);
        failure.exit_code = Some(1);
        assert!(message(failure).contains("Reason: The converter exited with an error."));

        let failure = ConversionFailure::new(Stage::EmptyOutput);
        assert!(message(failure).contains("Reason: The output could not be created or saved."));
    }

    #[test]
    fn log_text() {
        let report = SystemReport {
            version: "3.0.0".to_owned(),
            cuda: false,
            vulkan: true,
            converters: vec![
                (r"C:\S\w2x.exe".to_owned(), true),
                (r"C:\S\caffe.exe".to_owned(), false),
            ],
            processor_listing: None,
        };
        let header = log_header(&report);
        assert!(header.starts_with(
            "Snowshell conversion error log\n[System]\nSnowshell: 3.0.0\nCuda: Unavailable\nVulkan: OK\n"
        ));
        assert!(header.contains("C:\\S\\w2x.exe: Present\nC:\\S\\caffe.exe: Unavailable\n"));
        assert!(header.ends_with("[Processor listing]\nProcessor listing unavailable\n"));

        let mut failure = ConversionFailure::new(Stage::ExitCode);
        failure.time = LocalTime {
            year: 2026,
            month: 12,
            day: 10,
            hour: 9,
            minute: 5,
            second: 7,
        };
        failure.exit_code = Some(0xC000_0005);
        failure.stderr.push(b"crash\r\n");
        let entry = log_entry(2, &failure, &describe_error);
        assert!(entry.starts_with("\n[Failure 2]\nLocal time: 2026-12-10 09:05:07\nStage: exit_code\nInput: \n"));
        assert!(entry.contains("Model name: (converter default / not specified)\n"));
        assert!(entry.contains("Exit code: 3221225477 (0xC0000005)\n"));
        assert!(entry.ends_with("[stdout]\n\n[stderr]\ncrash\n\n"));
    }
}
