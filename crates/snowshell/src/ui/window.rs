//! Main window: application state, window procedure and message loop (C++ `WndProc`
//! and `Execute` in the former Main.cpp).
//!
//! The state lives in a thread-local `RefCell` on the UI thread. Message boxes and
//! dialogs run nested message loops that re-enter the window procedure, so the state
//! is never borrowed across one: handlers copy out what they need, show the dialog,
//! then borrow again to apply the answer.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::sync::{Arc, Mutex, PoisonError};

use snowshell::ini_store::IniFile;
use snowshell::input::{self, InputError, TooLongPath};
use snowshell::probe::{self, ReportContext, SystemProbe};
use snowshell::win::{error_text, os_error};
use snowshell::worker::{Job, Worker, WorkerConfig, WorkerEvent};
use snowshell_core::converter::{ConverterKind, JobOption};
use snowshell_core::failure::ErrorNotice;
use snowshell_core::locale::{Language, Strings};
use snowshell_core::settings::{
    CUGAN_SCALE_RATIOS, Confirm, Export, Gpu, Noise, OUTPUT_EXTENSIONS, Scale, Settings, Tta, VULKAN_SCALE_RATIOS,
};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, GetSysColorBrush, InvalidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE, CBS_DROPDOWNLIST, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT,
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, DrawMenuBar, GetDlgItem, GetMessageW, HMENU,
    IDC_ARROW, IDCANCEL, LoadCursorW, LoadIconW, LoadMenuW, MB_ICONERROR, MB_ICONEXCLAMATION, MB_ICONWARNING, MB_OK,
    MB_SYSTEMMODAL, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOWDEFAULT, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SendMessageW, SetWindowPos, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
    WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_INITDIALOG, WM_INITMENU, WM_KEYDOWN, WM_PAINT,
    WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_OVERLAPPED, WS_SYSMENU, WS_VISIBLE,
};
use windows::core::{HRESULT, HSTRING, w};

use super::dialogs::{self, ScaleChoice};
use super::ids::*;
use super::menu;
use super::paint::{self, Fonts, Scene, scale};

/// Fixed-size window with a title bar and system menu.
const MAIN_STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_BORDER.0);

/// Worker notifications, posted from the conversion thread.
const WM_APP_PROGRESS: u32 = WM_APP + 1;
const WM_APP_FINISHED: u32 = WM_APP + 2;
const WM_APP_FAILED: u32 = WM_APP + 3;

/// `ERROR_NO_UNICODE_TRANSLATION`, for dropped paths that are not valid UTF-16.
const ERROR_NO_UNICODE_TRANSLATION: u32 = 1113;
/// Paths listed in one "path too long" message.
const MAX_LISTED_PATHS: usize = 10;

struct App {
    hwnd: HWND,
    instance: HINSTANCE,
    ini: IniFile,
    settings: Settings,
    strings: Strings,
    /// Owned by the window, destroyed with it.
    menu: HMENU,
    /// DPI of the monitor the window is on; layout and fonts are scaled to it.
    dpi: u32,
    fonts: Fonts,
    worker: Worker,
    /// Error notices from the worker, shown on `WM_APP_FAILED`.
    failures: Arc<Mutex<VecDeque<ErrorNotice>>>,
    /// Modeless progress dialog of the running batch. It gets no `IsDialogMessageW`
    /// (as in the C++ version): it takes the foreground when it opens, and keys
    /// typed for another program must not abort the conversion.
    progress: Option<HWND>,
}

