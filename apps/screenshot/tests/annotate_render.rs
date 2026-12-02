//! The annotator's marks as saved (helixdesktop/apps#218): each tool
//! drawn into a PNG file, decoded again and compared with a reference
//! image in `tests/annotate-ref/1` and, for the same marks on an image
//! of twice the scale, `tests/annotate-ref/2`. Blur and pixelate must
//! leave nothing of the original detail. What the canvas paints at 100 %
//! is the saved image, pixel for pixel.
//!
//! `HELIX_BLESS_REFS=1` writes the reference images anew (look at them
//! before committing them).

use std::path::PathBuf;

use gtk::cairo;
use helix_screenshot::annotate::doc::{Doc, Image, Kind, Rect, Rgba, Shape};
use helix_screenshot::annotate::render;
use helix_screenshot::annotate::view::View;

const W: i32 = 200;
const H: i32 = 150;
const RED: Rgba = Rgba::rgb(0xe0, 0x1b, 0x24);
const BLUE: Rgba = Rgba::rgb(0x35, 0x84, 0xe4);
const YELLOW: Rgba = Rgba::rgb(0xf6, 0xd3, 0x2d);
const BLACK: Rgba = Rgba::rgb(0, 0, 0);

/// The background at `scale`: light, with a dark grid every 10 pixels
/// (20 at scale 2), the same picture at either scale.
fn background(scale: i32) -> Image {
    let (w, h) = (W * scale, H * scale);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = (x / scale, y / scale);
            let grid = sx % 10 == 0 || sy % 10 == 0;
            let v = if grid {
                60
            } else {
                235 - ((sx + sy) / 8) as u8
            };
            rgba.extend_from_slice(&[v, v, v.saturating_add(10), 255]);
        }
    }
    Image::from_rgba(w, h, &rgba)
}

/// Noise, for the redaction tests.
fn noise(w: i32, h: i32) -> Image {
    let mut seed: u32 = 12345;
    let mut next = || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 16) as u8
    };
    let rgba: Vec<u8> = (0..w * h)
        .flat_map(|_| [next(), next(), next(), 255])
        .collect();
    Image::from_rgba(w, h, &rgba)
}

fn shape(kind: Kind, color: Rgba, width: f64) -> Shape {
    Shape { kind, color, width }
}

/// The marks each test draws, at scale 1.
fn marks(tool: &str) -> Vec<Shape> {
    let wave: Vec<(f64, f64)> = (0..=40)
        .map(|i| {
            (
                20.0 + f64::from(i) * 4.0,
                75.0 + 30.0 * (f64::from(i) / 5.0).sin(),
            )
        })
        .collect();
    match tool {
        "pen" => vec![shape(
            Kind::Pen {
                points: wave.iter().map(|p| (p.0, p.1, 1.0)).collect(),
            },
            RED,
            4.0,
        )],
        "pen-pressure" => vec![shape(
            Kind::Pen {
                points: wave
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (p.0, p.1, i as f64 / 40.0))
                    .collect(),
            },
            BLUE,
            8.0,
        )],
        "highlighter" => vec![shape(
            Kind::Highlighter {
                points: vec![(20.0, 40.0), (100.0, 42.0), (180.0, 40.0)],
            },
            YELLOW,
            16.0,
        )],
        "line" => vec![shape(
            Kind::Line {
                from: (20.0, 130.0),
                to: (180.0, 20.0),
                arrow: false,
            },
            RED,
            4.0,
        )],
        "arrow" => vec![shape(
            Kind::Line {
                from: (20.0, 130.0),
                to: (170.0, 30.0),
                arrow: true,
            },
            RED,
            4.0,
        )],
        "rectangle" => vec![shape(
            Kind::Rect {
                from: (30.0, 30.0),
                to: (170.0, 110.0),
                filled: false,
            },
            BLUE,
            4.0,
        )],
        "rectangle-filled" => vec![shape(
            Kind::Rect {
                from: (30.0, 30.0),
                to: (170.0, 110.0),
                filled: true,
            },
            BLUE,
            4.0,
        )],
        "ellipse" => vec![shape(
            Kind::Ellipse {
                from: (30.0, 30.0),
                to: (170.0, 120.0),
                filled: false,
            },
            RED,
            4.0,
        )],
        "ellipse-filled" => vec![shape(
            Kind::Ellipse {
                from: (30.0, 30.0),
                to: (170.0, 120.0),
                filled: true,
            },
            RED,
            4.0,
        )],
        "markers" => (1..=3)
            .map(|n| {
                shape(
                    Kind::Marker {
                        at: (40.0 + f64::from(n) * 30.0, 75.0),
                        number: n,
                        radius: 14.0,
                    },
                    RED,
                    4.0,
                )
            })
            .collect(),
        _ => unreachable!(),
    }
}

