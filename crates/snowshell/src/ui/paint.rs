//! Drawing of the main window: title bar, drop area, settings bar and panel. The
//! drop-down lists and text boxes in the panel are child windows; only the text box
//! frames are drawn here.

use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BS_SOLID, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, DC_BRUSH, DRAW_TEXT_FORMAT,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC, DrawTextW,
    EndPaint, ExtCreatePen, FillRect, GetStockObject, GetTextExtentPoint32W, GetTextMetricsW, HBRUSH, HDC, HFONT,
    LOGBRUSH, NULL_BRUSH, PAINTSTRUCT, PS_ENDCAP_FLAT, PS_GEOMETRIC, PS_SOLID, PS_USERSTYLE, RoundRect, SRCCOPY,
    SelectObject, SetBkMode, SetDCBrushColor, SetTextColor, TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DrawIconEx, GetClientRect, HICON};

use super::layout::{Hit, ICON_LEFT, ICON_SIZE, Layout, TITLE_TEXT_LEFT};
use super::theme::{self, GdiObject, glyph};

/// Font handles owned by the app's [`theme::Fonts`].
#[derive(Clone, Copy)]
pub struct FontSet {
    pub body: HFONT,
    pub small: HFONT,
    pub strong: HFONT,
    pub title: HFONT,
    pub icon_small: HFONT,
    pub icon: HFONT,
    pub icon_large: HFONT,
    pub icon_badge: HFONT,
}

impl From<&theme::Fonts> for FontSet {
    fn from(fonts: &theme::Fonts) -> Self {
        Self {
            body: fonts.body.0,
            small: fonts.small.0,
            strong: fonts.strong.0,
            title: fonts.title.0,
            icon_small: fonts.icon_small.0,
            icon: fonts.icon.0,
            icon_large: fonts.icon_large.0,
            icon_badge: fonts.icon_badge.0,
        }
    }
}

/// A text box frame in a panel row.
pub struct EditFrame {
    pub focused: bool,
    pub invalid: bool,
}

/// Radio buttons in a panel row, placed at [`Layout::radios`].
pub struct Radios {
    pub texts: Vec<String>,
    pub selected: Option<usize>,
    pub enabled: bool,
}

pub struct PanelRow {
    pub label: String,
    pub edit: Option<EditFrame>,
    pub radios: Option<Radios>,
}

/// Conversion progress shown in the drop area.
pub struct Busy {
    pub completed: usize,
    pub total: usize,
}

