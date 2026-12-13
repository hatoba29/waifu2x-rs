//! Conversion pipeline tests against the fake converter (Windows only).
//!
//! Each test works in its own folder under %TEMP% holding a copy of the fake converter.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use std::{env, fs, process};

use snowshell::ini_store::IniFile;
use snowshell::input;
use snowshell::probe::ReportContext;
use snowshell::worker::{Job, Worker, WorkerConfig, WorkerEvent};
use snowshell_core::converter::{Backend, ConverterKind, JobOption, OutputNaming, build_invocation};
use snowshell_core::encode::{EncodeError, Encoding};
use snowshell_core::failure::{ErrorNotice, Stage};
use snowshell_core::locale::Language;
use snowshell_core::naming;
use snowshell_core::settings::{ConfigSource, Export, Settings};

const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\nnot really an image";
const TIMEOUT: Duration = Duration::from_secs(30);

/// A scratch folder, removed when the test passes.
struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("snowshell-test-{}-{name}", process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn file(&self, name: &str) -> String {
        self.path.join(name).to_str().unwrap().to_owned()
    }

    /// Copies the fake converter into the folder and returns its path. The copy has a
    /// plain Windows path even when the tests are started from WSL.
    fn fake_converter(&self) -> String {
        let exe = self.file("fake-converter.exe");
        fs::copy(env!("CARGO_BIN_EXE_snowshell-fake-converter"), &exe).unwrap();
        exe
    }

    /// Files whose name starts with the temporary output prefix.
    fn leftover_temp_files(&self) -> Vec<String> {
        fs::read_dir(&self.path)
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with("snw"))
            .collect()
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn job_option(input: &str) -> JobOption {
    JobOption {
        input: input.to_owned(),
        noise_level: 1,
        scale_ratio: "2.0".to_owned(),
        output_ext: "png".to_owned(),
        ..JobOption::default()
    }
}

fn job(exe: &str, custom_option: &str, option: JobOption) -> Job {
    Job {
        kind: ConverterKind::Vulkan,
        backend: Backend {
            exe_path: exe.to_owned(),
            model_dir: String::new(),
            custom_option: custom_option.to_owned(),
        },
        option,
        report: Arc::new(ReportContext {
            version: "test".to_owned(),
            ..ReportContext::default()
        }),
    }
}

fn expected_output(job: &Job) -> String {
    build_invocation(job.kind, &job.backend, &job.option).unwrap().output
}

fn start_worker(dir: &TestDir) -> (Worker, Receiver<WorkerEvent>) {
    let (sender, receiver) = mpsc::channel();
    let config = WorkerConfig {
        self_exe: env::current_exe().unwrap(),
        log_path: dir.file("error.log"),
    };
    let worker = Worker::start(config, move |event| {
        let _ = sender.send(event);
    })
    .unwrap();
    (worker, receiver)
}

/// Waits for the end of the batch; returns the failure notice, if any.
fn wait_finished(events: &Receiver<WorkerEvent>) -> Option<ErrorNotice> {
    let deadline = Instant::now() + TIMEOUT;
    let mut notice = None;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(left).expect("the batch did not finish") {
            WorkerEvent::Progress => {}
            WorkerEvent::Failed(failed) => notice = Some(*failed),
            WorkerEvent::Finished => return notice,
        }
    }
}

/// Runs one job to the end of its batch.
fn run_one(dir: &TestDir, job: Job) -> Option<ErrorNotice> {
    let (worker, events) = start_worker(dir);
    worker.enqueue([job]);
    wait_finished(&events)
}

fn expect_failure(dir: &TestDir, job: Job, stage: Stage) -> ErrorNotice {
    let output = expected_output(&job);
    let notice = run_one(dir, job).expect("the job should fail");
    assert_eq!(notice.failed_count, 1);
    assert_eq!(notice.first_failure.stage, stage);
    assert_eq!(notice.log_result, Ok(()));
    assert!(!Path::new(&output).exists(), "no output should be published");
    assert_eq!(dir.leftover_temp_files(), Vec::<String>::new());
    notice
}

