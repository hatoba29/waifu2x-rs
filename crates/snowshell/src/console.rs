//! "Show conversion log" console.
//!
//! While a job runs with debug output enabled, Snowshell starts itself again with
//! [`CONSOLE_ARG`] in a new console window and mirrors the backend's output to its
//! stdin. The mirror never blocks conversion: data waits in a bounded buffer and is
//! written by a separate thread, so a paused (QuickEdit) or closed console only
//! loses output. Closing the console stops the backend.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use snowshell_core::failure::OUTPUT_LIMIT;
use windows::Win32::System::Console::{
    AllocConsole, GetStdHandle, STD_INPUT_HANDLE, SetConsoleOutputCP, SetConsoleTitleW,
};
use windows::Win32::System::Threading::CREATE_NEW_CONSOLE;
use windows::core::w;

/// Command-line switch that runs Snowshell as the log console.
pub const CONSOLE_ARG: &str = "--snowshell-conversion-console";

/// How long to wait for the console to drain or exit before killing it.
const CONSOLE_GRACE: Duration = Duration::from_secs(1);
const CP_UTF8: u32 = 65001;

#[derive(Default)]
struct MirrorState {
    pending: Vec<u8>,
    stopping: bool,
}

/// Cloneable handle used by output readers to send bytes to the console.
#[derive(Clone)]
pub struct Mirror {
    shared: Arc<(Mutex<MirrorState>, Condvar)>,
}

impl Mirror {
    /// Queues bytes for the console, keeping at most the last 64 KiB pending.
    pub fn send(&self, data: &[u8]) {
        let (state, ready) = &*self.shared;
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        state.pending.extend_from_slice(data);
        if state.pending.len() > OUTPUT_LIMIT {
            let excess = state.pending.len() - OUTPUT_LIMIT;
            state.pending.drain(..excess);
        }
        ready.notify_one();
    }
}

/// A running log console.
pub struct DebugConsole {
    child: Child,
    mirror: Mirror,
    writer_done: Receiver<()>,
}

impl DebugConsole {
    /// Starts `self_exe` as a console showing mirrored output.
    pub fn start(self_exe: &Path) -> io::Result<Self> {
        let mut child = Command::new(self_exe)
            .arg(CONSOLE_ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NEW_CONSOLE.0)
            .spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("console stdin missing"))?;
        let mirror = Mirror { shared: Arc::default() };
        let (done, writer_done) = mpsc::channel();
        let writer_mirror = mirror.clone();
        let spawned = thread::Builder::new().name("console-mirror".into()).spawn(move || {
            write_pending(&writer_mirror, stdin);
            let _ = done.send(());
        });
        if let Err(error) = spawned {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok(Self {
            child,
            mirror,
            writer_done,
        })
    }

    pub fn mirror(&self) -> Mirror {
        self.mirror.clone()
    }

    /// Process handle, signalled when the user closes the console.
    pub fn process_handle(&self) -> RawHandle {
        self.child.as_raw_handle()
    }

    /// Flushes what it can, closes the console's input (which ends it) and waits.
    pub fn finish(mut self) {
        {
            let (state, ready) = &*self.mirror.shared;
            state.lock().unwrap_or_else(|e| e.into_inner()).stopping = true;
            ready.notify_one();
        }
        if self.writer_done.recv_timeout(CONSOLE_GRACE).is_err() {
            // The console is not reading (paused or hung); killing it fails the write.
            let _ = self.child.kill();
            let _ = self.writer_done.recv();
        }
        if !wait_with_timeout(&mut self.child, CONSOLE_GRACE) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Writer thread: forwards pending bytes until stopped and drained, or a write fails.
/// Dropping `stdin` at the end gives the console end-of-file.
fn write_pending(mirror: &Mirror, mut stdin: ChildStdin) {
    let (state, ready) = &*mirror.shared;
    loop {
        let bytes = {
            let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
            while state.pending.is_empty() && !state.stopping {
                state = ready.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if state.pending.is_empty() {
                return;
            }
            std::mem::take(&mut state.pending)
        };
        if stdin.write_all(&bytes).is_err() {
            return;
        }
    }
}

fn wait_with_timeout(child: &mut Child, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if std::time::Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => return false,
        }
    }
}

/// Entry point of the console process: copies stdin to a new console window.
pub fn run_console() -> i32 {
    // Take the pipe handle before AllocConsole, which may replace the standard handles.
    // SAFETY: GetStdHandle returns this process's inherited stdin pipe.
    let Ok(input) = (unsafe { GetStdHandle(STD_INPUT_HANDLE) }) else {
        return 1;
    };
    // SAFETY: the handle is owned by this process and used only through this File.
    let mut input = unsafe { File::from_raw_handle(input.0) };
    // SAFETY: plain console setup calls; failures leave a usable (or no) console.
    unsafe {
        let _ = AllocConsole();
        let _ = SetConsoleOutputCP(CP_UTF8);
        let _ = SetConsoleTitleW(w!("Snowshell - Conversion Log"));
    }
    let Ok(mut console) = OpenOptions::new().write(true).open("CONOUT$") else {
        return 1;
    };
    let mut buffer = [0u8; 8192];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => return 0,
            Ok(count) => {
                if console.write_all(&buffer[..count]).is_err() {
                    return 1;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            // A broken pipe means Snowshell closed the log: normal end.
            Err(_) => return 0,
        }
    }
}
