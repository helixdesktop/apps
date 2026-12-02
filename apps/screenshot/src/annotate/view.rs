//! Where the image is in the canvas: fitted to it, or zoomed and panned.
//! Marks are made in image pixels, so they land where they appear at any
//! zoom and on any monitor scale.

use super::doc::{Point, Rect};

/// The smallest and largest zoom (logical pixels per image pixel).
pub const MIN_ZOOM: f64 = 0.05;
pub const MAX_ZOOM: f64 = 16.0;

/// The zoom and pan the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct View {
    /// Logical pixels per image pixel; fitted when `None`.
    pub zoom: Option<f64>,
    /// The image point at the canvas's centre while zoomed.
    pub center: Option<Point>,
}

/// The view laid out on a canvas: image point = (canvas point − offset)
/// ÷ zoom + the visible area's origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub zoom: f64,
    pub offset: Point,
    pub origin: Point,
}

impl View {
    /// The zoom that fits `area` in a `width`×`height` canvas on a
    /// monitor of `scale`: never more than one image pixel to a device
    /// pixel, so a screenshot shows at its own size when it fits.
    pub fn fit(area: Rect, (width, height): (f64, f64), scale: f64) -> f64 {
        let (w, h) = (f64::from(area.width.max(1)), f64::from(area.height.max(1)));
        (width / w)
            .min(height / h)
            .min(1.0 / scale.max(1.0))
            .max(MIN_ZOOM)
    }

    pub fn layout(&self, area: Rect, canvas: (f64, f64), scale: f64) -> Layout {
        let zoom = self.zoom.unwrap_or_else(|| View::fit(area, canvas, scale));
        let (iw, ih) = (f64::from(area.width) * zoom, f64::from(area.height) * zoom);
        // Centred when it fits; else panned, never past its edges.
        let axis = |canvas: f64, size: f64, origin: i32, center: Option<f64>| {
            if size <= canvas {
                (canvas - size) / 2.0
            } else {
                let c = center.unwrap_or(f64::from(origin) + size / zoom / 2.0);
                (canvas / 2.0 - (c - f64::from(origin)) * zoom).clamp(canvas - size, 0.0)
            }
        };
        let offset = (
            axis(canvas.0, iw, area.x, self.center.map(|c| c.0)),
            axis(canvas.1, ih, area.y, self.center.map(|c| c.1)),
        );
        Layout {
            zoom,
            offset,
            origin: (f64::from(area.x), f64::from(area.y)),
        }
    }

    /// Zoomed by `factor`, keeping image point `anchor` under canvas
    /// point `at`.
    pub fn zoom_by(&mut self, factor: f64, area: Rect, canvas: (f64, f64), scale: f64, at: Point) {
        let before = self.layout(area, canvas, scale);
        let anchor = before.to_image(at);
        let zoom = (before.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let fit = View::fit(area, canvas, scale);
        if (zoom - fit).abs() < 1e-3 {
            *self = View::default();
            return;
        }
        // The centre that puts `anchor` at `at`.
        let center = (
            anchor.0 + (canvas.0 / 2.0 - at.0) / zoom,
            anchor.1 + (canvas.1 / 2.0 - at.1) / zoom,
        );
        *self = View {
            zoom: Some(zoom),
            center: Some(center),
        };
    }

    /// Panned by (`dx`, `dy`) canvas pixels.
    pub fn pan(&mut self, dx: f64, dy: f64, area: Rect, canvas: (f64, f64), scale: f64) {
        let l = self.layout(area, canvas, scale);
        if self.zoom.is_none() {
            return;
        }
        let c = l.to_image((canvas.0 / 2.0 + dx, canvas.1 / 2.0 + dy));
        self.center = Some(c);
    }
}

impl Layout {
    pub fn to_image(&self, p: Point) -> Point {
        (
            (p.0 - self.offset.0) / self.zoom + self.origin.0,
            (p.1 - self.offset.1) / self.zoom + self.origin.1,
        )
    }

    pub fn to_canvas(&self, p: Point) -> Point {
        (
            (p.0 - self.origin.0) * self.zoom + self.offset.0,
            (p.1 - self.origin.1) * self.zoom + self.offset.1,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };

    fn close(a: Point, b: Point) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    #[test]
    fn fitted_and_centred() {
        let l = View::default().layout(AREA, (960.0, 800.0), 1.0);
        assert_eq!(l.zoom, 0.5);
        assert_eq!(l.offset, (0.0, (800.0 - 540.0) / 2.0));
        assert!(close(l.to_image((480.0, 400.0)), (960.0, 540.0)));
        // Small enough: one image pixel to a device pixel, so at a
        // monitor scale of 2 half a logical pixel each.
        let l = View::default().layout(AREA, (4000.0, 3000.0), 2.0);
        assert_eq!(l.zoom, 0.5);
        let l = View::default().layout(AREA, (4000.0, 3000.0), 1.0);
        assert_eq!(l.zoom, 1.0);
    }

    #[test]
    fn marks_land_where_they_appear() {
        // At any zoom, scale and crop, a point maps back to itself.
        let crop = Rect {
            x: 100,
            y: 50,
            width: 400,
            height: 300,
        };
        for scale in [1.0, 2.0] {
            for zoom in [None, Some(0.25), Some(1.0), Some(3.0)] {
                for area in [AREA, crop] {
                    let v = View {
                        zoom,
                        center: Some((200.0, 120.0)),
                    };
                    let l = v.layout(area, (800.0, 600.0), scale);
                    let p = (150.0, 77.0);
                    assert!(
                        close(l.to_image(l.to_canvas(p)), p),
                        "{v:?} {area:?} {scale}"
                    );
                }
            }
        }
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut v = View::default();
        let canvas = (960.0, 540.0);
        let at = (700.0, 100.0);
        let under = v.layout(AREA, canvas, 1.0).to_image(at);
        v.zoom_by(4.0, AREA, canvas, 1.0, at);
        let l = v.layout(AREA, canvas, 1.0);
        assert_eq!(l.zoom, 2.0);
        assert!(
            close(l.to_image(at), under),
            "{:?} {:?}",
            l.to_image(at),
            under
        );
        // Back to the fit.
        v.zoom_by(0.25, AREA, canvas, 1.0, at);
        assert_eq!(v, View::default());
    }
}
