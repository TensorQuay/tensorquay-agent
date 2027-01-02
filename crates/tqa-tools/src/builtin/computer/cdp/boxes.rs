//! Where a page's elements are on the screen (ADR-0039 slice 3, set-of-marks): one `DOMSnapshot.captureSnapshot` gives
//! every laid-out node's box in the document, and the window's own metrics (read once a snapshot) map them to the
//! screen. A box outside the page's visible part is cut to it, or dropped when none of it shows.
use std::collections::HashMap;

use serde_json::Value;

use crate::builtin::computer::raster::Rect;

/// The script that reads the window's metrics, in [`Viewport::from_metrics`]'s order.
pub const METRICS: &str = "[screenX,screenY,outerWidth,outerHeight,innerWidth,innerHeight,scrollX,scrollY,\
                           devicePixelRatio,document.visibilityState]";

/// The page's visible part on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Its left edge on the screen, in screen pixels.
    pub left: f64,
    /// Its top edge.
    pub top: f64,
    /// Its width, in screen pixels as all of these: the browser's boxes hold the page's zoom already, and only what the
    /// page itself says is in its own pixels.
    pub width: f64,
    /// Its height.
    pub height: f64,
    /// How far the page is scrolled across.
    pub scroll_x: f64,
    /// How far down.
    pub scroll_y: f64,
    /// Screen pixels to one of the page's own.
    pub scale: f64,
    /// The window has no more around the page than its own frame, so the page's place is known. A side panel or
    /// developer tools take their room on a side the metrics don't name.
    pub sure: bool,
    /// The page is in sight: not a tab behind another, nor in a window put away.
    pub seen: bool,
}

/// The most a window's borders take of its width, both sides together, in screen pixels.
const BORDERS: f64 = 32.0;
/// The most its tabs, toolbar, bookmarks and one line of notice take of its height.
const TOOLBARS: f64 = 180.0;

impl Viewport {
    /// The viewport from [`METRICS`]' answer. The browser's own frame is the difference between the window's outer
    /// and inner sizes: an even border on each side, and the rest of the height (its tabs and toolbar) above.
    #[must_use]
    pub fn from_metrics(metrics: &Value) -> Option<Self> {
        let number = |index: usize| metrics.get(index).and_then(Value::as_f64);
        let (screen_x, screen_y) = (number(0)?, number(1)?);
        let (outer_width, outer_height) = (number(2)?, number(3)?);
        let scale = number(8).filter(|scale| *scale > 0.0).unwrap_or(1.0);
        let (width, height) = (number(4)? * scale, number(5)? * scale);
        let (beside, above) = (outer_width - width, outer_height - height);
        let border = (beside / 2.0).max(0.0);
        Some(Self {
            left: screen_x + border,
            top: screen_y + (above - border).max(0.0),
            width,
            height,
            scroll_x: number(6)? * scale,
            scroll_y: number(7)? * scale,
            scale,
            sure: beside.abs() <= BORDERS && (-BORDERS..=TOOLBARS).contains(&above),
            seen: metrics.get(9).and_then(Value::as_str) != Some("hidden"),
        })
    }

    /// A box as the browser gives it (x, y, width, height in the document, the page's zoom in it) on the screen, cut to
    /// the visible part.
    #[must_use]
    pub fn on_screen(&self, bounds: [f64; 4]) -> Option<Rect> {
        let [x, y, width, height] = bounds;
        let (left, top) = (x - self.scroll_x, y - self.scroll_y);
        self.visible([left, top, left + width, top + height])
    }

    /// An area of the visible part in the page's own pixels (left, top, right, bottom), on the screen.
    #[must_use]
    pub fn area(&self, area: [f64; 4]) -> Option<Rect> {
        self.visible(area.map(|value| value * self.scale))
    }

    fn visible(&self, [left, top, right, bottom]: [f64; 4]) -> Option<Rect> {
        let (left, top) = (left.max(0.0), top.max(0.0));
        let (right, bottom) = (right.min(self.width), bottom.min(self.height));
        if right <= left || bottom <= top {
            return None;
        }
        let (x0, y0) = (self.left + left, self.top + top);
        let (x1, y1) = (self.left + right, self.top + bottom);
        Rect::new(
            pixels(x0.floor())?,
            pixels(y0.floor())?,
            u32::try_from(pixels(x1.ceil())? - pixels(x0.floor())?).ok()?,
            u32::try_from(pixels(y1.ceil())? - pixels(y0.floor())?).ok()?,
        )
    }
}

