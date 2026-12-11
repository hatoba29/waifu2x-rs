//! Where everything is on the main window.
//!
//! From the top: the title bar, the drop area, the settings bar and, when the
//! settings are open, the panel with its tabs and one row per setting. Opening the
//! panel only makes the window taller; nothing above it moves.

use windows::Win32::Foundation::RECT;

use super::theme::scale;

/// Client width (the window has no frame, so also the window width).
pub const WIDTH: i32 = 520;
pub const TITLE_HEIGHT: i32 = 32;
const CAPTION_BUTTON_WIDTH: i32 = 46;
/// App icon in the title bar: left, size, and the width of its click area.
pub const ICON_LEFT: i32 = 12;
pub const ICON_SIZE: i32 = 16;
const ICON_HIT_WIDTH: i32 = 36;
/// Where the title text starts.
pub const TITLE_TEXT_LEFT: i32 = 36;
const MARGIN: i32 = 16;
const DROP_HEIGHT: i32 = 250;
const BAR_TOP: i32 = TITLE_HEIGHT + MARGIN + DROP_HEIGHT + MARGIN;
const BAR_HEIGHT: i32 = 40;
/// Window height with the settings closed.
const COLLAPSED_HEIGHT: i32 = BAR_TOP + BAR_HEIGHT;
const TAB_TOP: i32 = COLLAPSED_HEIGHT + 1;
const TAB_HEIGHT: i32 = 30;
const TAB_GAP: i32 = 18;
const TAB_PADDING: i32 = 2;
const ROWS_TOP: i32 = TAB_TOP + TAB_HEIGHT + 1 + 4;
const ROW_HEIGHT: i32 = 36;
const PANEL_BOTTOM_PADDING: i32 = 8;
/// Least left edge of the drop-down lists and text boxes in a row; it moves right
/// when a label needs more room.
const CONTROL_LEFT: i32 = 136;
/// Space between the longest label and the controls.
const LABEL_GAP: i32 = 16;
pub const CONTROL_HEIGHT: i32 = 26;
/// Horizontal space between a text box frame and its text.
pub const EDIT_PADDING: i32 = 8;

/// What is under a point of the client area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    None,
    /// Title bar outside the buttons: moves the window.
    Caption,
    Icon,
    Minimize,
    Close,
    Drop,
    Bar,
    Tab(usize),
    /// A radio button of the panel, by position in [`Layout::radios`].
    Radio(usize),
}

impl Hit {
    /// Whether clicking it does something (hand cursor, hover feedback).
    pub fn clickable(self) -> bool {
        !matches!(self, Self::None | Self::Caption)
    }
}

/// Positions in device pixels for one DPI and panel state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub dpi: u32,
    pub width: i32,
    pub height: i32,
    pub title: RECT,
    pub icon: RECT,
    pub minimize: RECT,
    pub close: RECT,
    pub drop: RECT,
    pub bar: RECT,
    /// Panel below the bar; empty when closed.
    pub panel: RECT,
    /// Tab row and each tab title.
    pub tab_row: RECT,
    pub tabs: Vec<RECT>,
    /// Full-width rows of the visible tab.
    pub rows: Vec<RECT>,
    /// Radio buttons (circle and text) in the visible rows, placed by the window.
    pub radios: Vec<RECT>,
    /// Whether the radio buttons react to the mouse.
    pub radios_enabled: bool,
    /// Left edge of the controls in the rows.
    control_left: i32,
}

impl Layout {
    /// `tab_widths` are the tab titles' text widths and `label_width` the widest row
    /// label, in device pixels.
    pub fn new(dpi: u32, expanded: bool, tab_widths: &[i32], row_count: usize, label_width: i32) -> Self {
        let px = |value: i32| scale(value, dpi);
        let rect = |left: i32, top: i32, width: i32, height: i32| RECT {
            left: px(left),
            top: px(top),
            right: px(left + width),
            bottom: px(top + height),
        };
        let width = px(WIDTH);
        let rows_height = ROW_HEIGHT * row_count as i32;
        let height = if expanded {
            ROWS_TOP + rows_height + PANEL_BOTTOM_PADDING
        } else {
            COLLAPSED_HEIGHT
        };
        let mut tabs = Vec::new();
        let mut rows = Vec::new();
        let (panel, tab_row) = if expanded {
            let mut left = px(MARGIN - TAB_PADDING);
            for &text in tab_widths {
                let right = left + text + 2 * px(TAB_PADDING);
                tabs.push(RECT {
                    left,
                    top: px(TAB_TOP),
                    right,
                    bottom: px(TAB_TOP + TAB_HEIGHT),
                });
                left = right + px(TAB_GAP);
            }
            rows = (0..row_count as i32)
                .map(|i| rect(0, ROWS_TOP + i * ROW_HEIGHT, WIDTH, ROW_HEIGHT))
                .collect();
            (
                rect(0, COLLAPSED_HEIGHT, WIDTH, height - COLLAPSED_HEIGHT),
                rect(0, TAB_TOP, WIDTH, TAB_HEIGHT),
            )
        } else {
            (RECT::default(), RECT::default())
        };
        Self {
            dpi,
            width,
            height: px(height),
            title: rect(0, 0, WIDTH, TITLE_HEIGHT),
            icon: rect(0, 0, ICON_HIT_WIDTH, TITLE_HEIGHT),
            minimize: rect(WIDTH - 2 * CAPTION_BUTTON_WIDTH, 0, CAPTION_BUTTON_WIDTH, TITLE_HEIGHT),
            close: rect(WIDTH - CAPTION_BUTTON_WIDTH, 0, CAPTION_BUTTON_WIDTH, TITLE_HEIGHT),
            drop: rect(MARGIN, TITLE_HEIGHT + MARGIN, WIDTH - 2 * MARGIN, DROP_HEIGHT),
            bar: rect(0, BAR_TOP, WIDTH, BAR_HEIGHT),
            panel,
            tab_row,
            tabs,
            rows,
            radios: Vec::new(),
            radios_enabled: false,
            control_left: px(CONTROL_LEFT).max(px(MARGIN + LABEL_GAP) + label_width),
        }
    }

