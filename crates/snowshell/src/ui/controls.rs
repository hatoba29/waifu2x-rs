//! Drop-down lists and text boxes of the settings panel, in the dark theme.
//!
//! The drop-down lists are native combo boxes (keyboard, accessibility and the list
//! itself come from Windows). Their closed face is painted here through a subclass,
//! and the list items are owner-drawn by the main window with [`draw_item`].
//! Text boxes are borderless edit controls inside a frame the main window draws.

use std::ffi::c_void;

use snowshell_core::panel::Choices;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DT_LEFT, DT_RIGHT, DeleteDC, EndPaint, HFONT,
    InvalidateRect, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    CB_SETMINVISIBLE, DRAWITEMSTRUCT, EM_SETLIMITTEXT, EM_SETMARGINS, MEASUREITEMSTRUCT, ODS_COMBOBOXEDIT,
    ODS_SELECTED, ODT_COMBOBOX,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CB_ADDSTRING, CB_GETCURSEL, CB_GETDROPPEDSTATE, CB_GETITEMDATA, CB_GETLBTEXT, CB_GETLBTEXTLEN, CB_RESETCONTENT,
    CB_SETCURSEL, CB_SETITEMDATA, CB_SETITEMHEIGHT, CBS_DROPDOWNLIST, CBS_HASSTRINGS, CBS_OWNERDRAWFIXED,
    CreateWindowExW, ES_AUTOHSCROLL, GetClientRect, GetWindowRect, HMENU, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW,
    SetWindowPos, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ERASEBKGND, WM_GETFONT, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT,
    WM_SETFONT, WS_CHILD, WS_TABSTOP, WS_VSCROLL,
};
use windows::core::{HSTRING, w};

use super::paint::{fill, round_rect, text};
use super::theme::{self, GdiObject, chevron_font, glyph, scale};

/// Items shown at once in an open list (more scroll).
const VISIBLE_ITEMS: usize = 12;
/// `EC_LEFTMARGIN | EC_RIGHTMARGIN`.
const EDIT_MARGINS: usize = 0x3;

/// Creates a hidden drop-down list with the control ID `id`.
pub fn create_combo(parent: HWND, instance: HINSTANCE, id: u16) -> windows::core::Result<HWND> {
    let style = WS_CHILD
        | WS_TABSTOP
        | WS_VSCROLL
        | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32);
    // SAFETY: creates a child of our window and subclasses it; the subclass is
    // removed again on WM_NCDESTROY.
    unsafe {
        let combo = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("COMBOBOX"),
            None,
            style,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(usize::from(id) as *mut c_void)),
            Some(instance),
            None,
        )?;
        let _ = SetWindowSubclass(combo, Some(combo_proc), 0, 0);
        SendMessageW(combo, CB_SETMINVISIBLE, Some(WPARAM(VISIBLE_ITEMS)), None);
        Ok(combo)
    }
}

/// Creates a hidden borderless text box with the control ID `id`.
pub fn create_edit(parent: HWND, instance: HINSTANCE, id: u16, limit: usize) -> windows::core::Result<HWND> {
    // SAFETY: creates a child of our window.
    unsafe {
        let edit = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            None,
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(usize::from(id) as *mut c_void)),
            Some(instance),
            None,
        )?;
        SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(limit)), None);
        Ok(edit)
    }
}