/// The main document's laid-out nodes by backend node id, each with its box on the screen.
#[must_use]
pub fn boxes(snapshot: &Value, viewport: &Viewport) -> HashMap<i64, Rect> {
    let document = &snapshot["documents"][0];
    let ids = document["nodes"]["backendNodeId"].as_array();
    let indices = document["layout"]["nodeIndex"].as_array();
    let bounds = document["layout"]["bounds"].as_array();
    let (Some(ids), Some(indices), Some(bounds)) = (ids, indices, bounds) else {
        return HashMap::new();
    };
    let mut found = HashMap::new();
    for (index, bound) in indices.iter().zip(bounds) {
        let Some(id) = index
            .as_u64()
            .and_then(|index| ids.get(usize::try_from(index).ok()?))
            .and_then(Value::as_i64)
        else {
            continue;
        };
        let Some(bound) = bound.as_array().filter(|bound| bound.len() == 4) else {
            continue;
        };
        let values: Vec<f64> = bound.iter().filter_map(Value::as_f64).collect();
        let Ok(values) = <[f64; 4]>::try_from(values) else {
            continue;
        };
        if let Some(rect) = viewport.on_screen(values) {
            // A node laid out in several boxes (a wrapped inline) keeps its first.
            found.entry(id).or_insert(rect);
        }
    }
    found
}

/// A screen coordinate as whole pixels, within `i32`.
#[allow(
    clippy::cast_possible_truncation,
    reason = "the value is finite and checked to be within i32 before the cast"
)]
fn pixels(value: f64) -> Option<i32> {
    (value.is_finite() && value.abs() < f64::from(i32::MAX)).then(|| value.round() as i32)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Viewport, boxes};
    use crate::builtin::computer::raster::Rect;

    // TEST: TOOL-U-186
    /// Seen on the Desktop image (27 Dec 2026): Chromium's boxes hold the page's zoom, and its window's inner size and
    /// scroll don't, so a cover lay beside the field at 125 %.
    #[test]
    fn tool_u_186_a_zoomed_pages_boxes_are_not_zoomed_twice()
    -> Result<(), Box<dyn std::error::Error>> {
        for (ratio, inner, scrolled, bounds, expected) in [
            (
                1.25,
                [1016.0, 568.0],
                0.0,
                [50, 253, 380, 53],
                [55, 338, 380, 53],
            ),
            (
                0.5,
                [2544.0, 1418.0],
                200.0,
                [20, 200, 152, 21],
                [24, 187, 152, 21],
            ),
        ] {
            let metrics = json!([
                0, 0, 1280, 800, inner[0], inner[1], 0, scrolled, ratio, "visible"
            ]);
            let viewport = Viewport::from_metrics(&metrics).ok_or("unreadable metrics")?;
            let snapshot = json!({"documents": [{
                "nodes": {"backendNodeId": [1]},
                "layout": {"nodeIndex": [0], "bounds": [bounds]},
            }]});
            let [x, y, width, height] = expected;
            let place = Rect::new(x, y, u32::try_from(width)?, u32::try_from(height)?);
            assert_eq!(
                boxes(&snapshot, &viewport).get(&1).copied(),
                place,
                "{ratio}"
            );
            // The same field in the page's own pixels, as its frames and fields are asked for.
            let [x, y, width, height] = bounds.map(f64::from);
            let y = y - scrolled * ratio;
            let own = [x, y, x + width, y + height].map(|value| value / ratio);
            assert_eq!(viewport.area(own), place, "{ratio}");
            assert!(viewport.sure, "{ratio}");
        }
        Ok(())
    }

    // TEST: TOOL-U-179
    #[test]
    fn tool_u_179_a_page_beside_a_panel_has_no_sure_place() -> Result<(), Box<dyn std::error::Error>>
    {
        for (metrics, sure) in [
            (json!([0, 0, 1280, 800, 1280, 713, 0, 0, 1]), true),
            (json!([0, 0, 1280, 800, 1264, 705, 0, 0, 1]), true),
            // The page at twice its size: the same window.
            (json!([0, 0, 1280, 800, 640, 356.5, 0, 0, 2]), true),
            // A side panel, and developer tools under the page: on which side they stand isn't said.
            (json!([0, 0, 1280, 800, 920, 713, 0, 0, 1]), false),
            (json!([0, 0, 1280, 800, 1280, 400, 0, 0, 1]), false),
        ] {
            let viewport = Viewport::from_metrics(&metrics).ok_or("unreadable metrics")?;
            assert_eq!(viewport.sure, sure, "{metrics}");
        }
        Ok(())
    }
}
