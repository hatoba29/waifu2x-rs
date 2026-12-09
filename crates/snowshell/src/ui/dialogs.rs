//! Dialogs: custom scale input, conversion progress, file selection and message boxes.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW};
use windows::Win32::UI::Controls::{EM_SETLIMITTEXT, PBM_SETPOS, PBM_SETRANGE32};
use windows::Win32::UI::WindowsAndMessaging::{
    CB_ADDSTRING, CB_ERR, CB_GETCURSEL, CB_SETCURSEL, CreateDialogParamW, DialogBoxParamW, EndDialog, GWLP_USERDATA,
    GetDlgItemTextW, GetWindowLongPtrW, IDCANCEL, IDOK, IDYES, MB_ICONEXCLAMATION, MB_OK, MB_SYSTEMMODAL, MB_YESNO,
    MESSAGEBOX_STYLE, MessageBoxW, SW_SHOW, SendDlgItemMessageW, SetDlgItemTextW, SetWindowLongPtrW, ShowWindow,
    WM_CLOSE, WM_COMMAND, WM_INITDIALOG,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use super::ids::{
    IDC_COMBO1, IDC_EDIT1, IDC_PROGRESS1, IDC_TEXT1, IDD_DIALOG1, IDD_DIALOG2, IDD_DIALOG3, int_resource,
};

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

/// What the custom scale dialog offers.
pub enum ScaleChoice {
    /// Free text (IDD_DIALOG1).
    Text,
    /// Fixed ratios for the Vulkan converters (IDD_DIALOG3).
    List(&'static [&'static str]),
}

struct ScaleDialog<'a> {
    label: &'a str,
    current: &'a str,
    choice: &'a ScaleChoice,
    result: Option<String>,
}

/// Asks for the custom scale ratio. Returns `None` when cancelled. With a list and
/// no selection the current ratio is kept, as in the C++ version.
pub fn custom_scale(
    instance: HINSTANCE,
    owner: HWND,
    label: &str,
    current: &str,
    choice: &ScaleChoice,
) -> Option<String> {
    let template = match choice {
        ScaleChoice::Text => IDD_DIALOG1,
        ScaleChoice::List(_) => IDD_DIALOG3,
    };
    let mut dialog = ScaleDialog {
        label,
        current,
        choice,
        result: None,
    };
    // SAFETY: `dialog` outlives the modal dialog, which only uses it during the call.
    let result = unsafe {
        DialogBoxParamW(
            Some(instance),
            int_resource(template),
            Some(owner),
            Some(scale_dialog_proc),
            LPARAM(&raw mut dialog as isize),
        )
    };
    if result == IDOK.0 as isize { dialog.result } else { None }
}

extern "system" fn scale_dialog_proc(hdlg: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    // SAFETY: GWLP_USERDATA holds the `ScaleDialog` set in WM_INITDIALOG, which lives
    // until DialogBoxParamW returns; the dialog only touches its own controls.
    unsafe {
        match msg {
            WM_INITDIALOG => {
                SetWindowLongPtrW(hdlg, GWLP_USERDATA, lparam.0);
                let dialog = &*(lparam.0 as *const ScaleDialog);
                let _ = SetDlgItemTextW(hdlg, i32::from(IDC_TEXT1), &HSTRING::from(dialog.label));
                match dialog.choice {
                    ScaleChoice::Text => {
                        let _ = SetDlgItemTextW(hdlg, i32::from(IDC_EDIT1), &HSTRING::from(dialog.current));
                        // The C++ version read at most 5 characters.
                        SendDlgItemMessageW(hdlg, i32::from(IDC_EDIT1), EM_SETLIMITTEXT, WPARAM(5), LPARAM(0));
                    }
                    ScaleChoice::List(ratios) => {
                        for (index, ratio) in ratios.iter().enumerate() {
                            let text = HSTRING::from(*ratio);
                            let combo = i32::from(IDC_COMBO1);
                            SendDlgItemMessageW(hdlg, combo, CB_ADDSTRING, WPARAM(0), LPARAM(text.as_ptr() as isize));
                            if *ratio == dialog.current {
                                SendDlgItemMessageW(hdlg, combo, CB_SETCURSEL, WPARAM(index), LPARAM(0));
                            }
                        }
                    }
                }
                1
            }
            WM_COMMAND => match (wparam.0 & 0xFFFF) as i32 {
                id if id == IDOK.0 => {
                    let dialog = &mut *(GetWindowLongPtrW(hdlg, GWLP_USERDATA) as *mut ScaleDialog);
                    dialog.result = Some(match dialog.choice {
                        ScaleChoice::Text => {
                            let mut buffer = [0u16; 16];
                            let length = GetDlgItemTextW(hdlg, i32::from(IDC_EDIT1), &mut buffer) as usize;
                            String::from_utf16_lossy(&buffer[..length])
                        }
                        ScaleChoice::List(ratios) => {
                            let selection =
                                SendDlgItemMessageW(hdlg, i32::from(IDC_COMBO1), CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                            match usize::try_from(selection).ok().and_then(|i| ratios.get(i)) {
                                Some(ratio) if selection != CB_ERR as isize => (*ratio).to_owned(),
                                _ => dialog.current.to_owned(),
                            }
                        }
                    });
                    let _ = EndDialog(hdlg, IDOK.0 as isize);
                    1
                }
                id if id == IDCANCEL.0 => {
                    let _ = EndDialog(hdlg, IDCANCEL.0 as isize);
                    1
                }
                _ => 0,
            },
            WM_CLOSE => {
                let _ = EndDialog(hdlg, IDCANCEL.0 as isize);
                1
            }
            _ => 0,
        }
    }
}

/// Creates the modeless progress dialog (IDD_DIALOG2). `proc` handles its messages.
pub fn create_progress(
    instance: HINSTANCE,
    owner: HWND,
    proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> isize,
) -> Option<HWND> {
    // SAFETY: creates a dialog from this module's resources.
    let dialog = unsafe {
        CreateDialogParamW(
            Some(instance),
            int_resource(IDD_DIALOG2),
            Some(owner),
            Some(proc),
            LPARAM(0),
        )
    };
    let dialog = dialog.ok()?;
    // SAFETY: `dialog` was just created.
    unsafe {
        let _ = SetDlgItemTextW(dialog, i32::from(IDC_TEXT1), &HSTRING::from("In queue: 0"));
        let _ = ShowWindow(dialog, SW_SHOW);
    }
    Some(dialog)
}

/// Shows `completed / total` in the progress dialog.
pub fn update_progress(dialog: HWND, completed: usize, total: usize) {
    let text = HSTRING::from(format!("In queue: {completed}/{total}"));
    // SAFETY: messages to the dialog's own controls.
    unsafe {
        let _ = SetDlgItemTextW(dialog, i32::from(IDC_TEXT1), &text);
        let progress = i32::from(IDC_PROGRESS1);
        SendDlgItemMessageW(dialog, progress, PBM_SETRANGE32, WPARAM(0), LPARAM(total as isize));
        SendDlgItemMessageW(dialog, progress, PBM_SETPOS, WPARAM(completed), LPARAM(0));
    }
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
