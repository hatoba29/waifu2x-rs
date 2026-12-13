//! Main window: application state, window procedure and message loop (C++ `WndProc`
//! and `Execute` in the former Main.cpp).
//!
//! The window draws its own title bar (it has no system frame), a drop area that
//! also shows the conversion progress, and a settings bar that opens the settings
//! panel below it.
//!
//! The state lives in a thread-local `RefCell` on the UI thread. Message boxes,
//! menus and the file dialog run nested message loops that re-enter the window
//! procedure, so the state is never borrowed across one: handlers copy out what
//! they need, show the dialog, then borrow again to apply the answer. Messages that
//! arrive while the state is borrowed (sent by a control the handler changes) find
//! no state and are skipped or answered with defaults.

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
use snowshell_core::locale::Strings;
use snowshell_core::panel::{self, Choices, Field, Row, Tab};
use snowshell_core::settings::{Confirm, Export, MAX_AFFIX_LENGTH, Scale, Settings};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateSolidBrush, GetDC, HDC, InvalidateRect, ReleaseDC, ScreenToClient, SetBkColor, SetTextColor,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CBN_CLOSEUP, CBN_DROPDOWN, CBN_SELCHANGE, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, EN_CHANGE,
    EN_KILLFOCUS, EN_SETFOCUS, GetDlgCtrlID, GetMessageW, GetParent, GetWindowTextLengthW, GetWindowTextW, HCURSOR,
    HICON, HTCAPTION, HTCLIENT, IDC_ARROW, IDC_HAND, IMAGE_ICON, IsWindowVisible, LR_DEFAULTCOLOR, LoadCursorW,
    LoadIconW, LoadImageW, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_MINIMIZE, SW_SHOWDEFAULT, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetCursor,
    SetWindowPos, SetWindowTextW, ShowWindow, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenuEx,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM, WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MEASUREITEM, WM_MOUSEMOVE, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_SETCURSOR,
    WNDCLASSW, WS_CAPTION, WS_CLIPCHILDREN, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};
use windows::core::{HRESULT, HSTRING, w};

use super::controls;
use super::dialogs;
use super::dragdrop;
use super::ids::*;
use super::layout::{EDIT_PADDING, Hit, ICON_SIZE, Layout};
use super::message::{self, Icon, Labels};
use super::paint::{self, Busy, EditFrame, FontSet, PanelRow, Radios, Scene};
use super::screen;
use super::theme::{self, Fonts, scale};

/// A captioned window (for the taskbar, Alt+Tab, snapping and the minimize
/// animation) whose frame is removed in WM_NCCALCSIZE; the title bar is drawn
/// in the client area.
const MAIN_STYLE: WINDOW_STYLE =
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0);

const APP_NAME: &str = "waifu2x-rs";

/// Worker notifications, posted from the conversion thread.
const WM_APP_PROGRESS: u32 = WM_APP + 1;
const WM_APP_FINISHED: u32 = WM_APP + 2;
const WM_APP_FAILED: u32 = WM_APP + 3;
/// A drop-down list item was chosen: wParam = index in [`FIELDS`], lParam = value.
/// Posted so the list has finished with its notification before it is refilled.
const WM_APP_CHOICE: u32 = WM_APP + 4;
/// Files are dragged over the window (wParam 1) or no longer (wParam 0).
const WM_APP_DRAG: u32 = WM_APP + 5;
/// Files were dropped; see [`dragdrop::take_dropped`].
const WM_APP_DROP: u32 = WM_APP + 6;

/// Control IDs: drop-down lists are `ID_FIRST_FIELD` + index in [`FIELDS`].
const ID_FIRST_FIELD: u16 = 1000;
const ID_RATIO_EDIT: u16 = 1100;
const ID_FOLDER_EDIT: u16 = 1101;
const ID_AFFIX_EDIT: u16 = 1102;
/// Title bar icon menu commands.
const MENU_ABOUT: usize = 1;
const MENU_QUIT: usize = 2;

const FIELDS: [Field; 13] = [
    Field::Converter,
    Field::Noise,
    Field::Scale,
    Field::CustomRatio,
    Field::Device,
    Field::Tta,
    Field::Format,
    Field::Quality,
    Field::Export,
    Field::NameMode,
    Field::Confirm,
    Field::Language,
    Field::Debug,
];

/// Drop-down list item height.
const ITEM_HEIGHT: i32 = 28;
/// Longest custom ratio text.
const RATIO_LIMIT: usize = 16;
/// Longest folder name (a path component).
const FOLDER_LIMIT: usize = 255;
/// Space between two radio buttons.
const RADIO_GAP: i32 = 20;

/// `ERROR_NO_UNICODE_TRANSLATION`, for dropped paths that are not valid UTF-16.
const ERROR_NO_UNICODE_TRANSLATION: u32 = 1113;
/// Paths listed in one "path too long" message.
const MAX_LISTED_PATHS: usize = 10;