thread_local! {
    static STATE: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app state; `None` before startup, after shutdown, or when the
/// state is already borrowed further up the stack (a re-entrant message).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    STATE.with(|state| state.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Starts Snowshell and runs the message loop; returns the process exit code.
pub fn run() -> i32 {
    let init = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_STANDARD_CLASSES | ICC_PROGRESS_CLASS,
    };
    // SAFETY: registers the common control classes used by the dialogs.
    let _ = unsafe { InitCommonControlsEx(&init) };

    let Some(exe_dir) = exe_dir() else {
        fatal("Cannot locate the Snowshell executable.");
        return 1;
    };
    let ini = IniFile::new(format!("{exe_dir}\\config.ini"));
    let settings = Settings::load(&ini, &exe_dir, probe::os_language().as_deref(), &SystemProbe);
    let strings = settings.language().strings();
    if settings.converter().is_none() {
        dialogs::message_box(
            None,
            &strings.no_converter_message,
            &strings.no_converter_title,
            MB_OK | MB_ICONEXCLAMATION | MB_SYSTEMMODAL,
        );
        return 1;
    }

    let hwnd = match create_window(&settings, &strings, ini, &exe_dir) {
        Ok(hwnd) => hwnd,
        Err(error) => {
            fatal(&format!("Failed to create the main window.\n{error}"));
            return 1;
        }
    };
    // SAFETY: shows the window created above.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWDEFAULT) };

    // Files passed on the command line (e.g. dropped on the executable).
    let paths: Vec<OsString> = std::env::args_os().skip(1).collect();
    if !paths.is_empty() {
        execute(hwnd, paths);
    }
    message_loop()
}

fn exe_dir() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.to_str()?.to_owned())
}

fn fatal(text: &str) {
    dialogs::message_box(None, text, "Snowshell", MB_OK | MB_ICONERROR);
}

fn create_window(settings: &Settings, strings: &Strings, ini: IniFile, exe_dir: &str) -> windows::core::Result<HWND> {
    // SAFETY: straightforward Win32 calls; every pointer passed refers to live data.
    let (hwnd, instance, menu) = unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class_name = w!("Snowshell");
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), int_resource(IDI_ICON1))?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        // The window owns the menu and destroys it with itself.
        let menu = LoadMenuW(Some(instance), int_resource(IDR_MENU1))?;
        let title = HSTRING::from(format!(
            "Snowshell v{} - Waifu2x Image Upscaler",
            env!("CARGO_PKG_VERSION")
        ));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            &title,
            MAIN_STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            Some(menu),
            Some(instance),
            None,
        )?;
        (hwnd, instance, menu)
    };
    // Sized only now: the DPI is known once the window is on a monitor.
    // SAFETY: queries our own window.
    resize_window(hwnd, unsafe { GetDpiForWindow(hwnd) }, None);

    let result = App::new(hwnd, instance, menu, settings, strings, ini, exe_dir);
    match result {
        Ok(app) => {
            STATE.set(Some(app));
            Ok(hwnd)
        }
        Err(error) => {
            // SAFETY: the window was created above and has no state yet.
            let _ = unsafe { DestroyWindow(hwnd) };
            Err(error)
        }
    }
}

impl App {
    fn new(
        hwnd: HWND,
        instance: HINSTANCE,
        menu: HMENU,
        settings: &Settings,
        strings: &Strings,
        ini: IniFile,
        exe_dir: &str,
    ) -> windows::core::Result<Self> {
        // SAFETY: queries our own window.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let fonts = Fonts::new(dpi);
        create_format_box(hwnd, instance, dpi, &fonts, settings.output_ext())?;

        let failures = Arc::new(Mutex::new(VecDeque::new()));
        let worker = {
            let failures = Arc::clone(&failures);
            // HWND is a pointer and not `Send`; the worker only posts to it.
            let target = hwnd.0 as isize;
            let config = WorkerConfig {
                self_exe: std::env::current_exe().map_err(|_| windows::core::Error::from_thread())?,
                log_path: format!("{exe_dir}\\error.log"),
            };
            Worker::start(config, move |event| {
                let message = match event {
                    WorkerEvent::Progress => WM_APP_PROGRESS,
                    WorkerEvent::Finished => WM_APP_FINISHED,
                    WorkerEvent::Failed(notice) => {
                        failures
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push_back(*notice);
                        WM_APP_FAILED
                    }
                };
                // SAFETY: posting to a window that may already be gone only fails.
                let _ = unsafe { PostMessageW(Some(HWND(target as *mut c_void)), message, WPARAM(0), LPARAM(0)) };
            })
            .map_err(|error| windows::core::Error::from(HRESULT((0x8007_0000 | os_error(&error)) as i32)))?
        };

        let app = Self {
            hwnd,
            instance,
            ini,
            settings: settings.clone(),
            strings: strings.clone(),
            menu,
            dpi,
            fonts,
            worker,
            failures,
            progress: None,
        };
        menu::localize(menu, &app.strings);
        app.refresh_menu_state();
        // SAFETY: enables WM_DROPFILES for this window.
        unsafe { DragAcceptFiles(hwnd, true) };
        Ok(app)
    }