const TOOLS: [&str; 10] = [
    "pen",
    "pen-pressure",
    "highlighter",
    "line",
    "arrow",
    "rectangle",
    "rectangle-filled",
    "ellipse",
    "ellipse-filled",
    "markers",
];

/// The marks at `scale`: every point, width and size times it.
fn scaled(mut s: Shape, k: f64) -> Shape {
    let m = |p: &mut (f64, f64)| {
        p.0 *= k;
        p.1 *= k;
    };
    s.width *= k;
    match &mut s.kind {
        Kind::Pen { points } => points.iter_mut().for_each(|p| {
            p.0 *= k;
            p.1 *= k;
        }),
        Kind::Highlighter { points } => points.iter_mut().for_each(m),
        Kind::Line { from, to, .. }
        | Kind::Rect { from, to, .. }
        | Kind::Ellipse { from, to, .. } => {
            m(from);
            m(to);
        }
        Kind::Blur { from, to, block } | Kind::Pixelate { from, to, block } => {
            m(from);
            m(to);
            *block *= k;
        }
        Kind::Text { at, size, .. } => {
            m(at);
            *size *= k;
        }
        Kind::Marker { at, radius, .. } => {
            m(at);
            *radius *= k;
        }
    }
    s
}

/// Saves the document into a file as the annotator does, and reads it
/// back.
fn saved(doc: &Doc, name: &str) -> Image {
    let dir = std::env::temp_dir().join(format!("helix-annotate-render-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.png"));
    render::write_atomically(&path, &render::document_png(doc)).unwrap();
    let image = decode(&std::fs::read(&path).unwrap());
    std::fs::remove_file(&path).unwrap();
    image
}

/// Decoded with the png crate alone (not the annotator's decoder).
fn decode(bytes: &[u8]) -> Image {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(
        (info.color_type, info.bit_depth),
        (png::ColorType::Rgba, png::BitDepth::Eight)
    );
    Image::from_rgba(
        info.width as i32,
        info.height as i32,
        &buf[..info.buffer_size()],
    )
}

fn ref_path(scale: i32, tool: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/annotate-ref/{scale}/{tool}.png"))
}

/// Whether to compare pixel (x, y) at `scale` (not inside the markers'
/// numbers, whose glyphs depend on the fonts installed).
fn compared(tool: &str, x: i32, y: i32, scale: i32) -> bool {
    if tool != "markers" {
        return true;
    }
    let (x, y) = (
        f64::from(x) / f64::from(scale),
        f64::from(y) / f64::from(scale),
    );
    (1..=3).all(|n| (x - (40.0 + f64::from(n) * 30.0)).hypot(y - 75.0) > 10.0)
}

/// `got` and `want` match: the same size, and at most 0.5 % of the
/// compared pixels off by more than 32 in a channel (antialiasing may
/// differ a little between cairo versions).
fn assert_matches(tool: &str, scale: i32, got: &Image, want: &Image) {
    assert_eq!(
        (got.width, got.height),
        (want.width, want.height),
        "{tool} at {scale}"
    );
    let (g, w) = (got.to_rgba(), want.to_rgba());
    let mut off = 0;
    let mut total = 0;
    for y in 0..got.height {
        for x in 0..got.width {
            if !compared(tool, x, y, scale) {
                continue;
            }
            total += 1;
            let o = ((y * got.width + x) * 4) as usize;
            if (0..4).any(|c| g[o + c].abs_diff(w[o + c]) > 32) {
                off += 1;
            }
        }
    }
    assert!(
        off * 200 <= total,
        "{tool} at scale {scale}: {off} of {total} pixels differ from {}",
        ref_path(scale, tool).display()
    );
}

