//! Message dialogs in the main window's dark theme.
//!
//! `MessageBoxW` is always drawn light, so warnings, errors and questions use this
//! small window instead: the same title bar as the main window, a colored icon,
//! the message, and buttons in a footer. It keeps what users expect from a message
//! box: it is modal to its owner, Enter presses the focused (or default) button,
//! Esc and the close button answer "No"/"OK", Tab moves between buttons, Ctrl+C
//! copies the message, and the system sound plays.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::OnceLock;

use snowshell_core::locale::{Language, Strings};
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER,
    DT_EDITCONTROL, DT_END_ELLIPSIS, DT_EXPANDTABS, DT_LEFT, DT_NOPREFIX, DT_WORDBREAK, DeleteDC, DrawTextW, EndPaint,
    GetMonitorInfoW, HDC, HFONT, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow, PAINTSTRUCT, SRCCOPY, ScreenToClient, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED, ODT_BUTTON, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE,
    TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, BS_OWNERDRAW, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DC_HASDEFID, DM_GETDEFID,
    DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetClientRect, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, HMENU, HTCAPTION, HTCLIENT, IDC_ARROW, IDCANCEL, IDNO, IDOK, IDYES,
    IsDialogMessageW, LoadCursorW, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MESSAGEBOX_STYLE, MSG,
    PostQuitMessage, RegisterClassW, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DPICHANGED,
    WM_DRAWITEM, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCACTIVATE, WM_NCCALCSIZE,
    WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_EX_TOPMOST, WS_POPUP,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::paint::{fill, round_rect, text, text_width};
use super::theme::{self, Fonts, GdiObject, glyph, scale};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Info,
    Warning,
    Error,
}

impl Icon {
    fn glyph(self) -> &'static str {
        match self {
            Self::Info => glyph::INFO,
            Self::Warning => glyph::WARNING,
            Self::Error => glyph::ERROR,
        }
    }

    fn color(self) -> windows::Win32::Foundation::COLORREF {
        match self {
            Self::Info => theme::BLUE,
            Self::Warning => theme::YELLOW,
            Self::Error => theme::RED,
        }
    }

    fn sound(self) -> MESSAGEBOX_STYLE {
        match self {
            Self::Info => MB_ICONINFORMATION,
            Self::Warning => MB_ICONWARNING,
            Self::Error => MB_ICONERROR,
        }
    }
}

/// Button texts and the language that picks the font.
#[derive(Debug, Clone)]
pub struct Labels {
    pub language: Language,
    pub ok: String,
    pub yes: String,
    pub no: String,
}

impl Labels {
    pub fn new(strings: &Strings, language: Language) -> Self {
        Self {
            language,
            ok: strings.ok.clone(),
            yes: strings.yes.clone(),
            no: strings.no.clone(),
        }
    }

    /// For messages shown before the settings are read.
    pub fn english() -> Self {
        Self::new(&Language::ENGLISH.strings(), Language::ENGLISH)
    }
}

/// Shows a message with an OK button.
pub fn alert(owner: Option<HWND>, icon: Icon, text: &str, title: &str, labels: &Labels) {
    let buttons = vec![Button::new(IDOK.0 as u16, &labels.ok, true)];
    show(owner, icon, text, title, labels.language, buttons, IDOK.0 as u16);
}

/// Asks a Yes/No question with the warning icon; returns whether the answer is Yes.
pub fn confirm(owner: HWND, text: &str, title: &str, labels: &Labels) -> bool {
    let buttons = vec![
        Button::new(IDYES.0 as u16, &labels.yes, true),
        Button::new(IDNO.0 as u16, &labels.no, false),
    ];
    let answer = show(
        Some(owner),
        Icon::Warning,
        text,
        title,
        labels.language,
        buttons,
        IDNO.0 as u16,
    );
    answer == IDYES.0 as u16
}

