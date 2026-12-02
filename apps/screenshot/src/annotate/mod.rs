//! The annotator (helixdesktop/apps#218): draw on, mark up and redact a
//! screenshot, then save it over the file (its original kept until the
//! annotator closes), save it as another file or copy it.
//!
//! `helix-screenshot --annotate [FILE]`, with its own app ID and desktop
//! file (`org.helixdesktop.Screenshot.Annotator`, "Annotate"), so Files
//! offers it for PNG images and the shell can start it.

pub mod doc;
pub mod originals;
pub mod render;
pub mod shortcuts;
pub mod view;
pub mod window;

use std::path::{Path, PathBuf};

use adw::prelude::*;
use gtk::{gio, glib};

use helix_app_common::i18n::{n_, tr};
use helix_app_common::Prefs;

pub use window::{Annotator, SaveError, Tool};

/// Its app ID (and desktop file's name).
pub const APP_ID: &str = "org.helixdesktop.Screenshot.Annotator";
const APP_NAME: &str = n_("Annotate");
const COMMENTS: &str = n_("Draw on, mark up and redact screenshots");

/// Runs the annotator on `path`, or on an image the user chooses.
pub fn run(path: Option<PathBuf>) -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    helix_app_common::install_standard_actions(&app, tr(APP_NAME), tr(COMMENTS));
    helix_app_common::shortcuts::install(&app, shortcuts::ACCELS, shortcuts::GROUPS);
    let path = path.map(|p| std::path::absolute(&p).unwrap_or(p));
    app.connect_activate(move |app| match &path {
        Some(path) => open(app, path),
        None => choose(app),
    });
    app.run_with_args::<&str>(&[])
}

/// A window on `path`, or a message saying why there is none.
pub fn open(app: &adw::Application, path: &Path) {
    match Annotator::open(app, path, Prefs::new(window::SCHEMA)) {
        Ok(a) => a.window().present(),
        Err(why) => {
            let dialog = adw::AlertDialog::new(
                Some(tr("Could Not Open Image")),
                Some(&helix_app_common::trf!(
                    "{name}: {why}",
                    name = window::display_name(path),
                    why = why
                )),
            );
            dialog.add_response("close", tr("_Close"));
            let hold = std::cell::RefCell::new(Some(app.hold()));
            dialog.connect_closed(move |_| drop(hold.borrow_mut().take()));
            dialog.present(None::<&gtk::Widget>);
        }
    }
}

/// Asks for an image to annotate (started without one).
fn choose(app: &adw::Application) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(tr("PNG Images")));
    filter.add_mime_type("image/png");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title(tr("Open Image to Annotate"))
        .modal(true)
        .filters(&filters)
        .build();
    let hold = app.hold();
    let app = app.clone();
    dialog.open(
        None::<&gtk::Window>,
        gio::Cancellable::NONE,
        move |result| {
            if let Some(path) = result.ok().and_then(|f| f.path()) {
                open(&app, &path);
            }
            drop(hold);
        },
    );
}
