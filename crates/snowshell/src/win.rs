//! Small Win32 helpers shared by the platform modules.

use std::io;

use snowshell_core::failure::LocalTime;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::HRESULT;

/// `ERROR_GEN_FAILURE`, used when an I/O error carries no Windows error code.
const ERROR_GEN_FAILURE: u32 = 31;

/// System message for a Windows error code, without the trailing line break.
pub fn error_text(code: u32) -> String {
    // HRESULT_FROM_WIN32
    let hresult = HRESULT((0x8007_0000 | (code & 0xFFFF)) as i32);
    let message = hresult.message();
    let message = message.trim_end();
    if message.is_empty() {
        "Unknown Windows error".to_owned()
    } else {
        message.to_owned()
    }
}

/// Windows error code of an I/O error.
pub fn os_error(error: &io::Error) -> u32 {
    error.raw_os_error().map_or(ERROR_GEN_FAILURE, |code| code as u32)
}

/// Current local time.
pub fn local_time() -> LocalTime {
    // SAFETY: GetLocalTime only fills a struct.
    let time = unsafe { GetLocalTime() };
    LocalTime {
        year: time.wYear,
        month: time.wMonth,
        day: time.wDay,
        hour: time.wHour,
        minute: time.wMinute,
        second: time.wSecond,
    }
}