const TITLE_HEIGHT: i32 = 32;
const CLOSE_WIDTH: i32 = 46;
const TITLE_LEFT: i32 = 16;
const PADDING: i32 = 22;
const ICON_SIZE: i32 = 28;
const ICON_GAP: i32 = 14;
const MAX_TEXT_WIDTH: i32 = 420;
const MIN_WIDTH: i32 = 360;
const FOOTER_HEIGHT: i32 = 56;
const BUTTON_HEIGHT: i32 = 30;
const BUTTON_MIN_WIDTH: i32 = 88;
const BUTTON_TEXT_PADDING: i32 = 16;
const BUTTON_GAP: i32 = 8;
const FOOTER_RIGHT: i32 = 16;
/// Message text format: wrapped, long words (paths) broken, `&` shown as is.
const TEXT_FORMAT: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_WORDBREAK.0 | DT_EDITCONTROL.0 | DT_NOPREFIX.0 | DT_EXPANDTABS.0);

struct Button {
    id: u16,
    label: String,
    primary: bool,
}

impl Button {
    fn new(id: u16, label: &str, primary: bool) -> Self {
        Self {
            id,
            label: label.to_owned(),
            primary,
        }
    }
}

/// Positions in device pixels for one DPI.
#[derive(Default)]
struct Geometry {
    width: i32,
    height: i32,
    title: RECT,
    close: RECT,
    icon: RECT,
    text: RECT,
    footer: RECT,
    buttons: Vec<RECT>,
}

struct State {
    icon: Icon,
    text: String,
    title: String,
    language: Language,
    buttons: Vec<Button>,
    /// Answer of Esc, Alt+F4 and the close button.
    cancel_id: u16,
    dpi: Cell<u32>,
    fonts: RefCell<Fonts>,
    geometry: RefCell<Geometry>,
    button_windows: RefCell<Vec<HWND>>,
    result: Cell<Option<u16>>,
    close_hot: Cell<bool>,
    close_pressed: Cell<bool>,
    tracking: Cell<bool>,
    active: Cell<bool>,
}

impl State {
    fn px(&self, value: i32) -> i32 {
        scale(value, self.dpi.get())
    }

    fn measure(&self) -> Geometry {
        let px = |value: i32| self.px(value);
        let fonts = self.fonts.borrow();
        // SAFETY: a memory DC used only for measuring, deleted before returning.
        let (text_size, button_widths) = unsafe {
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, fonts.body.0.into());
            let mut wide: Vec<u16> = self.text.encode_utf16().collect();
            let mut rect = RECT {
                right: px(MAX_TEXT_WIDTH),
                ..Default::default()
            };
            DrawTextW(dc, &mut wide, &mut rect, TEXT_FORMAT | DT_CALCRECT);
            SelectObject(dc, old);
            let widths: Vec<i32> = self
                .buttons
                .iter()
                .map(|button| {
                    (text_width(dc, fonts.body.0, &button.label) + 2 * px(BUTTON_TEXT_PADDING))
                        .max(px(BUTTON_MIN_WIDTH))
                })
                .collect();
            let _ = DeleteDC(dc);
            ((rect.right - rect.left, rect.bottom - rect.top), widths)
        };

        let buttons_width: i32 =
            button_widths.iter().sum::<i32>() + px(BUTTON_GAP) * (button_widths.len() as i32 - 1).max(0);
        let content_width = px(PADDING + ICON_SIZE + ICON_GAP) + text_size.0 + px(PADDING);
        let width = px(MIN_WIDTH)
            .max(content_width)
            .max(buttons_width + 2 * px(FOOTER_RIGHT));
        let body_top = px(TITLE_HEIGHT + PADDING);
        let body_height = text_size.1.max(px(ICON_SIZE));
        let footer_top = body_top + body_height + px(PADDING);
        let height = footer_top + px(FOOTER_HEIGHT);