/// Everything drawn on the window, copied out of the app state before painting.
pub struct Scene {
    pub layout: Layout,
    pub fonts: FontSet,
    pub icon: Option<HICON>,
    pub active: bool,
    pub hot: Hit,
    pub app_name: String,
    pub version: String,
    pub drop_title: String,
    pub drop_folders: String,
    pub choose_file: String,
    pub converting: String,
    pub cancel_hint: String,
    /// Files are dragged over the window: the drop area lights up.
    pub dragging: bool,
    pub drop_release: String,
    pub busy: Option<Busy>,
    pub settings_title: String,
    pub summary: String,
    pub expanded: bool,
    pub tabs: Vec<String>,
    pub tab: usize,
    pub rows: Vec<PanelRow>,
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
unsafe fn draw(hdc: HDC, client: &RECT, scene: &Scene) {
    unsafe {
        SetBkMode(hdc, TRANSPARENT);
        fill(hdc, client, theme::BG);
        draw_title_bar(hdc, scene);
        draw_drop_area(hdc, scene);
        draw_settings_bar(hdc, scene);
        if scene.expanded {
            draw_panel(hdc, scene);
        }
    }
}

unsafe fn draw_title_bar(hdc: HDC, scene: &Scene) {
    let layout = &scene.layout;
    let px = |value: i32| layout.px(value);
    unsafe {
        fill(hdc, &layout.title, theme::PANEL);
        if let Some(icon) = scene.icon {
            let size = px(ICON_SIZE);
            let top = (layout.title.bottom - size) / 2;
            let _ = DrawIconEx(hdc, px(ICON_LEFT), top, icon, size, size, 0, None, DI_NORMAL);
        }
        let name_color = if scene.active { theme::FG } else { theme::DIM };
        let mut name = layout.title;
        name.left = px(TITLE_TEXT_LEFT);
        let name_width = text_width(hdc, scene.fonts.small, &scene.app_name);
        text(hdc, scene.fonts.small, &scene.app_name, name, name_color, DT_LEFT);
        name.left += name_width + px(6);
        text(hdc, scene.fonts.small, &scene.version, name, theme::DIM, DT_LEFT);

        for (hit, rect, symbol) in [
            (Hit::Minimize, layout.minimize, glyph::MINIMIZE),
            (Hit::Close, layout.close, glyph::CLOSE),
        ] {
            let hot = scene.hot == hit;
            let color = match (hit, hot) {
                (Hit::Close, true) => {
                    fill(hdc, &rect, theme::CLOSE_HOVER);
                    theme::WHITE
                }
                (_, true) => {
                    fill(hdc, &rect, theme::HOVER);
                    theme::BRIGHT
                }
                _ if scene.active => theme::FG,
                _ => theme::DIM,
            };
            text(hdc, scene.fonts.icon_small, symbol, rect, color, DT_CENTER);
        }
    }
}

unsafe fn draw_drop_area(hdc: HDC, scene: &Scene) {
    let layout = &scene.layout;
    let px = |value: i32| layout.px(value);
    let drop = layout.drop;
    let center_x = (drop.left + drop.right) / 2;
    let center_y = (drop.top + drop.bottom) / 2;
    let line = |offset: i32, height: i32| RECT {
        left: drop.left,
        top: center_y + px(offset),
        right: drop.right,
        bottom: center_y + px(offset + height),
    };
    unsafe {
        let hot = scene.hot == Hit::Drop;
        let (background, border, border_width) = if scene.dragging {
            (theme::DROP_TINT, theme::BLUE, px(2).max(1))
        } else if hot {
            (theme::HOVER, theme::DIM, px(1).max(1))
        } else {
            (theme::BG, theme::LINE, px(1).max(1))
        };
        if background != theme::BG {
            round_rect(hdc, &drop, px(10), Some(background), None);
        }
        dashed_round_rect(hdc, &drop, px(10), border, border_width, &[px(5) as u32, px(4) as u32]);

        if let Some(busy) = scene.busy.as_ref().filter(|_| !scene.dragging) {
            let title = format!("{}/{} {}", busy.completed, busy.total, scene.converting);
            text(hdc, scene.fonts.title, &title, line(-44, 28), theme::BRIGHT, DT_CENTER);
            let width = px(280);
            let left = center_x - width / 2;
            let track = RECT {
                left,
                top: center_y - px(3),
                right: left + width,
                bottom: center_y + px(3),
            };
            round_rect(hdc, &track, px(6), Some(theme::LINE), None);
            if busy.total > 0 {
                let done = (i64::from(width) * busy.completed as i64 / busy.total as i64) as i32;
                if done > 0 {
                    let bar = RECT {
                        right: left + done.max(px(6)),
                        ..track
                    };
                    round_rect(hdc, &bar, px(6), Some(theme::BLUE), None);
                }
            }
            text(
                hdc,
                scene.fonts.small,
                &scene.cancel_hint,
                line(16, 20),
                theme::DIM,
                DT_CENTER,
            );
            return;
        }

        // Picture with an upload badge on its lower right.
        let picture = line(-84, 60);
        text(
            hdc,
            scene.fonts.icon_large,
            glyph::PICTURE,
            picture,
            if scene.dragging { theme::BLUE } else { theme::DIM },
            DT_CENTER,
        );
        // A ring in the background color separates the badge from the picture.
        let badge_center = (center_x + px(20), picture.top + px(46));
        let circle = |radius: i32| RECT {
            left: badge_center.0 - px(radius),
            top: badge_center.1 - px(radius),
            right: badge_center.0 + px(radius),
            bottom: badge_center.1 + px(radius),
        };
        round_rect(hdc, &circle(15), px(30), Some(background), None);
        round_rect(hdc, &circle(12), px(24), Some(theme::BLUE), None);
        text(
            hdc,
            scene.fonts.icon_badge,
            glyph::ARROW_UP,
            circle(12),
            background,
            DT_CENTER,
        );

        text(
            hdc,
            scene.fonts.title,
            if scene.dragging {
                &scene.drop_release
            } else {
                &scene.drop_title
            },
            line(-6, 28),
            theme::BRIGHT,
            DT_CENTER,
        );
        if scene.dragging {
            return;
        }

        // "Folders work too · Choose a file…", centered as one line.
        let lead = format!("{} · ", scene.drop_folders);
        let lead_width = text_width(hdc, scene.fonts.small, &lead);
        let link_width = text_width(hdc, scene.fonts.small, &scene.choose_file);
        let mut sub = line(24, 20);
        sub.left = center_x - (lead_width + link_width) / 2;
        text(hdc, scene.fonts.small, &lead, sub, theme::DIM, DT_LEFT);
        sub.left += lead_width;
        text(hdc, scene.fonts.small, &scene.choose_file, sub, theme::BLUE, DT_LEFT);
    }
}

unsafe fn draw_settings_bar(hdc: HDC, scene: &Scene) {
    let layout = &scene.layout;
    let px = |value: i32| layout.px(value);
    let bar = layout.bar;
    unsafe {
        let hot = scene.hot == Hit::Bar;
        fill(hdc, &bar, if hot { theme::HOVER } else { theme::PANEL });
        let edge = RECT {
            bottom: bar.top + 1,
            ..bar
        };
        fill(hdc, &edge, theme::EDGE);
        let mut area = RECT {
            left: bar.left + px(16),
            right: bar.right - px(16),
            ..bar
        };
        text(hdc, scene.fonts.icon, glyph::SETTINGS, area, theme::LABEL, DT_LEFT);
        area.left += px(24);
        text(
            hdc,
            scene.fonts.strong,
            &scene.settings_title,
            area,
            theme::BRIGHT,
            DT_LEFT,
        );
        area.left += text_width(hdc, scene.fonts.strong, &scene.settings_title) + px(12);
        let chevron = if scene.expanded {
            glyph::CHEVRON_UP
        } else {
            glyph::CHEVRON_DOWN
        };
        text(hdc, scene.fonts.icon_small, chevron, area, theme::FG, DT_RIGHT);
        area.right -= px(24);
        text(
            hdc,
            scene.fonts.small,
            &scene.summary,
            area,
            theme::DIM,
            DT_LEFT | DT_END_ELLIPSIS,
        );
    }
}

unsafe fn draw_panel(hdc: HDC, scene: &Scene) {
    let layout = &scene.layout;
    let px = |value: i32| layout.px(value);
    let hline = |y: i32, color: COLORREF| {
        let rect = RECT {
            left: 0,
            top: y,
            right: layout.width,
            bottom: y + 1,
        };
        // SAFETY: as for the enclosing function.
        unsafe { fill(hdc, &rect, color) };
    };
    unsafe {
        fill(hdc, &layout.panel, theme::PANEL);
        hline(layout.panel.top, theme::EDGE);
        hline(layout.tab_row.bottom, theme::EDGE);

        for (index, (title, rect)) in scene.tabs.iter().zip(&layout.tabs).enumerate() {
            let color = if index == scene.tab {
                theme::BRIGHT
            } else if scene.hot == Hit::Tab(index) {
                theme::FG
            } else {
                theme::MUTED
            };
            text(hdc, scene.fonts.small, title, *rect, color, DT_CENTER);
            if index == scene.tab {
                let underline = RECT {
                    top: rect.bottom - px(2).max(1),
                    ..*rect
                };
                fill(hdc, &underline, theme::BLUE);
            }
        }

        for (index, (row, rect)) in scene.rows.iter().zip(&layout.rows).enumerate() {
            let control = layout.control(rect);
            let label = RECT {
                left: layout.label_left(),
                right: control.left - px(8),
                ..*rect
            };
            text(
                hdc,
                scene.fonts.body,
                &row.label,
                label,
                theme::LABEL,
                DT_LEFT | DT_END_ELLIPSIS,
            );
            if let Some(edit) = &row.edit {
                let border = if edit.invalid {
                    theme::RED
                } else if edit.focused {
                    theme::BLUE
                } else {
                    theme::EDGE
                };
                round_rect(hdc, &control, px(6), Some(theme::INPUT), Some(border));
            }
            if let Some(radios) = &row.radios {
                draw_radios(hdc, scene, radios);
            }
            if index + 1 < scene.rows.len() {
                hline(rect.bottom - 1, theme::HOVER);
            }
        }
    }
}

/// Circle diameter of a radio button and the space between it and its text.
pub const RADIO_SIZE: i32 = 14;
const RADIO_DOT: i32 = 6;
pub const RADIO_TEXT_GAP: i32 = 6;

/// # Safety
/// `hdc` must be a valid DC and the scene's fonts valid.
unsafe fn draw_radios(hdc: HDC, scene: &Scene, radios: &Radios) {
    let layout = &scene.layout;
    let px = |value: i32| layout.px(value);
    for (index, (label, rect)) in radios.texts.iter().zip(&layout.radios).enumerate() {
        let selected = radios.selected == Some(index);
        let hot = radios.enabled && scene.hot == Hit::Radio(index);
        let middle = (rect.top + rect.bottom) / 2;
        let circle = |size: i32| {
            let left = rect.left + (px(RADIO_SIZE) - px(size)) / 2;
            let top = middle - px(size) / 2;
            RECT {
                left,
                top,
                right: left + px(size),
                bottom: top + px(size),
            }
        };
        let (border, text_color) = match (radios.enabled, selected, hot) {
            (false, _, _) => (theme::LINE, theme::DIM),
            (true, true, _) => (theme::BLUE, if hot { theme::BRIGHT } else { theme::FG }),
            (true, false, true) => (theme::FG, theme::BRIGHT),
            (true, false, false) => (theme::DIM, theme::FG),
        };
        // SAFETY: as for the caller.
        unsafe {
            round_rect(
                hdc,
                &circle(RADIO_SIZE),
                px(RADIO_SIZE),
                Some(theme::INPUT),
                Some(border),
            );
            if selected {
                let dot = if radios.enabled { theme::BLUE } else { theme::DIM };
                round_rect(hdc, &circle(RADIO_DOT), px(RADIO_DOT), Some(dot), None);
            }
            let text_rect = RECT {
                left: rect.left + px(RADIO_SIZE + RADIO_TEXT_GAP),
                ..*rect
            };
            text(hdc, scene.fonts.body, label, text_rect, text_color, DT_LEFT);
        }
    }
}

/// Fills `rect` with `color`.
///
/// # Safety
/// `hdc` must be a valid DC.
pub unsafe fn fill(hdc: HDC, rect: &RECT, color: COLORREF) {
    unsafe {
        SetDCBrushColor(hdc, color);
        FillRect(hdc, rect, HBRUSH(GetStockObject(DC_BRUSH).0));
    }
}

/// Rounded rectangle with an optional fill and a 1-pixel border (in the fill color
/// when there is none). `radius` is the corner diameter, as for `RoundRect`.
///
/// # Safety
/// `hdc` must be a valid DC.
pub unsafe fn round_rect(hdc: HDC, rect: &RECT, radius: i32, fill: Option<COLORREF>, border: Option<COLORREF>) {
    unsafe {
        let pen = GdiObject(CreatePen(PS_SOLID, 1, border.or(fill).unwrap_or_default()));
        let brush = match fill {
            Some(color) => {
                SetDCBrushColor(hdc, color);
                GetStockObject(DC_BRUSH)
            }
            None => GetStockObject(NULL_BRUSH),
        };
        let old_pen = SelectObject(hdc, pen.0.into());
        let old_brush = SelectObject(hdc, brush);
        let _ = RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, radius, radius);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
    }
}

