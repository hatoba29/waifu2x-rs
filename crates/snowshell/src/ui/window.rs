//! Main window: registration, message loop and painting.
//!
//! Phase 0 scope: a fixed-size window with the application icon, the resource menu
//! and the background bitmap. Text overlay, menu handling, drag and drop and
//! conversion are added in later phases (see the C++ `WndProc` in Main.cpp).

use std::cell::RefCell;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, EndPaint, GetStockObject,
    HBITMAP, HBRUSH, LoadBitmapW, PAINTSTRUCT, SRCCOPY, SelectObject, WHITE_BRUSH,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect,
    GetMessageW, IDC_ARROW, LoadCursorW, LoadIconW, LoadMenuW, MB_ICONERROR, MB_OK, MSG, MessageBoxW, PostQuitMessage,
    RegisterClassW, SW_SHOWDEFAULT, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_CREATE, WM_DESTROY, WM_PAINT,
    WNDCLASSW, WS_BORDER, WS_CAPTION, WS_OVERLAPPED, WS_SYSMENU,
};
use windows::core::{HSTRING, Result, w};

use super::ids::{IDB_BITMAP1, IDI_ICON1, IDR_MENU1, int_resource};

/// Outer window size, as in the C++ build (the client area fits the 530x350 bitmap).
const WINDOW_WIDTH: i32 = 530;
const WINDOW_HEIGHT: i32 = 370;

/// Resources owned by the main window, released in `WM_DESTROY`.
struct WindowState {
    background: HBITMAP,
}

impl WindowState {
    fn load(instance: HINSTANCE) -> Option<Self> {
        // SAFETY: loads a bitmap resource from this module; failure returns a null handle.
        let background = unsafe { LoadBitmapW(Some(instance), int_resource(IDB_BITMAP1)) };
        (!background.is_invalid()).then_some(Self { background })
    }
}

impl Drop for WindowState {
    fn drop(&mut self) {
        // SAFETY: the bitmap was created by LoadBitmapW and is not selected into any DC.
        let _ = unsafe { DeleteObject(self.background.into()) };
    }
}

thread_local! {
    // Only touched on the UI thread from the window procedure.
    static STATE: RefCell<Option<WindowState>> = const { RefCell::new(None) };
}

/// Creates the main window and runs the message loop; returns the process exit code.
pub fn run() -> i32 {
    match create_main_window() {
        Ok(()) => message_loop(),
        Err(error) => {
            let text = HSTRING::from(format!("Failed to create the main window.\n{error}"));
            // SAFETY: plain modal message box without an owner.
            unsafe { MessageBoxW(None, &text, w!("Snowshell"), MB_OK | MB_ICONERROR) };
            1
        }
    }
}

fn create_main_window() -> Result<()> {
    // SAFETY: straightforward Win32 calls; every pointer passed refers to live data.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class_name = w!("Snowshell");
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), int_resource(IDI_ICON1))?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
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
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_BORDER,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            WINDOW_WIDTH,
            WINDOW_HEIGHT,
            None,
            Some(menu),
            Some(instance),
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOWDEFAULT);
    }
    Ok(())
}

fn message_loop() -> i32 {
    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread that owns the window.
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
        WM_CREATE => {
            // SAFETY: GetModuleHandleW(None) returns this executable's module handle.
            let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
                return LRESULT(-1);
            };
            match WindowState::load(module.into()) {
                Some(state) => {
                    STATE.set(Some(state));
                    LRESULT(0)
                }
                None => LRESULT(-1),
            }
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            STATE.set(None);
            // SAFETY: posts WM_QUIT to this thread's queue.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling with the arguments we received.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Double-buffered paint of the background bitmap (C++ `WM_PAINT`, minus the text).
fn paint(hwnd: HWND) {
    // Copy the handle out so no RefCell borrow is held while painting.
    let background = STATE.with_borrow(|state| state.as_ref().map(|s| s.background));
    // SAFETY: GDI objects created here are selected out and released before returning;
    // `background` stays alive until WM_DESTROY.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rect = RECT::default();
        if GetClientRect(hwnd, &mut rect).is_ok() {
            let memory = CreateCompatibleDC(Some(hdc));
            let buffer = CreateCompatibleBitmap(hdc, rect.right, rect.bottom);
            let old_buffer = SelectObject(memory, buffer.into());

            if let Some(background) = background {
                let source = CreateCompatibleDC(Some(memory));
                let old_source = SelectObject(source, background.into());
                let _ = BitBlt(memory, 0, 0, rect.right, rect.bottom, Some(source), 0, 0, SRCCOPY);
                SelectObject(source, old_source);
                let _ = DeleteDC(source);
            }

            let _ = BitBlt(hdc, 0, 0, rect.right, rect.bottom, Some(memory), 0, 0, SRCCOPY);
            SelectObject(memory, old_buffer);
            let _ = DeleteObject(buffer.into());
            let _ = DeleteDC(memory);
        }
        let _ = EndPaint(hwnd, &ps);
    }
}