        let text_left = px(PADDING + ICON_SIZE + ICON_GAP);
        // A short message is centered on the icon.
        let text_top = body_top + (px(ICON_SIZE) - text_size.1).max(0) / 2;
        let mut right = width - px(FOOTER_RIGHT);
        let button_top = footer_top + (px(FOOTER_HEIGHT) - px(BUTTON_HEIGHT)) / 2;
        let mut buttons: Vec<RECT> = button_widths
            .iter()
            .rev()
            .map(|&button_width| {
                let rect = RECT {
                    left: right - button_width,
                    top: button_top,
                    right,
                    bottom: button_top + px(BUTTON_HEIGHT),
                };
                right = rect.left - px(BUTTON_GAP);
                rect
            })
            .collect();
        buttons.reverse();
        Geometry {
            width,
            height,
            title: RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: px(TITLE_HEIGHT),
            },
            close: RECT {
                left: width - px(CLOSE_WIDTH),
                top: 0,
                right: width,
                bottom: px(TITLE_HEIGHT),
            },
            icon: RECT {
                left: px(PADDING),
                top: body_top,
                right: px(PADDING + ICON_SIZE),
                bottom: body_top + px(ICON_SIZE),
            },
            text: RECT {
                left: text_left,
                top: text_top,
                right: text_left + text_size.0,
                bottom: text_top + text_size.1,
            },
            footer: RECT {
                left: 0,
                top: footer_top,
                right: width,
                bottom: height,
            },
            buttons,
        }
    }

    /// Sizes the dialog for its DPI around `center` (screen coordinates), inside the
    /// work area of the monitor there, and places the buttons.
    fn place(&self, hwnd: HWND, center: POINT) {
        let geometry = self.measure();
        // SAFETY: positions our own window and its buttons.
        unsafe {
            let monitor = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let work = if GetMonitorInfoW(monitor, &mut info).as_bool() {
                info.rcWork
            } else {
                RECT {
                    left: i32::MIN / 2,
                    top: i32::MIN / 2,
                    right: i32::MAX / 2,
                    bottom: i32::MAX / 2,
                }
            };
            let left = (center.x - geometry.width / 2)
                .min(work.right - geometry.width)
                .max(work.left);
            let top = (center.y - geometry.height / 2)
                .min(work.bottom - geometry.height)
                .max(work.top);
            let _ = SetWindowPos(
                hwnd,
                None,
                left,
                top,
                geometry.width,
                geometry.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            for (button, rect) in self.button_windows.borrow().iter().zip(&geometry.buttons) {
                let _ = SetWindowPos(
                    *button,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        *self.geometry.borrow_mut() = geometry;
    }

    fn finish(&self, id: u16) {
        if self.result.get().is_none() {
            self.result.set(Some(id));
        }
    }

    /// The button Enter presses: the focused one, else the first.
    fn enter_button(&self) -> u16 {
        // SAFETY: reads the focus of this thread.
        let focus = unsafe { GetFocus() };
        let windows = self.button_windows.borrow();
        windows
            .iter()
            .position(|&button| button == focus)
            .or_else(|| self.buttons.iter().position(|button| button.primary))
            .map_or(self.cancel_id, |index| self.buttons[index].id)
    }
}

const CLASS_NAME: PCWSTR = w!("waifu2x-rs-message");

fn register_class(instance: HINSTANCE) -> bool {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    *REGISTERED.get_or_init(|| {
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dialog_proc),
            hInstance: instance,
            // SAFETY: loads a system cursor.
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // SAFETY: registers a window class whose procedure lives for the process.
        unsafe { RegisterClassW(&class) != 0 }
    })
}

/// Runs the dialog modally; returns the ID of the button chosen.
fn show(
    owner: Option<HWND>,
    icon: Icon,
    text: &str,
    title: &str,
    language: Language,
    buttons: Vec<Button>,
    cancel_id: u16,
) -> u16 {
    // SAFETY: our own module handle.
    let Ok(instance) = (unsafe { GetModuleHandleW(None) }).map(HINSTANCE::from) else {
        return cancel_id;
    };
    if !register_class(instance) {
        return cancel_id;
    }
    let center = anchor(owner);
    let state = Box::new(State {
        icon,
        text: text.to_owned(),
        title: title.to_owned(),
        language,
        buttons,
        cancel_id,
        dpi: Cell::new(96),
        fonts: RefCell::new(Fonts::new(96, language)),
        geometry: RefCell::new(Geometry::default()),
        button_windows: RefCell::new(Vec::new()),
        result: Cell::new(None),
        close_hot: Cell::new(false),
        close_pressed: Cell::new(false),
        tracking: Cell::new(false),
        active: Cell::new(true),
    });
    let style = WINDOW_STYLE(WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0);
    // With no owner (startup errors) keep the message above other windows, as the
    // system-modal message boxes did.
    let ex_style = if owner.is_some() {
        WINDOW_EX_STYLE::default()
    } else {
        WS_EX_TOPMOST
    };
    // SAFETY: the state outlives the window: the window is destroyed below, before
    // the box is dropped.
    let dialog = unsafe {
        CreateWindowExW(
            ex_style,
            CLASS_NAME,
            &HSTRING::from(title),
            style,
            center.x,
            center.y,
            1,
            1,
            owner,
            None,
            Some(instance),
            Some((&raw const *state).cast()),
        )
    };
    let Ok(dialog) = dialog else {
        return cancel_id;
    };
    theme::style_window(dialog);

    // SAFETY: the window was just created on this monitor.
    let dpi = unsafe { GetDpiForWindow(dialog) };
    state.dpi.set(dpi);
    *state.fonts.borrow_mut() = Fonts::new(dpi, language);
    let mut button_windows = Vec::new();
    for button in &state.buttons {
        // SAFETY: creates child buttons of our dialog.
        let created = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                &HSTRING::from(button.label.as_str()),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
                0,
                0,
                0,
                Some(dialog),
                Some(HMENU(usize::from(button.id) as *mut c_void)),
                Some(instance),
                None,
            )
        };
        if let Ok(created) = created {
            // SAFETY: tracks hover on our own button; removed on WM_NCDESTROY.
            let _ = unsafe { SetWindowSubclass(created, Some(button_proc), 0, 0) };
            button_windows.push(created);
        }
    }
    *state.button_windows.borrow_mut() = button_windows;
    state.place(dialog, center);

    // Modal to the owner, like a message box. A dialog opened from another one
    // leaves the owner as it found it.
    // SAFETY: plain calls on our own windows.
    let owner_was_enabled = owner.is_some_and(|owner| unsafe { IsWindowEnabled(owner) }.as_bool());
    unsafe {
        if let Some(owner) = owner {
            let _ = EnableWindow(owner, false);
        }
        let _ = MessageBeep(icon.sound());
        let _ = ShowWindow(dialog, SW_SHOW);
        let _ = SetForegroundWindow(dialog);
        let primary = state.buttons.iter().position(|button| button.primary).unwrap_or(0);
        if let Some(&button) = state.button_windows.borrow().get(primary) {
            let _ = SetFocus(Some(button));
        }
    }

    let mut msg = MSG::default();
    while state.result.get().is_none() {
        // SAFETY: a standard modal loop on the thread that owns the windows.
        unsafe {
            let got = GetMessageW(&mut msg, None, 0, 0).0;
            if got <= 0 {
                // WM_QUIT (or an error): end the dialog and let the outer loop quit.
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
            if msg.message == WM_KEYDOWN
                && msg.wParam.0 == usize::from(b'C')
                && GetKeyState(i32::from(VK_CONTROL.0)) < 0
                && (msg.hwnd == dialog || state.button_windows.borrow().contains(&msg.hwnd))
            {
                copy_to_clipboard(
                    dialog,
                    &format!("{}\r\n\r\n{}", state.title, state.text.replace('\n', "\r\n")),
                );
                continue;
            }
            if IsDialogMessageW(dialog, &msg).as_bool() {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // SAFETY: give the owner back its state before the dialog goes, so Windows
    // activates the owner rather than another program.
    unsafe {
        if let (Some(owner), true) = (owner, owner_was_enabled) {
            let _ = EnableWindow(owner, true);
        }
        let _ = DestroyWindow(dialog);
    }
    state.result.get().unwrap_or(cancel_id)
}

/// Screen point the dialog is centered on: the owner's center, else the center
/// of the work area of the monitor with the mouse.
fn anchor(owner: Option<HWND>) -> POINT {
    // SAFETY: plain queries.
    unsafe {
        if let Some(owner) = owner {
            let mut rect = RECT::default();
            if GetWindowRect(owner, &mut rect).is_ok() {
                return POINT {
                    x: (rect.left + rect.right) / 2,
                    y: (rect.top + rect.bottom) / 2,
                };
            }
        }
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = match owner {
            Some(owner) => MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST),
            None => MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST),
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            POINT {
                x: (work.left + work.right) / 2,
                y: (work.top + work.bottom) / 2,
            }
        } else {
            cursor
        }
    }
}

fn copy_to_clipboard(owner: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    // SAFETY: the global memory is filled while locked and handed to the
    // clipboard, which then owns it.
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * size_of::<u16>()) {
            let target = GlobalLock(memory).cast::<u16>();
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
                let _ = GlobalUnlock(memory);
                let _ = SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

/// # Safety
/// `hwnd` must be a dialog created by [`show`], whose state is still alive.
unsafe fn state<'a>(hwnd: HWND) -> Option<&'a State> {
    // SAFETY: set on WM_NCCREATE to the boxed state, which outlives the window.
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() }
}

fn mouse_point(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam.0 & 0xFFFF) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    }
}

