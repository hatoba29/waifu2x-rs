//! Main window drawing: background bitmap and outlined text (C++ `WM_PAINT`).

use snowshell_core::converter::ConverterKind;
use snowshell_core::locale::Background;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLIP_STROKE_PRECIS, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, DeleteDC,
    DeleteObject, EndPaint, FF_MODERN, FW_BOLD, HANGEUL_CHARSET, HBITMAP, HDC, HFONT, HGDIOBJ, LoadBitmapW,
    OUT_OUTLINE_PRECIS, PAINTSTRUCT, PROOF_QUALITY, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    TextOutW, VARIABLE_PITCH,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::w;

use super::ids::{IDB_BITMAP1, IDB_BITMAP2, IDB_BITMAP3, IDB_BITMAP4, IDB_BITMAP5, int_resource};

const TEXT_COLOR: COLORREF = rgb(0xef, 0xef, 0xef);
const BORDER_COLOR: COLORREF = rgb(0x21, 0x21, 0x21);
/// Top of the first settings row and the distance between rows.
const ROW_TOP: i32 = 133;
const ROW_HEIGHT: i32 = 33;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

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

/// Loads the background for a language. The C++ version forgot the Portuguese
/// bitmap at startup and only used it after switching languages.
pub fn load_background(instance: HINSTANCE, background: Background) -> Option<GdiObject<HBITMAP>> {
    let id = match background {
        Background::Default => IDB_BITMAP1,
        Background::Korean => IDB_BITMAP2,
        Background::Japanese => IDB_BITMAP3,
        Background::Chinese => IDB_BITMAP4,
        Background::Portuguese => IDB_BITMAP5,
    };
    // SAFETY: loads a bitmap resource of this module; failure returns a null handle.
    let bitmap = unsafe { LoadBitmapW(Some(instance), int_resource(id)) };
    (!bitmap.is_invalid()).then_some(GdiObject(bitmap))
}

/// Everything drawn on the window, copied out of the app state before painting.
pub struct Scene {
    pub background: HBITMAP,
    pub large_font: HFONT,
    pub small_font: HFONT,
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
        let source = CreateCompatibleDC(Some(hdc));
        let old_source = SelectObject(source, scene.background.into());
        let _ = BitBlt(hdc, 0, 0, rect.right, rect.bottom, Some(source), 0, 0, SRCCOPY);
        SelectObject(source, old_source);
        let _ = DeleteDC(source);

        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, TEXT_COLOR);
        let old_font = SelectObject(hdc, scene.large_font.into());
        let value_x = (f64::from(scene.text_tab) * 12.5 + 7.0) as i32;
        for (row, (title, value)) in scene.rows.iter().enumerate() {
            let y = ROW_TOP + ROW_HEIGHT * row as i32;
            outlined_text(hdc, 7, y, title, 2);
            outlined_text(hdc, value_x, y, value, 2);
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
            outlined_text(hdc, x, 2, converter.display_name(), 1);
        }
        // Arrow pointing at the output format box.
        outlined_text(hdc, 410, 288, " =▶", 1);
        SelectObject(hdc, old_font);
    }
}

/// Text with a `border`-pixel outline (C++ `prtTextBorder`).
///
/// # Safety
/// `hdc` must be a valid DC.
unsafe fn outlined_text(hdc: HDC, x: i32, y: i32, text: &str, border: i32) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let color = SetTextColor(hdc, BORDER_COLOR);
        for dx in -border..=border {
            for dy in -border..=border {
                let _ = TextOutW(hdc, x + dx, y + dy, &wide);
            }
        }
        SetTextColor(hdc, color);
        let _ = TextOutW(hdc, x, y, &wide);
    }
}
