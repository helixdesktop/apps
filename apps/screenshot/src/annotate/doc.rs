//! The annotated document: the image as it was opened, the marks drawn on
//! it (in image pixels, in drawing order), the crop, and the undo and
//! redo history. Pure data: no GTK.

/// A point in image pixels.
pub type Point = (f64, f64);

/// A colour, straight (not premultiplied) alpha, each part 0–1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba {
            r: r as f64 / 255.0,
            g: g as f64 / 255.0,
            b: b as f64 / 255.0,
            a: 1.0,
        }
    }

    /// Light enough that black reads better on it than white.
    pub fn is_light(self) -> bool {
        0.299 * self.r + 0.587 * self.g + 0.114 * self.b > 0.6
    }
}

/// An area in whole image pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    /// The pixels the rectangle between two points covers.
    pub fn spanning(a: Point, b: Point) -> Rect {
        let (x0, x1) = (a.0.min(b.0).floor(), a.0.max(b.0).ceil());
        let (y0, y1) = (a.1.min(b.1).floor(), a.1.max(b.1).ceil());
        Rect {
            x: x0 as i32,
            y: y0 as i32,
            width: (x1 - x0) as i32,
            height: (y1 - y0) as i32,
        }
    }

    /// The part inside `other` (empty when none).
    pub fn intersect(self, other: Rect) -> Rect {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.width).min(other.x + other.width);
        let y1 = (self.y + self.height).min(other.y + other.height);
        Rect {
            x: x0,
            y: y0,
            width: (x1 - x0).max(0),
            height: (y1 - y0).max(0),
        }
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }
}

/// What a mark is.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// Freehand, smoothed; each point with the stylus pressure (0–1; 1
    /// without a stylus).
    Pen {
        points: Vec<(f64, f64, f64)>,
    },
    /// Freehand, translucent, multiplied with what is under it.
    Highlighter {
        points: Vec<Point>,
    },
    Line {
        from: Point,
        to: Point,
        arrow: bool,
    },
    Rect {
        from: Point,
        to: Point,
        filled: bool,
    },
    Ellipse {
        from: Point,
        to: Point,
        filled: bool,
    },
    /// Text with its top left corner at `at`, `size` pixels high.
    Text {
        at: Point,
        text: String,
        size: f64,
    },
    /// A numbered circle centred at `at`.
    Marker {
        at: Point,
        number: u32,
        radius: f64,
    },
    /// Redactions: the pixels under them are replaced by averages of
    /// `block`-pixel squares (blurred between them, or as squares).
    Blur {
        from: Point,
        to: Point,
        block: f64,
    },
    Pixelate {
        from: Point,
        to: Point,
        block: f64,
    },
}

/// One mark: what it is, its colour and its stroke width (image pixels).
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub kind: Kind,
    pub color: Rgba,
    pub width: f64,
}

impl Shape {
    /// The mark moved by (`dx`, `dy`).
    pub fn translate(&mut self, dx: f64, dy: f64) {
        let mv = |p: &mut Point| {
            p.0 += dx;
            p.1 += dy;
        };
        match &mut self.kind {
            Kind::Pen { points } => points.iter_mut().for_each(|p| {
                p.0 += dx;
                p.1 += dy;
            }),
            Kind::Highlighter { points } => points.iter_mut().for_each(mv),
            Kind::Line { from, to, .. }
            | Kind::Rect { from, to, .. }
            | Kind::Ellipse { from, to, .. }
            | Kind::Blur { from, to, .. }
            | Kind::Pixelate { from, to, .. } => {
                mv(from);
                mv(to);
            }
            Kind::Text { at, .. } | Kind::Marker { at, .. } => mv(at),
        }
    }

    /// Whether it replaces the pixels under it.
    pub fn is_redaction(&self) -> bool {
        matches!(self.kind, Kind::Blur { .. } | Kind::Pixelate { .. })
    }

