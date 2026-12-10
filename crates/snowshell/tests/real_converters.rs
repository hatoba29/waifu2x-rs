//! Conversions with the real converter backends, run on request:
//!
//! ```text
//! SNOWSHELL_REAL_DIR=<Snowshell folder with converters and config.ini>
//! SNOWSHELL_REAL_IMAGE=<a PNG image>
//! cargo test -p snowshell --test real_converters -- --ignored --nocapture
//! ```
//!
//! The folder is only read: its config.ini is loaded from a copy, and the image is
//! converted in a temporary folder.

#![cfg(windows)]

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use std::{env, fs, process};

use snowshell::ini_store::IniFile;
use snowshell::probe::{ReportContext, SystemProbe, cuda_available};
use snowshell::worker::{Job, Worker, WorkerConfig, WorkerEvent};
use snowshell_core::converter::{ConverterKind, build_invocation};
use snowshell_core::settings::{Export, Settings};

/// Output formats tried with every converter; jpg and webp are encoded by Snowshell.
const EXTENSIONS: [&str; 3] = ["png", "jpg", "webp"];

/// Checks the file signature of an output in `ext` format.
fn assert_format(bytes: &[u8], ext: &str) {
    match ext {
        "jpg" => assert!(bytes.starts_with(&[0xFF, 0xD8, 0xFF]), "not a JPEG"),
        "webp" => assert!(bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP", "not a WebP"),
        _ => unreachable!(),
    }
}

/// Width and height from a PNG header.
fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
    let number = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    (number(16), number(20))
}

#[test]
#[ignore = "needs real converters (SNOWSHELL_REAL_DIR, SNOWSHELL_REAL_IMAGE)"]
fn converts_with_real_backends() {
    let real_dir = env::var("SNOWSHELL_REAL_DIR").expect("SNOWSHELL_REAL_DIR");
    let image = fs::read(env::var("SNOWSHELL_REAL_IMAGE").expect("SNOWSHELL_REAL_IMAGE")).unwrap();
    let (width, height) = png_size(&image);

    let work = env::temp_dir().join(format!("snowshell-real-{}", process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let work = work.to_str().unwrap().to_owned();
    fs::copy(format!("{real_dir}\\config.ini"), format!("{work}\\config.ini")).unwrap();
    let config = IniFile::new(format!("{work}\\config.ini"));
    let mut settings = Settings::load(&config, &real_dir, None, &SystemProbe);
    println!(
        "loaded: converter {:?}, scale {}",
        settings.converter(),
        settings.scale_ratio()
    );
    settings.set_export(Export::SameFolder);

    let (sender, events) = mpsc::channel();
    let worker_config = WorkerConfig {
        self_exe: env::current_exe().unwrap(),
        log_path: format!("{work}\\error.log"),
    };
    let worker = Worker::start(worker_config, move |event| {
        let _ = sender.send(event);
    })
    .unwrap();
    let report = Arc::new(ReportContext {
        version: "real-test".to_owned(),
        ..ReportContext::default()
    });

    let mut ran = 0;
    for kind in ConverterKind::ALL {
        if !settings.select_converter(kind, &SystemProbe) {
            println!("{}: not installed", kind.display_name());
            continue;
        }
        for ext in EXTENSIONS {
            settings.set_output_ext(ext);
            let input = format!("{work}\\{}.png", kind.config_key());
            fs::write(&input, &image).unwrap();
            let job = Job {
                kind,
                backend: settings.backend(kind).clone(),
                option: settings.job_for_input(&input, cuda_available()),
                report: Arc::clone(&report),
            };
            let invocation = build_invocation(kind, &job.backend, &job.option).unwrap();
            let scale: f64 = job.option.scale_ratio.parse().unwrap();
            println!("{}: {}", kind.display_name(), invocation.args());

            let started = Instant::now();
            worker.enqueue([job]);
            let mut notice = None;
            loop {
                match events
                    .recv_timeout(Duration::from_secs(300))
                    .expect("conversion timed out")
                {
                    WorkerEvent::Progress => {}
                    WorkerEvent::Failed(failed) => notice = Some(failed),
                    WorkerEvent::Finished => break,
                }
            }
            if let Some(notice) = notice {
                let log = fs::read_to_string(&notice.log_path).unwrap_or_default();
                panic!(
                    "{} failed at {:?}\n{log}",
                    kind.display_name(),
                    notice.first_failure.stage
                );
            }
            let output = fs::read(&invocation.output).unwrap();
            if ext == "png" {
                let size = png_size(&output);
                println!("  -> {} {size:?} in {:?}", invocation.output, started.elapsed());
                let expected = |side: u32| (f64::from(side) * scale).round() as u32;
                assert_eq!(size, (expected(width), expected(height)));
            } else {
                assert_format(&output, ext);
                println!(
                    "  -> {} ({} bytes) in {:?}",
                    invocation.output,
                    output.len(),
                    started.elapsed()
                );
            }
            ran += 1;
        }
    }
    assert!(ran > 0, "no converter is installed");
    let _ = fs::remove_dir_all(&work);
}
