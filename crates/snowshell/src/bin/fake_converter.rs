//! Stand-in for a converter backend, used by the integration tests.
//!
//! Copies the `-i` file to the `-o` path. Switches (passed through the converter's
//! custom option) simulate failures:
//!
//! - `--fake-exit <code>`: exit with this code after writing the output
//! - `--fake-stderr <text>`: print a line to stderr
//! - `--fake-empty`: write an empty output file
//! - `--fake-no-output`: remove the output file instead of writing it
//! - `--fake-sleep <ms>`: wait before writing (to test cancelling)
//!
//! Other arguments (`-n`, `-s`, ...) are accepted and ignored.

use std::time::Duration;
use std::{env, fs, process, thread};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let has = |flag: &str| args.iter().any(|a| a == flag);

    println!("fake converter: {}", args.join(" "));
    if let Some(text) = value("--fake-stderr") {
        eprintln!("{text}");
    }
    if let Some(ms) = value("--fake-sleep").and_then(|ms| ms.parse().ok()) {
        thread::sleep(Duration::from_millis(ms));
    }

    let Some(output) = value("-o") else {
        eprintln!("missing -o");
        process::exit(2);
    };
    let result = if has("--fake-no-output") {
        fs::remove_file(&output)
    } else if has("--fake-empty") {
        fs::write(&output, b"")
    } else {
        let Some(input) = value("-i") else {
            eprintln!("missing -i");
            process::exit(2);
        };
        fs::copy(&input, &output).map(|_| ())
    };
    if let Err(error) = result {
        eprintln!("cannot write {output}: {error}");
        process::exit(1);
    }
    process::exit(value("--fake-exit").and_then(|code| code.parse().ok()).unwrap_or(0));
}