    /// Its name, for the accessibility bus ("Arrow", "Text “Hello”").
    pub fn describe(&self) -> String {
        use helix_app_common::i18n::tr;
        use helix_app_common::trf;
        match &self.kind {
            Kind::Pen { .. } => tr("Pen stroke").into(),
            Kind::Highlighter { .. } => tr("Highlight").into(),
            Kind::Line { arrow: false, .. } => tr("Line").into(),
            Kind::Line { arrow: true, .. } => tr("Arrow").into(),
            Kind::Rect { .. } => tr("Rectangle").into(),
            Kind::Ellipse { .. } => tr("Ellipse").into(),
            Kind::Text { text, .. } => trf!("Text “{text}”", text = text),
            Kind::Marker { number, .. } => trf!("Marker {number}", number = number),
            Kind::Blur { .. } => tr("Blurred area").into(),
            Kind::Pixelate { .. } => tr("Pixelated area").into(),
        }
    }
}

/// The image as opened: `width`×`height` pixels in cairo's ARGB32 layout
/// (premultiplied, native-endian, `width * 4` bytes a row).
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: i32,
    pub height: i32,
    pub data: Vec<u8>,
}

impl Image {
    /// From straight-alpha RGBA bytes.
    pub fn from_rgba(width: i32, height: i32, rgba: &[u8]) -> Image {
        let mut data = Vec::with_capacity(rgba.len());
        for px in rgba.as_chunks::<4>().0 {
            let a = u32::from(px[3]);
            let pre = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
            let argb = (a << 24)
                | (u32::from(pre(px[0])) << 16)
                | (u32::from(pre(px[1])) << 8)
                | u32::from(pre(px[2]));
            data.extend_from_slice(&argb.to_ne_bytes());
        }
        Image {
            width,
            height,
            data,
        }
    }

    /// The pixels as straight-alpha RGBA bytes.
    pub fn to_rgba(&self) -> Vec<u8> {
        argb_to_rgba(&self.data, self.width, self.height, self.width as usize * 4)
    }

    pub fn bounds(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        }
    }
}

/// Cairo ARGB32 rows (`stride` bytes apart) as straight-alpha RGBA bytes.
pub fn argb_to_rgba(data: &[u8], width: i32, height: i32, stride: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height as usize {
        let row = &data[y * stride..y * stride + width as usize * 4];
        for px in row.as_chunks::<4>().0 {
            let v = u32::from_ne_bytes([px[0], px[1], px[2], px[3]]);
            let a = v >> 24;
            let un = |c: u32| {
                (c * 255 + a / 2)
                    .checked_div(a)
                    .map_or(0, |v| v.min(255) as u8)
            };
            out.extend_from_slice(&[
                un((v >> 16) & 0xff),
                un((v >> 8) & 0xff),
                un(v & 0xff),
                a as u8,
            ]);
        }
    }
    out
}

/// What undo and redo bring back.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub shapes: Vec<Shape>,
    /// The part of the image kept; the whole of it when `None`.
    pub crop: Option<Rect>,
}

/// The document being annotated.
#[derive(Debug)]
pub struct Doc {
    pub image: Image,
    /// The image's scale (2 for a screenshot of a monitor at 200 %): the
    /// default sizes of new marks are multiplied by it.
    pub scale: f64,
    pub state: State,
    undo: Vec<State>,
    redo: Vec<State>,
    /// The state last saved (or as opened).
    saved: State,
}

impl Doc {
    pub fn new(image: Image) -> Doc {
        let scale = guess_scale(image.width, image.height);
        Doc {
            image,
            scale,
            state: State::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            saved: State::default(),
        }
    }

    /// Before a change: the state now goes on the undo stack and redo
    /// is forgotten. A change made in steps (a drag) calls it once.
    pub fn checkpoint(&mut self) {
        self.undo.push(self.state.clone());
        self.redo.clear();
    }

    /// Takes back the last checkpoint if nothing changed since (a drag
    /// that moved nothing).
    pub fn drop_checkpoint_if_unchanged(&mut self) {
        if self.undo.last() == Some(&self.state) {
            self.undo.pop();
        }
    }

    /// Adds a mark on top; returns its index.
    pub fn push(&mut self, shape: Shape) -> usize {
        self.checkpoint();
        self.state.shapes.push(shape);
        self.state.shapes.len() - 1
    }

