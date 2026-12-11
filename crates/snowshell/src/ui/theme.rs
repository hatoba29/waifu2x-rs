//! One Dark colors, fonts and the dark-mode switches of the window frame and menus.
//!
//! Lengths are in pixels at 96 DPI and scaled with [`scale`].

use std::cell::Cell;

use snowshell_core::locale::Language;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
    DeleteDC, DeleteObject, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, GetTextFaceW, HBRUSH, HFONT, HGDIOBJ, OUT_OUTLINE_PRECIS,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOW};
use windows::core::{HSTRING, PCSTR, w};

/// The DPI that layout values are given in.
pub const BASE_DPI: u32 = 96;

/// Converts a 96-DPI length to `dpi`.
pub fn scale(value: i32, dpi: u32) -> i32 {
    let dpi = i64::from(dpi);
    ((i64::from(value) * dpi + i64::from(BASE_DPI) / 2) / i64::from(BASE_DPI)) as i32
}

const fn rgb(value: u32) -> COLORREF {
    // 0xRRGGBB to COLORREF's 0x00BBGGRR.
    COLORREF(((value & 0xFF) << 16) | (value & 0xFF00) | ((value >> 16) & 0xFF))
}

/// Window background (drop area).
pub const BG: COLORREF = rgb(0x282c34);
/// Title bar, settings bar and panel.
pub const PANEL: COLORREF = rgb(0x21252b);
/// Drop-down lists and text boxes.
pub const INPUT: COLORREF = rgb(0x1e2227);
/// Separators between areas.
pub const EDGE: COLORREF = rgb(0x181a1f);
/// Borders of the drop area and of inputs.
pub const LINE: COLORREF = rgb(0x3e4451);
/// Drop area while files are dragged over it (a blue tint of `BG`).
pub const DROP_TINT: COLORREF = rgb(0x2c3542);
/// Hovered buttons and the selected list item.
pub const HOVER: COLORREF = rgb(0x2c313a);
pub const FG: COLORREF = rgb(0xabb2bf);
pub const DIM: COLORREF = rgb(0x5c6370);
/// Inactive tabs.
pub const MUTED: COLORREF = rgb(0x7f8796);
pub const BRIGHT: COLORREF = rgb(0xd7dae0);
pub const LABEL: COLORREF = rgb(0x9da5b4);
pub const BLUE: COLORREF = rgb(0x61afef);
/// Primary buttons under the mouse and pressed.
pub const BLUE_HOVER: COLORREF = rgb(0x7dbdf2);
pub const BLUE_PRESSED: COLORREF = rgb(0x4d9bdb);
pub const YELLOW: COLORREF = rgb(0xe5c07b);
pub const RED: COLORREF = rgb(0xe06c75);
/// Close button background on hover.
pub const CLOSE_HOVER: COLORREF = rgb(0xc4434e);
pub const WHITE: COLORREF = rgb(0xffffff);

/// Icon font glyphs (Segoe Fluent Icons / Segoe MDL2 Assets share these code points).
pub mod glyph {
    pub const MINIMIZE: &str = "\u{E921}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const CHEVRON_UP: &str = "\u{E70E}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const PICTURE: &str = "\u{EB9F}";
    pub const ARROW_UP: &str = "\u{E74A}";
    pub const INFO: &str = "\u{E946}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const ERROR: &str = "\u{EA39}";
}

/// A GDI object deleted on drop.
pub struct GdiObject<T: Into<HGDIOBJ> + Copy>(pub T);