#[test]
fn converts_through_a_temporary_file() {
    let dir = TestDir::new("success");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let job = job(&dir.fake_converter(), "", job_option(&input));
    let output = expected_output(&job);
    assert_eq!(output, dir.file("a_png_waifu2x_noise1_scale_x2.0.png"));

    assert!(run_one(&dir, job).is_none());
    assert_eq!(fs::read(&output).unwrap(), IMAGE);
    assert_eq!(dir.leftover_temp_files(), Vec::<String>::new());
    assert!(!Path::new(&dir.file("error.log")).exists());
}

/// A real 16x16 RGBA PNG with a transparent column.
fn real_png() -> Vec<u8> {
    let data: Vec<u8> = (0..16 * 16u32)
        .flat_map(|i| [(i * 3) as u8, (i * 5) as u8, 128, if i % 16 == 0 { 0 } else { 255 }])
        .collect();
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, 16, 16);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&data).unwrap();
    writer.finish().unwrap();
    output
}

fn encoded_job_option(input: &str, ext: &str, encoding: Encoding) -> JobOption {
    JobOption {
        output_ext: ext.to_owned(),
        encoding: Some(encoding),
        ..job_option(input)
    }
}

#[test]
fn encodes_the_output_from_the_converters_png() {
    let dir = TestDir::new("encode");
    let input = dir.file("a.png");
    fs::write(&input, real_png()).unwrap();
    let exe = dir.fake_converter();

    let jpeg = job(
        &exe,
        "",
        encoded_job_option(&input, "jpg", Encoding::Jpeg { quality: 80 }),
    );
    let jpeg_output = expected_output(&jpeg);
    assert!(jpeg_output.ends_with(".jpg"));
    assert!(run_one(&dir, jpeg).is_none());
    assert!(fs::read(&jpeg_output).unwrap().starts_with(&[0xFF, 0xD8, 0xFF]));

    let webp = job(
        &exe,
        "",
        encoded_job_option(&input, "webp", Encoding::Webp { quality: None }),
    );
    let webp_output = expected_output(&webp);
    assert!(run_one(&dir, webp).is_none());
    let webp_data = fs::read(&webp_output).unwrap();
    assert!(webp_data.starts_with(b"RIFF") && &webp_data[8..12] == b"WEBP");

    assert_eq!(dir.leftover_temp_files(), Vec::<String>::new());
    assert!(!Path::new(&dir.file("error.log")).exists());
}

#[test]
fn reports_encode_failures() {
    let dir = TestDir::new("encode-failure");
    let input = dir.file("a.png");
    // The fake converter copies this, so the "converted" PNG cannot be decoded.
    fs::write(&input, IMAGE).unwrap();
    let job = job(
        &dir.fake_converter(),
        "",
        encoded_job_option(&input, "jpg", Encoding::Jpeg { quality: 90 }),
    );

    let notice = expect_failure(&dir, job, Stage::EncodeOutput);
    assert!(matches!(
        notice.first_failure.encode_error,
        Some(EncodeError::Decode(_))
    ));
    let strings = Language::ENGLISH.strings();
    let message = notice.message(&strings, &|code| format!("error {code}"));
    assert!(message.contains(&strings.convert_encode_failed), "{message}");
    let log = fs::read_to_string(dir.file("error.log")).unwrap();
    assert!(log.contains("Stage: encode_output"), "{log}");
    assert!(
        log.contains("Encode error: cannot read the converter's PNG output"),
        "{log}"
    );
}

