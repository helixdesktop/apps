//! The annotator's window: the image fitted to it with the marks, tools
//! along the bottom, Undo and Redo, Copy and Save in the header bar.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{cairo, gdk, gio, glib};

use helix_app_common::i18n::tr;
use helix_app_common::{trf, Prefs};

use super::doc::{bounds, Doc, Image, Kind, Point, Rect, Rgba, Shape};
use super::originals::Originals;
use super::render;
use super::view::View;

/// The annotator's settings (`org.helixdesktop.Screenshot`).
pub const SCHEMA: &str = "org.helixdesktop.Screenshot";
/// Keep `NAME (original).png` when the annotator closes.
pub const KEEP_ORIGINALS: &str = "keep-originals";

/// What a press on the canvas does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pen,
    Highlighter,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Text,
    Marker,
    Blur,
    Pixelate,
    Crop,
}

impl Tool {
    pub const ALL: [Tool; 12] = [
        Tool::Select,
        Tool::Pen,
        Tool::Highlighter,
        Tool::Line,
        Tool::Arrow,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Text,
        Tool::Marker,
        Tool::Blur,
        Tool::Pixelate,
        Tool::Crop,
    ];

    /// The action target naming it.
    pub fn id(self) -> &'static str {
        match self {
            Tool::Select => "select",
            Tool::Pen => "pen",
            Tool::Highlighter => "highlighter",
            Tool::Line => "line",
            Tool::Arrow => "arrow",
            Tool::Rect => "rectangle",
            Tool::Ellipse => "ellipse",
            Tool::Text => "text",
            Tool::Marker => "marker",
            Tool::Blur => "blur",
            Tool::Pixelate => "pixelate",
            Tool::Crop => "crop",
        }
    }

    pub fn from_id(id: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::Select => tr("Select"),
            Tool::Pen => tr("Pen"),
            Tool::Highlighter => tr("Highlighter"),
            Tool::Line => tr("Line"),
            Tool::Arrow => tr("Arrow"),
            Tool::Rect => tr("Rectangle"),
            Tool::Ellipse => tr("Ellipse"),
            Tool::Text => tr("Text"),
            Tool::Marker => tr("Numbered Marker"),
            Tool::Blur => tr("Blur"),
            Tool::Pixelate => tr("Pixelate"),
            Tool::Crop => tr("Crop"),
        }
    }

    /// Its key (without modifiers).
    pub fn key(self) -> char {
        match self {
            Tool::Select => 'S',
            Tool::Pen => 'P',
            Tool::Highlighter => 'H',
            Tool::Line => 'L',
            Tool::Arrow => 'A',
            Tool::Rect => 'R',
            Tool::Ellipse => 'E',
            Tool::Text => 'T',
            Tool::Marker => 'N',
            Tool::Blur => 'B',
            Tool::Pixelate => 'X',
            Tool::Crop => 'C',
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Tool::Select => "annotate-select-symbolic",
            Tool::Pen => "annotate-pen-symbolic",
            Tool::Highlighter => "annotate-highlighter-symbolic",
            Tool::Line => "annotate-line-symbolic",
            Tool::Arrow => "annotate-arrow-symbolic",
            Tool::Rect => "annotate-rectangle-symbolic",
            Tool::Ellipse => "annotate-ellipse-symbolic",
            Tool::Text => "annotate-text-symbolic",
            Tool::Marker => "annotate-marker-symbolic",
            Tool::Blur => "annotate-blur-symbolic",
            Tool::Pixelate => "annotate-pixelate-symbolic",
            Tool::Crop => "crop-symbolic",
        }
    }
}

/// The palette: (name, colour).
pub fn palette() -> [(&'static str, Rgba); 8] {
    [
        (tr("Red"), Rgba::rgb(0xe0, 0x1b, 0x24)),
        (tr("Orange"), Rgba::rgb(0xff, 0x78, 0x00)),
        (tr("Yellow"), Rgba::rgb(0xf6, 0xd3, 0x2d)),
        (tr("Green"), Rgba::rgb(0x33, 0xd1, 0x7a)),
        (tr("Blue"), Rgba::rgb(0x35, 0x84, 0xe4)),
        (tr("Purple"), Rgba::rgb(0x91, 0x41, 0xac)),
        (tr("Black"), Rgba::rgb(0, 0, 0)),
        (tr("White"), Rgba::rgb(0xff, 0xff, 0xff)),
    ]
}

/// What new marks look like.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub color: Rgba,
    /// Stroke width (image pixels).
    pub width: f64,
    pub filled: bool,
    /// Text height (image pixels).
    pub text_size: f64,
}

/// A pointer drag on the canvas.
#[derive(Debug, Clone)]
enum Drag {
    /// Drawing the mark in `drawing`.
    Draw,
    /// Moving the selected mark; the last point.
    Move(Point),
    /// Choosing the crop: from, to.
    Crop(Point, Point),
}

/// What runs after Save As saved.
pub type AfterSave = Box<dyn Fn(&Annotator)>;

/// Why a Save did not save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// Not a PNG file of its own: Save As instead.
    NeedsName,
    Failed(String),
}

struct Inner {
    doc: RefCell<Doc>,
    /// The file Save writes.
    path: RefCell<Option<PathBuf>>,
    originals: RefCell<Originals>,
    prefs: Prefs,
    tool: Cell<Tool>,
    style: Cell<Style>,
    view: Cell<View>,
    /// [`render::compose`] of the document, until it changes.
    composed: RefCell<Option<cairo::ImageSurface>>,
    /// The mark being drawn.
    drawing: RefCell<Option<Shape>>,
    drag: RefCell<Option<Drag>>,
    selected: Cell<Option<usize>>,
    /// The text being typed: where, and the mark it edits.
    text_target: Cell<Option<(Point, Option<usize>)>>,
    /// Where the pointer is over the canvas.
    pointer: Cell<Point>,
    /// Pinch zoom: the zoom when it began.
    pinch: Cell<Option<f64>>,
    /// Closing for good (after asking).
    closing: Cell<bool>,
    /// Setting widgets from a selection, not the user.
    syncing: Cell<bool>,
    window: adw::ApplicationWindow,
    canvas: gtk::DrawingArea,
    toasts: adw::ToastOverlay,
    title: adw::WindowTitle,
    text_popover: gtk::Popover,
    text_entry: gtk::Entry,
    swatches: Vec<(Rgba, gtk::ToggleButton)>,
    custom: gtk::ColorDialogButton,
    width: gtk::SpinButton,
    text_size: gtk::SpinButton,
}

/// An annotator window on one image.
#[derive(Clone)]
pub struct Annotator(Rc<Inner>);

