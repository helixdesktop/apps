//! The live Markdown preview beside the editor: a WebKit view of the page
//! made by [`crate::markdown`].
//!
//! The page runs no scripts of its own and the document's HTML is
//! sanitized; only our own, in a script world the page can't reach,
//! replaces the contents as the text changes (so the page keeps its place
//! and doesn't flicker) and scrolls it with the editor.

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;
use webkit6::prelude::*;

use crate::markdown::{self, Link, Rendered};
use helix_app_common::i18n::tr;
use helix_app_common::webkit_sandbox::{self, Cause};

/// The script world of our functions.
const WORLD: &str = "helix";
/// Pause in typing before the page follows.
const UPDATE_DELAY: Duration = Duration::from_millis(200);
/// Least time between two scrolls of the page.
const SCROLL_DELAY: Duration = Duration::from_millis(30);

/// Before each function: waits for the page's contents (not its pictures,
/// which may take long).
const PARSED: &str = "
if (document.readyState === 'loading')
  await new Promise(r => document.addEventListener('DOMContentLoaded', r, { once: true }));
";

const SET_BODY: &str = "document.querySelector('main').innerHTML = html;";

/// Scrolls to source line `line` (with a fraction), placed between the
/// elements that start before and after it; -1 is the end.
const SCROLL: &str = "
const top = document.scrollingElement;
if (line < 0) { top.scrollTop = top.scrollHeight; return; }
let a = [1, 0], b = null;
for (const e of document.querySelectorAll('main [data-sourcepos]')) {
  const box = e.getBoundingClientRect();
  if (!box.height) continue;
  const at = [parseInt(e.dataset.sourcepos), box.top + top.scrollTop];
  if (at[0] <= line) { if (at[0] > a[0]) a = at; }
  else if (!b || at[0] < b[0]) b = at;
}
if (line <= 1) { top.scrollTop = 0; return; }
top.scrollTop = b ? a[1] + (b[1] - a[1]) * (line - a[0]) / (b[0] - a[0]) : a[1];
";

thread_local! {
    /// Whether WebKit's sandbox can start; checked once, before the first
    /// view: WebKit aborts the whole program (and the documents in it)
    /// when it can't.
    static SANDBOX: Cell<Option<Option<Cause>>> = const { Cell::new(None) };
    static CONTEXT: RefCell<Option<(webkit6::WebContext, webkit6::NetworkSession)>> =
        const { RefCell::new(None) };
}

async fn sandbox_problem() -> Option<Cause> {
    #[cfg(test)]
    if std::env::var_os("HELIX_EDITOR_PREVIEW_CHILD").is_some() {
        return None;
    }
    if let Some(known) = SANDBOX.get() {
        return known;
    }
    let found = gio::spawn_blocking(webkit_sandbox::check)
        .await
        .unwrap_or(Some(Cause::Unknown));
    SANDBOX.set(Some(found));
    found
}

/// The context of all previews, which serves the pictures beside the
/// documents, and their network session, which keeps nothing.
fn context() -> (webkit6::WebContext, webkit6::NetworkSession) {
    CONTEXT.with_borrow_mut(|slot| {
        slot.get_or_insert_with(|| {
            let context = webkit6::WebContext::new();
            context.register_uri_scheme(markdown::SCHEME, |request| {
                let request = request.clone();
                glib::spawn_future_local(async move {
                    let uri = request.uri().map(|u| u.to_string()).unwrap_or_default();
                    match gio::spawn_blocking(move || markdown::picture(&uri)).await {
                        Ok(Some((mime, data))) => {
                            let len = data.len() as i64;
                            let stream =
                                gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(data));
                            request.finish(&stream, len, Some(mime));
                        }
                        _ => request.finish_error(&mut glib::Error::new(
                            gio::IOErrorEnum::NotFound,
                            "no such picture",
                        )),
                    }
                });
            });
            (context, webkit6::NetworkSession::new_ephemeral())
        })
        .clone()
    })
}

type LinkHandler = Box<dyn Fn(Link)>;

