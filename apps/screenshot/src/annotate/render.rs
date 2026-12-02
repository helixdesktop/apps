//! Drawing the marks with cairo, and the image they make.
//!
//! The window shows exactly what is saved: it paints the surface
//! [`compose`] makes, scaled to the view; only the mark being drawn (not
//! yet part of the document) is drawn over it, with the same
//! [`draw_shape`]. Blur and pixelate are not drawn over the image: they
//! replace the pixels under them (image and marks below alike) in the
//! composed surface, so the saved file has nothing of the original
//! detail there.

use std::io::Write;
use std::path::Path;

use gtk::cairo;
use gtk::pango;

use super::doc::{argb_to_rgba, arrow_head, Doc, Image, Kind, Point, Rect, Shape, State};
use super::view::Layout;

/// The font of text marks and marker numbers.
const FONT: &str = "Sans Bold";

/// How translucent the highlighter is.
const HIGHLIGHT_ALPHA: f64 = 0.8;

/// The image with `state`'s marks, cropped: what is saved and shown.
pub fn compose(image: &Image, state: &State) -> cairo::ImageSurface {
    let area = state.crop.unwrap_or_else(|| image.bounds());
    let surface =
        cairo::ImageSurface::create(cairo::Format::ARgb32, area.width.max(1), area.height.max(1))
            .expect("an image surface");
    let base = cairo::ImageSurface::create_for_data(
        image.data.clone(),
        cairo::Format::ARgb32,
        image.width,
        image.height,
        image.width * 4,
    )
    .expect("the image's surface");
    let mut surface = surface;
    {
        let cr = cairo::Context::new(&surface).expect("a cairo context");
        cr.set_source_surface(&base, -f64::from(area.x), -f64::from(area.y))
            .ok();
        cr.set_operator(cairo::Operator::Source);
        cr.paint().ok();
    }
    // Vector marks are drawn in runs; a redaction then works on the
    // pixels so far.
    let mut i = 0;
    let shapes = &state.shapes;
    while i < shapes.len() {
        if shapes[i].is_redaction() {
            surface.flush();
            redact(&mut surface, &shapes[i], area);
            surface.mark_dirty();
            i += 1;
            continue;
        }
        let cr = cairo::Context::new(&surface).expect("a cairo context");
        cr.translate(-f64::from(area.x), -f64::from(area.y));
        while i < shapes.len() && !shapes[i].is_redaction() {
            draw_shape(&cr, &shapes[i]);
            i += 1;
        }
    }
    surface.flush();
    surface
}

/// Paints the composed image as the canvas shows it (`layout`, on a
/// monitor of `device_scale`), with the mark being drawn over it.
pub fn paint_view(
    cr: &cairo::Context,
    composed: &cairo::ImageSurface,
    layout: &Layout,
    device_scale: f64,
    drawing: Option<&Shape>,
) {
    cr.save().ok();
    cr.translate(layout.offset.0, layout.offset.1);
    cr.scale(layout.zoom, layout.zoom);
    if cr.set_source_surface(composed, 0.0, 0.0).is_ok() {
        // Pixels stay sharp from 200 % up.
        if layout.zoom * device_scale >= 2.0 {
            cr.source().set_filter(cairo::Filter::Nearest);
        }
        cr.paint().ok();
    }
    cr.translate(-layout.origin.0, -layout.origin.1);
    if let Some(shape) = drawing {
        draw_shape(cr, shape);
    }
    cr.restore().ok();
}

/// The document as PNG.
pub fn document_png(doc: &Doc) -> Vec<u8> {
    let mut surface = compose(&doc.image, &doc.state);
    encode_png(&mut surface)
}

/// A surface's pixels as PNG (RGBA, 8 bits).
pub fn encode_png(surface: &mut cairo::ImageSurface) -> Vec<u8> {
    surface.flush();
    let (w, h, stride) = (surface.width(), surface.height(), surface.stride() as usize);
    let data = surface.data().expect("the surface's pixels");
    let rgba = argb_to_rgba(&data, w, h, stride);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("a PNG header");
        writer.write_image_data(&rgba).expect("PNG data");
    }
    out
}