#[test]
fn each_tool_matches_its_reference() {
    let bless = std::env::var("HELIX_BLESS_REFS").is_ok_and(|v| v == "1");
    for scale in [1, 2] {
        for tool in TOOLS {
            let mut doc = Doc::new(background(scale));
            for m in marks(tool) {
                doc.push(scaled(m, f64::from(scale)));
            }
            let got = saved(&doc, &format!("{tool}-{scale}"));
            assert_eq!((got.width, got.height), (W * scale, H * scale));
            let path = ref_path(scale, tool);
            if bless {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, render::document_png(&doc)).unwrap();
                continue;
            }
            let want =
                decode(&std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())));
            assert_matches(tool, scale, &got, &want);
            // Something was drawn.
            assert_ne!(got.to_rgba(), background(scale).to_rgba(), "{tool}");
        }
    }
}

/// The marks' colours where they are, independently of the references.
#[test]
fn marks_are_where_they_were_drawn() {
    for scale in [1, 2] {
        let k = f64::from(scale);
        let px = |img: &Image, x: f64, y: f64| {
            let rgba = img.to_rgba();
            let o = (((y * k) as i32 * img.width + (x * k) as i32) * 4) as usize;
            [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]]
        };
        let render = |tool: &str| {
            let mut doc = Doc::new(background(scale));
            for m in marks(tool) {
                doc.push(scaled(m, k));
            }
            saved(&doc, tool)
        };
        // A filled rectangle: blue inside, its outline too, the
        // background outside.
        let r = render("rectangle-filled");
        assert_eq!(px(&r, 100.0, 70.0), [0x35, 0x84, 0xe4, 255]);
        assert_eq!(px(&r, 30.0, 70.0), [0x35, 0x84, 0xe4, 255]);
        assert_ne!(px(&r, 25.0, 70.0), [0x35, 0x84, 0xe4, 255]);
        // An outline only: the background inside.
        let r = render("rectangle");
        assert_eq!(px(&r, 30.0, 70.0), [0x35, 0x84, 0xe4, 255]);
        assert_eq!(
            px(&r, 100.0, 70.0),
            px(&saved(&Doc::new(background(scale)), "bg"), 100.0, 70.0)
        );
        // The highlighter multiplies: the grid line under it stays dark,
        // the light background turns yellowish.
        let r = render("highlighter");
        let on_grid = px(&r, 60.0, 41.0);
        assert!(on_grid[0] < 70 && on_grid[2] < 40, "{on_grid:?}");
        let on_light = px(&r, 65.0, 41.0);
        assert!(
            on_light[0] > 200 && on_light[1] > 180 && on_light[2] < 150,
            "{on_light:?}"
        );
        // The arrow's head is solid at its point.
        let r = render("arrow");
        assert_eq!(px(&r, 166.0, 33.5)[..3], [0xe0, 0x1b, 0x24]);
        // A marker: red ring, its number light on it.
        let r = render("markers");
        assert_eq!(px(&r, 70.0 - 11.0, 75.0), [0xe0, 0x1b, 0x24, 255]);
    }
}

