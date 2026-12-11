//! Main window drawing and layout (C++ `WM_PAINT`).
//!
//! Positions and sizes are in pixels at 96 DPI and scaled with [`scale`] to the
//! window's DPI, so the window stays sharp on high-DPI monitors.

use snowshell_core::converter::ConverterKind;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_WINDOW, COLOR_WINDOWTEXT, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontW, DEFAULT_CHARSET, DeleteDC, DeleteObject, EndPaint, FF_MODERN, FW_BOLD, FillRect,
    GetSysColor, GetSysColorBrush, HDC, HFONT, HGDIOBJ, OUT_OUTLINE_PRECIS, PAINTSTRUCT, SRCCOPY, SelectObject,
    SetBkMode, SetTextAlign, SetTextColor, TA_CENTER, TA_LEFT, TA_RIGHT, TA_TOP, TEXT_ALIGN_OPTIONS, TRANSPARENT,
    TextOutW, VARIABLE_PITCH,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::w;

/// The DPI that layout values are given in.
pub const BASE_DPI: u32 = 96;

/// Client area size.
pub const CLIENT_WIDTH: i32 = 516;
pub const CLIENT_HEIGHT: i32 = 314;

/// Output format combo box: left, top, width, and height including its drop-down list.
pub const FORMAT_BOX: (i32, i32, i32, i32) = (440, 283, 67, 120);

const LARGE_FONT_HEIGHT: i32 = 35;
const SMALL_FONT_HEIGHT: i32 = 15;
/// Top of the drag-and-drop hint.
const HINT_TOP: i32 = 40;
/// Top of the first settings row and the distance between rows.
const ROW_TOP: i32 = 133;
const ROW_HEIGHT: i32 = 33;
const MARGIN: i32 = 7;
/// Arrow pointing at the format box.
const ARROW: (i32, i32) = (410, 288);

/// Converts a 96-DPI length to `dpi`.
pub fn scale(value: i32, dpi: u32) -> i32 {
    let dpi = i64::from(dpi);
    ((i64::from(value) * dpi + i64::from(BASE_DPI) / 2) / i64::from(BASE_DPI)) as i32
}

/// A GDI object deleted on drop.
pub struct GdiObject<T: Into<HGDIOBJ> + Copy>(pub T);

impl<T: Into<HGDIOBJ> + Copy> Drop for GdiObject<T> {
    fn drop(&mut self) {
        // SAFETY: the object is owned here and no longer selected into a DC.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

/// Fonts for the hint and settings rows and for the small labels (and the format
/// combo box), sized for one DPI.
pub struct Fonts {
    pub large: GdiObject<HFONT>,
    pub small: GdiObject<HFONT>,
}

impl Fonts {
    pub fn new(dpi: u32) -> Self {
        let font = |height: i32| {
            // SAFETY: creates a font object from constant parameters.
            GdiObject(unsafe {
                CreateFontW(
                    scale(height, dpi),
                    0,
                    0,
                    0,
                    FW_BOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_OUTLINE_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    u32::from(VARIABLE_PITCH.0) | u32::from(FF_MODERN.0),
                    w!("Malgun Gothic"),
                )
            })
        };
        Self {
            large: font(LARGE_FONT_HEIGHT),
            small: font(SMALL_FONT_HEIGHT),
        }
    }
}

/// Everything drawn on the window, copied out of the app state before painting.
pub struct Scene {
    pub dpi: u32,
    pub large_font: HFONT,
    pub small_font: HFONT,
    /// Drag-and-drop hint at the top.
    pub hint: String,
    /// The five `(title, value)` rows.
    pub rows: [(String, String); 5],
    /// Value column, in units of 12.5 pixels (language files' `INT_TEXT_TAB`).
    pub text_tab: i32,
    pub converter: Option<ConverterKind>,
}

/// Paints the window; with no scene (state unavailable) only validates it.
pub fn paint(hwnd: HWND, scene: Option<&Scene>) {
    // SAFETY: GDI objects created here are selected out and deleted before returning;
    // the scene's handles stay alive while the app state exists.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rect = RECT::default();
        if let (Some(scene), Ok(())) = (scene, GetClientRect(hwnd, &mut rect)) {
            let memory = CreateCompatibleDC(Some(hdc));
            let buffer = GdiObject(CreateCompatibleBitmap(hdc, rect.right, rect.bottom));
            let old_buffer = SelectObject(memory, buffer.0.into());
            draw(memory, &rect, scene);
            let _ = BitBlt(hdc, 0, 0, rect.right, rect.bottom, Some(memory), 0, 0, SRCCOPY);
            SelectObject(memory, old_buffer);
            let _ = DeleteDC(memory);
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

/// # Safety
/// `hdc` must be a valid memory DC and the scene's handles valid GDI objects.
unsafe fn draw(hdc: HDC, rect: &RECT, scene: &Scene) {
    let px = |value: i32| scale(value, scene.dpi);
    unsafe {
        FillRect(hdc, rect, GetSysColorBrush(COLOR_WINDOW));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, windows::Win32::Foundation::COLORREF(GetSysColor(COLOR_WINDOWTEXT)));

        let old_font = SelectObject(hdc, scene.large_font.into());
        text(hdc, TA_CENTER, rect.right / 2, px(HINT_TOP), &scene.hint);
        let value_x = px((f64::from(scene.text_tab) * 12.5) as i32 + MARGIN);
        for (row, (title, value)) in scene.rows.iter().enumerate() {
            let y = px(ROW_TOP + ROW_HEIGHT * row as i32);
            text(hdc, TA_LEFT, px(MARGIN), y, title);
            text(hdc, TA_LEFT, value_x, y, value);
        }

        SelectObject(hdc, scene.small_font.into());
        if let Some(converter) = scene.converter {
            text(hdc, TA_RIGHT, rect.right - px(MARGIN), px(2), converter.display_name());
        }
        text(hdc, TA_LEFT, px(ARROW.0), px(ARROW.1), " =▶");
        SelectObject(hdc, old_font);
    }
}

/// # Safety
/// `hdc` must be a valid DC.
unsafe fn text(hdc: HDC, align: TEXT_ALIGN_OPTIONS, x: i32, y: i32, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        SetTextAlign(hdc, align | TA_TOP);
        let _ = TextOutW(hdc, x, y, &wide);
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
}