    pub fn px(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }

    /// Frame of the drop-down list or text box in `row`.
    pub fn control(&self, row: &RECT) -> RECT {
        let top = row.top + (row.bottom - row.top - self.px(CONTROL_HEIGHT)) / 2;
        RECT {
            left: self.control_left,
            top,
            right: self.width - self.px(MARGIN),
            bottom: top + self.px(CONTROL_HEIGHT),
        }
    }

    /// Left edge of the row labels.
    pub fn label_left(&self) -> i32 {
        self.px(MARGIN)
    }

    pub fn hit(&self, x: i32, y: i32) -> Hit {
        let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        if inside(&self.close) {
            Hit::Close
        } else if inside(&self.minimize) {
            Hit::Minimize
        } else if inside(&self.icon) {
            Hit::Icon
        } else if inside(&self.title) {
            Hit::Caption
        } else if inside(&self.drop) {
            Hit::Drop
        } else if inside(&self.bar) {
            Hit::Bar
        } else if let Some(tab) = self.tabs.iter().position(inside) {
            Hit::Tab(tab)
        } else if let Some(radio) = self.radios.iter().position(inside).filter(|_| self.radios_enabled) {
            Hit::Radio(radio)
        } else {
            Hit::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_the_panel_only_adds_height() {
        let closed = Layout::new(96, false, &[], 0, 0);
        let open = Layout::new(96, true, &[30, 30, 30], 5, 80);
        assert_eq!(closed.drop, open.drop);
        assert_eq!(closed.bar, open.bar);
        assert_eq!(closed.height, 354);
        assert_eq!(open.height, 390 + 5 * 36 + 8);
        assert_eq!(open.rows.len(), 5);
        assert_eq!(open.panel.top, closed.height);
    }

    #[test]
    fn hit_tests() {
        let layout = Layout::new(144, true, &[45, 45, 45], 3, 120);
        assert_eq!(layout.hit(10, 10), Hit::Icon);
        assert_eq!(layout.hit(300, 10), Hit::Caption);
        assert_eq!(layout.hit(layout.width - 5, 5), Hit::Close);
        assert_eq!(layout.hit(layout.width / 2, 200), Hit::Drop);
        assert_eq!(layout.hit(5, layout.bar.top + 5), Hit::Bar);
        let tab = layout.tabs[1];
        assert_eq!(layout.hit(tab.left + 1, tab.top + 1), Hit::Tab(1));
        assert_eq!(layout.hit(5, layout.rows[0].top + 5), Hit::None);
    }

    #[test]
    fn hits_enabled_radios_only() {
        let mut layout = Layout::new(96, true, &[], 2, 80);
        let frame = layout.control(&layout.rows[1]);
        layout.radios = vec![
            RECT {
                right: frame.left + 60,
                ..frame
            },
            RECT {
                left: frame.left + 80,
                right: frame.left + 140,
                ..frame
            },
        ];
        let y = frame.top + 2;
        assert_eq!(layout.hit(frame.left + 90, y), Hit::None, "disabled");
        layout.radios_enabled = true;
        assert_eq!(layout.hit(frame.left + 1, y), Hit::Radio(0));
        assert_eq!(layout.hit(frame.left + 90, y), Hit::Radio(1));
        assert_eq!(layout.hit(frame.left + 70, y), Hit::None, "between the buttons");
    }

    #[test]
    fn controls_are_centered_in_rows() {
        let layout = Layout::new(96, true, &[], 1, 80);
        let control = layout.control(&layout.rows[0]);
        assert_eq!(control.top - layout.rows[0].top, 5);
        assert_eq!((control.left, control.right), (136, WIDTH - 16));
        // A long label pushes the controls right.
        let wide = Layout::new(96, true, &[], 1, 150);
        assert_eq!(wide.control(&wide.rows[0]).left, 16 + 16 + 150);
    }
}