/// Decodes a PNG file.
pub fn decode_png(bytes: &[u8]) -> Result<Image, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf[..w * h * 4].to_vec(),
        png::ColorType::GrayscaleAlpha => buf[..w * h * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        other => return Err(format!("unexpected PNG colour type {other:?}")),
    };
    if w == 0 || h == 0 || w > i32::MAX as usize / 4 || h > i32::MAX as usize {
        return Err("empty or too large image".into());
    }
    Ok(Image::from_rgba(w as i32, h as i32, &rgba))
}

/// Writes `png` into `path` through a temporary file beside it, so the
/// file is never half written.
pub fn write_atomically(path: &Path, png: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(png)?;
        file.sync_all()?;
        // Keep the old file's permissions.
        if let Ok(meta) = std::fs::metadata(path) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// A text mark's layout.
pub fn text_layout(cr: &cairo::Context, text: &str, size: f64) -> pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    let mut font = pango::FontDescription::from_string(FONT);
    font.set_absolute_size(size * f64::from(pango::SCALE));
    layout.set_font_description(Some(&font));
    layout.set_text(text);
    layout
}

/// A text's size (width, height) in image pixels.
pub fn text_size(text: &str, size: f64) -> (f64, f64) {
    thread_local! {
        static CR: cairo::Context = {
            let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1).expect("a surface");
            cairo::Context::new(&surface).expect("a cairo context")
        };
    }
    CR.with(|cr| {
        let layout = text_layout(cr, text, size);
        let (_, logical) = layout.pixel_extents();
        (
            f64::from(logical.width()).max(size / 2.0),
            f64::from(logical.height()).max(size),
        )
    })
}

/// A path through `pts` smoothed with quadratic curves through the
/// midpoints between them.
fn smooth_path(cr: &cairo::Context, pts: &[Point]) {
    match pts {
        [] => {}
        [p] => {
            cr.move_to(p.0, p.1);
            cr.line_to(p.0, p.1);
        }
        [a, b] => {
            cr.move_to(a.0, a.1);
            cr.line_to(b.0, b.1);
        }
        _ => {
            cr.move_to(pts[0].0, pts[0].1);
            let mut cur = pts[0];
            for w in pts[1..].windows(2) {
                let (c, n) = (w[0], w[1]);
                let mid = ((c.0 + n.0) / 2.0, (c.1 + n.1) / 2.0);
                // A quadratic from cur over c to mid, as a cubic.
                let c1 = (
                    cur.0 + 2.0 / 3.0 * (c.0 - cur.0),
                    cur.1 + 2.0 / 3.0 * (c.1 - cur.1),
                );
                let c2 = (
                    mid.0 + 2.0 / 3.0 * (c.0 - mid.0),
                    mid.1 + 2.0 / 3.0 * (c.1 - mid.1),
                );
                cr.curve_to(c1.0, c1.1, c2.0, c2.1, mid.0, mid.1);
                cur = mid;
            }
            let last = pts[pts.len() - 1];
            cr.line_to(last.0, last.1);
        }
    }
}

fn set_color(cr: &cairo::Context, shape: &Shape) {
    let c = shape.color;
    cr.set_source_rgba(c.r, c.g, c.b, c.a);
}