/// An icon destroyed on drop.
struct OwnedIcon(HICON);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: the icon was loaded by us and is not shared.
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

struct Combo {
    field: Field,
    hwnd: HWND,
    /// What the list holds now.
    shown: Option<Choices>,
}

/// A text box and whether its text is currently rejected.
struct Edit {
    hwnd: HWND,
    invalid: bool,
}

struct App {
    hwnd: HWND,
    instance: HINSTANCE,
    ini: IniFile,
    settings: Settings,
    strings: Strings,
    /// DPI of the monitor the window is on; layout and fonts are scaled to it.
    dpi: u32,
    fonts: Fonts,
    icon: Option<OwnedIcon>,
    worker: Worker,
    /// Error notices from the worker, shown on `WM_APP_FAILED`.
    failures: Arc<Mutex<VecDeque<ErrorNotice>>>,
    expanded: bool,
    tab: Tab,
    /// Rows of the visible tab.
    rows: Vec<Row>,
    layout: Layout,
    /// Item under the mouse.
    hot: Hit,
    /// Item the left button went down on.
    pressed: Hit,
    tracking_mouse: bool,
    active: bool,
    /// Files are being dragged over the window.
    dragging: bool,
    combos: Vec<Combo>,
    ratio: Edit,
    folder: Edit,
    affix: Edit,
    /// Text box line height for the current font.
    line_height: i32,
}

thread_local! {
    static STATE: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app state; `None` before startup, after shutdown, or when the
/// state is already borrowed further up the stack (a re-entrant message).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    STATE.with(|state| state.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Starts the app and runs the message loop; returns the process exit code.
pub fn run() -> i32 {
    let Some(exe_dir) = exe_dir() else {
        fatal("Cannot locate the executable.");
        return 1;
    };
    let ini = IniFile::new(format!("{exe_dir}\\config.ini"));
    let settings = Settings::load(&ini, &exe_dir, probe::os_language().as_deref(), &SystemProbe);
    let strings = settings.language().strings();
    if settings.converter().is_none() {
        message::alert(
            None,
            Icon::Warning,
            &strings.no_converter_message,
            &strings.no_converter_title,
            &Labels::new(&strings, settings.language()),
        );
        return 1;
    }
    theme::enable_dark_menus();
    // OLE drag and drop (and the shell's drag image) need OLE on the UI thread.
    // SAFETY: initializes OLE once for this thread, released below.
    let ole = unsafe { OleInitialize(None) }.is_ok();

    let code = run_window(&settings, &strings, ini, &exe_dir, ole);
    if ole {
        // SAFETY: balances OleInitialize; every window is gone.
        unsafe { OleUninitialize() };
    }
    code
}

fn run_window(settings: &Settings, strings: &Strings, ini: IniFile, exe_dir: &str, ole: bool) -> i32 {
    let hwnd = match create_window(settings, strings, ini, exe_dir) {
        Ok(hwnd) => hwnd,
        Err(error) => {
            fatal(&format!("Failed to create the main window.\n{error}"));
            return 1;
        }
    };
    let messages = dragdrop::Messages {
        hover: WM_APP_DRAG,
        dropped: WM_APP_DROP,
    };
    if !ole || dragdrop::register(hwnd, messages).is_err() {
        // Without OLE, files can still be dropped, only without the highlight.
        // SAFETY: enables WM_DROPFILES for our window.
        unsafe { DragAcceptFiles(hwnd, true) };
    }
    // SAFETY: shows the window created above.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWDEFAULT) };

    // Files passed on the command line (e.g. dropped on the executable).
    let paths: Vec<OsString> = std::env::args_os().skip(1).collect();
    if !paths.is_empty() {
        execute(hwnd, paths);
    }
    message_loop(hwnd)
}

fn exe_dir() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.to_str()?.to_owned())
}

fn fatal(text: &str) {
    message::alert(None, Icon::Error, text, APP_NAME, &Labels::english());
}