/// Text: in its colour within its measured box, nothing outside it.
#[test]
fn text_is_drawn_in_its_box() {
    for scale in [1, 2] {
        let k = f64::from(scale);
        let mut doc = Doc::new(Image::from_rgba(
            W * scale,
            H * scale,
            &vec![255; (W * H * scale * scale * 4) as usize],
        ));
        let size = 24.0 * k;
        doc.push(shape(
            Kind::Text {
                at: (20.0 * k, 40.0 * k),
                text: "Hello".into(),
                size,
            },
            RED,
            4.0,
        ));
        let img = saved(&doc, "text");
        let (tw, th) = render::text_size("Hello", size);
        let rgba = img.to_rgba();
        let mut inside = 0;
        for y in 0..img.height {
            for x in 0..img.width {
                let o = ((y * img.width + x) * 4) as usize;
                let white = rgba[o..o + 3] == [255, 255, 255];
                let (fx, fy) = (f64::from(x), f64::from(y));
                let in_box = fx >= 20.0 * k - 1.0
                    && fx <= 20.0 * k + tw + 1.0
                    && fy >= 40.0 * k - 1.0
                    && fy <= 40.0 * k + th + 1.0;
                if !white {
                    assert!(in_box, "ink at {x},{y} outside the text's box");
                    if rgba[o..o + 3] == [0xe0, 0x1b, 0x24] {
                        inside += 1;
                    }
                }
            }
        }
        assert!(
            inside > 20 * scale * scale,
            "solid red glyph pixels: {inside}"
        );
    }
}

/// Blur and pixelate replace the pixels: each one differs from the
/// source, is opaque, and the area is smooth (blur) or in flat squares
/// (pixelate), so the noise under it cannot be read back. Marks below
/// are redacted with the image; marks above are not.
#[test]
fn redaction_destroys_the_pixels() {
    for scale in [1, 2] {
        let k = f64::from(scale);
        for pixelate in [false, true] {
            let source = noise(W * scale, H * scale);
            let mut doc = Doc::new(source.clone());
            let area = ((40.0 * k, 30.0 * k), (160.0 * k, 110.0 * k));
            let block = 12.0 * k;
            // A black line under the redaction, a blue one over it.
            doc.push(shape(
                Kind::Line {
                    from: (50.0 * k, 70.0 * k),
                    to: (150.0 * k, 70.0 * k),
                    arrow: false,
                },
                BLACK,
                6.0 * k,
            ));
            let kind = if pixelate {
                Kind::Pixelate {
                    from: area.0,
                    to: area.1,
                    block,
                }
            } else {
                Kind::Blur {
                    from: area.0,
                    to: area.1,
                    block,
                }
            };
            doc.push(shape(kind, RED, 4.0));
            doc.push(shape(
                Kind::Line {
                    from: (50.0 * k, 100.0 * k),
                    to: (150.0 * k, 100.0 * k),
                    arrow: false,
                },
                BLUE,
                4.0 * k,
            ));
            let got = saved(&doc, "redacted");
            let (g, s) = (got.to_rgba(), source.to_rgba());
            let r = Rect::spanning(area.0, area.1);
            let at = |x: i32, y: i32| ((y * got.width + x) * 4) as usize;
            let mut colours = std::collections::HashSet::new();
            let mut steepest = 0u8;
            // Under the blue line (round ends included).
            let over = |x: i32, y: i32| {
                (y as f64 - 100.0 * k).abs() <= 2.0 * k + 1.0
                    && (48.0 * k - 1.0..=152.0 * k + 1.0).contains(&(x as f64))
            };
            for y in r.y..r.y + r.height {
                for x in r.x..r.x + r.width {
                    let o = at(x, y);
                    if over(x, y) {
                        continue;
                    }
                    assert_eq!(g[o + 3], 255, "opaque at {x},{y}");
                    assert_ne!(
                        g[o..o + 3],
                        s[o..o + 3],
                        "pixel {x},{y} kept (scale {scale}, pixelate {pixelate})"
                    );
                    assert_ne!(
                        g[o..o + 3],
                        [0, 0, 0],
                        "the black line shows through at {x},{y}"
                    );
                    colours.insert([g[o], g[o + 1], g[o + 2]]);
                    if x + 1 < r.x + r.width && !over(x + 1, y) {
                        let n = at(x + 1, y);
                        for c in 0..3 {
                            steepest = steepest.max(g[o + c].abs_diff(g[n + c]));
                        }
                    }
                }
            }
            let blocks =
                ((r.width as f64 / block).ceil() * (r.height as f64 / block).ceil()) as usize;
            if pixelate {
                assert!(
                    colours.len() <= blocks,
                    "{} colours in {blocks} squares",
                    colours.len()
                );
            } else {
                // Smooth: neighbours differ little (the noise's differ by
                // about 85 on average).
                assert!(steepest <= 24, "blur steps by {steepest}");
            }
            // The blue line above it is drawn as it is.
            let o = at((100.0 * k) as i32, (100.0 * k) as i32);
            assert_eq!(g[o..o + 4], [0x35, 0x84, 0xe4, 255]);
            // Outside it, the source (where no line is).
            for (x, y) in [
                (10, 10),
                (W * scale - 1, H * scale - 1),
                (r.x - 1, r.y + 5),
                (r.x + r.width, r.y + 5),
            ] {
                assert_eq!(
                    g[at(x, y)..at(x, y) + 4],
                    s[at(x, y)..at(x, y) + 4],
                    "{x},{y}"
                );
            }
        }
    }
}

