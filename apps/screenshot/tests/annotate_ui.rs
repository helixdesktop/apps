//! The annotator's window (helixdesktop/apps#218) on a private headless
//! display, with in-memory settings: drawing with the pointer lands in
//! image pixels, Escape finishes a stroke, undo and redo, crop and undo,
//! a text edited again by clicking it, the keyboard selecting, moving and
//! deleting marks, numbered markers, Save keeping the original until the
//! window closes (or for good with Keep Originals), Copy putting
//! `image/png` on the clipboard, and closing with unsaved changes asking
//! first.
//!
//! One test: GTK starts once per process.

use std::path::Path;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use helix_app_common::Prefs;
use helix_screenshot::annotate::doc::{Image, Kind, State};
use helix_screenshot::annotate::{render, Annotator, Tool};

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let ctx = glib::MainContext::default();
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn settle(ms: u64) {
    let ctx = glib::MainContext::default();
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A 200×150 screenshot: grey, with a dark square.
fn write_shot(path: &Path) -> Vec<u8> {
    let mut rgba = Vec::new();
    for y in 0..150 {
        for x in 0..200 {
            let dark = (50..90).contains(&x) && (40..80).contains(&y);
            let v = if dark { 40 } else { 200 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let png = render::encode_png(&mut render::compose(
        &Image::from_rgba(200, 150, &rgba),
        &State::default(),
    ));
    std::fs::write(path, &png).unwrap();
    png
}

fn shown(a: &Annotator) -> Annotator {
    a.window().present();
    wait_for("the canvas", || {
        helix_app_common::testing::follow_default_size(a.window());
        a.canvas().width() > 300 && a.canvas().height() > 200
    });
    settle(50);
    a.clone()
}

/// A press, a drag and a release from image point `from` to `to`.
fn drag(a: &Annotator, from: (f64, f64), to: (f64, f64)) {
    a.press(a.to_canvas(from), None);
    let mid = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
    a.motion(a.to_canvas(mid), None);
    a.release(a.to_canvas(to));
}

fn click(a: &Annotator, at: (f64, f64)) {
    a.press(a.to_canvas(at), None);
    a.release(a.to_canvas(at));
}

fn count(a: &Annotator) -> usize {
    a.with_doc(|d| d.state.shapes.len())
}

fn close(p: (f64, f64), q: (f64, f64)) -> bool {
    (p.0 - q.0).abs() < 0.01 && (p.1 - q.1).abs() < 0.01
}

fn text_of(a: &Annotator, i: usize) -> String {
    a.with_doc(|d| match &d.state.shapes[i].kind {
        Kind::Text { text, .. } => text.clone(),
        other => panic!("not a text: {other:?}"),
    })
}

fn pixels(png: &[u8]) -> Vec<u8> {
    render::decode_png(png).unwrap().to_rgba()
}

fn respond(a: &Annotator, response: &str) {
    let dialog = a.window().visible_dialog().expect("a dialog");
    // As its buttons do: the dialog closes, then says which.
    dialog.force_close();
    dialog.emit_by_name::<()>("response", &[&response]);
}

#[test]
fn annotator_window() {
    // Before GTK or GIO read them.
    std::env::set_var("GSETTINGS_BACKEND", "memory");
    std::env::set_var("GDK_DEBUG", "no-portals");
    let Some(_display) = helix_app_common::testing::headless_gtk() else {
        return;
    };
    adw::init().unwrap();
    helix_app_common::register_icons();
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(false);
    }
    let app = adw::Application::builder()
        .application_id("org.helixdesktop.Screenshot.Annotator.Test")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let dir = std::env::temp_dir().join(format!("helix-annotate-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Screenshot From now.png");
    let first = write_shot(&path);
    let original = dir.join("Screenshot From now (original).png");

    let a = Annotator::open(&app, &path, Prefs::new("org.helixdesktop.Screenshot")).unwrap();
    let a = shown(&a);
    assert_eq!(a.tool(), Tool::Pen, "the pen at first");
    assert!(
        helix_app_common::testing::label_mismatch(a.canvas(), "Image being annotated").is_none()
    );

    // A rectangle dragged out lands in image pixels.
    a.set_tool(Tool::Rect);
    drag(&a, (20.0, 20.0), (60.0, 50.0));
    a.with_doc(|d| match d.state.shapes[0].kind {
        Kind::Rect { from, to, filled } => {
            assert!(
                close(from, (20.0, 20.0)) && close(to, (60.0, 50.0)) && !filled,
                "{from:?} {to:?}"
            );
        }
        ref other => panic!("{other:?}"),
    });

    // Escape finishes the stroke being drawn.
    a.set_tool(Tool::Pen);
    a.press(a.to_canvas((100.0, 100.0)), None);
    a.motion(a.to_canvas((120.0, 110.0)), Some(0.5));
    a.motion(a.to_canvas((140.0, 100.0)), Some(1.0));
    a.escape();
    assert_eq!(count(&a), 2);
    a.with_doc(|d| match &d.state.shapes[1].kind {
        Kind::Pen { points } => assert_eq!(points.len(), 3),
        other => panic!("{other:?}"),
    });
    assert!(
        a.window().is_visible(),
        "Escape finished the stroke and did not close"
    );

    // Undo and redo, as the header bar's buttons do.
    WidgetExt::activate_action(a.window(), "win.undo", None).unwrap();
    assert_eq!(count(&a), 1);
    WidgetExt::activate_action(a.window(), "win.redo", None).unwrap();
    assert_eq!(count(&a), 2);

    // Crop, then undo it.
    a.set_tool(Tool::Crop);
    drag(&a, (10.0, 10.0), (110.0, 90.0));
    a.with_doc(|d| {
        assert_eq!(
            (
                d.visible().x,
                d.visible().y,
                d.visible().width,
                d.visible().height
            ),
            (10, 10, 100, 80)
        )
    });
    assert_eq!(count(&a), 2, "marks are kept");
    WidgetExt::activate_action(a.window(), "win.undo", None).unwrap();
    a.with_doc(|d| assert_eq!(d.visible(), d.image.bounds()));

    // A text, then edited again by clicking it.
    a.set_tool(Tool::Text);
    click(&a, (100.0, 40.0));
    wait_for("the text entry", || a.text_popover().is_visible());
    a.text_entry().set_text("Helo");
    a.text_entry().emit_activate();
    wait_for("the entry to close", || !a.text_popover().is_visible());
    assert_eq!(count(&a), 3);
    assert_eq!(text_of(&a, 2), "Helo");
    click(&a, (106.0, 50.0));
    wait_for("the text entry again", || a.text_popover().is_visible());
    assert_eq!(a.text_entry().text(), "Helo", "the text to edit");
    a.text_entry().set_text("Hello");
    a.text_entry().emit_activate();
    wait_for("the entry to close", || !a.text_popover().is_visible());
    assert_eq!(count(&a), 3, "edited, not added");
    assert_eq!(text_of(&a, 2), "Hello");
    WidgetExt::activate_action(a.window(), "win.undo", None).unwrap();
    assert_eq!(text_of(&a, 2), "Helo");
    WidgetExt::activate_action(a.window(), "win.redo", None).unwrap();
    assert_eq!(text_of(&a, 2), "Hello");

    // The keyboard: Tab selects the first mark, an arrow moves it, Delete
    // removes it; undo brings it back.
    a.set_tool(Tool::Select);
    // The text edited is still selected: Escape lets it go.
    assert_eq!(a.selected(), Some(2));
    a.escape();
    assert_eq!(a.selected(), None);
    assert!(a.window().is_visible());
    assert_eq!(
        a.key(gdk::Key::Tab, gdk::ModifierType::empty()),
        glib::Propagation::Stop
    );
    assert_eq!(a.selected(), Some(0));
    a.key(gdk::Key::Right, gdk::ModifierType::SHIFT_MASK);
    a.with_doc(|d| match d.state.shapes[0].kind {
        Kind::Rect { from, .. } => assert!(close(from, (30.0, 20.0)), "{from:?}"),
        ref other => panic!("{other:?}"),
    });
    a.key(gdk::Key::Delete, gdk::ModifierType::empty());
    assert_eq!(count(&a), 2);
    WidgetExt::activate_action(a.window(), "win.undo", None).unwrap();
    assert_eq!(count(&a), 3);
    // Past the last mark the focus moves on.
    a.key(gdk::Key::ISO_Left_Tab, gdk::ModifierType::SHIFT_MASK);
    assert_eq!(a.selected(), Some(2));
    assert_eq!(
        a.key(gdk::Key::Tab, gdk::ModifierType::empty()),
        glib::Propagation::Proceed
    );
    assert_eq!(a.selected(), None);
    // A mark dragged with the pointer.
    drag(&a, (30.0, 35.0), (35.0, 40.0));
    a.with_doc(|d| match d.state.shapes[0].kind {
        Kind::Rect { from, .. } => assert!(close(from, (35.0, 25.0)), "{from:?}"),
        ref other => panic!("{other:?}"),
    });

    // Numbered markers count up.
    a.set_tool(Tool::Marker);
    click(&a, (150.0, 30.0));
    click(&a, (170.0, 30.0));
    let numbers: Vec<u32> = a.with_doc(|d| {
        d.state
            .shapes
            .iter()
            .filter_map(|s| match s.kind {
                Kind::Marker { number, .. } => Some(number),
                _ => None,
            })
            .collect()
    });
    assert_eq!(numbers, [1, 2]);

    // Save: over the file, the original kept beside it.
    a.save().unwrap();
    let saved = std::fs::read(&path).unwrap();
    assert_eq!(pixels(&saved), pixels(&a.png()));
    assert_ne!(pixels(&saved), pixels(&first));
    assert_eq!(
        std::fs::read(&original).unwrap(),
        first,
        "the original, as it was"
    );
    assert_eq!(a.original_of(&path).as_deref(), Some(original.as_path()));
    assert!(a.with_doc(|d| !d.is_dirty()));
    // Saving again keeps the first original.
    a.set_tool(Tool::Arrow);
    drag(&a, (10.0, 140.0), (60.0, 100.0));
    a.save().unwrap();
    assert_eq!(std::fs::read(&original).unwrap(), first);
    let saved = std::fs::read(&path).unwrap();

    // Copy: the image as PNG on the clipboard.
    a.copy();
    let clipboard = a.canvas().clipboard();
    assert!(
        clipboard.formats().contain_mime_type("image/png"),
        "{}",
        clipboard.formats()
    );
    // Read as another app would (the clipboard writes it from this
    // main loop, so the reading must not block it).
    let copied = glib::MainContext::default().block_on(async {
        let (stream, mime) = clipboard
            .read_future(&["image/png"], glib::Priority::DEFAULT)
            .await
            .unwrap();
        assert_eq!(mime, "image/png");
        let mut copied = Vec::new();
        loop {
            let bytes = stream
                .read_bytes_future(65536, glib::Priority::DEFAULT)
                .await
                .unwrap();
            if bytes.is_empty() {
                break;
            }
            copied.extend_from_slice(&bytes);
        }
        copied
    });
    assert_eq!(pixels(&copied), pixels(&saved));

    // Closing with an unsaved change asks first: Cancel keeps it open,
    // Discard closes without saving; then the original goes.
    a.set_tool(Tool::Ellipse);
    drag(&a, (120.0, 60.0), (190.0, 140.0));
    a.window().close();
    settle(50);
    assert!(a.window().is_visible(), "still open while it asks");
    respond(&a, "cancel");
    // libadwaita 1.5 lets the dialog go once its closing animation ends.
    wait_for("the dialog to close", || {
        a.window().visible_dialog().is_none()
    });
    assert!(a.window().is_visible());
    a.window().close();
    settle(50);
    respond(&a, "discard");
    wait_for("the window to close", || !a.window().is_visible());
    assert_eq!(
        std::fs::read(&path).unwrap(),
        saved,
        "the change was not saved"
    );
    assert!(!original.exists(), "the original is removed on closing");

    // With Keep Originals the original stays.
    let other = dir.join("Other.png");
    let other_first = write_shot(&other);
    let b =
        shown(&Annotator::open(&app, &other, Prefs::new("org.helixdesktop.Screenshot")).unwrap());
    b.set_keep_originals(true);
    assert!(b.keep_originals());
    b.set_tool(Tool::Blur);
    drag(&b, (40.0, 30.0), (100.0, 90.0));
    WidgetExt::activate_action(b.window(), "win.save", None).unwrap();
    // Nothing unsaved: it closes without asking.
    b.window().close();
    wait_for("the window to close", || !b.window().is_visible());
    let kept = dir.join("Other (original).png");
    assert_eq!(std::fs::read(&kept).unwrap(), other_first, "kept");
    assert_ne!(
        pixels(&std::fs::read(&other).unwrap()),
        pixels(&other_first)
    );

    std::fs::remove_dir_all(&dir).unwrap();
}