impl<T: Into<HGDIOBJ> + Copy> Drop for GdiObject<T> {
    fn drop(&mut self) {
        // SAFETY: the object is owned here and no longer selected into a DC.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

thread_local! {
    /// Background of the drop-down lists and text boxes (`WM_CTLCOLOR*`). Created
    /// once and kept for the life of the process.
    static INPUT_BRUSH: HBRUSH = {
        // SAFETY: creates a brush from a constant color.
        unsafe { CreateSolidBrush(INPUT) }
    };
}

pub fn input_brush() -> HBRUSH {
    INPUT_BRUSH.with(|brush| *brush)
}

/// Every font of the window for one DPI and language.
pub struct Fonts {
    /// Labels, list items and text boxes.
    pub body: GdiObject<HFONT>,
    /// Title bar, summary and tabs.
    pub small: GdiObject<HFONT>,
    /// Settings bar title.
    pub strong: GdiObject<HFONT>,
    /// Main line of the drop area.
    pub title: GdiObject<HFONT>,
    /// Caption buttons and chevrons.
    pub icon_small: GdiObject<HFONT>,
    /// Settings gear.
    pub icon: GdiObject<HFONT>,
    /// Message dialog icons.
    pub icon_medium: GdiObject<HFONT>,
    /// Picture in the drop area.
    pub icon_large: GdiObject<HFONT>,
    pub icon_badge: GdiObject<HFONT>,
}

thread_local! {
    /// Chevron font of the drop-down lists, which paint themselves (see controls.rs).
    static CHEVRON_FONT: Cell<HFONT> = const { Cell::new(HFONT(std::ptr::null_mut())) };
}

/// The chevron font of the main window's [`Fonts`].
pub fn chevron_font() -> HFONT {
    CHEVRON_FONT.with(Cell::get)
}

/// Makes the drop-down lists use `fonts`. They must stay alive until replaced.
pub fn set_chevron_font(fonts: &Fonts) {
    CHEVRON_FONT.with(|font| font.set(fonts.icon_small.0));
}

impl Fonts {
    pub fn new(dpi: u32, language: Language) -> Self {
        let face = HSTRING::from(text_face(language));
        let icons = HSTRING::from(icon_face());
        let font = |height: i32, weight: i32, face: &HSTRING| {
            // SAFETY: creates a font object from constant parameters.
            GdiObject(unsafe {
                CreateFontW(
                    -scale(height, dpi),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_OUTLINE_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    face,
                )
            })
        };
        let normal = FW_NORMAL.0 as i32;
        let semibold = FW_SEMIBOLD.0 as i32;
        Self {
            body: font(13, normal, &face),
            small: font(12, normal, &face),
            strong: font(13, semibold, &face),
            title: font(17, semibold, &face),
            icon_small: font(10, normal, &icons),
            icon: font(15, normal, &icons),
            icon_medium: font(28, normal, &icons),
            icon_large: font(52, normal, &icons),
            icon_badge: font(13, FW_BOLD.0 as i32, &icons),
        }
    }
}

/// UI font of each language: CJK text looks best in the font made for it.
fn text_face(language: Language) -> &'static str {
    match language.file_name() {
        "Korean.ini" => "Malgun Gothic",
        "Japanese.ini" => "Yu Gothic UI",
        "Chinese.ini" => "Microsoft YaHei UI",
        _ => "Segoe UI",
    }
}

/// "Segoe Fluent Icons" (Windows 11), else "Segoe MDL2 Assets" (Windows 10).
fn icon_face() -> &'static str {
    const FLUENT: &str = "Segoe Fluent Icons";
    // SAFETY: a temporary font is selected into a memory DC to read the face GDI
    // matched, then everything is released.
    let found = unsafe {
        let font = GdiObject(CreateFontW(
            -16,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_OUTLINE_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe Fluent Icons"),
        ));
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, font.0.into());
        let mut name = [0u16; 64];
        let length = GetTextFaceW(dc, Some(&mut name));
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let length = usize::try_from(length).unwrap_or(0).min(name.len());
        String::from_utf16_lossy(&name[..length]).trim_end_matches('\0') == FLUENT
    };
    if found { FLUENT } else { "Segoe MDL2 Assets" }
}

/// Dark frame on Windows 11: rounded corners, a dark border and a dark system
/// frame where Windows still shows one (e.g. Alt+Tab thumbnails).
pub fn style_window(hwnd: HWND) {
    let dark: i32 = 1;
    let corner = DWMWCP_ROUND;
    let border = EDGE;
    // SAFETY: attributes of our own window; older Windows versions reject the newer
    // ones, which is harmless.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corner).cast(),
            size_of_val(&corner) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border).cast(),
            size_of_val(&border) as u32,
        );
    }
}

/// Makes the popup menus of this process dark.
///
/// Windows has no documented switch for this. Since Windows 10 1903 (build 18362)
/// uxtheme.dll exports `SetPreferredAppMode` as ordinal 135 and `FlushMenuThemes` as
/// ordinal 136, which Explorer and Notepad use; older versions are left alone
/// because the ordinals meant something else there.
pub fn enable_dark_menus() {
    const MIN_BUILD: u32 = 18362;
    const FORCE_DARK: i32 = 2;
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: fills a correctly sized structure. The manifest declares Windows 10
    // support, so the real version is reported.
    if unsafe { GetVersionExW(&mut version) }.is_err()
        || version.dwMajorVersion < 10
        || version.dwBuildNumber < MIN_BUILD
    {
        return;
    }
    // SAFETY: uxtheme.dll stays loaded for the process (it is never freed); the
    // ordinals have these signatures on the builds checked above.
    unsafe {
        let Ok(uxtheme) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return;
        };
        let ordinal = |n: usize| GetProcAddress(uxtheme, PCSTR(std::ptr::without_provenance(n)));
        if let Some(set_mode) = ordinal(135) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            set_mode(FORCE_DARK);
        }
        if let Some(flush) = ordinal(136) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_lengths() {
        assert_eq!(scale(35, 96), 35);
        assert_eq!(scale(35, 120), 44);
        assert_eq!(scale(35, 144), 53);
        assert_eq!(scale(516, 192), 1032);
    }

    #[test]
    fn converts_colors() {
        assert_eq!(rgb(0x61afef), COLORREF(0x00ef_af61));
    }
}
