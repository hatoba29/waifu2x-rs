//! Main window drawing (C++ `WM_PAINT`).

use snowshell_core::converter::ConverterKind;
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLIP_STROKE_PRECIS, COLOR_WINDOW, COLOR_WINDOWTEXT, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateFontW, DeleteDC, DeleteObject, EndPaint, FF_MODERN, FW_BOLD, FillRect, GetSysColor, GetSysColorBrush,
    HANGEUL_CHARSET, HDC, HFONT, HGDIOBJ, OUT_OUTLINE_PRECIS, PAINTSTRUCT, PROOF_QUALITY, SRCCOPY, SelectObject,
    SetBkMode, SetTextAlign, SetTextColor, TA_CENTER, TA_LEFT, TA_TOP, TEXT_ALIGN_OPTIONS, TRANSPARENT, TextOutW,
    VARIABLE_PITCH,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::w;

/// Top of the drag-and-drop hint.
const HINT_TOP: i32 = 40;
/// Top of the first settings row and the distance between rows.
const ROW_TOP: i32 = 133;
const ROW_HEIGHT: i32 = 33;

/// A GDI object deleted on drop.
pub struct GdiObject<T: Into<HGDIOBJ> + Copy>(pub T);

impl<T: Into<HGDIOBJ> + Copy> Drop for GdiObject<T> {
    fn drop(&mut self) {
        // SAFETY: the object is owned here and no longer selected into a DC.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

/// Fonts used for the settings rows and the small labels (and the format combo box).
pub struct Fonts {
    pub large: GdiObject<HFONT>,
    pub small: GdiObject<HFONT>,
}

impl Fonts {
    pub fn new() -> Self {
        let font = |height: i32| {
            // SAFETY: creates a font object from constant parameters.
            GdiObject(unsafe {
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    FW_BOLD.0 as i32,
                    0,
                    0,
                    0,
                    HANGEUL_CHARSET,
                    OUT_OUTLINE_PRECIS,
                    CLIP_STROKE_PRECIS,
                    PROOF_QUALITY,
                    u32::from(VARIABLE_PITCH.0) | u32::from(FF_MODERN.0),
                    w!("Malgun Gothic"),
                )
            })
        };
        Self {
            large: font(35),
            small: font(15),
        }
    }
}

/// Everything drawn on the window, copied out of the app state before painting.
pub struct Scene {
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
    unsafe {
        FillRect(hdc, rect, GetSysColorBrush(COLOR_WINDOW));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, COLORREF(GetSysColor(COLOR_WINDOWTEXT)));
        let old_font = SelectObject(hdc, scene.large_font.into());
        text(hdc, TA_CENTER, rect.right / 2, HINT_TOP, &scene.hint);
        let value_x = (f64::from(scene.text_tab) * 12.5 + 7.0) as i32;
        for (row, (title, value)) in scene.rows.iter().enumerate() {
            let y = ROW_TOP + ROW_HEIGHT * row as i32;
            text(hdc, TA_LEFT, 7, y, title);
            text(hdc, TA_LEFT, value_x, y, value);
        }

        SelectObject(hdc, scene.small_font.into());
        if let Some(converter) = scene.converter {
            // Positions of the C++ version, which right-aligns the names by hand.
            let x = match converter {
                ConverterKind::Cpp => 375,
                ConverterKind::Caffe => 430,
                ConverterKind::Vulkan => 385,
                ConverterKind::Cugan => 405,
                ConverterKind::Esrgan => 400,
            };
            text(hdc, TA_LEFT, x, 2, converter.display_name());
        }
        // Arrow pointing at the output format box.
        text(hdc, TA_LEFT, 410, 288, " =▶");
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