fn create_window(settings: &Settings, strings: &Strings, ini: IniFile, exe_dir: &str) -> windows::core::Result<HWND> {
    // SAFETY: straightforward Win32 calls; every pointer passed refers to live data.
    let (hwnd, instance) = unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class_name = w!("waifu2x-rs");
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), int_resource(IDI_ICON1))?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // Shown before the first paint; kept for the life of the process.
            hbrBackground: CreateSolidBrush(theme::BG),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        // Where the window was at the last exit; first sized by `refresh` below.
        let (x, y) = settings.window_pos().unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            &HSTRING::from(APP_NAME),
            MAIN_STYLE,
            x,
            y,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        (hwnd, instance)
    };
    theme::style_window(hwnd);

    match App::new(hwnd, instance, settings, strings, ini, exe_dir) {
        Ok(app) => {
            STATE.set(Some(app));
            // Sized only now: the DPI is known once the window is on a monitor.
            with_app(|app| app.refresh());
            if settings.window_pos().is_some() {
                // Before it is shown: the saved position may be off the screens now.
                screen::fit(hwnd);
            }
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
        settings: &Settings,
        strings: &Strings,
        ini: IniFile,
        exe_dir: &str,
    ) -> windows::core::Result<Self> {
        // SAFETY: queries our own window.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let fonts = Fonts::new(dpi, settings.language());
        let combos = (ID_FIRST_FIELD..)
            .zip(FIELDS)
            .map(|(id, field)| {
                Ok(Combo {
                    field,
                    hwnd: controls::create_combo(hwnd, instance, id)?,
                    shown: None,
                })
            })
            .collect::<windows::core::Result<Vec<_>>>()?;
        let ratio = Edit {
            hwnd: controls::create_edit(hwnd, instance, ID_RATIO_EDIT, RATIO_LIMIT)?,
            invalid: false,
        };
        let folder = Edit {
            hwnd: controls::create_edit(hwnd, instance, ID_FOLDER_EDIT, FOLDER_LIMIT)?,
            invalid: false,
        };
        let affix = Edit {
            hwnd: controls::create_edit(hwnd, instance, ID_AFFIX_EDIT, MAX_AFFIX_LENGTH)?,
            invalid: false,
        };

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

        let mut app = Self {
            hwnd,
            instance,
            ini,
            settings: settings.clone(),
            strings: strings.clone(),
            dpi,
            fonts,
            icon: None,
            worker,
            failures,
            expanded: false,
            tab: Tab::Convert,
            rows: Vec::new(),
            layout: Layout::new(dpi, false, &[], 0, 0),
            hot: Hit::None,
            pressed: Hit::None,
            tracking_mouse: false,
            active: true,
            dragging: false,
            combos,
            ratio,
            folder,
            affix,
            line_height: 0,
        };
        app.apply_fonts();
        Ok(app)
    }

    fn px(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }

    /// Hands the current fonts to the controls and reloads the DPI-sized icon.
    fn apply_fonts(&mut self) {
        theme::set_chevron_font(&self.fonts);
        let body = self.fonts.body.0;
        for combo in &self.combos {
            controls::set_font(combo.hwnd, body);
        }
        controls::set_font(self.ratio.hwnd, body);
        controls::set_font(self.folder.hwnd, body);
        controls::set_font(self.affix.hwnd, body);
        self.line_height = with_dc(self.hwnd, |hdc| {
            // SAFETY: the DC and font are valid during the call.
            unsafe { paint::line_height(hdc, body) }
        });
        let size = self.px(ICON_SIZE);
        // SAFETY: loads our own icon resource at the size it is drawn.
        let icon = unsafe {
            LoadImageW(
                Some(self.instance),
                int_resource(IDI_ICON1),
                IMAGE_ICON,
                size,
                size,
                LR_DEFAULTCOLOR,
            )
        };
        self.icon = icon.ok().map(|handle| OwnedIcon(HICON(handle.0)));
    }

    /// Brings the lists, text boxes, layout and window size in line with the
    /// settings and redraws.
    fn refresh(&mut self) {
        let settings = &self.settings;
        for combo in &mut self.combos {
            let choices = panel::choices(combo.field, settings, &self.strings, |kind| settings.is_available(kind));
            if combo.shown.as_ref() == Some(&choices) {
                continue;
            }
            if combo.shown.as_ref().map(|shown| &shown.items) != Some(&choices.items) {
                controls::set_items(combo.hwnd, &choices);
            }
            controls::select(combo.hwnd, choices.selected_index());
            // SAFETY: enables or disables a child control.
            let _ = unsafe { EnableWindow(combo.hwnd, choices.enabled) };
            // SAFETY: repaints the closed face.
            let _ = unsafe { InvalidateRect(Some(combo.hwnd), None, false) };
            combo.shown = Some(choices);
        }
        // Text boxes show the stored value unless they are being edited.
        // SAFETY: reads the keyboard focus of this thread.
        let focus = unsafe { GetFocus() };
        for (edit, value) in [
            (&mut self.ratio, settings.custom_scale_ratio()),
            (&mut self.folder, settings.output_dir_name()),
            (&mut self.affix, settings.affix_text()),
        ] {
            if edit.hwnd != focus {
                edit.invalid = false;
                if window_text(edit.hwnd) != value {
                    // SAFETY: sets the text of a child control.
                    let _ = unsafe { SetWindowTextW(edit.hwnd, &HSTRING::from(value)) };
                }
            }
        }
        let folder_enabled = settings.export() == Export::OutputFolder;
        // SAFETY: enables or disables a child control.
        let _ = unsafe { EnableWindow(self.folder.hwnd, folder_enabled) };
        if !folder_enabled {
            self.folder.invalid = false;
        }
        let affix_enabled = panel::affix_enabled(settings);
        // SAFETY: enables or disables a child control.
        let _ = unsafe { EnableWindow(self.affix.hwnd, affix_enabled) };
        if !affix_enabled {
            self.affix.invalid = false;
        }
        self.rows = panel::rows(self.tab, settings);
        self.relayout(None);
    }

    /// Recomputes the layout, resizes the window (moving it to `position` if
    /// given), places the controls of the visible rows and redraws.
    fn relayout(&mut self, position: Option<&RECT>) {
        let small = self.fonts.small.0;
        let tab_widths: Vec<i32> = with_dc(self.hwnd, |hdc| {
            Tab::ALL
                .iter()
                // SAFETY: the DC and font are valid during the call.
                .map(|tab| unsafe { paint::text_width(hdc, small, tab.title(&self.strings)) })
                .collect()
        });
        // The label column fits every label of every tab, so switching tabs does
        // not move the controls.
        let body = self.fonts.body.0;
        let mut labels: Vec<&str> = Tab::ALL
            .iter()
            .flat_map(|&tab| panel::rows(tab, &self.settings))
            .chain([Row::CustomRatioText])
            .map(|row| panel::label(row, &self.settings, &self.strings))
            .collect();
        // The quality label changes with the format.
        labels.extend([
            self.strings.png_compression.as_str(),
            &self.strings.jpeg_quality,
            &self.strings.webp_quality,
        ]);
        let label_width = with_dc(self.hwnd, |hdc| {
            labels
                .iter()
                // SAFETY: the DC and font are valid during the call.
                .map(|label| unsafe { paint::text_width(hdc, body, label) })
                .max()
                .unwrap_or(0)
        });
        let rows = if self.expanded { self.rows.len() } else { 0 };
        self.layout = Layout::new(self.dpi, self.expanded, &tab_widths, rows, label_width);
        self.place_radios();

        let (width, height) = (self.layout.width, self.layout.height);
        // SAFETY: resizes our own window; with no frame, window size = client size.
        unsafe {
            let _ = match position {
                Some(rect) => SetWindowPos(
                    self.hwnd,
                    None,
                    rect.left,
                    rect.top,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                ),
                None => SetWindowPos(
                    self.hwnd,
                    None,
                    0,
                    0,
                    width,
                    height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                ),
            };
        }

        let mut visible: Vec<HWND> = Vec::new();
        if self.expanded {
            let item_height = self.px(ITEM_HEIGHT);
            for (row, rect) in self.rows.iter().zip(&self.layout.rows) {
                let frame = self.layout.control(rect);
                match *row {
                    Row::Choice(field) => {
                        if let Some(combo) = self.combos.iter().find(|combo| combo.field == field) {
                            controls::place_combo(combo.hwnd, &frame, item_height);
                            visible.push(combo.hwnd);
                        }
                    }
                    Row::CustomRatioText | Row::OutputDirName | Row::AffixText => {
                        let edit = match *row {
                            Row::OutputDirName => self.folder.hwnd,
                            Row::AffixText => self.affix.hwnd,
                            _ => self.ratio.hwnd,
                        };
                        controls::place_edit(edit, &frame, self.px(EDIT_PADDING), self.line_height);
                        visible.push(edit);
                    }
                    // Drawn by the window; see `place_radios`.
                    Row::AffixPosition => {}
                }
            }
        }
        let all =
            self.combos
                .iter()
                .map(|combo| combo.hwnd)
                .chain([self.ratio.hwnd, self.folder.hwnd, self.affix.hwnd]);
        for control in all {
            let show = visible.contains(&control);
            // SAFETY: shows or hides a child control.
            unsafe {
                if IsWindowVisible(control).as_bool() != show {
                    let _ = ShowWindow(control, if show { SW_SHOWNA } else { SW_HIDE });
                }
            }
        }
        self.invalidate();
    }

    /// Puts the affix position buttons side by side in their row's control area,
    /// each as wide as its circle and text.
    fn place_radios(&mut self) {
        self.layout.radios.clear();
        self.layout.radios_enabled = panel::affix_enabled(&self.settings);
        let Some(row) = self
            .rows
            .iter()
            .zip(&self.layout.rows)
            .find_map(|(&row, rect)| (row == Row::AffixPosition).then_some(*rect))
        else {
            return;
        };
        let frame = self.layout.control(&row);
        let body = self.fonts.body.0;
        let mut left = frame.left;
        for (text, _) in panel::affix_positions(&self.strings) {
            // SAFETY: the DC and font are valid during the call.
            let text_width = with_dc(self.hwnd, |hdc| unsafe { paint::text_width(hdc, body, text) });
            let right = left + self.px(paint::RADIO_SIZE + paint::RADIO_TEXT_GAP) + text_width;
            self.layout.radios.push(RECT { left, right, ..frame });
            left = right + self.px(RADIO_GAP);
        }
    }

    fn invalidate(&self) {
        // SAFETY: invalidates our own window (children are clipped).
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn set_hot(&mut self, hit: Hit) {
        if self.hot != hit {
            self.hot = hit;
            self.invalidate();
        }
    }

    fn set_language(&mut self) {
        self.strings = self.settings.language().strings();
        self.fonts = Fonts::new(self.dpi, self.settings.language());
        self.apply_fonts();
        // Every list shows translated text.
        for combo in &mut self.combos {
            combo.shown = None;
        }
    }

    /// The window moved to a monitor with another DPI: rescale fonts and the
    /// layout, and take Windows' suggested position.
    fn set_dpi(&mut self, dpi: u32, suggested: &RECT) {
        self.dpi = dpi;
        self.fonts = Fonts::new(dpi, self.settings.language());
        self.apply_fonts();
        self.relayout(Some(suggested));
    }

    fn scene(&self) -> Scene {
        let strings = &self.strings;
        let progress = self.worker.progress();
        let rows = self
            .rows
            .iter()
            .map(|&row| {
                let edit = match row {
                    Row::CustomRatioText => Some(&self.ratio),
                    Row::OutputDirName => Some(&self.folder),
                    Row::AffixText => Some(&self.affix),
                    Row::Choice(_) | Row::AffixPosition => None,
                };
                let radios = (row == Row::AffixPosition).then(|| {
                    let positions = panel::affix_positions(strings);
                    Radios {
                        texts: positions.iter().map(|(text, _)| (*text).to_owned()).collect(),
                        selected: positions
                            .iter()
                            .position(|&(_, position)| position == self.settings.affix_position()),
                        enabled: panel::affix_enabled(&self.settings),
                    }
                });
                PanelRow {
                    label: panel::label(row, &self.settings, strings).to_owned(),
                    radios,
                    edit: edit.map(|edit| EditFrame {
                        // SAFETY: reads the keyboard focus of this thread.
                        focused: unsafe { GetFocus() } == edit.hwnd,
                        invalid: edit.invalid,
                    }),
                }
            })
            .collect();
        Scene {
            layout: self.layout.clone(),
            fonts: FontSet::from(&self.fonts),
            icon: self.icon.as_ref().map(|icon| icon.0),
            active: self.active,
            hot: self.hot,
            app_name: APP_NAME.to_owned(),
            version: format!("v{}", env!("CARGO_PKG_VERSION")),
            drop_title: strings.drop_title.clone(),
            drop_folders: strings.drop_folders.clone(),
            choose_file: strings.choose_file.clone(),
            converting: strings.converting.clone(),
            cancel_hint: strings.cancel_hint.clone(),
            dragging: self.dragging,
            drop_release: strings.drop_release.clone(),
            busy: progress.busy.then_some(Busy {
                completed: progress.completed,
                total: progress.total,
            }),
            settings_title: strings.settings.clone(),
            summary: panel::summary(&self.settings, strings),
            expanded: self.expanded,
            tabs: Tab::ALL.iter().map(|tab| tab.title(strings).to_owned()).collect(),
            tab: Tab::ALL.iter().position(|&tab| tab == self.tab).unwrap_or(0),
            rows: if self.expanded { rows } else { Vec::new() },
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
        // Folders are converted into a separate folder, so only files can be
        // overwritten.
        batch.overwrite_warning =
            self.settings.warns_overwrite() && batch.jobs.iter().any(|job| job.output_folder.is_none());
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
        self.invalidate();
    }

    fn shutdown(mut self) {
        if let Some((x, y)) = screen::position(self.hwnd) {
            self.settings.set_window_pos(x, y);
        }
        // Saving can fail (e.g. a read-only folder); the C++ version ignored it too.
        let _ = self.ini.write_all(&self.settings.to_config());
        // Dropping the worker cancels the queue and waits for its thread.
    }
}

/// Button texts and font for message dialogs, in the current language.
fn labels() -> Labels {
    with_app(|app| Labels::new(&app.strings, app.settings.language())).unwrap_or_else(Labels::english)
}

/// Runs `f` with a DC of `hwnd`.
fn with_dc<R>(hwnd: HWND, f: impl FnOnce(HDC) -> R) -> R {
    // SAFETY: the DC is released after use.
    unsafe {
        let hdc = GetDC(Some(hwnd));
        let result = f(hdc);
        ReleaseDC(Some(hwnd), hdc);
        result
    }
}

fn window_text(hwnd: HWND) -> String {
    // SAFETY: the buffer is sized from GetWindowTextLengthW plus the terminator.
    unsafe {
        let length = usize::try_from(GetWindowTextLengthW(hwnd)).unwrap_or(0);
        let mut buffer = vec![0u16; length + 1];
        let copied = usize::try_from(GetWindowTextW(hwnd, &mut buffer)).unwrap_or(0);
        String::from_utf16_lossy(&buffer[..copied.min(length)])
    }
}

fn message_loop(main: HWND) -> i32 {
    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread that owns the windows.
    unsafe {
        // GetMessageW returns -1 on error, which must also end the loop.
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_KEYDOWN && handle_key(main, &msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    msg.wParam.0 as i32
}

/// Keys for the whole window, whichever control has the focus: Esc cancels the
/// conversion (unless it closes an open list) and Enter leaves a text box.
/// Returns whether the key was used.
fn handle_key(main: HWND, msg: &MSG) -> bool {
    // SAFETY: queries about windows of this thread.
    let ours = msg.hwnd == main || unsafe { GetParent(msg.hwnd) }.is_ok_and(|parent| parent == main);
    if !ours {
        return false;
    }
    let key = msg.wParam.0;
    if key == usize::from(VK_ESCAPE.0) && !controls::is_dropped(msg.hwnd) {
        request_abort(main);
        return true;
    }
    // SAFETY: as above.
    let id = unsafe { GetDlgCtrlID(msg.hwnd) };
    if key == usize::from(VK_RETURN.0)
        && matches!(u16::try_from(id), Ok(ID_RATIO_EDIT | ID_FOLDER_EDIT | ID_AFFIX_EDIT))
    {
        // SAFETY: moves the focus to our own window, which commits the text box.
        let _ = unsafe { SetFocus(Some(main)) };
        return true;
    }
    false
}

extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // The whole window is client area: no system frame or caption.
        WM_NCCALCSIZE if wparam.0 != 0 => LRESULT(0),
        WM_NCHITTEST => {
            let mut point = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            // SAFETY: converts a point for our own window.
            let _ = unsafe { ScreenToClient(hwnd, &mut point) };
            match with_app(|app| app.layout.hit(point.x, point.y)) {
                Some(Hit::Caption) => LRESULT(HTCAPTION as isize),
                Some(_) => LRESULT(HTCLIENT as isize),
                // SAFETY: default handling with the arguments we received.
                None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
        }
        WM_NCACTIVATE => {
            with_app(|app| {
                app.active = wparam.0 != 0;
                app.invalidate();
            });
            // lParam -1: activate without repainting the (absent) frame.
            // SAFETY: default handling of activation.
            unsafe { DefWindowProcW(hwnd, msg, wparam, LPARAM(-1)) }
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_point(lparam);
            with_app(|app| {
                if !app.tracking_mouse {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: asks for WM_MOUSELEAVE on our own window.
                    app.tracking_mouse = unsafe { TrackMouseEvent(&mut track) }.is_ok();
                }
                let hit = app.layout.hit(x, y);
                app.set_hot(if hit.clickable() { hit } else { Hit::None });
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(|app| {
                app.tracking_mouse = false;
                app.set_hot(Hit::None);
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            // Clicking anywhere commits a text box being edited.
            // SAFETY: focus and capture on our own window.
            unsafe {
                let _ = SetFocus(Some(hwnd));
                SetCapture(hwnd);
            }
            let (x, y) = mouse_point(lparam);
            let hit = with_app(|app| {
                app.pressed = app.layout.hit(x, y);
                app.pressed
            });
            // Menus open on press, like the system menu.
            if hit == Some(Hit::Icon) {
                // SAFETY: as above.
                let _ = unsafe { ReleaseCapture() };
                show_icon_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // SAFETY: releases the capture taken on button down.
            let _ = unsafe { ReleaseCapture() };
            let (x, y) = mouse_point(lparam);
            let clicked = with_app(|app| {
                let hit = app.layout.hit(x, y);
                let pressed = std::mem::replace(&mut app.pressed, Hit::None);
                (hit == pressed && hit != Hit::Icon).then_some(hit)
            });
            if let Some(Some(hit)) = clicked {
                click(hwnd, hit);
            }
            LRESULT(0)
        }
        // Only for the main window itself (wParam), not for its controls.
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT && wparam.0 == hwnd.0 as usize => {
            let hand =
                with_app(|app| matches!(app.hot, Hit::Drop | Hit::Bar | Hit::Tab(_) | Hit::Radio(_))).unwrap_or(false);
            // SAFETY: loads and sets a system cursor.
            unsafe {
                let cursor = LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }).unwrap_or(HCURSOR::default());
                SetCursor(Some(cursor));
            }
            LRESULT(1)
        }
        WM_APP_DRAG => {
            with_app(|app| {
                app.dragging = wparam.0 != 0;
                app.invalidate();
            });
            LRESULT(0)
        }
        WM_APP_DROP => {
            while let Some(paths) = dragdrop::take_dropped() {
                execute(hwnd, paths);
            }
            LRESULT(0)
        }
        // Only when OLE drag and drop could not be set up.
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
        WM_APP_CHOICE => {
            if let Some(&field) = FIELDS.get(wparam.0) {
                on_choice(hwnd, field, lparam.0 as i32);
            }
            LRESULT(0)
        }
        WM_MEASUREITEM => {
            // SAFETY: for WM_MEASUREITEM, lParam points to a MEASUREITEMSTRUCT.
            let item = unsafe { &mut *(lparam.0 as *mut MEASUREITEMSTRUCT) };
            // SAFETY: queries our own window.
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            controls::measure_item(item, scale(ITEM_HEIGHT, dpi), scale(20, dpi));
            LRESULT(1)
        }
        WM_DRAWITEM => {
            // SAFETY: for WM_DRAWITEM, lParam points to a DRAWITEMSTRUCT.
            let item = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            // SAFETY: queries our own window.
            controls::draw_item(item, unsafe { GetDpiForWindow(hwnd) });
            LRESULT(1)
        }
        // Text boxes (disabled ones send WM_CTLCOLORSTATIC) and open lists.
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let control = HWND(lparam.0 as *mut c_void);
            // SAFETY: colors of a DC the control passes for this message.
            unsafe {
                let enabled = windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(control).as_bool();
                SetTextColor(hdc, if enabled { theme::FG } else { theme::DIM });
                SetBkColor(hdc, theme::INPUT);
            }
            LRESULT(theme::input_brush().0 as isize)
        }
        WM_KEYDOWN if wparam.0 == usize::from(VK_ESCAPE.0) => {
            request_abort(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = u32::from((wparam.0 & 0xFFFF) as u16);
            // SAFETY: for WM_DPICHANGED, lParam points to the suggested window RECT.
            let suggested = unsafe { *(lparam.0 as *const RECT) };
            with_app(|app| app.set_dpi(dpi, &suggested));
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let scene = with_app(|app| app.scene());
            paint::paint(hwnd, scene.as_ref());
            LRESULT(0)
        }
        WM_APP_PROGRESS | WM_APP_FINISHED => {
            with_app(|app| app.invalidate());
            LRESULT(0)
        }
        WM_APP_FAILED => {
            show_failures(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            dragdrop::revoke(hwnd);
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

/// Client coordinates of a mouse message.
fn mouse_point(lparam: LPARAM) -> (i32, i32) {
    (
        (lparam.0 & 0xFFFF) as i16 as i32,
        ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    )
}

/// A click on a part of the window the main window draws.
fn click(hwnd: HWND, hit: Hit) {
    match hit {
        Hit::Minimize => {
            // SAFETY: minimizes our own window.
            let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
        }
        Hit::Close => {
            // SAFETY: asks our own window to close.
            unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
        }
        Hit::Drop => {
            if let Some(path) = dialogs::open_image(hwnd) {
                execute(hwnd, vec![path]);
            }
        }
        Hit::Bar => {
            with_app(|app| {
                app.expanded = !app.expanded;
                if app.expanded {
                    // Converters may have been added or removed meanwhile.
                    app.settings.refresh_availability(&SystemProbe);
                }
                app.refresh();
            });
        }
        Hit::Tab(index) => {
            with_app(|app| {
                if let Some(&tab) = Tab::ALL.get(index) {
                    app.tab = tab;
                    app.refresh();
                }
            });
        }
        Hit::Radio(index) => {
            with_app(|app| {
                let position = panel::affix_positions(&app.strings)
                    .get(index)
                    .map(|&(_, position)| position);
                if let Some(position) = position.filter(|_| panel::affix_enabled(&app.settings)) {
                    app.settings.set_affix_position(position);
                    app.invalidate();
                }
            });
        }
        Hit::None | Hit::Caption | Hit::Icon => {}
    }
}

fn show_icon_menu(hwnd: HWND) {
    let Some((about, quit, origin)) = with_app(|app| {
        let point = POINT {
            x: app.layout.icon.left,
            y: app.layout.icon.bottom,
        };
        (app.strings.about.clone(), app.strings.quit.clone(), point)
    }) else {
        return;
    };
    let mut origin = origin;
    // SAFETY: a popup menu owned and destroyed here; strings outlive the calls.
    let command = unsafe {
        let _ = ClientToScreen(hwnd, &mut origin);
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, MENU_ABOUT, &HSTRING::from(about));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, &HSTRING::from(quit));
        let command = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN).0,
            origin.x,
            origin.y,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        command.0 as usize
    };
    match command {
        MENU_ABOUT => show_credit(hwnd),
        MENU_QUIT => {
            // SAFETY: asks our own window to close.
            unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
        }
        _ => {}
    }
}

fn on_command(hwnd: HWND, id: u16, notification: u32, control: HWND) {
    if let Some(index) = id
        .checked_sub(ID_FIRST_FIELD)
        .map(usize::from)
        .filter(|&i| i < FIELDS.len())
    {
        match notification {
            CBN_SELCHANGE => {
                if let Some(value) = controls::selected_value(control) {
                    // SAFETY: posts to our own window.
                    let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_CHOICE, WPARAM(index), LPARAM(value as isize)) };
                }
            }
            CBN_DROPDOWN | CBN_CLOSEUP => {
                // SAFETY: repaints the list's face (its border shows the open state).
                let _ = unsafe { InvalidateRect(Some(control), None, false) };
            }
            _ => {}
        }
        return;
    }
    if !matches!(id, ID_RATIO_EDIT | ID_FOLDER_EDIT | ID_AFFIX_EDIT) {
        return;
    }
    match notification {
        EN_CHANGE => {
            with_app(|app| {
                let text = window_text(control);
                if id == ID_FOLDER_EDIT {
                    app.folder.invalid = !app.settings.set_output_dir_name(&text);
                } else if id == ID_AFFIX_EDIT {
                    app.affix.invalid = !app.settings.set_affix_text(&text);
                } else {
                    let valid = panel::valid_custom_ratio(&text);
                    if valid {
                        app.settings.set_custom_scale(&text);
                    }
                    app.ratio.invalid = !valid;
                }
                app.invalidate();
            });
        }
        // Leaving a rejected text box brings back the stored value.
        EN_KILLFOCUS => {
            with_app(App::refresh);
        }
        EN_SETFOCUS => {
            with_app(|app| app.invalidate());
        }
        _ => {}
    }
}

/// Applies an item chosen in a drop-down list.
fn on_choice(hwnd: HWND, field: Field, value: i32) {
    let custom = field == Field::Scale && value == Scale::Custom as i32;
    let ask = with_app(|app| {
        let ask = custom && app.settings.confirm() == Confirm::Show && app.settings.scale() != Scale::Custom;
        ask.then(|| {
            (
                app.strings.confirm_custom_scale_message.clone(),
                app.strings.confirm_custom_scale_title.clone(),
            )
        })
    });
    let Some(ask) = ask else { return };
    let declined = ask.is_some_and(|(message, title)| !message::confirm(hwnd, &message, &title, &labels()));
    if declined {
        // Put the list back on the current scale.
        with_app(|app| {
            for combo in &mut app.combos {
                combo.shown = None;
            }
            app.refresh();
        });
        return;
    }
    with_app(|app| {
        if panel::apply(field, value, &mut app.settings, &SystemProbe) && field == Field::Language {
            app.set_language();
        }
        app.refresh();
    });
}

fn show_credit(hwnd: HWND) {
    let korean = with_app(|app| app.settings.language().index() == 0).unwrap_or(false);
    let title = with_app(|app| app.strings.about.clone()).unwrap_or_default();
    let text = if korean {
        concat!(
            "원제작자: 유키\n\nEmail: (yukihoaa@gmail.com)\nGitHub: https://github.com/YukihoAA\n",
            "\n",
            "제작자: hatoba29\n\nEmail: (hatoba29@naver.com)\nGitHub: https://github.com/hatoba29\n",
        )
    } else {
        concat!(
            "Original Creator: Yuki\n\nEmail: (yukihoaa@gmail.com)\nGitHub: https://github.com/YukihoAA\n",
            "\n",
            "Creator: hatoba29\n\nEmail: (hatoba29@naver.com)\nGitHub: https://github.com/hatoba29\n",
        )
    };
    message::alert(Some(hwnd), Icon::Info, text, &title, &labels());
}

/// Inputs gathered for one drop, file selection or command line.
#[derive(Default)]
struct Batch {
    jobs: Vec<JobOption>,
    too_long: Vec<TooLongPath>,
    errors: Vec<InputError>,
    confirm: bool,
    /// Files would be written under their input's name next to it.
    overwrite_warning: bool,
    strings: Strings,
}

/// Queues conversions for `paths` (C++ `Execute`). Unlike the C++ version, a drop of
/// several items asks for confirmation once, and skipped long paths are listed in
/// one message.
fn execute(hwnd: HWND, paths: Vec<OsString>) {
    // No further drops while this one shows its message boxes.
    let _block = dragdrop::block();
    let Some(batch) = with_app(|app| app.collect(paths)) else {
        return;
    };
    let strings = &batch.strings;
    let labels = labels();
    for error in &batch.errors {
        let text = format!(
            "Failed to read input:\n{}\n\nWindows error {}: {}",
            error.path,
            error.error,
            error_text(error.error)
        );
        message::alert(Some(hwnd), Icon::Error, &text, "Error", &labels);
    }
    if !batch.too_long.is_empty() {
        message::alert(
            Some(hwnd),
            Icon::Error,
            &too_long_message(&batch.too_long, strings),
            &strings.too_long_path_title,
            &labels,
        );
    }
    if batch.jobs.is_empty() {
        return;
    }
    // Shown even when confirmations are off: it is about losing files.
    if batch.overwrite_warning && !message::confirm(hwnd, &strings.overwrite_message, &strings.overwrite_title, &labels)
    {
        return;
    }
    if batch.confirm && !message::confirm(hwnd, &strings.confirm_message, &strings.confirm_title, &labels) {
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

/// Asks before cancelling the queue (Esc).
fn request_abort(hwnd: HWND) {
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
    if !busy || !message::confirm(hwnd, &message, &title, &labels()) {
        return;
    }
    with_app(|app| {
        app.worker.cancel();
        app.invalidate();
    });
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
        message::alert(Some(hwnd), Icon::Warning, &text, &title, &labels());
    }
}
