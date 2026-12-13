//! Where the main window reopens: the position saved at exit, moved back onto the
//! screens when the monitor layout changed since (a monitor removed, moved or
//! set to another resolution, or the taskbar moved).

/// A screen rectangle in pixels; `right` and `bottom` are exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    fn contains(&self, (x, y): (i32, i32)) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }
}

/// Top-left corner for `window` so that all of it is on the screens.
///
/// `work_areas` are the work areas (screen minus taskbar) of every monitor and
/// `nearest` the one of the monitor nearest to the window. A window whose four
/// corners are each on some work area is left where it is, which keeps a window
/// spanning two monitors. Otherwise it is moved by the least distance that puts it
/// wholly inside `nearest`; a window larger than `nearest` keeps its top-left
/// corner (and so its title bar) on it.
pub fn fit(window: Rect, work_areas: &[Rect], nearest: Rect) -> (i32, i32) {
    let corners = [
        (window.left, window.top),
        (window.right - 1, window.top),
        (window.left, window.bottom - 1),
        (window.right - 1, window.bottom - 1),
    ];
    let visible = corners
        .iter()
        .all(|&corner| work_areas.iter().any(|area| area.contains(corner)));
    if visible {
        return (window.left, window.top);
    }
    let x = window.left.min(nearest.right - window.width()).max(nearest.left);
    let y = window.top.min(nearest.bottom - window.height()).max(nearest.top);
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, width: i32, height: i32) -> Rect {
        Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    /// 1920×1080 primary monitor with a 40 px taskbar at the bottom.
    const PRIMARY: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    /// 2560×1440 monitor right of the primary, no taskbar.
    const RIGHT: Rect = Rect {
        left: 1920,
        top: 0,
        right: 4480,
        bottom: 1440,
    };

    #[test]
    fn fully_visible_window_stays() {
        assert_eq!(fit(rect(100, 200, 400, 300), &[PRIMARY], PRIMARY), (100, 200));
        assert_eq!(fit(rect(3000, 900, 400, 300), &[PRIMARY, RIGHT], RIGHT), (3000, 900));
    }

    #[test]
    fn window_spanning_two_monitors_stays() {
        assert_eq!(fit(rect(1800, 100, 400, 300), &[PRIMARY, RIGHT], RIGHT), (1800, 100));
    }

    #[test]
    fn window_on_removed_monitor_moves_onto_nearest() {
        // Saved on the right monitor, which is gone.
        assert_eq!(fit(rect(3000, 900, 400, 300), &[PRIMARY], PRIMARY), (1520, 740));
    }

    #[test]
    fn partly_visible_window_moves_inside() {
        // Past the right edge.
        assert_eq!(fit(rect(1700, 100, 400, 300), &[PRIMARY], PRIMARY), (1520, 100));
        // Under the taskbar.
        assert_eq!(fit(rect(100, 900, 400, 300), &[PRIMARY], PRIMARY), (100, 740));
        // Above and left of the screen.
        assert_eq!(fit(rect(-50, -20, 400, 300), &[PRIMARY], PRIMARY), (0, 0));
        // Below the shorter primary, next to the taller right monitor.
        assert_eq!(fit(rect(1800, 1100, 400, 300), &[PRIMARY, RIGHT], RIGHT), (1920, 1100));
    }

    #[test]
    fn one_pixel_off_counts_as_off() {
        assert_eq!(fit(rect(1521, 100, 400, 300), &[PRIMARY], PRIMARY), (1520, 100));
        assert_eq!(fit(rect(1520, 100, 400, 300), &[PRIMARY], PRIMARY), (1520, 100));
    }

    #[test]
    fn window_larger_than_screen_keeps_top_left_on_it() {
        let small = rect(0, 0, 800, 600);
        assert_eq!(fit(rect(300, 200, 1000, 700), &[small], small), (0, 0));
    }

    #[test]
    fn monitor_left_of_primary() {
        let left = rect(-1280, 0, 1280, 1024);
        assert_eq!(fit(rect(-1300, 50, 400, 300), &[left, PRIMARY], left), (-1280, 50));
    }
}