/// Draws a mark (a redaction only as its outline, for the one being
/// dragged out; [`compose`] redacts).
pub fn draw_shape(cr: &cairo::Context, shape: &Shape) {
    cr.save().ok();
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    cr.set_line_width(shape.width);
    set_color(cr, shape);
    match &shape.kind {
        Kind::Pen { points } => {
            let pressured = points.iter().any(|p| p.2 < 1.0);
            if pressured && points.len() > 1 {
                // A stylus: each step as wide as it was pressed.
                for w in points.windows(2) {
                    let p = (w[0].2 + w[1].2) / 2.0;
                    cr.set_line_width(shape.width * (0.25 + 0.75 * p.clamp(0.0, 1.0)));
                    cr.move_to(w[0].0, w[0].1);
                    cr.line_to(w[1].0, w[1].1);
                    cr.stroke().ok();
                }
            } else {
                let pts: Vec<Point> = points.iter().map(|p| (p.0, p.1)).collect();
                smooth_path(cr, &pts);
                cr.stroke().ok();
            }
        }
        Kind::Highlighter { points } => {
            // Drawn opaque on its own, then multiplied in at once, so
            // where it crosses itself is no darker.
            cr.push_group();
            cr.set_source_rgb(shape.color.r, shape.color.g, shape.color.b);
            cr.set_line_cap(cairo::LineCap::Square);
            smooth_path(cr, points);
            cr.stroke().ok();
            cr.pop_group_to_source().ok();
            cr.set_operator(cairo::Operator::Multiply);
            cr.paint_with_alpha(HIGHLIGHT_ALPHA * shape.color.a).ok();
        }
        Kind::Line { from, to, arrow } => {
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let len = (dx * dx + dy * dy).sqrt();
            if *arrow && len > 0.0 {
                let head = arrow_head(shape.width).min(len);
                let (ux, uy) = (dx / len, dy / len);
                // The shaft stops inside the head, so its round end does
                // not show past the point.
                let base = (to.0 - ux * head * 0.8, to.1 - uy * head * 0.8);
                cr.move_to(from.0, from.1);
                cr.line_to(base.0, base.1);
                cr.stroke().ok();
                let half = head * 0.55;
                let back = (to.0 - ux * head, to.1 - uy * head);
                cr.move_to(to.0, to.1);
                cr.line_to(back.0 - uy * half, back.1 + ux * half);
                cr.line_to(back.0 + uy * half, back.1 - ux * half);
                cr.close_path();
                cr.fill().ok();
            } else {
                cr.move_to(from.0, from.1);
                cr.line_to(to.0, to.1);
                cr.stroke().ok();
            }
        }
        Kind::Rect { from, to, filled } => {
            cr.rectangle(
                from.0.min(to.0),
                from.1.min(to.1),
                (to.0 - from.0).abs(),
                (to.1 - from.1).abs(),
            );
            cr.set_line_join(cairo::LineJoin::Miter);
            if *filled {
                cr.fill_preserve().ok();
            }
            cr.stroke().ok();
        }
        Kind::Ellipse { from, to, filled } => {
            let (cx, cy) = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
            let (rx, ry) = (
                ((to.0 - from.0) / 2.0).abs().max(0.5),
                ((to.1 - from.1) / 2.0).abs().max(0.5),
            );
            cr.save().ok();
            cr.translate(cx, cy);
            cr.scale(rx, ry);
            cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
            cr.restore().ok();
            if *filled {
                cr.fill_preserve().ok();
            }
            cr.stroke().ok();
        }
        Kind::Text { at, text, size } => {
            let layout = text_layout(cr, text, *size);
            cr.move_to(at.0, at.1);
            pangocairo::functions::show_layout(cr, &layout);
        }
        Kind::Marker { at, number, radius } => {
            cr.arc(at.0, at.1, *radius, 0.0, std::f64::consts::TAU);
            cr.fill().ok();
            let words = number.to_string();
            let size = radius * if words.len() > 1 { 0.95 } else { 1.2 };
            let layout = text_layout(cr, &words, size);
            let (ink, _) = layout.pixel_extents();
            if shape.color.is_light() {
                cr.set_source_rgb(0.0, 0.0, 0.0);
            } else {
                cr.set_source_rgb(1.0, 1.0, 1.0);
            }
            cr.move_to(
                at.0 - f64::from(ink.x()) - f64::from(ink.width()) / 2.0,
                at.1 - f64::from(ink.y()) - f64::from(ink.height()) / 2.0,
            );
            pangocairo::functions::show_layout(cr, &layout);
        }
        Kind::Blur { from, to, .. } | Kind::Pixelate { from, to, .. } => {
            // Only while it is dragged out.
            cr.set_source_rgba(0.5, 0.5, 0.5, 0.35);
            cr.rectangle(
                from.0.min(to.0),
                from.1.min(to.1),
                (to.0 - from.0).abs(),
                (to.1 - from.1).abs(),
            );
            cr.fill_preserve().ok();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.0);
            cr.set_dash(&[4.0, 4.0], 0.0);
            cr.stroke().ok();
        }
    }
    cr.restore().ok();
}

/// Replaces the pixels under a redaction in `surface` (which shows
/// `area` of the image) with averages of `block`-sized squares: as they
/// are (pixelate), or blended smoothly between their centres (blur).
/// Either way only the averages are left of what was there.
fn redact(surface: &mut cairo::ImageSurface, shape: &Shape, area: Rect) {
    let (from, to, block, smooth) = match shape.kind {
        Kind::Blur { from, to, block } => (from, to, block, true),
        Kind::Pixelate { from, to, block } => (from, to, block, false),
        _ => return,
    };
    let r = Rect::spanning(from, to);
    let r = Rect {
        x: r.x - area.x,
        y: r.y - area.y,
        ..r
    };
    let (w, h, stride) = (surface.width(), surface.height(), surface.stride() as usize);
    let r = r.intersect(Rect {
        x: 0,
        y: 0,
        width: w,
        height: h,
    });
    if r.is_empty() {
        return;
    }
    let Ok(mut data) = surface.data() else { return };
    redact_pixels(&mut data, stride, r, block.round().max(2.0) as i32, smooth);
}