/// # Safety
/// `hdc` must be a valid DC.
unsafe fn dashed_round_rect(hdc: HDC, rect: &RECT, radius: i32, color: COLORREF, width: i32, dashes: &[u32]) {
    unsafe {
        let brush = LOGBRUSH {
            lbStyle: BS_SOLID,
            lbColor: color,
            lbHatch: 0,
        };
        let pen = GdiObject(ExtCreatePen(
            PS_GEOMETRIC | PS_USERSTYLE | PS_ENDCAP_FLAT,
            width as u32,
            &brush,
            Some(dashes),
        ));
        let old_pen = SelectObject(hdc, pen.0.into());
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        // The pen is centered on the outline; keep it inside `rect`.
        let inset = width / 2;
        let _ = RoundRect(
            hdc,
            rect.left + inset,
            rect.top + inset,
            rect.right - inset,
            rect.bottom - inset,
            radius,
            radius,
        );
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
    }
}

/// One line of text, vertically centered in `rect`.
///
/// # Safety
/// `hdc` must be a valid DC and `font` a valid font.
pub unsafe fn text(hdc: HDC, font: HFONT, text: &str, mut rect: RECT, color: COLORREF, align: DRAW_TEXT_FORMAT) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let old = SelectObject(hdc, font.into());
        SetTextColor(hdc, color);
        DrawTextW(
            hdc,
            &mut wide,
            &mut rect,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
    }
}

/// Width of `text` in `font`.
///
/// # Safety
/// `hdc` must be a valid DC and `font` a valid font.
pub unsafe fn text_width(hdc: HDC, font: HFONT, text: &str) -> i32 {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut size = Default::default();
    unsafe {
        let old = SelectObject(hdc, font.into());
        let _ = GetTextExtentPoint32W(hdc, &wide, &mut size);
        SelectObject(hdc, old);
    }
    size.cx
}

/// Line height of `font`.
///
/// # Safety
/// `hdc` must be a valid DC and `font` a valid font.
pub unsafe fn line_height(hdc: HDC, font: HFONT) -> i32 {
    let mut metrics = TEXTMETRICW::default();
    unsafe {
        let old = SelectObject(hdc, font.into());
        let _ = GetTextMetricsW(hdc, &mut metrics);
        SelectObject(hdc, old);
    }
    metrics.tmHeight
}
