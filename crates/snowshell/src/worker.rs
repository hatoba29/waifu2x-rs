//! The conversion queue: one background thread runs queued jobs in order.
//!
//! The UI enqueues jobs and receives [`WorkerEvent`]s through a callback (which runs
//! on the worker thread, so it should only post a message). Cancelling empties the
//! queue and kills the running backend; failures of a cancelled batch are dropped.

use std::collections::VecDeque;
use std::os::windows::io::RawHandle;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::{fs, io};

use snowshell_core::converter::{Backend, ConverterKind, JobOption, OutputNaming, build_invocation};
use snowshell_core::encode::{self, EncodeError, Encoding};
use snowshell_core::failure::{ConversionFailure, ErrorNotice, Stage};
use snowshell_core::naming;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::TerminateProcess;

use crate::errorlog::ErrorLog;
use crate::probe::ReportContext;
use crate::process::{self, ProcessGuard, RunError, RunRequest};
use crate::publish::TempOutput;
use crate::win::{local_time, os_error};

/// One queued conversion.
#[derive(Debug, Clone)]
pub struct Job {
    pub kind: ConverterKind,
    /// Backend settings at the time the job was queued.
    pub backend: Backend,
    pub option: JobOption,
    /// Machine description for error.log, shared by the jobs of one drop.
    pub report: Arc<ReportContext>,
}

#[derive(Debug)]
pub enum WorkerEvent {
    /// A job started or finished; read [`Worker::progress`].
    Progress,
    /// Jobs failed in the batch that just ended.
    Failed(Box<ErrorNotice>),
    /// The queue is empty and nothing is running.
    Finished,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub completed: usize,
    pub total: usize,
    /// A job is running or queued.
    pub busy: bool,
}

pub struct WorkerConfig {
    /// Snowshell's own executable, started as the debug log console.
    pub self_exe: PathBuf,
    /// Where error.log is written.
    pub log_path: String,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    stopping: bool,
    cancel_requested: bool,
    converting: bool,
    /// Jobs finished since the queue was last idle.
    completed: usize,
    /// Running backend, terminated on cancel.
    process: Option<RawHandle>,
}

// SAFETY: the raw process handle is only used under the mutex while the owning
// `Child` is alive (between `ProcessGuard::started` and `finished`).
unsafe impl Send for State {}

struct Shared {
    state: Mutex<State>,
    ready: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl ProcessGuard for Shared {
    fn started(&self, process: RawHandle) -> bool {
        let mut state = self.lock();
        if state.cancel_requested || state.stopping {
            return false;
        }
        state.process = Some(process);
        true
    }

    fn finished(&self) {
        self.lock().process = None;
    }
}

type EventSink = Box<dyn Fn(WorkerEvent) + Send + Sync>;

pub struct Worker {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// Starts the worker thread.
    pub fn start(config: WorkerConfig, events: impl Fn(WorkerEvent) + Send + Sync + 'static) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            ready: Condvar::new(),
        });
        let thread_shared = Arc::clone(&shared);
        let events: EventSink = Box::new(events);
        let thread = thread::Builder::new()
            .name("conversion".into())
            .spawn(move || run(&thread_shared, &config, &events))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Adds jobs to the end of the queue.
    pub fn enqueue(&self, jobs: impl IntoIterator<Item = Job>) {
        let mut state = self.shared.lock();
        if state.stopping {
            return;
        }
        if state.queue.is_empty() && !state.converting {
            state.completed = 0;
        }
        state.queue.extend(jobs);
        drop(state);
        self.shared.ready.notify_one();
    }

    /// Empties the queue and stops the running backend.
    pub fn cancel(&self) {
        let mut state = self.shared.lock();
        cancel_locked(&mut state);
    }

    pub fn progress(&self) -> Progress {
        let state = self.shared.lock();
        let running = usize::from(state.converting);
        Progress {
            completed: state.completed,
            total: state.completed + state.queue.len() + running,
            busy: state.converting || !state.queue.is_empty(),
        }
    }
}