/// Crop keeps the marks where they were on the image.
#[test]
fn crop_then_marks() {
    let mut doc = Doc::new(background(1));
    doc.push(shape(
        Kind::Rect {
            from: (60.0, 50.0),
            to: (100.0, 90.0),
            filled: true,
        },
        BLUE,
        2.0,
    ));
    doc.crop(Rect {
        x: 50,
        y: 40,
        width: 80,
        height: 60,
    });
    let img = saved(&doc, "cropped");
    assert_eq!((img.width, img.height), (80, 60));
    let rgba = img.to_rgba();
    let px = |x: i32, y: i32| {
        rgba[((y * 80 + x) * 4) as usize..((y * 80 + x) * 4 + 4) as usize].to_vec()
    };
    assert_eq!(
        px(30, 30),
        [0x35, 0x84, 0xe4, 255],
        "the rectangle's middle (80, 70) in the image"
    );
    assert_ne!(px(5, 5), [0x35, 0x84, 0xe4, 255]);
    doc.undo();
    assert_eq!(saved(&doc, "uncropped").width, W);
}

/// The canvas paints the saved image: at 100 % exactly, at 200 % (a
/// monitor at scale 2 showing it pixel for pixel) each pixel doubled.
#[test]
fn the_canvas_shows_what_is_saved() {
    let mut doc = Doc::new(background(1));
    for m in marks("arrow").into_iter().chain(marks("markers")) {
        doc.push(m);
    }
    doc.push(shape(
        Kind::Blur {
            from: (10.0, 10.0),
            to: (60.0, 50.0),
            block: 12.0,
        },
        RED,
        4.0,
    ));
    let saved_image = saved(&doc, "canvas");
    let composed = render::compose(&doc.image, &doc.state);
    for zoom in [1.0, 2.0] {
        let (cw, ch) = ((f64::from(W) * zoom) as i32, (f64::from(H) * zoom) as i32);
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, cw, ch).unwrap();
        {
            let cr = cairo::Context::new(&surface).unwrap();
            let view = View {
                zoom: Some(zoom),
                center: None,
            };
            let layout = view.layout(doc.visible(), (f64::from(cw), f64::from(ch)), 1.0);
            assert_eq!(layout.offset, (0.0, 0.0));
            render::paint_view(&cr, &composed, &layout, 1.0, None);
        }
        let shown = decode(&render::encode_png(&mut surface));
        let (a, b) = (shown.to_rgba(), saved_image.to_rgba());
        for y in 0..ch {
            for x in 0..cw {
                let o = ((y * cw + x) * 4) as usize;
                let (sx, sy) = ((f64::from(x) / zoom) as i32, (f64::from(y) / zoom) as i32);
                let p = ((sy * W + sx) * 4) as usize;
                assert_eq!(a[o..o + 4], b[p..p + 4], "canvas {x},{y} at {zoom}×");
            }
        }
    }
}