#[test]
fn reports_a_failing_exit_code() {
    let dir = TestDir::new("exit-code");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let job = job(
        &dir.fake_converter(),
        "--fake-exit 3 --fake-stderr \"model missing\"",
        job_option(&input),
    );

    let notice = expect_failure(&dir, job, Stage::ExitCode);
    assert_eq!(notice.first_failure.exit_code, Some(3));
    assert_eq!(notice.log_path, dir.file("error.log"));
    let log = fs::read_to_string(dir.file("error.log")).unwrap();
    assert!(log.contains("Snowshell: test"), "{log}");
    assert!(log.contains("model missing"), "{log}");
    assert!(log.contains("fake converter: "), "stdout is logged: {log}");
}

#[test]
fn detects_backend_errors_despite_exit_code_zero() {
    let dir = TestDir::new("backend-error");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let job = job(
        &dir.fake_converter(),
        "--fake-stderr \"vkQueueSubmit failed -4\"",
        job_option(&input),
    );

    let notice = expect_failure(&dir, job, Stage::BackendError);
    assert_eq!(
        notice.first_failure.backend_error.as_deref(),
        Some("vkQueueSubmit failed -4")
    );
}

#[test]
fn rejects_empty_output() {
    let dir = TestDir::new("empty");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let job = job(&dir.fake_converter(), "--fake-empty", job_option(&input));
    expect_failure(&dir, job, Stage::EmptyOutput);
}

#[test]
fn rejects_missing_output() {
    let dir = TestDir::new("missing");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let job = job(&dir.fake_converter(), "--fake-no-output", job_option(&input));
    expect_failure(&dir, job, Stage::ValidateOutput);
}

#[test]
fn reports_launch_errors() {
    let dir = TestDir::new("launch");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let job = job(&dir.file("missing.exe"), "", job_option(&input));

    let notice = expect_failure(&dir, job, Stage::LaunchProcess);
    assert_eq!(notice.first_failure.windows_error, Some(2)); // ERROR_FILE_NOT_FOUND
}

#[test]
fn counts_every_failure_of_a_batch() {
    let dir = TestDir::new("batch");
    let exe = dir.fake_converter();
    let (worker, events) = start_worker(&dir);
    let jobs = ["a", "b", "c"].map(|name| {
        let input = dir.file(&format!("{name}.png"));
        fs::write(&input, IMAGE).unwrap();
        let custom = if name == "b" { "" } else { "--fake-exit 1" };
        job(&exe, custom, job_option(&input))
    });
    worker.enqueue(jobs);

    let notice = wait_finished(&events).expect("two jobs fail");
    assert_eq!(notice.failed_count, 2);
    assert_eq!(notice.first_failure.input, dir.file("a.png"));
    let log = fs::read_to_string(dir.file("error.log")).unwrap();
    assert!(log.contains("[Failure 2]"), "{log}");
    assert!(Path::new(&dir.file("b_png_waifu2x_noise1_scale_x2.0.png")).exists());
}

#[test]
fn keeps_existing_output_when_preserving() {
    let dir = TestDir::new("preserve");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let option = JobOption {
        output_folder: Some(dir.file("out")),
        preserve_existing_output: true,
        no_label: true,
        ..job_option(&input)
    };
    let job = job(&dir.fake_converter(), "", option);
    let output = expected_output(&job);
    assert_eq!(output, dir.file("out\\a.png"));
    fs::create_dir_all(dir.file("out")).unwrap();
    fs::write(&output, b"old").unwrap();

    assert!(run_one(&dir, job.clone()).is_none());
    assert!(run_one(&dir, job).is_none());
    assert_eq!(fs::read(&output).unwrap(), b"old");
    assert_eq!(fs::read(naming::collision_candidate(&output, 1)).unwrap(), IMAGE);
    assert_eq!(fs::read(naming::collision_candidate(&output, 2)).unwrap(), IMAGE);
}

