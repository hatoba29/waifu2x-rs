//! Message boxes and file selection.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONEXCLAMATION, MB_OK, MB_SYSTEMMODAL, MB_YESNO, MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Shows a message box; returns whether the user answered "Yes".
pub fn message_box(owner: Option<HWND>, text: &str, title: &str, style: MESSAGEBOX_STYLE) -> bool {
    // SAFETY: both strings are valid for the call.
    unsafe { MessageBoxW(owner, &HSTRING::from(text), &HSTRING::from(title), style) == IDYES }
}

/// Yes/No question with the warning icon, as the C++ confirmations.
pub fn confirm(owner: HWND, text: &str, title: &str) -> bool {
    message_box(Some(owner), text, title, MB_YESNO | MB_ICONEXCLAMATION | MB_SYSTEMMODAL)
}

pub fn inform(owner: HWND, text: &str, title: &str) {
    message_box(Some(owner), text, title, MB_OK);
}

/// Filter of the C++ version (formats OpenCV and the ncnn converters read).
const IMAGE_FILTER: &str = "Supported Image Files\0*.bmp;*.dib;*.jpg;*.jpeg;*.jpe;*.jpf;*.jpx;*.jp2;*.j2c;*.j2k;\
*.jpc;*.jps;*.png;*.webp;*.pbm;*.pgm;*.ppm;*.pnm;*.pfm;*.pxm;*.pam;*.sr;*.ras;*.tif;*.tiff;*.exr;*.hdr;*.pic\0\
All Files\0*.*\0\0";

/// Asks for one image file.
pub fn open_image(owner: HWND) -> Option<OsString> {
    let filter: Vec<u16> = IMAGE_FILTER.encode_utf16().collect();
    let mut file = vec![0u16; 32_768];
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    // SAFETY: the buffers outlive the modal call.
    if !unsafe { GetOpenFileNameW(&mut ofn) }.as_bool() {
        return None;
    }
    let length = file.iter().position(|&c| c == 0).unwrap_or(file.len());
    Some(OsString::from_wide(&file[..length]))
}
