//! Where the window opens (PRD §9.1): the size and place it had when it last closed, kept on a screen that is
//! still there. All sizes are in logical pixels, as the Electron versions saved them.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub maximized: bool,
    /// The page's zoom (View > Zoom In), 1 for actual size.
    #[serde(default = "actual_size")]
    pub zoom: f64,
}

fn actual_size() -> f64 {
    1.0
}

impl SavedWindow {
    pub fn rect(&self) -> Rect {
        Rect { x: self.x, y: self.y, width: self.width, height: self.height }
    }
}

/// The saved window, or None when the file doesn't hold one.
pub fn parse_saved_window(raw: serde_json::Value) -> Option<SavedWindow> {
    let saved: SavedWindow = serde_json::from_value(raw).ok()?;
    (saved.width > 0.0 && saved.height > 0.0).then_some(saved)
}

fn overlap(a: Rect, b: Rect) -> f64 {
    let w = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
    let h = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
    if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
}

/// `value` moved into `low`–`high`; `low` wins when there is no room.
fn within(value: f64, low: f64, high: f64) -> f64 {
    value.min(high).max(low)
}

/// Where to open the window. The saved bounds go on the screen they overlap most, shrunk to fit its usable area
/// and moved fully onto it; bounds on no screen any more (a display unplugged) open centred where `fallback`
/// is, at the saved size as far as it fits. Nothing saved: `fallback`.
pub fn place_window(saved: Option<Rect>, areas: &[Rect], fallback: Rect, min: (f64, f64)) -> Rect {
    let Some(saved) = saved else { return fallback };
    let best = areas.iter().copied().max_by(|a, b| overlap(saved, *a).total_cmp(&overlap(saved, *b)));
    match best.filter(|area| overlap(saved, *area) > 0.0) {
        Some(area) => {
            let width = within(saved.width, min.0, area.width);
            let height = within(saved.height, min.1, area.height);
            Rect {
                x: within(saved.x, area.x, area.x + area.width - width),
                y: within(saved.y, area.y, area.y + area.height - height),
                width,
                height,
            }
        }
        None => {
            let centre = (fallback.x + fallback.width / 2.0, fallback.y + fallback.height / 2.0);
            let holds = |a: &&Rect| {
                centre.0 >= a.x && centre.0 < a.x + a.width && centre.1 >= a.y && centre.1 < a.y + a.height
            };
            let Some(area) = areas.iter().find(holds) else { return fallback };
            let width = within(saved.width, min.0, area.width);
            let height = within(saved.height, min.1, area.height);
            Rect {
                x: area.x + ((area.width - width) / 2.0).round(),
                y: area.y + ((area.height - height) / 2.0).round(),
                width,
                height,
            }
        }
    }
}

/// The window width that gives the page `page` CSS pixels: scaled by the page's zoom, plus the window's frame.
pub fn outer_width(page: f64, zoom: f64, frame: f64) -> f64 {
    let scale = if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 };
    // Rounded first, so float error (720 × 1.1 = 792.0000000000001) doesn't add a pixel.
    ((page * scale * 1000.0).round() / 1000.0).ceil() + frame.max(0.0)
}

/// The window after the page's layout grew or shrank by `change` window pixels (PRD §9.1): showing the session or
/// the Scientific keypad adds its width, at least up to `at_least`, kept on the screen; hiding it takes that width
/// away again, down to `min_width`, keeping the left edge. None when nothing changes.
pub fn resized(bounds: Rect, change: f64, at_least: f64, area: Rect, min_width: f64) -> Option<Rect> {
    if change > 0.0 {
        let width = (bounds.width + change).max(at_least).min(area.width);
        if bounds.width >= width {
            return None;
        }
        let x = within(bounds.x, area.x, area.x + area.width - width);
        return Some(Rect { x, width, ..bounds });
    }
    let width = (bounds.width + change).max(min_width);
    (width < bounds.width).then_some(Rect { width, ..bounds })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MIN: (f64, f64) = (300.0, 460.0);

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect { x, y, width, height }
    }

    #[test]
    fn reads_what_the_electron_versions_saved() {
        let old = json!({ "x": 10, "y": -20, "width": 400, "height": 620, "maximized": false });
        let saved = parse_saved_window(old).unwrap();
        assert_eq!((saved.rect(), saved.zoom), (rect(10.0, -20.0, 400.0, 620.0), 1.0));
        assert!(parse_saved_window(json!({ "x": 1, "y": 1, "width": 0, "height": 5 })).is_none());
        assert!(parse_saved_window(json!({ "x": "1" })).is_none());
    }

    #[test]
    fn opens_on_a_screen_that_is_there() {
        let screen = rect(0.0, 25.0, 1440.0, 875.0);
        let second = rect(1440.0, 0.0, 1920.0, 1080.0);
        let fallback = rect(520.0, 110.0, 400.0, 620.0);
        let place = |saved, areas: &[Rect]| place_window(saved, areas, fallback, MIN);
        assert_eq!(place(None, &[screen]), fallback);
        let kept = rect(1500.0, 50.0, 700.0, 700.0);
        assert_eq!(place(Some(kept), &[screen, second]), kept);
        // Its screen is gone: centred on the fallback's, at its own size.
        assert_eq!(place(Some(kept), &[screen]), rect(370.0, 113.0, 700.0, 700.0));
        // Partly off the edge, and too tall.
        let odd = rect(1300.0, 100.0, 400.0, 2000.0);
        assert_eq!(place(Some(odd), &[screen]), rect(1040.0, 25.0, 400.0, 875.0));
    }

    #[test]
    fn showing_a_panel_grows_the_window_and_hiding_it_gives_the_width_back() {
        let area = rect(0.0, 0.0, 1000.0, 800.0);
        let window = rect(100.0, 50.0, 400.0, 620.0);
        let grown = resized(window, 260.0, 660.0, area, 300.0).unwrap();
        assert_eq!(grown, rect(100.0, 50.0, 660.0, 620.0));
        assert_eq!(resized(grown, -260.0, 400.0, area, 300.0), Some(window));
        // Against the right edge it moves left; wider than the screen it stops there.
        let right = rect(580.0, 50.0, 400.0, 620.0);
        assert_eq!(resized(right, 260.0, 660.0, area, 300.0).unwrap().x, 340.0);
        assert_eq!(resized(window, 900.0, 1300.0, area, 300.0), Some(rect(0.0, 50.0, 1000.0, 620.0)));
        assert_eq!(resized(window, -500.0, 0.0, area, 300.0).unwrap().width, 300.0);
        assert_eq!(resized(rect(0.0, 0.0, 300.0, 620.0), -50.0, 0.0, area, 300.0), None);
    }

    #[test]
    fn widths_follow_the_zoom() {
        assert_eq!(outer_width(720.0, 1.1, 0.0), 792.0);
        assert_eq!(outer_width(400.0, f64::NAN, 16.0), 416.0);
    }
}