    /// Replaces mark `index` (text edited again, a new colour).
    pub fn replace(&mut self, index: usize, shape: Shape) {
        if index < self.state.shapes.len() && self.state.shapes[index] != shape {
            self.checkpoint();
            self.state.shapes[index] = shape;
        }
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.state.shapes.len() {
            self.checkpoint();
            self.state.shapes.remove(index);
        }
    }

    /// Keeps only `area` (in the image's pixels; clipped to it).
    pub fn crop(&mut self, area: Rect) {
        let area = area.intersect(self.image.bounds());
        if area.is_empty() || Some(area) == self.state.crop {
            return;
        }
        self.checkpoint();
        self.state.crop = Some(area).filter(|a| *a != self.image.bounds());
    }

    /// The part of the image shown and saved.
    pub fn visible(&self) -> Rect {
        self.state.crop.unwrap_or_else(|| self.image.bounds())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(state) => {
                self.redo.push(std::mem::replace(&mut self.state, state));
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(state) => {
                self.undo.push(std::mem::replace(&mut self.state, state));
                true
            }
            None => false,
        }
    }

    /// Changed since it was last saved.
    pub fn is_dirty(&self) -> bool {
        self.state != self.saved
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.state.clone();
    }

    /// The number the next marker gets: one more than the highest.
    pub fn next_marker(&self) -> u32 {
        self.state
            .shapes
            .iter()
            .filter_map(|s| match s.kind {
                Kind::Marker { number, .. } => Some(number),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1
    }

    /// The topmost mark at `p` (image pixels), within `slop` pixels.
    pub fn hit(&self, p: Point, slop: f64) -> Option<usize> {
        (0..self.state.shapes.len())
            .rev()
            .find(|&i| hits(&self.state.shapes[i], p, slop))
    }
}

/// A screenshot's likely scale from its size: 1 up to 1080 rows (or
/// columns, for a portrait one), 2 from 2160, and so on.
pub fn guess_scale(width: i32, height: i32) -> f64 {
    (f64::from(width.min(height)) / 1080.0).round().max(1.0)
}

/// The rectangle (x, y, width, height) a mark covers, in image pixels,
/// stroke included. Text needs its measured size, given by `text_size`
/// (width, height) for a text and a size.
pub fn bounds(shape: &Shape, text_size: &dyn Fn(&str, f64) -> (f64, f64)) -> (f64, f64, f64, f64) {
    let pad = shape.width / 2.0;
    let around = |pts: &mut dyn Iterator<Item = Point>, pad: f64| {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for (x, y) in pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        if x0 > x1 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        (x0 - pad, y0 - pad, x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad)
    };
    match &shape.kind {
        Kind::Pen { points } => around(&mut points.iter().map(|p| (p.0, p.1)), pad),
        Kind::Highlighter { points } => around(&mut points.iter().copied(), pad),
        Kind::Line { from, to, arrow } => {
            let pad = if *arrow {
                pad + arrow_head(shape.width)
            } else {
                pad
            };
            around(&mut [*from, *to].into_iter(), pad)
        }
        Kind::Rect { from, to, .. } | Kind::Ellipse { from, to, .. } => {
            around(&mut [*from, *to].into_iter(), pad)
        }
        Kind::Blur { from, to, .. } | Kind::Pixelate { from, to, .. } => {
            around(&mut [*from, *to].into_iter(), 0.0)
        }
        Kind::Text { at, text, size } => {
            let (w, h) = text_size(text, *size);
            (at.0, at.1, w, h)
        }
        Kind::Marker { at, radius, .. } => {
            (at.0 - radius, at.1 - radius, 2.0 * radius, 2.0 * radius)
        }
    }
}

/// An arrow head's length for a stroke `width` wide.
pub fn arrow_head(width: f64) -> f64 {
    (width * 4.0).max(10.0)
}

fn dist_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

fn near_polyline(p: Point, pts: &[Point], reach: f64) -> bool {
    match pts {
        [] => false,
        [only] => dist_to_segment(p, *only, *only) <= reach,
        _ => pts
            .windows(2)
            .any(|w| dist_to_segment(p, w[0], w[1]) <= reach),
    }
}

/// Whether `p` is on the mark (within `slop`). Outlines are hit near
/// their line; filled shapes, text, markers and redactions anywhere
/// inside.
fn hits(shape: &Shape, p: Point, slop: f64) -> bool {
    let reach = shape.width / 2.0 + slop;
    let inside = |from: Point, to: Point, slop: f64| {
        let (x0, x1) = (from.0.min(to.0) - slop, from.0.max(to.0) + slop);
        let (y0, y1) = (from.1.min(to.1) - slop, from.1.max(to.1) + slop);
        p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1
    };
    match &shape.kind {
        Kind::Pen { points } => {
            let pts: Vec<Point> = points.iter().map(|q| (q.0, q.1)).collect();
            near_polyline(p, &pts, reach)
        }
        Kind::Highlighter { points } => near_polyline(p, points, reach),
        Kind::Line { from, to, .. } => dist_to_segment(p, *from, *to) <= reach,
        Kind::Rect { from, to, filled } => {
            if *filled {
                inside(*from, *to, reach)
            } else {
                let (a, b, c, d) = (*from, (to.0, from.1), *to, (from.0, to.1));
                near_polyline(p, &[a, b, c, d, a], reach)
            }
        }
        Kind::Ellipse { from, to, filled } => {
            let (cx, cy) = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
            let (rx, ry) = (((to.0 - from.0) / 2.0).abs(), ((to.1 - from.1) / 2.0).abs());
            if rx < 1.0 || ry < 1.0 {
                return inside(*from, *to, reach);
            }
            let (dx, dy) = (p.0 - cx, p.1 - cy);
            let r = ((dx / rx).powi(2) + (dy / ry).powi(2)).sqrt();
            if *filled {
                r <= 1.0 + reach / rx.min(ry)
            } else {
                (r - 1.0).abs() * rx.min(ry) <= reach
            }
        }
        Kind::Blur { from, to, .. } | Kind::Pixelate { from, to, .. } => inside(*from, *to, slop),
        Kind::Text { .. } => false,
        Kind::Marker { at, radius, .. } => {
            ((p.0 - at.0).powi(2) + (p.1 - at.1).powi(2)).sqrt() <= radius + slop
        }
    }
}

/// Whether `p` is on the mark, with texts measured by `text_size`.
pub fn hits_measured(
    shape: &Shape,
    p: Point,
    slop: f64,
    text_size: &dyn Fn(&str, f64) -> (f64, f64),
) -> bool {
    match &shape.kind {
        Kind::Text { .. } => {
            let (x, y, w, h) = bounds(shape, text_size);
            p.0 >= x - slop && p.0 <= x + w + slop && p.1 >= y - slop && p.1 <= y + h + slop
        }
        _ => hits(shape, p, slop),
    }
}

impl Doc {
    /// [`Doc::hit`] with texts measured by `text_size`.
    pub fn hit_measured(
        &self,
        p: Point,
        slop: f64,
        text_size: &dyn Fn(&str, f64) -> (f64, f64),
    ) -> Option<usize> {
        (0..self.state.shapes.len())
            .rev()
            .find(|&i| hits_measured(&self.state.shapes[i], p, slop, text_size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Doc {
        Doc::new(Image::from_rgba(100, 80, &[255; 100 * 80 * 4]))
    }

    fn line(x: f64) -> Shape {
        Shape {
            kind: Kind::Line {
                from: (x, 10.0),
                to: (x, 60.0),
                arrow: false,
            },
            color: Rgba::rgb(255, 0, 0),
            width: 4.0,
        }
    }

    #[test]
    fn undo_and_redo() {
        let mut d = doc();
        assert!(!d.is_dirty() && !d.can_undo());
        d.push(line(10.0));
        d.push(line(20.0));
        assert_eq!(d.state.shapes.len(), 2);
        assert!(d.is_dirty());
        assert!(d.undo());
        assert_eq!(d.state.shapes, [line(10.0)]);
        assert!(d.redo());
        assert_eq!(d.state.shapes.len(), 2);
        assert!(!d.redo());
        d.undo();
        d.undo();
        assert!(!d.is_dirty(), "back as opened");
        // A new change forgets what could be redone.
        d.push(line(30.0));
        assert!(!d.can_redo());
    }

    #[test]
    fn crop_then_undo() {
        let mut d = doc();
        d.push(line(10.0));
        d.crop(Rect {
            x: 5,
            y: 5,
            width: 200,
            height: 20,
        });
        assert_eq!(
            d.visible(),
            Rect {
                x: 5,
                y: 5,
                width: 95,
                height: 20
            },
            "clipped to the image"
        );
        assert_eq!(d.state.shapes.len(), 1, "marks are kept");
        assert!(d.undo());
        assert_eq!(d.visible(), d.image.bounds());
        assert_eq!(d.state.shapes.len(), 1);
        assert!(d.redo());
        assert_eq!(d.visible().width, 95);
    }

    #[test]
    fn text_edited_again() {
        let mut d = doc();
        let text = |s: &str| Shape {
            kind: Kind::Text {
                at: (10.0, 10.0),
                text: s.into(),
                size: 20.0,
            },
            color: Rgba::rgb(0, 0, 0),
            width: 4.0,
        };
        let i = d.push(text("Helo"));
        d.replace(i, text("Hello"));
        assert_eq!(d.state.shapes[i], text("Hello"));
        // The same text again is no change.
        d.replace(i, text("Hello"));
        d.undo();
        assert_eq!(d.state.shapes[i], text("Helo"));
        d.redo();
        assert_eq!(d.state.shapes[i], text("Hello"));
        let measure = |s: &str, size: f64| (s.len() as f64 * size / 2.0, size);
        assert_eq!(d.hit_measured((20.0, 20.0), 2.0, &measure), Some(i));
        assert_eq!(d.hit_measured((90.0, 70.0), 2.0, &measure), None);
    }

    #[test]
    fn markers_count_up() {
        let mut d = doc();
        let marker = |n| Shape {
            kind: Kind::Marker {
                at: (10.0, 10.0),
                number: n,
                radius: 10.0,
            },
            color: Rgba::rgb(0, 0, 255),
            width: 1.0,
        };
        assert_eq!(d.next_marker(), 1);
        d.push(marker(1));
        d.push(marker(2));
        d.push(marker(3));
        d.remove(1);
        assert_eq!(d.next_marker(), 4, "never a number twice");
    }

    #[test]
    fn hit_and_move() {
        let mut d = doc();
        d.push(line(10.0));
        d.push(line(50.0));
        assert_eq!(d.hit((51.0, 30.0), 2.0), Some(1));
        assert_eq!(d.hit((11.0, 30.0), 2.0), Some(0));
        assert_eq!(d.hit((30.0, 30.0), 2.0), None);
        d.checkpoint();
        d.state.shapes[0].translate(5.0, 0.0);
        assert_eq!(d.hit((15.0, 30.0), 2.0), Some(0));
        d.undo();
        assert_eq!(d.hit((15.0, 30.0), 2.0), None);
        // A drag that moved nothing leaves no undo step.
        let before = d.can_undo();
        d.checkpoint();
        d.drop_checkpoint_if_unchanged();
        assert_eq!(d.can_undo(), before);
    }

    #[test]
    fn rgba_round_trip() {
        let rgba = [255, 0, 0, 255, 10, 20, 30, 128, 0, 0, 0, 0];
        let img = Image::from_rgba(3, 1, &rgba);
        let back = img.to_rgba();
        assert_eq!(&back[..4], &rgba[..4]);
        for (a, b) in back[4..8].iter().zip(&rgba[4..8]) {
            assert!(a.abs_diff(*b) <= 2, "{back:?}");
        }
        assert_eq!(&back[8..], &[0, 0, 0, 0]);
        assert_eq!(guess_scale(1920, 1080), 1.0);
        assert_eq!(guess_scale(3840, 2160), 2.0);
        assert_eq!(guess_scale(300, 200), 1.0);
    }
}