/// Reads an image file: PNG directly, other formats through GDK.
pub fn load(path: &Path) -> Result<Image, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return render::decode_png(&bytes);
    }
    let texture =
        gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).map_err(|e| e.to_string())?;
    let (w, h) = (texture.width(), texture.height());
    let mut data = vec![0u8; w as usize * h as usize * 4];
    // GDK's default format is cairo's ARGB32 (premultiplied, native).
    texture.download(&mut data, w as usize * 4);
    Ok(Image {
        width: w,
        height: h,
        data,
    })
}

impl Annotator {
    /// A window on `path` for `app`, with the settings in `prefs`.
    pub fn open(app: &adw::Application, path: &Path, prefs: Prefs) -> Result<Annotator, String> {
        let image = load(path)?;
        let doc = Doc::new(image);
        let s = doc.scale;
        let style = Style {
            color: palette()[0].1,
            width: 4.0 * s,
            filled: false,
            text_size: 24.0 * s,
        };
        let title = adw::WindowTitle::new(&display_name(path), "");
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .default_width(1000)
            .default_height(720)
            .width_request(360)
            .height_request(294)
            .build();
        let canvas = gtk::DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .accessible_role(gtk::AccessibleRole::Img)
            .build();
        canvas.update_property(&[gtk::accessible::Property::Label(tr(
            "Image being annotated",
        ))]);
        let text_entry = gtk::Entry::builder().width_chars(24).build();
        text_entry.update_property(&[gtk::accessible::Property::Label(tr("Text"))]);
        let text_popover = gtk::Popover::builder().child(&text_entry).build();
        text_popover.set_parent(&canvas);
        let mut swatches = Vec::new();
        for (name, color) in palette() {
            let button = gtk::ToggleButton::builder()
                .tooltip_text(name)
                .child(&swatch(color))
                .css_classes(["flat", "circular"])
                .build();
            button.update_property(&[gtk::accessible::Property::Label(name)]);
            swatches.push((color, button));
        }
        let custom = gtk::ColorDialogButton::new(Some(
            gtk::ColorDialog::builder()
                .title(tr("Custom Colour"))
                .with_alpha(false)
                .build(),
        ));
        custom.set_tooltip_text(Some(tr("Custom Colour")));
        custom.update_property(&[gtk::accessible::Property::Label(tr("Custom Colour"))]);
        let width = gtk::SpinButton::with_range(1.0, 64.0, 1.0);
        width.set_value(style.width);
        width.set_tooltip_text(Some(tr("Stroke Width")));
        width.update_property(&[gtk::accessible::Property::Label(tr("Stroke Width"))]);
        width.set_valign(gtk::Align::Center);
        let text_size = gtk::SpinButton::with_range(6.0, 400.0, 2.0);
        text_size.set_value(style.text_size);
        text_size.set_tooltip_text(Some(tr("Font Size")));
        text_size.update_property(&[gtk::accessible::Property::Label(tr("Font Size"))]);
        text_size.set_valign(gtk::Align::Center);
        let inner = Rc::new(Inner {
            doc: RefCell::new(doc),
            path: RefCell::new(Some(path.to_owned())),
            originals: RefCell::default(),
            prefs,
            tool: Cell::new(Tool::Pen),
            style: Cell::new(style),
            view: Cell::new(View::default()),
            composed: RefCell::new(None),
            drawing: RefCell::new(None),
            drag: RefCell::new(None),
            selected: Cell::new(None),
            text_target: Cell::new(None),
            pointer: Cell::new((0.0, 0.0)),
            pinch: Cell::new(None),
            closing: Cell::new(false),
            syncing: Cell::new(false),
            window,
            canvas,
            toasts: adw::ToastOverlay::new(),
            title,
            text_popover,
            text_entry,
            swatches,
            custom,
            width,
            text_size,
        });
        let a = Annotator(inner);
        a.build();
        a.changed();
        Ok(a)
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.0)
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.0.window
    }

    pub fn canvas(&self) -> &gtk::DrawingArea {
        &self.0.canvas
    }

    pub fn text_entry(&self) -> &gtk::Entry {
        &self.0.text_entry
    }

    pub fn text_popover(&self) -> &gtk::Popover {
        &self.0.text_popover
    }

    /// Looks at the document.
    pub fn with_doc<R>(&self, f: impl FnOnce(&Doc) -> R) -> R {
        f(&self.0.doc.borrow())
    }

    /// Changes the document, then shows the change.
    pub fn edit<R>(&self, f: impl FnOnce(&mut Doc) -> R) -> R {
        let r = f(&mut self.0.doc.borrow_mut());
        self.changed();
        r
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.0.path.borrow().clone()
    }

    pub fn original_of(&self, path: &Path) -> Option<PathBuf> {
        self.0
            .originals
            .borrow()
            .original_of(path)
            .map(Path::to_owned)
    }

    pub fn tool(&self) -> Tool {
        self.0.tool.get()
    }

    pub fn style(&self) -> Style {
        self.0.style.get()
    }

    pub fn selected(&self) -> Option<usize> {
        self.0.selected.get()
    }

    pub fn set_tool(&self, tool: Tool) {
        if let Some(action) = self.0.window.lookup_action("tool") {
            action.change_state(&tool.id().to_variant());
        }
    }

    fn build(&self) {
        let i = &self.0;
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&i.title));
        let undo = gtk::Button::builder()
            .icon_name("edit-undo-symbolic")
            .action_name("win.undo")
            .tooltip_text(tr("Undo"))
            .build();
        undo.update_property(&[gtk::accessible::Property::Label(tr("Undo"))]);
        let redo = gtk::Button::builder()
            .icon_name("edit-redo-symbolic")
            .action_name("win.redo")
            .tooltip_text(tr("Redo"))
            .build();
        redo.update_property(&[gtk::accessible::Property::Label(tr("Redo"))]);
        header.pack_start(&undo);
        header.pack_start(&redo);
        let menu = gio::Menu::new();
        let file = gio::Menu::new();
        file.append(Some(tr("Save _As…")), Some("win.save-as"));
        file.append(Some(tr("_Keep Originals")), Some("win.keep-originals"));
        menu.append_section(None, &file);
        let zoom = gio::Menu::new();
        zoom.append(Some(tr("Zoom _In")), Some("win.zoom-in"));
        zoom.append(Some(tr("Zoom _Out")), Some("win.zoom-out"));
        zoom.append(Some(tr("Best _Fit")), Some("win.zoom-fit"));
        menu.append_section(None, &zoom);
        let about = gio::Menu::new();
        about.append(
            Some(tr(helix_app_common::shortcuts::MENU_LABEL)),
            Some(helix_app_common::shortcuts::ACTION),
        );
        about.append(Some(tr("_About Annotate")), Some("app.about"));
        menu.append_section(None, &about);
        let menu_button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&menu)
            .primary(true)
            .tooltip_text(tr("Main Menu"))
            .build();
        menu_button.update_property(&[gtk::accessible::Property::Label(tr("Main Menu"))]);
        header.pack_end(&menu_button);
        let save = gtk::Button::builder()
            .label(tr("_Save"))
            .use_underline(true)
            .action_name("win.save")
            .css_classes(["suggested-action"])
            .build();
        header.pack_end(&save);
        let copy = gtk::Button::builder()
            .icon_name("edit-copy-symbolic")
            .action_name("win.copy")
            .tooltip_text(tr("Copy"))
            .build();
        copy.update_property(&[gtk::accessible::Property::Label(tr("Copy"))]);
        header.pack_end(&copy);

        // The tools, and their options.
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        tools.update_property(&[gtk::accessible::Property::Label(tr("Tools"))]);
        for tool in Tool::ALL {
            let tip = trf!("{tool} ({key})", tool = tool.name(), key = tool.key());
            let b = gtk::ToggleButton::builder()
                .icon_name(tool.icon())
                .tooltip_text(&tip)
                .action_name("win.tool")
                .action_target(&tool.id().to_variant())
                .css_classes(["flat"])
                .build();
            b.update_property(&[
                gtk::accessible::Property::Label(tool.name()),
                gtk::accessible::Property::KeyShortcuts(&tool.key().to_string()),
            ]);
            tools.append(&b);
            if matches!(
                tool,
                Tool::Select | Tool::Highlighter | Tool::Ellipse | Tool::Marker | Tool::Pixelate
            ) {
                tools.append(&gtk::Separator::new(gtk::Orientation::Vertical));
            }
        }
        let options = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        options.update_property(&[gtk::accessible::Property::Label(tr("Options"))]);
        for (_, b) in &i.swatches {
            options.append(b);
        }
        options.append(&i.custom);
        options.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        let fill = gtk::ToggleButton::builder()
            .icon_name("annotate-fill-symbolic")
            .action_name("win.fill")
            .tooltip_text(tr("Fill Shapes (F)"))
            .css_classes(["flat"])
            .build();
        fill.update_property(&[
            gtk::accessible::Property::Label(tr("Fill Shapes")),
            gtk::accessible::Property::KeyShortcuts("F"),
        ]);
        options.append(&fill);
        options.append(&i.width);
        options.append(&i.text_size);
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 4);
        bar.set_margin_top(4);
        bar.set_margin_bottom(4);
        bar.set_margin_start(6);
        bar.set_margin_end(6);
        for row in [&tools, &options] {
            row.set_halign(gtk::Align::Center);
            let scroller = gtk::ScrolledWindow::builder()
                .child(row)
                .vscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .build();
            bar.append(&scroller);
        }
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.add_bottom_bar(&bar);
        i.toasts.set_child(Some(&i.canvas));
        view.set_content(Some(&i.toasts));
        i.window.set_content(Some(&view));

        self.install_actions();
        self.connect_canvas();
        self.connect_options();
        self.connect_text();
        self.sync_style_widgets();

        let weak = self.weak();
        i.window.connect_close_request(move |_| {
            let Some(inner) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            Annotator(inner).close_request()
        });
        let popover = i.text_popover.clone();
        i.window.connect_destroy(move |_| popover.unparent());
    }

    fn install_actions(&self) {
        let i = &self.0;
        let w = &i.window;
        let add = |name: &str, f: Box<dyn Fn(&Annotator)>| {
            let action = gio::SimpleAction::new(name, None);
            let weak = self.weak();
            action.connect_activate(move |_, _| {
                if let Some(inner) = weak.upgrade() {
                    f(&Annotator(inner));
                }
            });
            w.add_action(&action);
        };
        add("undo", Box::new(|a| a.undo()));
        add("redo", Box::new(|a| a.redo()));
        add(
            "save",
            Box::new(|a| match a.save() {
                Ok(()) => {}
                Err(SaveError::NeedsName) => a.save_as(None),
                Err(SaveError::Failed(why)) => a.toast(&why),
            }),
        );
        add("save-as", Box::new(|a| a.save_as(None)));
        add("copy", Box::new(|a| a.copy()));
        add("delete", Box::new(|a| a.delete_selected()));
        add(
            "zoom-in",
            Box::new(|a| {
                let c = a.canvas_center();
                a.zoom_by(1.25, c)
            }),
        );
        add(
            "zoom-out",
            Box::new(|a| {
                let c = a.canvas_center();
                a.zoom_by(0.8, c)
            }),
        );
        add(
            "zoom-fit",
            Box::new(|a| {
                a.0.view.set(View::default());
                a.0.canvas.queue_draw();
            }),
        );

        let tool = gio::SimpleAction::new_stateful(
            "tool",
            Some(glib::VariantTy::STRING),
            &i.tool.get().id().to_variant(),
        );
        let weak = self.weak();
        tool.connect_change_state(move |action, value| {
            let Some(inner) = weak.upgrade() else { return };
            let Some(t) = value.and_then(|v| v.str()).and_then(Tool::from_id) else {
                return;
            };
            action.set_state(&t.id().to_variant());
            Annotator(inner).tool_changed(t);
        });
        w.add_action(&tool);

        let fill = gio::SimpleAction::new_stateful("fill", None, &false.to_variant());
        let weak = self.weak();
        fill.connect_change_state(move |action, value| {
            let Some(inner) = weak.upgrade() else { return };
            let Some(on) = value.and_then(|v| v.get::<bool>()) else {
                return;
            };
            action.set_state(&on.to_variant());
            let a = Annotator(inner);
            if a.0.syncing.get() {
                return;
            }
            let mut style = a.0.style.get();
            style.filled = on;
            a.0.style.set(style);
            a.restyle_selected(|s| match &mut s.kind {
                Kind::Rect { filled, .. } | Kind::Ellipse { filled, .. } => *filled = on,
                _ => {}
            });
        });
        w.add_action(&fill);

        let keep = gio::SimpleAction::new_stateful(
            "keep-originals",
            None,
            &i.prefs.get(KEEP_ORIGINALS, false).to_variant(),
        );
        let prefs = i.prefs.clone();
        keep.connect_change_state(move |action, value| {
            let Some(on) = value.and_then(|v| v.get::<bool>()) else {
                return;
            };
            action.set_state(&on.to_variant());
            prefs.set(KEEP_ORIGINALS, on);
        });
        w.add_action(&keep);

        if let Some(app) = w.application() {
            helix_app_common::shortcuts::set_accels(&app, super::shortcuts::ACCELS);
        }

        // Tool keys and Escape, unless something that takes text has the
        // keyboard (it handles letters itself).
        let keys = gtk::EventControllerKey::new();
        let weak = self.weak();
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(inner) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let a = Annotator(inner);
            if state.intersects(
                gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK,
            ) {
                return glib::Propagation::Proceed;
            }
            if key == gdk::Key::Escape {
                a.escape();
                return glib::Propagation::Stop;
            }
            let Some(c) = key.to_unicode().map(|c| c.to_ascii_uppercase()) else {
                return glib::Propagation::Proceed;
            };
            if c == 'F' {
                if let Some(fill) = a.0.window.lookup_action("fill") {
                    let on = fill.state().and_then(|v| v.get::<bool>()).unwrap_or(false);
                    fill.change_state(&(!on).to_variant());
                }
                return glib::Propagation::Stop;
            }
            match Tool::ALL.into_iter().find(|t| t.key() == c) {
                Some(t) => {
                    a.set_tool(t);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        w.add_controller(keys);
    }

    fn connect_canvas(&self) {
        let i = &self.0;
        let weak = self.weak();
        i.canvas.set_draw_func(move |area, cr, w, h| {
            if let Some(inner) = weak.upgrade() {
                Annotator(inner).draw(area, cr, (f64::from(w), f64::from(h)));
            }
        });
        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        let weak = self.weak();
        drag.connect_drag_begin(move |g, x, y| {
            let Some(inner) = weak.upgrade() else { return };
            let a = Annotator(inner);
            a.0.canvas.grab_focus();
            a.press((x, y), pressure(g));
        });
        let weak = self.weak();
        drag.connect_drag_update(move |g, dx, dy| {
            let Some(inner) = weak.upgrade() else { return };
            let Some((x, y)) = g.start_point() else {
                return;
            };
            Annotator(inner).motion((x + dx, y + dy), pressure(g));
        });
        let weak = self.weak();
        drag.connect_drag_end(move |g, dx, dy| {
            let Some(inner) = weak.upgrade() else { return };
            let Some((x, y)) = g.start_point() else {
                return;
            };
            Annotator(inner).release((x + dx, y + dy));
        });
        i.canvas.add_controller(drag);

        // The middle button pans.
        let pan = gtk::GestureDrag::new();
        pan.set_button(gdk::BUTTON_MIDDLE);
        let last = Rc::new(Cell::new((0.0, 0.0)));
        let l = last.clone();
        pan.connect_drag_begin(move |_, _, _| l.set((0.0, 0.0)));
        let weak = self.weak();
        pan.connect_drag_update(move |_, dx, dy| {
            let Some(inner) = weak.upgrade() else { return };
            let (lx, ly) = last.get();
            last.set((dx, dy));
            Annotator(inner).pan(-(dx - lx), -(dy - ly));
        });
        i.canvas.add_controller(pan);

        let motion = gtk::EventControllerMotion::new();
        let weak = self.weak();
        motion.connect_motion(move |_, x, y| {
            if let Some(inner) = weak.upgrade() {
                inner.pointer.set((x, y));
            }
        });
        i.canvas.add_controller(motion);

        // Ctrl+scroll zooms at the pointer; scrolling pans a zoomed image.
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let weak = self.weak();
        scroll.connect_scroll(move |c, dx, dy| {
            let Some(inner) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let a = Annotator(inner);
            if c.current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK)
            {
                let at = a.0.pointer.get();
                a.zoom_by(1.1f64.powf(-dy), at);
            } else {
                a.pan(dx * 40.0, dy * 40.0);
            }
            glib::Propagation::Stop
        });
        i.canvas.add_controller(scroll);

        let pinch = gtk::GestureZoom::new();
        let weak = self.weak();
        pinch.connect_begin(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                let a = Annotator(inner);
                let zoom = a.layout().zoom;
                a.0.pinch.set(Some(zoom));
                // A pinch is not a stroke.
                a.0.drawing.replace(None);
                a.0.drag.replace(None);
            }
        });
        let weak = self.weak();
        pinch.connect_scale_changed(move |g, scale| {
            let Some(inner) = weak.upgrade() else { return };
            let a = Annotator(inner);
            let Some(start) = a.0.pinch.get() else { return };
            let at = g.bounding_box_center().unwrap_or_else(|| a.canvas_center());
            let now = a.layout().zoom;
            a.zoom_by(start * scale / now, at);
        });
        let weak = self.weak();
        pinch.connect_end(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                inner.pinch.set(None);
            }
        });
        i.canvas.add_controller(pinch);

        // The keyboard on the canvas: Tab through the marks, arrows move
        // the selected one, Delete removes it, Enter edits a text.
        let keys = gtk::EventControllerKey::new();
        let weak = self.weak();
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(inner) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            Annotator(inner).key(key, state)
        });
        i.canvas.add_controller(keys);
    }

    fn connect_options(&self) {
        let i = &self.0;
        for (color, button) in &i.swatches {
            let weak = self.weak();
            let color = *color;
            button.connect_toggled(move |b| {
                let Some(inner) = weak.upgrade() else { return };
                let a = Annotator(inner);
                if a.0.syncing.get() {
                    return;
                }
                if b.is_active() {
                    a.set_color(color);
                } else {
                    // The chosen colour stays chosen.
                    a.sync_style_widgets();
                }
            });
        }
        let weak = self.weak();
        i.custom.connect_rgba_notify(move |b| {
            let Some(inner) = weak.upgrade() else { return };
            let a = Annotator(inner);
            if a.0.syncing.get() {
                return;
            }
            let c = b.rgba();
            a.set_color(Rgba {
                r: f64::from(c.red()),
                g: f64::from(c.green()),
                b: f64::from(c.blue()),
                a: 1.0,
            });
        });
        let weak = self.weak();
        i.width.connect_value_changed(move |s| {
            let Some(inner) = weak.upgrade() else { return };
            let a = Annotator(inner);
            if a.0.syncing.get() {
                return;
            }
            let v = s.value();
            let mut style = a.0.style.get();
            style.width = v;
            a.0.style.set(style);
            a.restyle_selected(|shape| {
                if !matches!(
                    shape.kind,
                    Kind::Text { .. }
                        | Kind::Marker { .. }
                        | Kind::Blur { .. }
                        | Kind::Pixelate { .. }
                ) {
                    shape.width = v;
                }
            });
        });
        let weak = self.weak();
        i.text_size.connect_value_changed(move |s| {
            let Some(inner) = weak.upgrade() else { return };
            let a = Annotator(inner);
            if a.0.syncing.get() {
                return;
            }
            let v = s.value();
            let mut style = a.0.style.get();
            style.text_size = v;
            a.0.style.set(style);
            a.restyle_selected(|shape| {
                if let Kind::Text { size, .. } = &mut shape.kind {
                    *size = v;
                }
            });
        });
    }

    fn connect_text(&self) {
        let i = &self.0;
        let weak = self.weak();
        i.text_entry.connect_activate(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.text_popover.popdown();
            }
        });
        let weak = self.weak();
        i.text_popover.connect_closed(move |_| {
            if let Some(inner) = weak.upgrade() {
                let a = Annotator(inner);
                a.commit_text();
                a.0.canvas.grab_focus();
            }
        });
    }

    // ----- Changes ---------------------------------------------------------

    /// The document changed: draw it again, update the title and actions.
    fn changed(&self) {
        let i = &self.0;
        i.composed.replace(None);
        let (dirty, can_undo, can_redo, count) = {
            let d = i.doc.borrow();
            (
                d.is_dirty(),
                d.can_undo(),
                d.can_redo(),
                d.state.shapes.len(),
            )
        };
        if i.selected.get().is_some_and(|s| s >= count) {
            i.selected.set(None);
        }
        let name = i
            .path
            .borrow()
            .as_deref()
            .map(display_name)
            .unwrap_or_default();
        let title = if dirty { format!("• {name}") } else { name };
        i.title.set_title(&title);
        i.window.set_title(Some(&title));
        for (name, on) in [
            ("undo", can_undo),
            ("redo", can_redo),
            ("delete", i.selected.get().is_some()),
        ] {
            if let Some(action) = i
                .window
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(on);
            }
        }
        self.describe_selection();
        i.canvas.queue_draw();
    }

    fn describe_selection(&self) {
        let i = &self.0;
        let d = i.doc.borrow();
        let text = match i
            .selected
            .get()
            .and_then(|s| d.state.shapes.get(s).map(|shape| (s, shape)))
        {
            Some((s, shape)) => trf!(
                "{mark} selected, {n} of {count}",
                mark = shape.describe(),
                n = s + 1,
                count = d.state.shapes.len()
            ),
            None => {
                helix_app_common::i18n::trn("{n} mark", "{n} marks", d.state.shapes.len() as u64)
            }
        };
        i.canvas
            .update_property(&[gtk::accessible::Property::Description(&text)]);
    }

    pub fn undo(&self) {
        self.finish_drawing();
        if self.0.doc.borrow_mut().undo() {
            self.0.view.set(View::default());
            self.changed();
        }
    }

    pub fn redo(&self) {
        if self.0.doc.borrow_mut().redo() {
            self.0.view.set(View::default());
            self.changed();
        }
    }

    fn tool_changed(&self, tool: Tool) {
        self.finish_drawing();
        self.0.tool.set(tool);
        if tool != Tool::Select {
            self.select(None);
        }
        self.0.canvas.set_cursor_from_name(Some(match tool {
            Tool::Select => "default",
            Tool::Text => "text",
            _ => "crosshair",
        }));
        self.0.canvas.queue_draw();
    }

    fn set_color(&self, color: Rgba) {
        let mut style = self.0.style.get();
        style.color = color;
        self.0.style.set(style);
        self.restyle_selected(|s| {
            if !s.is_redaction() {
                s.color = color;
            }
        });
        self.sync_style_widgets();
    }

    /// Applies an option to the selected mark, as one change.
    fn restyle_selected(&self, f: impl FnOnce(&mut Shape)) {
        let Some(index) = self.0.selected.get() else {
            return;
        };
        let shape = {
            let d = self.0.doc.borrow();
            let Some(old) = d.state.shapes.get(index) else {
                return;
            };
            let mut new = old.clone();
            f(&mut new);
            new
        };
        self.edit(|d| d.replace(index, shape));
    }

    /// Shows the style (of the selected mark, or for new ones) in the
    /// option widgets.
    fn sync_style_widgets(&self) {
        let i = &self.0;
        let mut style = i.style.get();
        if let Some(shape) = i
            .selected
            .get()
            .and_then(|s| i.doc.borrow().state.shapes.get(s).cloned())
        {
            style.color = shape.color;
            if !matches!(shape.kind, Kind::Text { .. } | Kind::Marker { .. }) {
                style.width = shape.width;
            }
            match shape.kind {
                Kind::Text { size, .. } => style.text_size = size,
                Kind::Rect { filled, .. } | Kind::Ellipse { filled, .. } => style.filled = filled,
                _ => {}
            }
        }
        i.syncing.set(true);
        let mut in_palette = false;
        for (color, b) in &i.swatches {
            let on = *color == style.color;
            in_palette |= on;
            b.set_active(on);
        }
        if !in_palette {
            let c = style.color;
            i.custom
                .set_rgba(&gdk::RGBA::new(c.r as f32, c.g as f32, c.b as f32, 1.0));
        }
        i.width.set_value(style.width);
        i.text_size.set_value(style.text_size);
        if let Some(fill) = i.window.lookup_action("fill") {
            fill.change_state(&style.filled.to_variant());
        }
        i.syncing.set(false);
    }

    fn select(&self, index: Option<usize>) {
        self.0.selected.set(index);
        if index.is_some() {
            self.sync_style_widgets();
        }
        if let Some(action) = self
            .0
            .window
            .lookup_action("delete")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(index.is_some());
        }
        self.describe_selection();
        self.0.canvas.queue_draw();
    }

    pub fn delete_selected(&self) {
        if let Some(index) = self.0.selected.get() {
            self.0.selected.set(None);
            self.edit(|d| d.remove(index));
        }
    }

    /// Escape: finish the mark being drawn, else drop the selection, else
    /// close.
    pub fn escape(&self) {
        let i = &self.0;
        if i.drawing.borrow().is_some() {
            self.finish_drawing();
        } else if matches!(*i.drag.borrow(), Some(Drag::Crop(..))) {
            i.drag.replace(None);
            i.canvas.queue_draw();
        } else if i.selected.get().is_some() {
            self.select(None);
        } else {
            i.window.close();
        }
    }

    // ----- The pointer -------------------------------------------------------

    fn layout(&self) -> super::view::Layout {
        let i = &self.0;
        let area = i.doc.borrow().visible();
        let size = (f64::from(i.canvas.width()), f64::from(i.canvas.height()));
        i.view
            .get()
            .layout(area, size, f64::from(i.canvas.scale_factor()))
    }

    /// Where image point `p` is on the canvas.
    pub fn to_canvas(&self, p: Point) -> Point {
        self.layout().to_canvas(p)
    }

    fn canvas_center(&self) -> Point {
        (
            f64::from(self.0.canvas.width()) / 2.0,
            f64::from(self.0.canvas.height()) / 2.0,
        )
    }

    fn zoom_by(&self, factor: f64, at: Point) {
        let i = &self.0;
        let area = i.doc.borrow().visible();
        let size = (f64::from(i.canvas.width()), f64::from(i.canvas.height()));
        let mut v = i.view.get();
        v.zoom_by(factor, area, size, f64::from(i.canvas.scale_factor()), at);
        i.view.set(v);
        i.canvas.queue_draw();
    }

    fn pan(&self, dx: f64, dy: f64) {
        let i = &self.0;
        let area = i.doc.borrow().visible();
        let size = (f64::from(i.canvas.width()), f64::from(i.canvas.height()));
        let mut v = i.view.get();
        v.pan(dx, dy, area, size, f64::from(i.canvas.scale_factor()));
        i.view.set(v);
        i.canvas.queue_draw();
    }

    /// The pointer went down at canvas point `at` (`pressure`: a
    /// stylus's, 0–1).
    pub fn press(&self, at: Point, pressure: Option<f64>) {
        let i = &self.0;
        let layout = self.layout();
        let p = layout.to_image(at);
        let style = i.style.get();
        let slop = 6.0 / layout.zoom;
        let (scale, hit) = {
            let d = i.doc.borrow();
            (d.scale, d.hit_measured(p, slop, &render::text_size))
        };
        let shape = |kind| Shape {
            kind,
            color: style.color,
            width: style.width,
        };
        match i.tool.get() {
            Tool::Select => {
                self.select(hit);
                if hit.is_some() {
                    i.doc.borrow_mut().checkpoint();
                    i.drag.replace(Some(Drag::Move(p)));
                }
            }
            Tool::Text => {
                let existing = hit
                    .filter(|&h| matches!(i.doc.borrow().state.shapes[h].kind, Kind::Text { .. }));
                self.begin_text(p, existing);
            }
            Tool::Marker => {
                let number = i.doc.borrow().next_marker();
                self.edit(|d| {
                    d.push(shape(Kind::Marker {
                        at: p,
                        number,
                        radius: 14.0 * scale,
                    }))
                });
            }
            Tool::Crop => {
                i.drag.replace(Some(Drag::Crop(p, p)));
            }
            tool => {
                let kind = match tool {
                    Tool::Pen => Kind::Pen {
                        points: vec![(p.0, p.1, pressure.unwrap_or(1.0))],
                    },
                    Tool::Highlighter => Kind::Highlighter { points: vec![p] },
                    Tool::Line | Tool::Arrow => Kind::Line {
                        from: p,
                        to: p,
                        arrow: tool == Tool::Arrow,
                    },
                    Tool::Rect => Kind::Rect {
                        from: p,
                        to: p,
                        filled: style.filled,
                    },
                    Tool::Ellipse => Kind::Ellipse {
                        from: p,
                        to: p,
                        filled: style.filled,
                    },
                    Tool::Blur => Kind::Blur {
                        from: p,
                        to: p,
                        block: 12.0 * scale,
                    },
                    _ => Kind::Pixelate {
                        from: p,
                        to: p,
                        block: 12.0 * scale,
                    },
                };
                let mut s = shape(kind);
                if tool == Tool::Highlighter {
                    s.width = style.width * 4.0;
                }
                i.drawing.replace(Some(s));
                i.drag.replace(Some(Drag::Draw));
            }
        }
        i.canvas.queue_draw();
    }

    /// The pointer moved to `at` while down.
    pub fn motion(&self, at: Point, pressure: Option<f64>) {
        let i = &self.0;
        let layout = self.layout();
        let p = layout.to_image(at);
        let drag = i.drag.borrow().clone();
        match drag {
            Some(Drag::Draw) => {
                let min_step = 1.0 / layout.zoom.max(1e-3);
                if let Some(s) = i.drawing.borrow_mut().as_mut() {
                    match &mut s.kind {
                        Kind::Pen { points } => {
                            let last = points[points.len() - 1];
                            if (last.0 - p.0).hypot(last.1 - p.1) >= min_step {
                                points.push((p.0, p.1, pressure.unwrap_or(1.0)));
                            }
                        }
                        Kind::Highlighter { points } => {
                            let last = points[points.len() - 1];
                            if (last.0 - p.0).hypot(last.1 - p.1) >= min_step {
                                points.push(p);
                            }
                        }
                        Kind::Line { to, .. }
                        | Kind::Rect { to, .. }
                        | Kind::Ellipse { to, .. }
                        | Kind::Blur { to, .. }
                        | Kind::Pixelate { to, .. } => *to = p,
                        _ => {}
                    }
                }
                i.canvas.queue_draw();
            }
            Some(Drag::Move(last)) => {
                let Some(index) = i.selected.get() else {
                    return;
                };
                {
                    let mut d = i.doc.borrow_mut();
                    if let Some(s) = d.state.shapes.get_mut(index) {
                        s.translate(p.0 - last.0, p.1 - last.1);
                    }
                }
                i.drag.replace(Some(Drag::Move(p)));
                self.changed();
            }
            Some(Drag::Crop(from, _)) => {
                i.drag.replace(Some(Drag::Crop(from, p)));
                i.canvas.queue_draw();
            }
            None => {}
        }
    }

    /// The pointer went up at `at`.
    pub fn release(&self, at: Point) {
        let i = &self.0;
        self.motion(at, None);
        let drag = i.drag.replace(None);
        match drag {
            Some(Drag::Draw) => self.finish_drawing(),
            Some(Drag::Move(_)) => {
                i.doc.borrow_mut().drop_checkpoint_if_unchanged();
                self.changed();
            }
            Some(Drag::Crop(from, to)) => {
                let r = Rect::spanning(from, to);
                if r.width >= 4 && r.height >= 4 {
                    self.select(None);
                    self.edit(|d| d.crop(r));
                    i.view.set(View::default());
                }
                i.canvas.queue_draw();
            }
            None => {}
        }
    }

    /// Adds the mark being drawn to the document (unless it is too small
    /// to see).
    fn finish_drawing(&self) {
        let i = &self.0;
        let Some(shape) = i.drawing.replace(None) else {
            return;
        };
        i.drag.replace(None);
        let big_enough = match &shape.kind {
            Kind::Pen { .. } | Kind::Highlighter { .. } => true,
            Kind::Line { from, to, .. } => (to.0 - from.0).hypot(to.1 - from.1) >= 2.0,
            Kind::Rect { from, to, .. }
            | Kind::Ellipse { from, to, .. }
            | Kind::Blur { from, to, .. }
            | Kind::Pixelate { from, to, .. } => {
                (to.0 - from.0).abs() >= 2.0 && (to.1 - from.1).abs() >= 2.0
            }
            _ => true,
        };
        if big_enough {
            self.edit(|d| d.push(shape));
        } else {
            i.canvas.queue_draw();
        }
    }

    /// Adds a finished mark (as drawing it would).
    pub fn add(&self, shape: Shape) -> usize {
        self.edit(|d| d.push(shape))
    }

    // ----- Text ------------------------------------------------------------

    /// Opens the text entry at image point `at`, for a new text or to
    /// edit mark `existing`.
    pub fn begin_text(&self, at: Point, existing: Option<usize>) {
        let i = &self.0;
        let (anchor, text) =
            match existing.and_then(|e| i.doc.borrow().state.shapes.get(e).cloned()) {
                Some(Shape {
                    kind: Kind::Text { at, text, .. },
                    ..
                }) => (at, text),
                _ => (at, String::new()),
            };
        if let Some(e) = existing {
            self.select(Some(e));
        }
        i.text_target.set(Some((anchor, existing)));
        i.text_entry.set_text(&text);
        let c = self.layout().to_canvas(anchor);
        i.text_popover
            .set_pointing_to(Some(&gdk::Rectangle::new(c.0 as i32, c.1 as i32, 1, 1)));
        i.text_popover.popup();
        i.text_entry.grab_focus();
    }

    /// The text entry closed: add, change or (emptied) remove the text.
    fn commit_text(&self) {
        let i = &self.0;
        let Some((at, existing)) = i.text_target.take() else {
            return;
        };
        let text = i.text_entry.text().to_string();
        let style = i.style.get();
        match existing {
            Some(index) if text.trim().is_empty() => {
                self.0.selected.set(None);
                self.edit(|d| d.remove(index));
            }
            Some(index) => {
                let Some(mut shape) = i.doc.borrow().state.shapes.get(index).cloned() else {
                    return;
                };
                if let Kind::Text { text: t, .. } = &mut shape.kind {
                    *t = text;
                }
                self.edit(|d| d.replace(index, shape));
            }
            None if text.trim().is_empty() => {}
            None => {
                let index = self.add(Shape {
                    kind: Kind::Text {
                        at,
                        text,
                        size: style.text_size,
                    },
                    color: style.color,
                    width: style.width,
                });
                let _ = index;
            }
        }
    }

    // ----- The keyboard on the canvas -----------------------------------

    /// A key pressed on the canvas: Tab and Shift+Tab select the marks
    /// in turn, arrows move the selected one (Shift: by 10 pixels),
    /// Delete removes it, Enter edits a text again.
    pub fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        let i = &self.0;
        let count = i.doc.borrow().state.shapes.len();
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
            return glib::Propagation::Proceed;
        }
        let step = if shift { 10.0 } else { 1.0 };
        let arrow = match key {
            gdk::Key::Left | gdk::Key::KP_Left => Some((-step, 0.0)),
            gdk::Key::Right | gdk::Key::KP_Right => Some((step, 0.0)),
            gdk::Key::Up | gdk::Key::KP_Up => Some((0.0, -step)),
            gdk::Key::Down | gdk::Key::KP_Down => Some((0.0, step)),
            _ => None,
        };
        match key {
            gdk::Key::Tab | gdk::Key::ISO_Left_Tab | gdk::Key::KP_Tab => {
                let back = key == gdk::Key::ISO_Left_Tab || shift;
                let next = match (i.selected.get(), back) {
                    (None, false) if count > 0 => Some(0),
                    (None, true) if count > 0 => Some(count - 1),
                    (Some(s), false) if s + 1 < count => Some(s + 1),
                    (Some(s), true) if s > 0 => Some(s - 1),
                    _ => None,
                };
                if next.is_none() {
                    // Past the last mark: the focus moves on.
                    self.select(None);
                    return glib::Propagation::Proceed;
                }
                self.select(next);
                glib::Propagation::Stop
            }
            gdk::Key::Delete | gdk::Key::KP_Delete | gdk::Key::BackSpace
                if i.selected.get().is_some() =>
            {
                self.delete_selected();
                glib::Propagation::Stop
            }
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                if let Some(s) = i.selected.get() {
                    let at = match &i.doc.borrow().state.shapes[s].kind {
                        Kind::Text { at, .. } => Some(*at),
                        _ => None,
                    };
                    if let Some(at) = at {
                        self.begin_text(at, Some(s));
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            }
            _ => match (arrow, i.selected.get()) {
                (Some((dx, dy)), Some(s)) => {
                    self.edit(|d| {
                        d.checkpoint();
                        d.state.shapes[s].translate(dx, dy);
                    });
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            },
        }
    }

    // ----- Drawing ---------------------------------------------------------

    fn composed(&self) -> cairo::ImageSurface {
        let i = &self.0;
        if let Some(s) = i.composed.borrow().as_ref() {
            return s.clone();
        }
        let d = i.doc.borrow();
        let s = render::compose(&d.image, &d.state);
        i.composed.replace(Some(s.clone()));
        s
    }

    fn draw(&self, area: &gtk::DrawingArea, cr: &cairo::Context, size: (f64, f64)) {
        let i = &self.0;
        let layout = self.layout();
        let composed = self.composed();
        render::paint_view(
            cr,
            &composed,
            &layout,
            f64::from(area.scale_factor()),
            i.drawing.borrow().as_ref(),
        );

        // The crop being chosen: the rest dimmed.
        if let Some(Drag::Crop(from, to)) = *i.drag.borrow() {
            let (a, b) = (layout.to_canvas(from), layout.to_canvas(to));
            cr.set_fill_rule(cairo::FillRule::EvenOdd);
            cr.rectangle(0.0, 0.0, size.0, size.1);
            cr.rectangle(
                a.0.min(b.0),
                a.1.min(b.1),
                (b.0 - a.0).abs(),
                (b.1 - a.1).abs(),
            );
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.5);
            cr.fill().ok();
            outline(cr, a, b);
        }
        // The selected mark.
        if let Some(s) = i.selected.get() {
            if let Some(shape) = i.doc.borrow().state.shapes.get(s) {
                let (x, y, w, h) = bounds(shape, &render::text_size);
                let a = layout.to_canvas((x - 3.0, y - 3.0));
                let b = layout.to_canvas((x + w + 3.0, y + h + 3.0));
                outline(cr, a, b);
            }
        }
    }

    // ----- Saving ------------------------------------------------------------

    /// The annotated image as PNG.
    pub fn png(&self) -> Vec<u8> {
        render::document_png(&self.0.doc.borrow())
    }

    /// Saves over the file (keeping its original until the annotator
    /// closes).
    pub fn save(&self) -> Result<(), SaveError> {
        self.finish_drawing();
        let Some(path) = self.path().filter(|p| is_png_name(p)) else {
            return Err(SaveError::NeedsName);
        };
        let png = self.png();
        self.0
            .originals
            .borrow_mut()
            .save_over(&path, &png)
            .map_err(|e| {
                SaveError::Failed(trf!(
                    "Could not save {name}: {e}",
                    name = display_name(&path),
                    e = e
                ))
            })?;
        self.0.doc.borrow_mut().mark_saved();
        self.changed();
        self.toast(tr("Saved"));
        Ok(())
    }

    /// Saves into `path` (a new file: its original is not kept), which
    /// Save writes from now on.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        self.finish_drawing();
        let png = self.png();
        if Some(path) == self.path().as_deref() {
            self.0
                .originals
                .borrow_mut()
                .save_over(path, &png)
                .map_err(|e| e.to_string())?;
        } else {
            render::write_atomically(path, &png).map_err(|e| e.to_string())?;
        }
        self.0.path.replace(Some(path.to_owned()));
        self.0.doc.borrow_mut().mark_saved();
        self.changed();
        Ok(())
    }

    /// Save As…: asks for a file (through the portal), then saves;
    /// `then` runs after a save.
    pub fn save_as(&self, then: Option<AfterSave>) {
        let path = self.path();
        let name = path
            .as_deref()
            .and_then(|p| p.file_stem())
            .map(|s| format!("{}.png", s.to_string_lossy()))
            .unwrap_or_else(|| tr("Annotated Screenshot.png").to_owned());
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(tr("PNG Images")));
        filter.add_mime_type("image/png");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let builder = gtk::FileDialog::builder()
            .title(tr("Save As"))
            .modal(true)
            .initial_name(name)
            .filters(&filters);
        let dialog = match path.as_deref().and_then(Path::parent) {
            Some(dir) => builder.initial_folder(&gio::File::for_path(dir)).build(),
            None => builder.build(),
        };
        let weak = self.weak();
        dialog.save(
            Some(&self.0.window),
            gio::Cancellable::NONE,
            move |result| {
                let Some(inner) = weak.upgrade() else { return };
                let a = Annotator(inner);
                let Ok(file) = result else { return };
                let Some(mut path) = file.path() else { return };
                if !is_png_name(&path) {
                    path.set_extension("png");
                }
                match a.save_to(&path) {
                    Ok(()) => {
                        a.toast(tr("Saved"));
                        if let Some(then) = then {
                            then(&a);
                        }
                    }
                    Err(e) => a.toast(&trf!(
                        "Could not save {name}: {e}",
                        name = display_name(&path),
                        e = e
                    )),
                }
            },
        );
    }

    /// Puts the annotated image on the clipboard (`image/png`).
    pub fn copy(&self) {
        self.finish_drawing();
        let png = self.png();
        match gdk::Texture::from_bytes(&glib::Bytes::from_owned(png)) {
            Ok(texture) => {
                self.0.canvas.clipboard().set_texture(&texture);
                self.toast(tr("Copied to the clipboard"));
            }
            Err(e) => self.toast(&e.to_string()),
        }
    }

    fn toast(&self, text: &str) {
        let toast = adw::Toast::new(text);
        toast.set_timeout(2);
        self.0.toasts.add_toast(toast);
    }

    // ----- Closing -----------------------------------------------------------

    fn close_request(&self) -> glib::Propagation {
        let i = &self.0;
        self.finish_drawing();
        if i.text_target.get().is_some() {
            i.text_popover.popdown();
        }
        if i.closing.get() || !i.doc.borrow().is_dirty() {
            self.finish();
            return glib::Propagation::Proceed;
        }
        let dialog = adw::AlertDialog::new(
            Some(tr("Save Changes?")),
            Some(tr(
                "The marks drawn on this image will be lost if they are not saved.",
            )),
        );
        dialog.add_responses(&[
            ("cancel", tr("_Cancel")),
            ("discard", tr("_Discard")),
            ("save", tr("_Save")),
        ]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let weak = self.weak();
        dialog.connect_response(None, move |_, response| {
            let Some(inner) = weak.upgrade() else { return };
            let a = Annotator(inner);
            // Destroyed, not closed: while a dialog is up (closing),
            // libadwaita 1.5 takes a close of the window for the dialog.
            let close = |a: &Annotator| {
                a.0.closing.set(true);
                a.finish();
                let window = a.0.window.clone();
                glib::idle_add_local_once(move || window.destroy());
            };
            match response {
                "discard" => close(&a),
                "save" => match a.save() {
                    Ok(()) => close(&a),
                    Err(SaveError::NeedsName) => a.save_as(Some(Box::new(close))),
                    Err(SaveError::Failed(why)) => a.toast(&why),
                },
                _ => {}
            }
        });
        dialog.present(Some(&i.window));
        glib::Propagation::Stop
    }

    /// The annotator is done with its file: originals go unless kept.
    pub fn finish(&self) {
        let keep = self.0.prefs.get(KEEP_ORIGINALS, false);
        self.0.originals.borrow_mut().finish(keep);
    }

    /// Whether Keep Originals is on.
    pub fn keep_originals(&self) -> bool {
        self.0.prefs.get(KEEP_ORIGINALS, false)
    }

    pub fn set_keep_originals(&self, on: bool) {
        if let Some(action) = self.0.window.lookup_action("keep-originals") {
            action.change_state(&on.to_variant());
        }
    }
}