    fn refresh_menu_state(&self) {
        menu::apply(self.menu, &self.settings.menu_state(), |kind| {
            self.settings.is_available(kind)
        });
        // SAFETY: redraws the menu bar of our window (top-level items may be greyed).
        let _ = unsafe { DrawMenuBar(self.hwnd) };
    }

    /// Re-checks converter executables and updates the menu.
    fn refresh_menu(&mut self) {
        self.settings.refresh_availability(&SystemProbe);
        self.refresh_menu_state();
    }

    /// After a settings change: update the menu and redraw the window.
    fn changed(&mut self) {
        self.refresh_menu();
        // SAFETY: invalidates our own window.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, true) };
    }

    fn set_language(&mut self, language: Language) {
        self.settings.set_language(language);
        self.strings = language.strings();
        menu::localize(self.menu, &self.strings);
    }

    /// The window moved to a monitor with another DPI: rescale fonts and the
    /// format box, then resize the window (keeping Windows' suggested position).
    fn set_dpi(&mut self, dpi: u32, suggested: &RECT) {
        self.dpi = dpi;
        let fonts = Fonts::new(dpi);
        // SAFETY: the format box is a child of our window; the new font is set
        // before the old one is deleted.
        unsafe {
            if let Ok(combo) = GetDlgItem(Some(self.hwnd), i32::from(ID_EXT_COMBO)) {
                place_format_box(combo, dpi);
                SendMessageW(
                    combo,
                    WM_SETFONT,
                    Some(WPARAM(fonts.small.0.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
        }
        self.fonts = fonts;
        resize_window(self.hwnd, dpi, Some(suggested));
        // SAFETY: invalidates our own window.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, true) };
    }

    fn scene(&self) -> Scene {
        Scene {
            dpi: self.dpi,
            large_font: self.fonts.large.0,
            small_font: self.fonts.small.0,
            hint: self.strings.text_drop_hint.clone(),
            rows: self.settings.display_rows(&self.strings),
            text_tab: self.strings.text_tab,
            converter: self.settings.converter(),
        }
    }

    fn report_context(&self) -> ReportContext {
        let available = |kind| self.settings.is_available(kind);
        let exe = |kind| self.settings.backend(kind).exe_path.clone();
        ReportContext {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            converters: ConverterKind::ALL
                .iter()
                .map(|&kind| (exe(kind), available(kind)))
                .collect(),
            converter_cpp: available(ConverterKind::Cpp).then(|| exe(ConverterKind::Cpp)),
        }
    }

    /// Turns paths into job options (C++ `Execute`, before queueing).
    fn collect(&self, paths: Vec<OsString>) -> Batch {
        let cuda = probe::cuda_available();
        let mut batch = Batch {
            confirm: self.settings.confirm() == Confirm::Show,
            strings: self.strings.clone(),
            ..Batch::default()
        };
        for path in paths {
            let path = match path.into_string() {
                Ok(path) => path,
                Err(path) => {
                    let path = path.to_string_lossy().into_owned();
                    batch.errors.push(InputError {
                        path,
                        error: ERROR_NO_UNICODE_TRANSLATION,
                    });
                    continue;
                }
            };
            match input::collect(&path, &self.settings, cuda) {
                Ok(collected) => {
                    batch.jobs.extend(collected.jobs);
                    batch.too_long.extend(collected.too_long);
                }
                Err(error) => batch.errors.push(error),
            }
        }
        batch
    }

    fn enqueue(&mut self, options: Vec<JobOption>) {
        let Some(kind) = self.settings.converter() else { return };
        let backend = self.settings.backend(kind).clone();
        let report = Arc::new(self.report_context());
        self.worker.enqueue(options.into_iter().map(|option| Job {
            kind,
            backend: backend.clone(),
            option,
            report: Arc::clone(&report),
        }));
        if self.progress.is_none() {
            self.progress = dialogs::create_progress(self.instance, self.hwnd, progress_proc);
        }
        self.show_progress();
    }

    fn show_progress(&self) {
        if let Some(dialog) = self.progress {
            let progress = self.worker.progress();
            dialogs::update_progress(dialog, progress.completed, progress.total);
        }
    }

    fn close_progress(&mut self) {
        if let Some(dialog) = self.progress.take() {
            // SAFETY: the dialog belongs to this thread.
            let _ = unsafe { DestroyWindow(dialog) };
        }
    }

    /// Closes the progress dialog once nothing is queued any more.
    fn batch_finished(&mut self) {
        if !self.worker.progress().busy {
            self.close_progress();
        }
    }

    fn shutdown(mut self) {
        // SAFETY: the window is being destroyed.
        unsafe { DragAcceptFiles(self.hwnd, false) };
        self.close_progress();
        // Saving can fail (e.g. a read-only folder); the C++ version ignored it too.
        let _ = self.ini.write_all(&self.settings.to_config());
        // Dropping the worker cancels the queue and waits for its thread.
    }
}

/// Sizes the window so its client area is the layout size at `dpi`. `position`
/// supplies the top-left corner; otherwise the window keeps its place.
fn resize_window(hwnd: HWND, dpi: u32, position: Option<&RECT>) {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: scale(paint::CLIENT_WIDTH, dpi),
        bottom: scale(paint::CLIENT_HEIGHT, dpi),
    };
    // SAFETY: plain calls on our own window with a valid RECT.
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rect, MAIN_STYLE, true, WINDOW_EX_STYLE::default(), dpi);
        let (x, y, flags) = match position {
            Some(position) => (position.left, position.top, SWP_NOZORDER | SWP_NOACTIVATE),
            None => (0, 0, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE),
        };
        let _ = SetWindowPos(hwnd, None, x, y, rect.right - rect.left, rect.bottom - rect.top, flags);
    }
}

/// Moves the format box to its layout position at `dpi`.
fn place_format_box(combo: HWND, dpi: u32) {
    let (left, top, width, height) = paint::FORMAT_BOX;
    // SAFETY: repositions a child control of our window.
    let _ = unsafe {
        SetWindowPos(
            combo,
            None,
            scale(left, dpi),
            scale(top, dpi),
            scale(width, dpi),
            scale(height, dpi),
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

/// The output format combo box (C++ `hCombo`).
fn create_format_box(
    hwnd: HWND,
    instance: HINSTANCE,
    dpi: u32,
    fonts: &Fonts,
    current: &str,
) -> windows::core::Result<()> {
    // SAFETY: creates a child control of our window and sends it plain messages.
    unsafe {
        let combo = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("COMBOBOX"),
            None,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            0,
            0,
            0,
            0,
            Some(hwnd),
            Some(HMENU(usize::from(ID_EXT_COMBO) as *mut c_void)),
            Some(instance),
            None,
        )?;
        for (index, ext) in OUTPUT_EXTENSIONS.iter().enumerate() {
            let text = HSTRING::from(*ext);
            SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(text.as_ptr() as isize)));
            if *ext == current {
                SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
            }
        }
        SendMessageW(combo, WM_SETFONT, Some(WPARAM(fonts.small.0.0 as usize)), None);
        place_format_box(combo, dpi);
    }
    Ok(())
}

fn message_loop() -> i32 {
    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread that owns the windows.
    unsafe {
        // GetMessageW returns -1 on error, which must also end the loop.
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    msg.wParam.0 as i32
}

extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_INITMENU => {
            with_app(App::refresh_menu);
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == usize::from(VK_ESCAPE.0) => {
            request_abort(hwnd, None);
            LRESULT(0)
        }
        WM_DROPFILES => {
            let paths = dropped_paths(HDROP(wparam.0 as *mut c_void));
            // No further drops while this one shows its message boxes.
            // SAFETY: toggles drag and drop for our window.
            unsafe { DragAcceptFiles(hwnd, false) };
            execute(hwnd, paths);
            // SAFETY: as above.
            unsafe { DragAcceptFiles(hwnd, true) };
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u16;
            let notification = ((wparam.0 >> 16) & 0xFFFF) as u32;
            on_command(hwnd, id, notification, HWND(lparam.0 as *mut c_void));
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = u32::from((wparam.0 & 0xFFFF) as u16);
            // SAFETY: for WM_DPICHANGED, lParam points to the suggested window RECT.
            let suggested = unsafe { *(lparam.0 as *const RECT) };
            with_app(|app| app.set_dpi(dpi, &suggested));
            LRESULT(0)
        }
        WM_PAINT => {
            let scene = with_app(|app| app.scene());
            paint::paint(hwnd, scene.as_ref());
            LRESULT(0)
        }
        WM_APP_PROGRESS => {
            with_app(|app| app.show_progress());
            LRESULT(0)
        }
        WM_APP_FINISHED => {
            with_app(App::batch_finished);
            LRESULT(0)
        }
        WM_APP_FAILED => {
            show_failures(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let app = STATE.with(|state| state.try_borrow_mut().ok().and_then(|mut state| state.take()));
            if let Some(app) = app {
                app.shutdown();
            }
            // SAFETY: posts WM_QUIT to this thread's queue.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling with the arguments we received.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn dropped_paths(drop: HDROP) -> Vec<OsString> {
    // SAFETY: `drop` comes from WM_DROPFILES and is released once read.
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut paths = Vec::with_capacity(count as usize);
        for index in 0..count {
            let length = DragQueryFileW(drop, index, None) as usize;
            let mut buffer = vec![0u16; length + 1];
            let copied = DragQueryFileW(drop, index, Some(&mut buffer)) as usize;
            paths.push(OsString::from_wide(&buffer[..copied]));
        }
        DragFinish(drop);
        paths
    }
}

fn on_command(hwnd: HWND, id: u16, notification: u32, control: HWND) {
    let offset = |first: u16| i32::from(id - first);
    match id {
        ID_MENU_FILE_IMGSEL => {
            if let Some(path) = dialogs::open_image(hwnd) {
                execute(hwnd, vec![path]);
            }
        }
        ID_MENU_FILE_CREDIT => show_credit(hwnd),
        ID_MENU_FILE_QUIT => {
            // SAFETY: asks our own window to close.
            unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
        }
        ID_MENU_NOISE_NONE..=ID_MENU_NOISE_VERY_HIGH => {
            if let Some(noise) = Noise::from_index(offset(ID_MENU_NOISE_NONE)) {
                change(|app| app.settings.set_noise(noise));
            }
        }
        ID_MENU_SCALE_CUSTOM => choose_custom_scale(hwnd),
        ID_MENU_SCALE_x1_0..=ID_MENU_SCALE_x4_0 => {
            if let Some(scale) = Scale::from_index(offset(ID_MENU_SCALE_x1_0)) {
                change(|app| app.settings.set_scale(scale));
            }
        }
        ID_MENU_GPU_CPU | ID_MENU_GPU_GPU => {
            if let Some(gpu) = Gpu::from_index(offset(ID_MENU_GPU_CPU)) {
                change(|app| app.settings.set_gpu(gpu));
            }
        }
        ID_MENU_TTA_DISABLED | ID_MENU_TTA_ENABLED => {
            if let Some(tta) = Tta::from_index(offset(ID_MENU_TTA_DISABLED)) {
                change(|app| app.settings.set_tta(tta));
            }
        }
        ID_MENU_EXPORT_SAME | ID_MENU_EXPORT_NEW => {
            if let Some(export) = Export::from_index(offset(ID_MENU_EXPORT_SAME)) {
                change(|app| app.settings.set_export(export));
            }
        }
        ID_MENU_CONFIRM_SHOW | ID_MENU_CONFIRM_HIDE => {
            if let Some(confirm) = Confirm::from_index(offset(ID_MENU_CONFIRM_SHOW)) {
                change(|app| app.settings.set_confirm(confirm));
            }
        }
        ID_MENU_CONFIRM_DEBUG => change(|app| app.settings.set_debug(!app.settings.debug())),
        ID_MENU_LANG_KO..=ID_MENU_LANG_CN => {
            if let Some(language) = Language::from_index(usize::from(id - ID_MENU_LANG_KO)) {
                change(|app| app.set_language(language));
            }
        }
        ID_MENU_CONVERTER_CPP..=ID_MENU_CONVERTER_ESRGAN => {
            if let Some(kind) = ConverterKind::from_index(offset(ID_MENU_CONVERTER_CPP)) {
                change(|app| {
                    app.settings.select_converter(kind, &SystemProbe);
                });
            }
        }
        ID_EXT_COMBO if notification == CBN_SELCHANGE => {
            // SAFETY: `control` is the combo box that sent the notification.
            let selection = unsafe { SendMessageW(control, CB_GETCURSEL, None, None) }.0;
            if let Some(ext) = usize::try_from(selection).ok().and_then(|i| OUTPUT_EXTENSIONS.get(i)) {
                with_app(|app| app.settings.set_output_ext(ext));
            }
        }
        _ => {}
    }
}

fn change(f: impl FnOnce(&mut App)) {
    with_app(|app| {
        f(app);
        app.changed();
    });
}

fn show_credit(hwnd: HWND) {
    let korean = with_app(|app| app.settings.language().index() == 0).unwrap_or(false);
    let (text, title) = if korean {
        (
            concat!(
                "원제작자: 유키\n\nEmail: (yukihoaa@gmail.com)\nGitHub: https://github.com/YukihoAA\n",
                "\n",
                "제작자: hatoba29\n\nEmail: (hatoba29@naver.com)\nGitHub: https://github.com/hatoba29\n",
            ),
            "정보",
        )
    } else {
        (
            concat!(
                "Original Creator: Yuki\n\nEmail: (yukihoaa@gmail.com)\nGitHub: https://github.com/YukihoAA\n",
                "\n",
                "Creator: hatoba29\n\nEmail: (hatoba29@naver.com)\nGitHub: https://github.com/hatoba29\n",
            ),
            "Credit",
        )
    };
    dialogs::inform(hwnd, text, title);
}

fn choose_custom_scale(hwnd: HWND) {
    let Some((instance, ask, strings, current, choice)) = with_app(|app| {
        let choice = match app.settings.converter() {
            Some(ConverterKind::Vulkan) => ScaleChoice::List(&VULKAN_SCALE_RATIOS),
            Some(ConverterKind::Cugan) => ScaleChoice::List(&CUGAN_SCALE_RATIOS),
            _ => ScaleChoice::Text,
        };
        let ask = app.settings.confirm() == Confirm::Show;
        (
            app.instance,
            ask,
            app.strings.clone(),
            app.settings.custom_scale_ratio().to_owned(),
            choice,
        )
    }) else {
        return;
    };
    if ask
        && !dialogs::confirm(
            hwnd,
            &strings.confirm_custom_scale_message,
            &strings.confirm_custom_scale_title,
        )
    {
        return;
    }
    let Some(ratio) = dialogs::custom_scale(instance, hwnd, &strings.text_scale, &current, &choice) else {
        return;
    };
    change(|app| {
        app.settings.set_custom_scale(&ratio);
    });
}

/// Inputs gathered for one drop, file selection or command line.
#[derive(Default)]
struct Batch {
    jobs: Vec<JobOption>,
    too_long: Vec<TooLongPath>,
    errors: Vec<InputError>,
    confirm: bool,
    strings: Strings,
}

/// Queues conversions for `paths` (C++ `Execute`). Unlike the C++ version, a drop of
/// several items asks for confirmation once, and skipped long paths are listed in
/// one message.
fn execute(hwnd: HWND, paths: Vec<OsString>) {
    let Some(batch) = with_app(|app| app.collect(paths)) else {
        return;
    };
    let strings = &batch.strings;
    for error in &batch.errors {
        let text = format!(
            "Failed to read input:\n{}\n\nWindows error {}: {}",
            error.path,
            error.error,
            error_text(error.error)
        );
        dialogs::message_box(Some(hwnd), &text, "Error", MB_ICONERROR | MB_SYSTEMMODAL | MB_OK);
    }
    if !batch.too_long.is_empty() {
        dialogs::message_box(
            Some(hwnd),
            &too_long_message(&batch.too_long, strings),
            &strings.too_long_path_title,
            MB_ICONERROR | MB_SYSTEMMODAL | MB_OK,
        );
    }
    if batch.jobs.is_empty() {
        return;
    }
    if batch.confirm && !dialogs::confirm(hwnd, &strings.confirm_message, &strings.confirm_title) {
        return;
    }
    with_app(|app| app.enqueue(batch.jobs));
}

fn too_long_message(paths: &[TooLongPath], strings: &Strings) -> String {
    let count = &strings.too_long_path_count;
    let mut entries: Vec<String> = paths
        .iter()
        .take(MAX_LISTED_PATHS)
        .map(|p| {
            format!(
                "{} ({}{count}/{}{count})\n{}",
                strings.too_long_path_message, p.length, p.limit, p.path
            )
        })
        .collect();
    if paths.len() > MAX_LISTED_PATHS {
        entries.push(format!("... (+{})", paths.len() - MAX_LISTED_PATHS));
    }
    entries.join("\n\n")
}

/// Asks before cancelling the queue (Esc on the main window, or Abort/close on the
/// progress dialog `from_dialog`).
fn request_abort(hwnd: HWND, from_dialog: Option<HWND>) {
    let Some((busy, title, message)) = with_app(|app| {
        let strings = &app.strings;
        (
            app.worker.progress().busy,
            strings.abort_convert_title.clone(),
            strings.abort_convert_message.clone(),
        )
    }) else {
        return;
    };
    if !busy && from_dialog.is_none() {
        return;
    }
    if !dialogs::confirm(hwnd, &message, &title) {
        return;
    }
    with_app(|app| {
        // The dialog's batch may have ended while the question was open.
        if from_dialog.is_some() && app.progress != from_dialog {
            return;
        }
        app.worker.cancel();
        app.close_progress();
    });
}

/// Progress dialog procedure (C++ `Converter::ProgressDlgProc`).
unsafe extern "system" fn progress_proc(hdlg: HWND, msg: u32, wparam: WPARAM, _lparam: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => 1,
        WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == IDCANCEL.0 => {
            abort_from_dialog(hdlg);
            1
        }
        WM_CLOSE => {
            abort_from_dialog(hdlg);
            1
        }
        _ => 0,
    }
}

fn abort_from_dialog(dialog: HWND) {
    if let Some(main) = with_app(|app| app.hwnd) {
        request_abort(main, Some(dialog));
    }
}

fn show_failures(hwnd: HWND) {
    loop {
        let next = with_app(|app| {
            let notice = app
                .failures
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()?;
            let text = notice.message(&app.strings, &error_text);
            Some((text, app.strings.convert_error_title.clone()))
        });
        let Some(Some((text, title))) = next else { break };
        dialogs::message_box(Some(hwnd), &text, &title, MB_ICONWARNING | MB_OK);
    }
}
