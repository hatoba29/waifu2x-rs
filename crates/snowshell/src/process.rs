//! Running a converter backend and capturing its output.

use std::io::{self, Read};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use snowshell_core::failure::{BackendErrorDetector, TailBuffer};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, INFINITE, WaitForMultipleObjects};

use crate::console::{DebugConsole, Mirror};
use crate::win::os_error;

/// How long output readers may keep going after the backend exits. A backend's own
/// child process can hold the pipes open; its output is then abandoned.
const READER_GRACE: Duration = Duration::from_secs(5);

/// Lets the caller cancel a running backend.
pub trait ProcessGuard {
    /// Called right after the backend starts. Returning `false` (cancelled) kills it.
    /// The handle stays valid until [`ProcessGuard::finished`].
    fn started(&self, process: RawHandle) -> bool;
    /// Called after the backend has exited, before its handle is closed.
    fn finished(&self);
}

/// What to run.
pub struct RunRequest<'a> {
    pub exe: &'a str,
    /// Raw argument string, passed verbatim.
    pub args: &'a str,
    /// Working directory; empty = inherit.
    pub work_dir: &'a str,
    /// Mirror output to a console window, started from `self_exe`.
    pub debug_console: Option<&'a Path>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunError {
    /// The backend could not be started (Windows error code).
    Launch(u32),
    /// Cancelled before the backend could run.
    Cancelled,
}

/// Result of a backend run that started.
#[derive(Debug, Default)]
pub struct RunOutput {
    /// `None` if the exit code could not be read.
    pub exit_code: Option<u32>,
    /// Windows error while waiting or reading the exit code.
    pub wait_error: Option<u32>,
    pub stdout: TailBuffer,
    pub stderr: TailBuffer,
    /// Vulkan error line found in stderr.
    pub backend_error: Option<String>,
    pub capture_error: Option<u32>,
    pub console_error: Option<u32>,
    /// The user closed the log console, which stopped the backend.
    pub console_closed: bool,
}

/// Runs the backend to completion.
pub fn run(request: &RunRequest<'_>, guard: &dyn ProcessGuard) -> Result<RunOutput, RunError> {
    let mut output = RunOutput::default();
    let console = match request.debug_console.map(DebugConsole::start) {
        Some(Ok(console)) => Some(console),
        Some(Err(error)) => {
            output.console_error = Some(os_error(&error));
            None
        }
        None => None,
    };
    let mirror = console.as_ref().map(DebugConsole::mirror);

    let mut command = Command::new(request.exe);
    command
        .raw_arg(request.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0);
    if !request.work_dir.is_empty() {
        command.current_dir(request.work_dir);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            if let Some(console) = console {
                console.finish();
            }
            return Err(RunError::Launch(os_error(&error)));
        }
    };
    let stdout = child
        .stdout
        .take()
        .map(|stream| Capture::start(stream, false, mirror.clone()));
    let stderr = child.stderr.take().map(|stream| Capture::start(stream, true, mirror));

    let cancelled = !guard.started(child.as_raw_handle());
    if cancelled {
        let _ = child.kill();
    } else if let Some(console) = &console {
        let handles = [HANDLE(child.as_raw_handle()), HANDLE(console.process_handle())];
        // SAFETY: both handles belong to live Child objects owned here.
        let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if wait.0 == WAIT_OBJECT_0.0 + 1 {
            output.console_closed = true;
            let _ = child.kill();
        }
    }
    match child.wait() {
        Ok(status) => output.exit_code = status.code().map(|code| code as u32),
        Err(error) => output.wait_error = Some(os_error(&error)),
    }
    guard.finished();

    for (capture, target) in [(stdout, &mut output.stdout), (stderr, &mut output.stderr)] {
        if let Some(capture) = capture {
            let result = capture.finish();
            *target = result.tail;
            output.backend_error = output.backend_error.take().or(result.backend_error);
            output.capture_error = output.capture_error.or(result.error);
        }
    }
    if let Some(console) = console {
        console.finish();
    }
    if cancelled {
        Err(RunError::Cancelled)
    } else {
        Ok(output)
    }
}

#[derive(Default)]
struct StreamState {
    tail: TailBuffer,
    detector: Option<BackendErrorDetector>,
    error: Option<u32>,
}

struct CaptureResult {
    tail: TailBuffer,
    backend_error: Option<String>,
    error: Option<u32>,
}

/// Reads one output stream on its own thread.
struct Capture {
    state: Arc<Mutex<StreamState>>,
    done: Receiver<()>,
}

impl Capture {
    fn start(mut stream: impl Read + Send + 'static, detect_errors: bool, mirror: Option<Mirror>) -> Self {
        let state = Arc::new(Mutex::new(StreamState {
            detector: detect_errors.then(BackendErrorDetector::default),
            ..StreamState::default()
        }));
        let (done, receiver) = mpsc::channel();
        let shared = Arc::clone(&state);
        let spawned = thread::Builder::new().name("backend-output".into()).spawn(move || {
            let mut buffer = [0u8; 8192];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        let data = &buffer[..count];
                        if let Some(mirror) = &mirror {
                            mirror.send(data);
                        }
                        let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(detector) = &mut state.detector {
                            detector.feed(data);
                        }
                        state.tail.push(data);
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => {
                        if error.kind() != io::ErrorKind::BrokenPipe {
                            shared.lock().unwrap_or_else(|e| e.into_inner()).error = Some(os_error(&error));
                        }
                        break;
                    }
                }
            }
            let _ = done.send(());
        });
        if let Err(error) = spawned {
            state.lock().unwrap_or_else(|e| e.into_inner()).error = Some(os_error(&error));
        }
        Self { state, done: receiver }
    }

    /// Waits briefly for end-of-output and returns what was captured so far.
    fn finish(self) -> CaptureResult {
        // If the reader is still blocked after the grace period, it is left running
        // detached; it only touches its own shared state.
        let _ = self.done.recv_timeout(READER_GRACE);
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        CaptureResult {
            tail: std::mem::take(&mut state.tail),
            backend_error: state.detector.take().and_then(BackendErrorDetector::finish),
            error: state.error,
        }
    }
}