impl Drop for Worker {
    /// Cancels everything and waits for the worker thread.
    fn drop(&mut self) {
        {
            let mut state = self.shared.lock();
            state.stopping = true;
            cancel_locked(&mut state);
        }
        self.shared.ready.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn cancel_locked(state: &mut State) {
    state.cancel_requested = true;
    state.queue.clear();
    if let Some(process) = state.process {
        // SAFETY: the handle is valid while registered (see `State`).
        let _ = unsafe { TerminateProcess(HANDLE(process), 1) };
    }
}

fn run(shared: &Shared, config: &WorkerConfig, events: &EventSink) {
    let mut log = ErrorLog::new(config.log_path.clone());
    loop {
        let job = {
            let mut state = shared.lock();
            while !state.stopping && state.queue.is_empty() {
                state = shared.ready.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if state.stopping {
                return;
            }
            let Some(job) = state.queue.pop_front() else { continue };
            state.cancel_requested = false;
            state.converting = true;
            job
        };
        events(WorkerEvent::Progress);

        let result = convert(&job, shared, config);

        let (cancelled, idle) = {
            let mut state = shared.lock();
            state.converting = false;
            state.completed += 1;
            (state.cancel_requested || state.stopping, state.queue.is_empty())
        };
        if cancelled {
            log.reset();
        } else if let Err(failure) = &result {
            log.add(failure, || job.report.report());
        }
        events(WorkerEvent::Progress);
        if idle {
            if let Some(notice) = log.finish() {
                events(WorkerEvent::Failed(Box::new(notice)));
            }
            events(WorkerEvent::Finished);
        }
    }
}

/// Converts one job (C++ `Converter::convert`).
fn convert(job: &Job, shared: &Shared, config: &WorkerConfig) -> Result<(), Box<ConversionFailure>> {
    let backend = &job.backend;
    let mut failure = ConversionFailure::new(Stage::PrepareArguments);
    failure.input = job.option.input.clone();
    failure.scale = job.option.scale_ratio.clone();
    failure.executable = backend.exe_path.clone();
    failure.work_dir = backend.working_dir().to_owned();
    failure.model_directory = backend.model_dir.clone();
    let fail = |mut failure: ConversionFailure, stage: Stage, error: Option<u32>| {
        failure.stage = stage;
        failure.windows_error = error;
        failure.time = local_time();
        Err(Box::new(failure))
    };

    let Ok(invocation) = build_invocation(job.kind, backend, &job.option) else {
        return fail(failure, Stage::PrepareArguments, None);
    };
    failure.output = invocation.output.clone();
    failure.describe(&invocation.args(), job.kind == ConverterKind::Esrgan);
    if job.kind == ConverterKind::Esrgan {
        failure.model_directory = full_path(&failure.model_directory);
    }
    failure.command = format!("\"{}\" {}", backend.exe_path, invocation.args());

    // When Snowshell encodes the output, the converter writes a PNG next to it.
    let converter_output = match job.option.encoding {
        Some(_) => format!(
            "{}.{}",
            naming::without_extension(&invocation.output),
            encode::INTERMEDIATE_EXTENSION
        ),
        None => invocation.output.clone(),
    };
    let temp = match TempOutput::create(&converter_output) {
        Ok(temp) => temp,
        Err((stage, error)) => return fail(failure, stage, error),
    };
    let args = invocation.args_with_output(temp.path());
    failure.command = format!("\"{}\" {args}", backend.exe_path);

    let request = RunRequest {
        exe: &backend.exe_path,
        args: &args,
        work_dir: backend.working_dir(),
        debug_console: job.option.debug.then_some(config.self_exe.as_path()),
    };
    let output = match process::run(&request, shared) {
        Ok(output) => output,
        Err(RunError::Cancelled) => return fail(failure, Stage::Cancelled, None),
        Err(RunError::Launch(error)) => return fail(failure, Stage::LaunchProcess, Some(error)),
    };
    failure.exit_code = output.exit_code;
    failure.stdout = output.stdout;
    failure.stderr = output.stderr;
    failure.backend_error = output.backend_error;
    failure.capture_error = output.capture_error;
    failure.debug_console_error = output.console_error;

    if output.console_closed {
        return fail(failure, Stage::DebugConsoleClosed, None);
    }
    match output.exit_code {
        None => return fail(failure, Stage::WaitProcess, output.wait_error),
        Some(0) => {}
        Some(_) => return fail(failure, Stage::ExitCode, None),
    }
    if failure.backend_error.is_some() {
        return fail(failure, Stage::BackendError, None);
    }
    if let Err((stage, error)) = temp.validate() {
        return fail(failure, stage, error);
    }
    let temp = match job.option.encoding {
        None => temp,
        Some(_) if cancelled(shared) => return fail(failure, Stage::Cancelled, None),
        Some(encoding) => match encode_output(&temp, &invocation.output, encoding) {
            Ok(encoded) => encoded,
            Err(EncodeFailure {
                stage,
                error,
                encode_error,
            }) => {
                failure.encode_error = encode_error;
                return fail(failure, stage, error);
            }
        },
    };
    // An MD5 name is known only now. Equal names mean equal contents, so an
    // existing file of that name is replaced rather than kept beside a copy.
    let (output, preserve_existing) = match job.option.naming {
        OutputNaming::Md5 => match fs::File::open(temp.path()).and_then(naming::md5_base64) {
            Ok(digest) => (naming::with_stem(&invocation.output, &digest), false),
            Err(error) => return fail(failure, Stage::ReadOutput, Some(os_error(&error))),
        },
        _ => (invocation.output.clone(), job.option.preserve_existing_output),
    };
    failure.output.clone_from(&output);
    // Publish under the lock so a cancel cannot slip in between check and move.
    let state = shared.lock();
    if state.cancel_requested || state.stopping {
        drop(state);
        return fail(failure, Stage::Cancelled, None);
    }
    let published = temp.publish(&output, preserve_existing);
    drop(state);
    match published {
        Ok(_) => Ok(()),
        Err((stage, error)) => fail(failure, stage, error),
    }
}

fn cancelled(shared: &Shared) -> bool {
    let state = shared.lock();
    state.cancel_requested || state.stopping
}

struct EncodeFailure {
    stage: Stage,
    error: Option<u32>,
    encode_error: Option<EncodeError>,
}

impl From<(Stage, Option<u32>)> for EncodeFailure {
    fn from((stage, error): (Stage, Option<u32>)) -> Self {
        Self {
            stage,
            error,
            encode_error: None,
        }
    }
}

/// Encodes the converter's PNG into a new temporary file for `output`.
fn encode_output(converted: &TempOutput, output: &str, encoding: Encoding) -> Result<TempOutput, EncodeFailure> {
    let io_failure = |stage, error: io::Error| EncodeFailure::from((stage, Some(os_error(&error))));
    let source = fs::read(converted.path()).map_err(|error| io_failure(Stage::ReadOutput, error))?;
    let encoded = encode::encode(&source, encoding).map_err(|error| EncodeFailure {
        stage: Stage::EncodeOutput,
        error: None,
        encode_error: Some(error),
    })?;
    drop(source);
    let temp = TempOutput::create(output)?;
    fs::write(temp.path(), encoded).map_err(|error| io_failure(Stage::WriteOutput, error))?;
    Ok(temp)
}

/// Absolute, normalized form of a path (as `GetFullPathNameW`), or the input.
fn full_path(path: &str) -> String {
    std::path::absolute(path)
        .ok()
        .and_then(|path| path.to_str().map(str::to_owned))
        .unwrap_or_else(|| path.to_owned())
}