pub struct Preview {
    pub root: gtk::Box,
    this: Weak<Preview>,
    banner: adw::Banner,
    stack: gtk::Stack,
    message: adw::StatusPage,
    reload: gtk::Button,
    view: RefCell<Option<webkit6::WebView>>,
    styles: webkit6::UserContentManager,
    on_link: LinkHandler,
    /// The document as last given.
    text: RefCell<String>,
    path: RefCell<Option<PathBuf>>,
    update_pending: Cell<bool>,
    serial: Cell<u64>,
    rendered: RefCell<Rendered>,
    /// Address of the page loaded, once it is being loaded.
    page: RefCell<Option<String>>,
    /// The page is there to be changed.
    ready: Cell<bool>,
    /// Changed while it was loading.
    stale: Cell<bool>,
    show_remote: Cell<bool>,
    zoom: Cell<f64>,
    line: Cell<f64>,
    scroll_pending: Cell<bool>,
    handlers: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        for (object, id) in self.handlers.take() {
            object.disconnect(id);
        }
    }
}

impl Preview {
    pub fn new(zoom: f64, on_link: impl Fn(Link) + 'static) -> Rc<Preview> {
        let banner = adw::Banner::new(tr("Pictures from the web are not shown"));
        banner.set_button_label(Some(tr("_Show")));
        let reload = gtk::Button::builder()
            .label(tr("_Reload"))
            .use_underline(true)
            .halign(gtk::Align::Center)
            .css_classes(["pill"])
            .build();
        let message = adw::StatusPage::builder()
            .icon_name("computer-fail-symbolic")
            .child(&reload)
            .build();
        let spinner = gtk::Spinner::builder()
            .spinning(true)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        stack.add_named(&spinner, Some("loading"));
        stack.add_named(&message, Some("message"));
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&banner);
        root.append(&stack);
        root.set_size_request(200, -1);