pub fn set_font(control: HWND, font: HFONT) {
    // SAFETY: plain message to a child control; the font outlives it or is
    // replaced before being deleted.
    unsafe {
        SendMessageW(control, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        // Edit controls reset their margins on WM_SETFONT.
        SendMessageW(control, EM_SETMARGINS, Some(WPARAM(EDIT_MARGINS)), Some(LPARAM(0)));
    }
}

/// Moves a drop-down list onto `frame`, with list items `item_height` high.
pub fn place_combo(combo: HWND, frame: &RECT, item_height: i32) {
    let height = frame.bottom - frame.top;
    let list_height = item_height * VISIBLE_ITEMS as i32 + 2;
    // SAFETY: messages and placement of a child control.
    unsafe {
        SendMessageW(
            combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM(0)),
            Some(LPARAM(item_height as isize)),
        );
        // The closed height is the selection field plus a border the control adds;
        // measure that border instead of assuming it.
        let mut field = height - 6;
        for _ in 0..2 {
            SendMessageW(
                combo,
                CB_SETITEMHEIGHT,
                Some(WPARAM(usize::MAX)),
                Some(LPARAM(field as isize)),
            );
            let _ = SetWindowPos(
                combo,
                None,
                frame.left,
                frame.top,
                frame.right - frame.left,
                height + list_height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let mut actual = RECT::default();
            let _ = GetWindowRect(combo, &mut actual);
            let error = actual.bottom - actual.top - height;
            if error == 0 {
                break;
            }
            field -= error;
        }
    }
}

/// Puts a text box inside `frame`, vertically centered for `line_height`.
pub fn place_edit(edit: HWND, frame: &RECT, padding: i32, line_height: i32) {
    let top = frame.top + (frame.bottom - frame.top - line_height) / 2;
    // SAFETY: placement of a child control.
    let _ = unsafe {
        SetWindowPos(
            edit,
            None,
            frame.left + padding,
            top,
            frame.right - frame.left - 2 * padding,
            line_height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

/// Replaces the items of a drop-down list.
pub fn set_items(combo: HWND, choices: &Choices) {
    // SAFETY: messages to a child combo box with strings that outlive each call.
    unsafe {
        SendMessageW(combo, CB_RESETCONTENT, None, None);
        for (text, value) in &choices.items {
            let text = HSTRING::from(text.as_str());
            let index = SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(text.as_ptr() as isize))).0;
            if let Ok(index) = usize::try_from(index) {
                SendMessageW(
                    combo,
                    CB_SETITEMDATA,
                    Some(WPARAM(index)),
                    Some(LPARAM(*value as isize)),
                );
            }
        }
    }
}

/// Selects the item at `index`, or none.
pub fn select(combo: HWND, index: Option<usize>) {
    // SAFETY: message to a child combo box; -1 clears the selection.
    unsafe {
        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index.unwrap_or(usize::MAX))), None);
    }
}

/// Value of the selected item.
pub fn selected_value(combo: HWND) -> Option<i32> {
    // SAFETY: messages to a child combo box.
    unsafe {
        let index = usize::try_from(SendMessageW(combo, CB_GETCURSEL, None, None).0).ok()?;
        Some(SendMessageW(combo, CB_GETITEMDATA, Some(WPARAM(index)), None).0 as i32)
    }
}

pub fn is_dropped(combo: HWND) -> bool {
    // SAFETY: message to a combo box.
    unsafe { SendMessageW(combo, CB_GETDROPPEDSTATE, None, None).0 != 0 }
}

fn item_text(combo: HWND, index: usize) -> String {
    // SAFETY: the buffer is sized from CB_GETLBTEXTLEN plus the terminator.
    unsafe {
        let Ok(length) = usize::try_from(SendMessageW(combo, CB_GETLBTEXTLEN, Some(WPARAM(index)), None).0) else {
            return String::new();
        };
        let mut buffer = vec![0u16; length + 1];
        let copied = SendMessageW(
            combo,
            CB_GETLBTEXT,
            Some(WPARAM(index)),
            Some(LPARAM(buffer.as_mut_ptr() as isize)),
        )
        .0;
        let copied = usize::try_from(copied).unwrap_or(0).min(length);
        String::from_utf16_lossy(&buffer[..copied])
    }
}

