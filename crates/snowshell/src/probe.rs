//! Machine checks: converter executables, GPU runtimes, OS language, and the system
//! section of error.log.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use snowshell_core::failure::SystemReport;
use snowshell_core::settings::Probe;
use windows::Win32::Foundation::FreeLibrary;
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SENGLISHLANGUAGENAME};
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::{HSTRING, PCWSTR};

/// How long `--list-processor` may run while writing error.log.
const PROCESSOR_LISTING_TIMEOUT: Duration = Duration::from_secs(10);

/// [`Probe`] backed by the real machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemProbe;

impl Probe for SystemProbe {
    fn exe_available(&self, exe_path: &str) -> bool {
        !exe_path.is_empty() && Path::new(exe_path).is_file()
    }

    fn vulkan_available(&self) -> bool {
        vulkan_available()
    }

    fn cuda_available(&self) -> bool {
        cuda_available()
    }
}

/// `vulkan-1.dll` can be loaded (checked once).
pub fn vulkan_available() -> bool {
    static RESULT: OnceLock<bool> = OnceLock::new();
    *RESULT.get_or_init(|| library_loads("vulkan-1.dll"))
}

/// `nvcuda.dll` can be loaded (checked once).
pub fn cuda_available() -> bool {
    static RESULT: OnceLock<bool> = OnceLock::new();
    *RESULT.get_or_init(|| library_loads("nvcuda.dll"))
}

fn library_loads(name: &str) -> bool {
    // SAFETY: loads and immediately frees a system library by name.
    unsafe {
        match LoadLibraryW(&HSTRING::from(name)) {
            Ok(module) => {
                let _ = FreeLibrary(module);
                true
            }
            Err(_) => false,
        }
    }
}

/// English name of the user's language, e.g. "Korean" (`LOCALE_SENGLISHLANGUAGENAME`).
pub fn os_language() -> Option<String> {
    let mut buffer = [0u16; 80];
    // SAFETY: a null locale name means the user default locale; the buffer is writable.
    let length = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SENGLISHLANGUAGENAME, Some(&mut buffer)) };
    // The returned length includes the terminating NUL.
    let length = usize::try_from(length).ok()?.checked_sub(1)?;
    Some(String::from_utf16_lossy(&buffer[..length]))
}

/// What error.log reports about the machine.
#[derive(Debug, Clone, Default)]
pub struct ReportContext {
    pub version: String,
    /// `(executable, present)` for every converter.
    pub converters: Vec<(String, bool)>,
    /// waifu2x-converter-cpp, when available, lists the processors it can use.
    pub converter_cpp: Option<String>,
}

impl ReportContext {
    /// Builds the report; runs `waifu2x-converter-cpp --list-processor` if available.
    pub fn report(&self) -> SystemReport {
        SystemReport {
            version: self.version.clone(),
            cuda: cuda_available(),
            vulkan: vulkan_available(),
            converters: self.converters.clone(),
            processor_listing: self.converter_cpp.as_deref().and_then(processor_listing),
        }
    }
}

/// Output of `<exe> --list-processor`, or `None` if it fails or times out.
fn processor_listing(exe: &str) -> Option<String> {
    let mut child = Command::new(exe)
        .arg("--list-processor")
        .current_dir(Path::new(exe).parent()?)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .ok()?;
    let readers = [child.stdout.take().map(read_all), child.stderr.take().map(read_all)];

    let deadline = Instant::now() + PROCESSOR_LISTING_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    if !status?.success() {
        return None;
    }
    let mut output = Vec::new();
    for reader in readers.into_iter().flatten() {
        output.extend(reader.join().unwrap_or_default());
    }
    Some(String::from_utf8_lossy(&output).into_owned())
}

fn read_all(mut stream: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stream.read_to_end(&mut bytes);
        bytes
    })
}