/// [`redact`] on raw ARGB32 rows.
pub fn redact_pixels(data: &mut [u8], stride: usize, r: Rect, block: i32, smooth: bool) {
    let (bw, bh) = (
        (r.width + block - 1) / block,
        (r.height + block - 1) / block,
    );
    // The average of each block (premultiplied channels, alpha).
    let mut avg = vec![[0f64; 4]; (bw * bh) as usize];
    for by in 0..bh {
        for bx in 0..bw {
            let (x0, y0) = (r.x + bx * block, r.y + by * block);
            let (x1, y1) = (
                (x0 + block).min(r.x + r.width),
                (y0 + block).min(r.y + r.height),
            );
            let mut sum = [0f64; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let o = y as usize * stride + x as usize * 4;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += f64::from(data[o + c]);
                    }
                }
            }
            let n = f64::from((x1 - x0) * (y1 - y0));
            avg[(by * bw + bx) as usize] = sum.map(|s| s / n);
        }
    }
    let at = |bx: i32, by: i32| avg[(by.clamp(0, bh - 1) * bw + bx.clamp(0, bw - 1)) as usize];
    for y in r.y..r.y + r.height {
        for x in r.x..r.x + r.width {
            let px = if smooth {
                // Between the centres of the four nearest blocks.
                let fx = (f64::from(x - r.x) + 0.5) / f64::from(block) - 0.5;
                let fy = (f64::from(y - r.y) + 0.5) / f64::from(block) - 0.5;
                let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
                let (tx, ty) = (fx - f64::from(ix), fy - f64::from(iy));
                let (a, b, c, d) = (
                    at(ix, iy),
                    at(ix + 1, iy),
                    at(ix, iy + 1),
                    at(ix + 1, iy + 1),
                );
                let mut out = [0f64; 4];
                for i in 0..4 {
                    out[i] = (a[i] * (1.0 - tx) + b[i] * tx) * (1.0 - ty)
                        + (c[i] * (1.0 - tx) + d[i] * tx) * ty;
                }
                out
            } else {
                at((x - r.x) / block, (y - r.y) / block)
            };
            let o = y as usize * stride + x as usize * 4;
            // Native-endian ARGB: keep each colour channel within alpha.
            let alpha_index = if cfg!(target_endian = "little") { 3 } else { 0 };
            let alpha = px[alpha_index].round().clamp(0.0, 255.0);
            for c in 0..4 {
                let v = px[c].round().clamp(0.0, 255.0);
                data[o + c] = if c == alpha_index {
                    alpha as u8
                } else {
                    v.min(alpha) as u8
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::doc::Rgba;

    #[test]
    fn png_round_trip() {
        let img = Image::from_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]);
        let mut s = compose(&img, &State::default());
        let png = encode_png(&mut s);
        let back = decode_png(&png).unwrap();
        assert_eq!(back, img);
    }

    #[test]
    fn crop_shows_only_the_area() {
        let mut rgba = vec![0u8; 4 * 4 * 4];
        for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px.copy_from_slice(&[i as u8 * 10, 0, 0, 255]);
        }
        let img = Image::from_rgba(4, 4, &rgba);
        let state = State {
            shapes: Vec::new(),
            crop: Some(Rect {
                x: 1,
                y: 2,
                width: 2,
                height: 1,
            }),
        };
        let mut s = compose(&img, &state);
        let out = decode_png(&encode_png(&mut s)).unwrap();
        assert_eq!((out.width, out.height), (2, 1));
        assert_eq!(out.to_rgba(), [90, 0, 0, 255, 100, 0, 0, 255]);
    }

    #[test]
    fn text_has_a_size() {
        let (w, h) = text_size("Hello", 20.0);
        assert!(w > 20.0 && h >= 20.0, "{w}×{h}");
        let _ = Rgba::rgb(0, 0, 0);
    }
}