/// `WM_MEASUREITEM` of a drop-down list: item and selection field heights.
pub fn measure_item(item: &mut MEASUREITEMSTRUCT, item_height: i32, field_height: i32) {
    if item.CtlType == ODT_COMBOBOX {
        let height = if item.itemID == u32::MAX {
            field_height
        } else {
            item_height
        };
        item.itemHeight = height.max(1) as u32;
    }
}

/// `WM_DRAWITEM` of a drop-down list. The closed face is painted by the subclass,
/// so a request for it only schedules a repaint.
pub fn draw_item(item: &DRAWITEMSTRUCT, dpi: u32) {
    if item.CtlType != ODT_COMBOBOX {
        return;
    }
    // SAFETY: the DC and rectangle come from the control for this call.
    unsafe {
        if item.itemState.0 & ODS_COMBOBOXEDIT.0 != 0 {
            let _ = InvalidateRect(Some(item.hwndItem), None, false);
            return;
        }
        let selected = item.itemState.0 & ODS_SELECTED.0 != 0;
        fill(
            item.hDC,
            &item.rcItem,
            if selected { theme::LINE } else { theme::INPUT },
        );
        if item.itemID == u32::MAX {
            return;
        }
        SetBkMode(item.hDC, TRANSPARENT);
        let font = HFONT(SendMessageW(item.hwndItem, WM_GETFONT, None, None).0 as *mut c_void);
        let mut rect = item.rcItem;
        rect.left += scale(10, dpi);
        let color = if selected { theme::BRIGHT } else { theme::FG };
        text(
            item.hDC,
            font,
            &item_text(item.hwndItem, item.itemID as usize),
            rect,
            color,
            DT_LEFT,
        );
    }
}

/// Subclass of the drop-down lists: paints the closed face and ignores the mouse
/// wheel while closed, so scrolling the panel never changes a setting.
unsafe extern "system" fn combo_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: called by comctl32 for our subclassed combo box.
    unsafe {
        match msg {
            WM_PAINT => {
                paint_combo(hwnd);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEWHEEL if !is_dropped(hwnd) => LRESULT(0),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(combo_proc), 0);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

/// # Safety
/// `combo` must be one of our drop-down lists, during its WM_PAINT.
unsafe fn paint_combo(combo: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(combo, &mut ps);
        let mut rect = RECT::default();
        if GetClientRect(combo, &mut rect).is_ok() {
            let memory = CreateCompatibleDC(Some(hdc));
            let buffer = GdiObject(CreateCompatibleBitmap(hdc, rect.right, rect.bottom));
            let old_buffer = SelectObject(memory, buffer.0.into());
            SetBkMode(memory, TRANSPARENT);

            let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(combo);
            let px = |value: i32| scale(value, dpi);
            let enabled = IsWindowEnabled(combo).as_bool();
            let focused = GetFocus() == combo || is_dropped(combo);
            fill(memory, &rect, theme::PANEL);
            let border = if focused { theme::BLUE } else { theme::EDGE };
            round_rect(memory, &rect, px(6), Some(theme::INPUT), Some(border));

            let color = if enabled { theme::FG } else { theme::DIM };
            let mut inner = RECT {
                left: rect.left + px(10),
                right: rect.right - px(10),
                ..rect
            };
            text(memory, chevron_font(), glyph::CHEVRON_DOWN, inner, color, DT_RIGHT);
            inner.right -= px(20);
            let index = SendMessageW(combo, CB_GETCURSEL, None, None).0;
            if let Ok(index) = usize::try_from(index) {
                let font = HFONT(SendMessageW(combo, WM_GETFONT, None, None).0 as *mut c_void);
                text(
                    memory,
                    font,
                    &item_text(combo, index),
                    inner,
                    color,
                    DT_LEFT | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS,
                );
            }

            let _ = BitBlt(hdc, 0, 0, rect.right, rect.bottom, Some(memory), 0, 0, SRCCOPY);
            SelectObject(memory, old_buffer);
            let _ = DeleteDC(memory);
        }
        let _ = EndPaint(combo, &ps);
    }
}