        let p = Rc::new_cyclic(|this: &Weak<Preview>| Preview {
            root,
            this: this.clone(),
            banner,
            stack,
            message,
            reload,
            view: RefCell::default(),
            styles: webkit6::UserContentManager::new(),
            on_link: Box::new(on_link),
            text: RefCell::default(),
            path: RefCell::default(),
            update_pending: Cell::new(false),
            serial: Cell::new(0),
            rendered: RefCell::default(),
            page: RefCell::default(),
            ready: Cell::new(false),
            stale: Cell::new(false),
            show_remote: Cell::new(false),
            zoom: Cell::new(zoom),
            line: Cell::new(0.0),
            scroll_pending: Cell::new(false),
            handlers: RefCell::default(),
        });
        let weak = p.this.clone();
        p.banner.connect_button_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.show_remote.set(true);
                // Another content policy: another page.
                p.page.take();
                p.put();
            }
        });
        let weak = p.this.clone();
        p.reload.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.page.take();
                p.put();
            }
        });
        p.follow_style();
        p
    }

    fn follow_style(&self) {
        self.restyle();
        let style = adw::StyleManager::default();
        let mut handlers = self.handlers.borrow_mut();
        for prop in ["dark", "high-contrast"] {
            let weak = self.this.clone();
            let id = style.connect_notify_local(Some(prop), move |_, _| {
                if let Some(p) = weak.upgrade() {
                    p.restyle();
                }
            });
            handlers.push((style.clone().upcast(), id));
        }
        if let Some(settings) = gtk::Settings::default() {
            let weak = self.this.clone();
            let id = settings.connect_gtk_xft_dpi_notify(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.set_zoom(p.zoom.get());
                }
            });
            handlers.push((settings.upcast(), id));
        }
    }

    fn restyle(&self) {
        let dark = helix_app_common::style::is_dark();
        let contrast = helix_app_common::style::is_high_contrast();
        self.styles.remove_all_style_sheets();
        self.styles.add_style_sheet(&webkit6::UserStyleSheet::new(
            &markdown::palette(dark, contrast),
            webkit6::UserContentInjectedFrames::TopFrame,
            webkit6::UserStyleLevel::Author,
            &[],
            &[],
        ));
        if let Some(view) = self.view.borrow().as_ref() {
            set_background(view, dark, contrast);
        }
    }

    /// Sets the editor's zoom (1 is 100 %); the desktop's text scaling is
    /// added.
    pub fn set_zoom(&self, zoom: f64) {
        self.zoom.set(zoom);
        if let Some(view) = self.view.borrow().as_ref() {
            view.set_zoom_level(zoom * text_scale());
        }
    }

    /// Shows `text`, the document at `path`, at once.
    pub fn show(&self, text: String, path: Option<PathBuf>) {
        *self.text.borrow_mut() = text;
        *self.path.borrow_mut() = path;
        self.render();
    }

    /// The document changed: shows what `text` gives soon.
    pub fn queue_update(&self, text: impl Fn() -> Option<(String, Option<PathBuf>)> + 'static) {
        if self.update_pending.replace(true) {
            return;
        }
        let weak = self.this.clone();
        glib::timeout_add_local_once(UPDATE_DELAY, move || {
            let Some(p) = weak.upgrade() else { return };
            p.update_pending.set(false);
            if let Some((text, path)) = text() {
                p.show(text, path);
            }
        });
    }

    fn render(&self) {
        let serial = self.serial.get() + 1;
        self.serial.set(serial);
        let text = self.text.borrow().clone();
        let weak = self.this.clone();
        glib::spawn_future_local(async move {
            let rendered = gio::spawn_blocking(move || markdown::render(&text)).await;
            let problem = sandbox_problem().await;
            let Some(p) = weak.upgrade() else { return };
            // A newer text is on its way.
            if p.serial.get() != serial {
                return;
            }
            if let Some(cause) = problem {
                eprintln!("helix-text-editor: WebKit sandbox unavailable ({cause:?}); no preview");
                p.show_message(
                    tr("Preview Unavailable"),
                    tr("The preview is shown only inside WebKit’s sandbox, which this system does not allow Text Editor to start. See if its AppArmor profile is installed and loaded."),
                    false,
                );
                return;
            }
            match rendered {
                Ok(r) => {
                    *p.rendered.borrow_mut() = r;
                    p.put();
                }
                Err(_) => p.show_message(
                    tr("Preview Unavailable"),
                    tr("This document could not be shown."),
                    false,
                ),
            }
        });
    }

    fn show_message(&self, title: &str, body: &str, reload: bool) {
        self.banner.set_revealed(false);
        self.message.set_title(title);
        self.message
            .set_description(Some(&glib::markup_escape_text(body)));
        self.reload.set_visible(reload);
        self.stack.set_visible_child_name("message");
    }

    /// Puts what was rendered in the page: a new one for another
    /// document, else in the place of the old contents.
    fn put(&self) {
        let view = self.ensure_view();
        let rendered = self.rendered.borrow();
        let remote = self.show_remote.get();
        self.banner
            .set_revealed(rendered.remote_pictures && !remote);
        let uri = markdown::page_uri(self.path.borrow().as_deref());
        if self.page.borrow().as_ref() != Some(&uri) {
            *self.page.borrow_mut() = Some(uri.clone());
            self.ready.set(false);
            self.stale.set(false);
            view.load_html(&markdown::shell(&rendered.html, remote), Some(&uri));
        } else if self.ready.get() {
            self.run(SET_BODY, "html", rendered.html.to_variant());
        } else {
            self.stale.set(true);
        }
    }

    fn run(&self, function: &str, name: &str, value: glib::Variant) {
        let args = glib::VariantDict::new(None);
        args.insert_value(name, &value);
        if let Some(view) = self.view.borrow().as_ref() {
            view.call_async_javascript_function(
                &format!("{PARSED}{function}"),
                Some(&args.end()),
                Some(WORLD),
                None,
                gio::Cancellable::NONE,
                |r| {
                    if let Err(e) = r {
                        eprintln!("helix-text-editor: preview: {e}");
                    }
                },
            );
        }
    }

    /// Scrolls the page to source line `line` (1-based, with a fraction;
    /// -1 is the end).
    pub fn scroll_to_line(&self, line: f64) {
        if self.line.replace(line) == line || self.scroll_pending.replace(true) {
            return;
        }
        let weak = self.this.clone();
        glib::timeout_add_local_once(SCROLL_DELAY, move || {
            let Some(p) = weak.upgrade() else { return };
            p.scroll_pending.set(false);
            p.scroll_now();
        });
    }

    fn scroll_now(&self) {
        if self.ready.get() {
            self.run(SCROLL, "line", self.line.get().to_variant());
        }
    }

    fn ensure_view(&self) -> webkit6::WebView {
        if let Some(view) = self.view.borrow().as_ref() {
            return view.clone();
        }
        let (context, session) = context();
        let settings = webkit6::Settings::new();
        // Ours run in their own world; scripts in the page never do.
        settings.set_enable_javascript(true);
        settings.set_enable_javascript_markup(false);
        settings.set_javascript_can_open_windows_automatically(false);
        settings.set_enable_developer_extras(false);
        let view = webkit6::WebView::builder()
            .web_context(&context)
            .network_session(&session)
            .settings(&settings)
            .user_content_manager(&self.styles)
            .build();
        helix_app_common::set_accessible_label(&view, tr("Markdown Preview"));
        view.set_zoom_level(self.zoom.get() * text_scale());
        set_background(
            &view,
            helix_app_common::style::is_dark(),
            helix_app_common::style::is_high_contrast(),
        );

        let weak = self.this.clone();
        view.connect_load_changed(move |_, event| {
            let Some(p) = weak.upgrade() else { return };
            if event != webkit6::LoadEvent::Committed || p.page.borrow().is_none() {
                return;
            }
            p.ready.set(true);
            p.stack.set_visible_child_name("page");
            if p.stale.take() {
                p.put();
            }
            p.scroll_now();
        });
        let weak = self.this.clone();
        view.connect_decide_policy(move |_, decision, kind| {
            weak.upgrade().is_none_or(|p| p.decide(decision, kind))
        });
        view.connect_context_menu(|_, menu, _| {
            use webkit6::ContextMenuAction as A;
            for item in menu.items() {
                if !matches!(
                    item.stock_action(),
                    A::Copy | A::SelectAll | A::CopyLinkToClipboard | A::CopyImageToClipboard
                ) {
                    menu.remove(&item);
                }
            }
            // Nothing left: no menu.
            menu.n_items() == 0
        });
        let weak = self.this.clone();
        view.connect_web_process_terminated(move |_, reason| {
            let Some(p) = weak.upgrade() else { return };
            p.ready.set(false);
            if reason != webkit6::WebProcessTerminationReason::TerminatedByApi {
                p.show_message(
                    tr("Preview Stopped"),
                    tr("The process showing this page stopped unexpectedly."),
                    true,
                );
            }
        });
        crate::doc::zoom_on_scroll(&view);
        self.stack.add_named(&view, Some("page"));
        *self.view.borrow_mut() = Some(view.clone());
        view
    }

    /// Only our own pages load; links go to [`Preview::on_link`].
    /// Returns true: always decided here, unless it is a resource.
    fn decide(
        &self,
        decision: &webkit6::PolicyDecision,
        kind: webkit6::PolicyDecisionType,
    ) -> bool {
        if kind == webkit6::PolicyDecisionType::Response {
            return false;
        }
        let action = decision
            .downcast_ref::<webkit6::NavigationPolicyDecision>()
            .and_then(|d| d.navigation_action());
        let Some(mut action) = action else {
            decision.ignore();
            return true;
        };
        let uri = action
            .request()
            .and_then(|r| r.uri())
            .map(|u| u.to_string())
            .unwrap_or_default();
        let page = self.page.borrow().clone().unwrap_or_default();
        if action.navigation_type() != webkit6::NavigationType::LinkClicked {
            if uri == page {
                decision.use_();
            } else {
                decision.ignore();
            }
            return true;
        }
        match markdown::link(&page, &uri) {
            Link::Here => decision.use_(),
            link => {
                decision.ignore();
                (self.on_link)(link);
            }
        }
        true
    }

    #[cfg(test)]
    pub fn web_view(&self) -> Option<webkit6::WebView> {
        self.view.borrow().clone().filter(|_| self.ready.get())
    }

    #[cfg(test)]
    pub fn offers_remote(&self) -> bool {
        self.banner.is_revealed()
    }
}