#[test]
fn replaces_existing_output_otherwise() {
    let dir = TestDir::new("replace");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let job = job(&dir.fake_converter(), "", job_option(&input));
    let output = expected_output(&job);
    fs::write(&output, b"old").unwrap();

    assert!(run_one(&dir, job).is_none());
    assert_eq!(fs::read(&output).unwrap(), IMAGE);
    assert!(!Path::new(&naming::collision_candidate(&output, 1)).exists());
}

#[test]
fn names_the_output_after_its_md5() {
    let dir = TestDir::new("md5");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let option = JobOption {
        output_folder: Some(dir.file("out")),
        preserve_existing_output: true,
        naming: OutputNaming::Md5,
        ..job_option(&input)
    };
    let job = job(&dir.fake_converter(), "", option);

    // Converting twice leaves one file: equal names mean equal contents.
    assert!(run_one(&dir, job.clone()).is_none());
    assert!(run_one(&dir, job).is_none());
    let digest = naming::md5_base64(IMAGE).unwrap();
    let outputs: Vec<_> = fs::read_dir(dir.file("out"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(outputs, [format!("{digest}.png")]);
    assert_eq!(fs::read(dir.file(&format!("out\\{digest}.png"))).unwrap(), IMAGE);
    assert_eq!(dir.leftover_temp_files(), Vec::<String>::new());
}

#[test]
fn adds_text_to_the_input_name() {
    let dir = TestDir::new("affix");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let option = JobOption {
        naming: OutputNaming::Affix {
            prefix: "pre_".to_owned(),
            suffix: " post".to_owned(),
        },
        ..job_option(&input)
    };
    let job = job(&dir.fake_converter(), "", option);
    assert_eq!(expected_output(&job), dir.file("pre_a post.png"));
    assert!(run_one(&dir, job).is_none());
    assert_eq!(fs::read(dir.file("pre_a post.png")).unwrap(), IMAGE);
}

#[test]
fn empty_affix_next_to_the_input_publishes_over_it() {
    let dir = TestDir::new("affix-empty");
    let input = dir.file("a.png");
    fs::write(&input, b"original").unwrap();
    let option = JobOption {
        naming: OutputNaming::Affix {
            prefix: String::new(),
            suffix: String::new(),
        },
        ..job_option(&input)
    };
    let job = job(&dir.fake_converter(), "", option);
    assert_eq!(expected_output(&job), input);
    // The converter reads the input before the output replaces it.
    assert!(run_one(&dir, job).is_none());
    assert_eq!(fs::read(&input).unwrap(), b"original");
    assert_eq!(dir.leftover_temp_files(), Vec::<String>::new());
}

#[test]
fn cancel_stops_the_backend_and_drops_the_queue() {
    let dir = TestDir::new("cancel");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let job = job(&dir.fake_converter(), "--fake-sleep 20000", job_option(&input));
    let output = expected_output(&job);
    let (worker, events) = start_worker(&dir);
    worker.enqueue([job.clone(), job]);

    // Wait until the first job runs, then give the backend time to start.
    assert!(matches!(events.recv_timeout(TIMEOUT).unwrap(), WorkerEvent::Progress));
    assert_eq!(worker.progress().total, 2);
    std::thread::sleep(Duration::from_millis(500));
    let started = Instant::now();
    worker.cancel();

    assert!(wait_finished(&events).is_none(), "cancelled jobs are not reported");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the backend was not stopped"
    );
    assert!(!worker.progress().busy);
    assert!(!Path::new(&output).exists());
    assert!(!Path::new(&dir.file("error.log")).exists());
    // Let the terminated process release the folder.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(dir.leftover_temp_files(), Vec::<String>::new());
}

#[test]
fn collects_folder_trees() {
    let dir = TestDir::new("collect");
    let root = dir.file("pics");
    for file in [
        "B.png",
        "a.png",
        ".hidden.png",
        "sub\\c.png",
        "sub\\deeper\\d.png",
        ".git\\e.png",
    ] {
        let path = format!("{root}\\{file}");
        fs::create_dir_all(naming::parent(&path).unwrap()).unwrap();
        fs::write(path, IMAGE).unwrap();
    }
    let settings = Settings::new(&dir.file(""));
    let output_root = format!("{root}_waifu2x_noise1_scale_x1_6");

    let collected = input::collect(&root, &settings, false).unwrap();
    assert!(collected.too_long.is_empty());
    let jobs: Vec<(&str, Option<&str>)> = collected
        .jobs
        .iter()
        .map(|job| (job.input.as_str(), job.output_folder.as_deref()))
        .collect();
    let expected = [
        (format!("{root}\\a.png"), output_root.clone()),
        (format!("{root}\\B.png"), output_root.clone()),
        (format!("{root}\\sub\\c.png"), format!("{output_root}\\sub")),
        (
            format!("{root}\\sub\\deeper\\d.png"),
            format!("{output_root}\\sub\\deeper"),
        ),
    ];
    let expected: Vec<(&str, Option<&str>)> = expected
        .iter()
        .map(|(input, folder)| (input.as_str(), Some(folder.as_str())))
        .collect();
    assert_eq!(jobs, expected);
    assert!(
        collected
            .jobs
            .iter()
            .all(|job| job.no_label && job.preserve_existing_output)
    );
}

#[test]
fn collects_single_files_with_the_output_folder() {
    let dir = TestDir::new("collect-file");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    let mut settings = Settings::new(&dir.file(""));
    settings.set_export(Export::OutputFolder);

    let collected = input::collect(&input, &settings, false).unwrap();
    assert_eq!(collected.jobs.len(), 1);
    let job = &collected.jobs[0];
    assert_eq!(
        job.output_folder.as_deref(),
        Some(dir.file(settings.output_dir_name()).as_str())
    );
    assert!(job.preserve_existing_output && !job.no_label);
}

#[test]
fn skips_paths_too_long_for_converters() {
    let dir = TestDir::new("collect-long");
    let root = dir.file("long");
    let long_name = format!("{}.png", "x".repeat(input::MAX_INPUT_PATH));
    fs::create_dir_all(&root).unwrap();
    fs::write(format!("{root}\\short.png"), IMAGE).unwrap();
    // Plain paths cannot hold the long name; use the extended-length form.
    let long_path = format!("{root}\\{long_name}");
    fs::write(format!("\\\\?\\{long_path}"), IMAGE).unwrap();
    let settings = Settings::new(&dir.file(""));

    let collected = input::collect(&root, &settings, false).unwrap();
    assert_eq!(collected.jobs.len(), 1);
    assert_eq!(collected.too_long.len(), 1);
    assert_eq!(collected.too_long[0].path, long_path);
    assert_eq!(collected.too_long[0].limit, input::MAX_INPUT_PATH);
    fs::remove_file(format!("\\\\?\\{long_path}")).unwrap();
}

#[test]
fn reports_missing_inputs() {
    let dir = TestDir::new("collect-missing");
    let settings = Settings::new(&dir.file(""));
    let error = input::collect(&dir.file("missing.png"), &settings, false).unwrap_err();
    assert_eq!(error.path, dir.file("missing.png"));
    assert_eq!(error.error, 2);
}

#[test]
fn ini_round_trip() {
    let dir = TestDir::new("ini");
    let ini = IniFile::new(dir.file("config.ini"));
    assert_eq!(ini.get("Snowshell", "Noise"), None);

    let mut settings = Settings::new("C:\\snowshell");
    settings.set_output_ext("webp");
    assert!(settings.set_affix_text(" up "));
    ini.write_all(&settings.to_config()).unwrap();
    // Saved in quotes so the profile API keeps the spaces (and drops the quotes).
    assert_eq!(ini.get("Snowshell", "NameAffixText").as_deref(), Some(" up "));
    for (section, key, value) in settings.to_config() {
        if key == "NameAffixText" {
            continue;
        }
        assert_eq!(
            ini.get(section, key).as_deref(),
            Some(value.as_str()),
            "[{section}] {key}"
        );
    }
    // Empty values are present, unlike missing keys.
    assert_eq!(ini.get("Model", "waifu2x-ncnn-vulkan"), Some(String::new()));
    assert_eq!(ini.get("Model", "no-such-key"), None);
}

#[test]
fn reads_long_and_non_ascii_values() {
    let dir = TestDir::new("ini-long");
    let ini = IniFile::new(dir.file("config.ini"));
    // Outside every ANSI code page, so this needs the UTF-16 file.
    let long = "가é漢😀".repeat(500);
    ini.write_all(&[("CustomOption", "waifu2x-caffe", long.clone())])
        .unwrap();
    assert_eq!(ini.get("CustomOption", "waifu2x-caffe"), Some(long));
    assert!(fs::read(dir.file("config.ini")).unwrap().starts_with(&[0xFF, 0xFE]));
}

#[test]
fn keeps_ansi_files_ansi() {
    let dir = TestDir::new("ini-ansi");
    let path = dir.file("config.ini");
    fs::write(
        &path,
        b"[Snowshell]\r\nNoise=1\r\n[Model]\r\nwaifu2x-caffe=models/cunet\r\n",
    )
    .unwrap();
    let ini = IniFile::new(&path);
    assert_eq!(ini.get("Snowshell", "Noise").as_deref(), Some("1"));
    assert_eq!(ini.get("Model", "waifu2x-caffe").as_deref(), Some("models/cunet"));

    ini.write_all(&[("Snowshell", "Noise", "2".to_owned())]).unwrap();
    let bytes = fs::read(&path).unwrap();
    assert!(bytes.is_ascii(), "the file stays ANSI");
    assert_eq!(ini.get("Snowshell", "Noise").as_deref(), Some("2"));
    assert_eq!(ini.get("Model", "waifu2x-caffe").as_deref(), Some("models/cunet"));
}

/// Opens console windows, so it only runs on request: `cargo test -- --ignored`.
#[test]
#[ignore = "opens console windows"]
fn debug_console_follows_the_backend() {
    let dir = TestDir::new("console");
    let input = dir.file("a.png");
    fs::write(&input, IMAGE).unwrap();
    // A uniquely named copy, so the test can close exactly this console.
    let console_exe = dir.file("snowshell-console-test.exe");
    fs::copy(env!("CARGO_BIN_EXE_waifu2x-rs"), &console_exe).unwrap();
    let exe = dir.fake_converter();
    let debug = |custom: &str| {
        job(
            &exe,
            custom,
            JobOption {
                debug: true,
                ..job_option(&input)
            },
        )
    };
    let (sender, events) = mpsc::channel();
    let config = WorkerConfig {
        self_exe: PathBuf::from(&console_exe),
        log_path: dir.file("error.log"),
    };
    let worker = Worker::start(config, move |event| {
        let _ = sender.send(event);
    })
    .unwrap();

    // Normal run: the console opens, mirrors the output and closes again.
    let ok = debug("--fake-sleep 1000");
    let output = expected_output(&ok);
    worker.enqueue([ok]);
    assert!(wait_finished(&events).is_none());
    assert_eq!(fs::read(&output).unwrap(), IMAGE);
    fs::remove_file(&output).unwrap();

    // Closing the console stops the backend.
    worker.enqueue([debug("--fake-sleep 20000")]);
    std::thread::sleep(Duration::from_millis(1500));
    let status = process::Command::new("taskkill")
        .args(["/F", "/IM", "snowshell-console-test.exe"])
        .status()
        .unwrap();
    assert!(status.success());
    let notice = wait_finished(&events).expect("closing the console fails the job");
    assert_eq!(notice.first_failure.stage, Stage::DebugConsoleClosed);
    assert!(!Path::new(&output).exists());
    drop(worker);
    std::thread::sleep(Duration::from_millis(500));
}