fn inside(rect: &RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

extern "system" fn dialog_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: messages for our dialog windows; see `state`.
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let Some(state) = state(hwnd) else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        match msg {
            // No system frame: the title bar is drawn in the client area.
            WM_NCCALCSIZE if wparam.0 != 0 => LRESULT(0),
            WM_NCHITTEST => {
                let mut point = mouse_point(lparam);
                let _ = ScreenToClient(hwnd, &mut point);
                let geometry = state.geometry.borrow();
                if inside(&geometry.title, point) && !inside(&geometry.close, point) {
                    LRESULT(HTCAPTION as isize)
                } else {
                    LRESULT(HTCLIENT as isize)
                }
            }
            WM_NCACTIVATE => {
                state.active.set(wparam.0 != 0);
                let _ = InvalidateRect(Some(hwnd), None, false);
                DefWindowProcW(hwnd, msg, wparam, LPARAM(-1))
            }
            WM_MOUSEMOVE => {
                if !state.tracking.get() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    state.tracking.set(TrackMouseEvent(&mut track).is_ok());
                }
                let hot = inside(&state.geometry.borrow().close, mouse_point(lparam));
                if state.close_hot.replace(hot) != hot {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                state.tracking.set(false);
                if state.close_hot.replace(false) {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                if inside(&state.geometry.borrow().close, mouse_point(lparam)) {
                    state.close_pressed.set(true);
                    SetCapture(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                if state.close_pressed.replace(false) && inside(&state.geometry.borrow().close, mouse_point(lparam)) {
                    state.finish(state.cancel_id);
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as u16;
                let notification = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if id == IDCANCEL.0 as u16 {
                    // Esc.
                    state.finish(state.cancel_id);
                } else if notification == BN_CLICKED && state.buttons.iter().any(|button| button.id == id) {
                    state.finish(id);
                }
                LRESULT(0)
            }
            // Enter: IsDialogMessage asks which button is the default.
            DM_GETDEFID => LRESULT(((DC_HASDEFID as isize) << 16) | state.enter_button() as isize),
            WM_CLOSE => {
                // Alt+F4 or the system menu: answer like Esc; the window is
                // destroyed by `show`.
                state.finish(state.cancel_id);
                LRESULT(0)
            }
            WM_DRAWITEM => {
                let item = &*(lparam.0 as *const DRAWITEMSTRUCT);
                if item.CtlType == ODT_BUTTON {
                    draw_button(state, item);
                }
                LRESULT(1)
            }
            WM_DPICHANGED => {
                let dpi = u32::from((wparam.0 & 0xFFFF) as u16);
                let suggested = *(lparam.0 as *const RECT);
                state.dpi.set(dpi);
                *state.fonts.borrow_mut() = Fonts::new(dpi, state.language);
                let center = POINT {
                    x: (suggested.left + suggested.right) / 2,
                    y: (suggested.top + suggested.bottom) / 2,
                };
                state.place(hwnd, center);
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                paint(hwnd, state);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// # Safety
/// Called during WM_PAINT of the dialog.
unsafe fn paint(hwnd: HWND, state: &State) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut client = RECT::default();
        if GetClientRect(hwnd, &mut client).is_ok() {
            let memory = CreateCompatibleDC(Some(hdc));
            let buffer = GdiObject(CreateCompatibleBitmap(hdc, client.right, client.bottom));
            let old = SelectObject(memory, buffer.0.into());
            draw(memory, &client, state);
            let _ = BitBlt(hdc, 0, 0, client.right, client.bottom, Some(memory), 0, 0, SRCCOPY);
            SelectObject(memory, old);
            let _ = DeleteDC(memory);
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

/// # Safety
/// `hdc` must be a valid memory DC.
unsafe fn draw(hdc: HDC, client: &RECT, state: &State) {
    let geometry = state.geometry.borrow();
    let fonts = state.fonts.borrow();
    let px = |value: i32| state.px(value);
    unsafe {
        SetBkMode(hdc, TRANSPARENT);
        fill(hdc, client, theme::BG);

        fill(hdc, &geometry.title, theme::PANEL);
        let title = RECT {
            left: px(TITLE_LEFT),
            right: geometry.close.left - px(8),
            ..geometry.title
        };
        let title_color = if state.active.get() { theme::FG } else { theme::DIM };
        text(
            hdc,
            fonts.small.0,
            &state.title,
            title,
            title_color,
            DT_LEFT | DT_END_ELLIPSIS,
        );
        let close_color = if state.close_hot.get() {
            fill(hdc, &geometry.close, theme::CLOSE_HOVER);
            theme::WHITE
        } else {
            title_color
        };
        text(
            hdc,
            fonts.icon_small.0,
            glyph::CLOSE,
            geometry.close,
            close_color,
            DT_CENTER,
        );

        text(
            hdc,
            fonts.icon_medium.0,
            state.icon.glyph(),
            geometry.icon,
            state.icon.color(),
            DT_CENTER,
        );
        draw_message(hdc, fonts.body.0, &state.text, geometry.text);

        fill(hdc, &geometry.footer, theme::PANEL);
        let edge = RECT {
            bottom: geometry.footer.top + 1,
            ..geometry.footer
        };
        fill(hdc, &edge, theme::EDGE);
    }
}

/// # Safety
/// `hdc` must be a valid DC and `font` a valid font.
unsafe fn draw_message(hdc: HDC, font: HFONT, message: &str, mut rect: RECT) {
    let mut wide: Vec<u16> = message.encode_utf16().collect();
    unsafe {
        let old = SelectObject(hdc, font.into());
        SetTextColor(hdc, theme::FG);
        DrawTextW(hdc, &mut wide, &mut rect, TEXT_FORMAT);
        SelectObject(hdc, old);
    }
}

/// # Safety
/// `item` comes from WM_DRAWITEM for one of the dialog's buttons.
unsafe fn draw_button(state: &State, item: &DRAWITEMSTRUCT) {
    let Some(button) = state.buttons.iter().find(|button| u32::from(button.id) == item.CtlID) else {
        return;
    };
    let fonts = state.fonts.borrow();
    let rect = item.rcItem;
    let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
    let focused = item.itemState.0 & ODS_FOCUS.0 != 0;
    // SAFETY: reads the hover flag the subclass keeps on the button.
    let hot = unsafe { GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) } != 0;
    let (background, color) = match (button.primary, pressed, hot) {
        (true, true, _) => (theme::BLUE_PRESSED, theme::PANEL),
        (true, false, true) => (theme::BLUE_HOVER, theme::PANEL),
        (true, false, false) => (theme::BLUE, theme::PANEL),
        (false, true, _) => (theme::LINE, theme::BRIGHT),
        (false, false, true) => (theme::HOVER, theme::BRIGHT),
        (false, false, false) => (theme::INPUT, theme::FG),
    };
    let border = if focused {
        theme::BRIGHT
    } else if button.primary {
        background
    } else {
        theme::LINE
    };
    // SAFETY: draws into the DC the button passed for this message.
    unsafe {
        SetBkMode(item.hDC, TRANSPARENT);
        fill(item.hDC, &rect, theme::PANEL);
        round_rect(item.hDC, &rect, state.px(6), Some(background), Some(border));
        text(item.hDC, fonts.body.0, &button.label, rect, color, DT_CENTER);
    }
}

/// Tracks the mouse over a dialog button for the hover color.
unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: called by comctl32 for our subclassed buttons, which do not use
    // GWLP_USERDATA themselves.
    unsafe {
        match msg {
            WM_MOUSEMOVE => {
                if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 1);
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_MOUSELEAVE => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = InvalidateRect(Some(hwnd), None, false);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(button_proc), 0);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}