fn set_background(view: &webkit6::WebView, dark: bool, contrast: bool) {
    let [r, g, b] = markdown::background(dark, contrast);
    view.set_background_color(&gdk::RGBA::new(r, g, b, 1.0));
}

/// The desktop's text scaling.
fn text_scale() -> f64 {
    match gtk::Settings::default().map_or(-1, |s| s.gtk_xft_dpi()) {
        dpi if dpi > 0 => (dpi as f64 / 1024.0 / 96.0).clamp(0.5, 3.0),
        _ => 1.0,
    }
}

/// Whether the file at `path` is text, which the editor can open.
pub fn is_text(path: &Path) -> bool {
    gio::File::for_path(path)
        .query_info(
            "standard::content-type,standard::type",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .is_ok_and(|i| {
            i.file_type() == gio::FileType::Regular
                && i.content_type()
                    .is_some_and(|t| gio::content_type_is_a(&t, "text/plain"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use helix_app_common::testing::{follow_default_size, headless_gtk};
    use std::time::Instant;

    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        let ctx = glib::MainContext::default();
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            if !ctx.iteration(false) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// What `script` gives in our script world of the page.
    fn eval(p: &Preview, script: &str) -> String {
        let view = p.web_view().expect("page");
        let out: Rc<RefCell<Option<String>>> = Rc::default();
        let o = out.clone();
        view.evaluate_javascript(
            script,
            Some(WORLD),
            None,
            gio::Cancellable::NONE,
            move |r| {
                *o.borrow_mut() = Some(match r {
                    Ok(v) => v.to_str().to_string(),
                    Err(e) => format!("error: {e}"),
                });
            },
        );
        wait_for(script, || out.borrow().is_some());
        out.take().unwrap()
    }

    #[test]
    fn the_page_follows_the_document() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "preview::tests::the_page_follows_the_document_child",
                "--ignored",
                "--nocapture",
            ])
            .env("HELIX_EDITOR_PREVIEW_CHILD", "1")
            // Only this test's own pages are shown, and test binaries have
            // no AppArmor profile to start the sandbox with.
            .env("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS", "1")
            .env("LIBGL_ALWAYS_SOFTWARE", "1")
            .env("GSETTINGS_BACKEND", "memory")
            .env("GDK_DEBUG", "no-portals")
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    #[ignore = "run by the_page_follows_the_document"]
    fn the_page_follows_the_document_child() {
        if std::env::var_os("HELIX_EDITOR_PREVIEW_CHILD").is_none() {
            return;
        }
        let Some(_display) = headless_gtk() else {
            return;
        };
        adw::init().unwrap();
        let dir = std::env::temp_dir().join(format!("helix-preview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a b.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"30\" height=\"20\"/>",
        )
        .unwrap();
        let links: Rc<RefCell<Vec<Link>>> = Rc::default();
        let l = links.clone();
        let p = Preview::new(1.0, move |link| l.borrow_mut().push(link));
        let window = gtk::Window::builder()
            .default_width(600)
            .default_height(400)
            .child(&p.root)
            .build();
        window.present();

        let filler = "para\n\n".repeat(200);
        let doc = format!(
            "# Title\n\n![pic](<a b.svg>) [other](sub/other.md) [web](https://example.org/)\n\n\
             <img src=x onerror=\"document.title='ran'\">\n\n{filler}"
        );
        let path = Some(dir.join("doc.md"));
        p.show(doc.clone(), path.clone());
        wait_for("the page", || {
            follow_default_size(&window);
            p.web_view().is_some()
        });
        assert_eq!(
            eval(&p, "document.querySelector('h1').textContent"),
            "Title"
        );
        assert!(!p.offers_remote());
        // The picture beside the document is served.
        wait_for("the picture", || {
            eval(&p, "document.querySelector('img').naturalWidth") == "30"
        });
        assert_ne!(eval(&p, "document.title"), "ran");

        // Links are ours to follow; the page stays.
        for n in [1, 2] {
            eval(
                &p,
                &format!("document.querySelectorAll('p a')[{}].click()", n - 1),
            );
            wait_for("the link", || links.borrow().len() == n);
        }
        assert_eq!(
            *links.borrow(),
            [
                Link::File(dir.join("sub/other.md")),
                Link::Web("https://example.org/".into())
            ]
        );

        // It scrolls with the editor, and keeps its place in an edit.
        let top = || {
            eval(&p, "document.scrollingElement.scrollTop")
                .parse::<f64>()
                .unwrap()
        };
        p.scroll_to_line(101.0);
        wait_for("the scroll", || top() > 100.0);
        let near = eval(
            &p,
            "[...document.querySelectorAll('p')].find(e => e.getBoundingClientRect().top > -1).dataset.sourcepos",
        );
        assert!(near.starts_with("101:"), "{near}");
        let before = top();
        let text = doc.replace("# Title", "# Changed");
        let path2 = path.clone();
        p.queue_update(move || Some((text.clone(), path2.clone())));
        wait_for("the edit", || {
            eval(&p, "document.querySelector('h1').textContent") == "Changed"
        });
        assert_eq!(top(), before);

        // Pictures from the web wait to be asked for.
        p.show("![x](https://127.0.0.1:1/x.png)".into(), path);
        wait_for("the banner", || p.offers_remote());

        drop(window);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