/// A dashed outline between canvas points `a` and `b`.
fn outline(cr: &cairo::Context, a: Point, b: Point) {
    let (x, y, w, h) = (
        a.0.min(b.0).round() + 0.5,
        a.1.min(b.1).round() + 0.5,
        (b.0 - a.0).abs().round(),
        (b.1 - a.1).abs().round(),
    );
    cr.save().ok();
    cr.set_line_width(1.0);
    cr.rectangle(x, y, w, h);
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.stroke_preserve().ok();
    cr.set_dash(&[4.0, 4.0], 0.0);
    cr.set_source_rgb(0.21, 0.52, 0.89);
    cr.stroke().ok();
    cr.restore().ok();
}

/// A stylus's pressure on the gesture's current event.
fn pressure(g: &gtk::GestureDrag) -> Option<f64> {
    let event = g.current_event()?;
    let tool = event.device_tool()?;
    if !tool.axes().contains(gdk::AxisFlags::PRESSURE) {
        return None;
    }
    event
        .axis(gdk::AxisUse::Pressure)
        .map(|p| p.clamp(0.0, 1.0))
}

/// A round swatch of `color`.
fn swatch(color: Rgba) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(16)
        .content_height(16)
        .build();
    area.set_draw_func(move |_, cr, w, h| {
        let r = f64::from(w.min(h)) / 2.0;
        cr.arc(
            f64::from(w) / 2.0,
            f64::from(h) / 2.0,
            r - 1.0,
            0.0,
            std::f64::consts::TAU,
        );
        cr.set_source_rgb(color.r, color.g, color.b);
        cr.fill_preserve().ok();
        cr.set_line_width(1.0);
        cr.set_source_rgba(0.5, 0.5, 0.5, 0.6);
        cr.stroke().ok();
    });
    area
}

/// The name shown for `path`.
pub fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn is_png_name(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}
