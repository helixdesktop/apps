//! Helix Screenshot: screenshots the Hyprshot way, taken by the desktop
//! shell (helixdesktop/apps#217). Run with no options (as from the app
//! grid) it opens the shell's capture overlay; with a mode it picks a
//! region, window or screen at once. The shell saves, copies and
//! announces the image; this program only asks for it.

mod args;
mod prefs;
mod shell;

use std::io::{IsTerminal, Write};

use adw::prelude::*;
use gtk::{gio, glib};

use args::Command;
use helix_app_common::i18n::tr;
use helix_app_common::trf;
use shell::CaptureError;

fn main() -> glib::ExitCode {
    helix_app_common::i18n::init();
    let argv = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned());
    let args = match args::parse(argv) {
        Ok(Command::Run(args)) => args,
        Ok(Command::Preferences) => return prefs::run(),
        Ok(Command::Annotate(path)) => return helix_screenshot::annotate::run(path),
        Ok(Command::Help) => {
            println!("{}", args::USAGE);
            return glib::ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("helix-screenshot {}", env!("CARGO_PKG_VERSION"));
            return glib::ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("helix-screenshot: {e}\n\n{}", args::USAGE);
            return glib::ExitCode::from(2);
        }
    };
    match shell::take(&args).and_then(|taken| deliver(&args, taken)) {
        Ok(()) => glib::ExitCode::SUCCESS,
        // Escape or a right click: nothing to say.
        Err(CaptureError::Cancelled) => glib::ExitCode::FAILURE,
        Err(CaptureError::Failed(reason)) => {
            eprintln!("helix-screenshot: {reason}");
            // Started from the app grid or a shortcut: no terminal shows
            // the reason, so a dialog does.
            if !std::io::stderr().is_terminal() {
                show_error(&reason);
            }
            glib::ExitCode::FAILURE
        }
    }
}

/// `--raw`'s image to standard output, then `-- COMMAND` with the file.
fn deliver(args: &args::Args, taken: shell::Taken) -> Result<(), CaptureError> {
    if let Some(png) = taken.raw {
        let mut out = std::io::stdout().lock();
        out.write_all(&png)
            .and_then(|_| out.flush())
            .map_err(|e| CaptureError::Failed(trf!("Could not write the image: {e}", e = e)))?;
    }
    if let (Some((program, rest)), Some(path)) = (args.command.split_first(), taken.path) {
        let status = std::process::Command::new(program)
            .args(rest)
            .arg(&path)
            .status()
            .map_err(|e| {
                CaptureError::Failed(trf!(
                    "Could not run {program}: {e}",
                    program = program,
                    e = e
                ))
            })?;
        if !status.success() {
            return Err(CaptureError::Failed(trf!(
                "{program} failed ({status})",
                program = program,
                status = status
            )));
        }
    }
    Ok(())
}

/// Say why there is no screenshot, in a dialog.
fn show_error(reason: &str) {
    if gtk::init().is_err() || adw::init().is_err() {
        return;
    }
    let app = adw::Application::builder()
        .application_id(prefs::APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let reason = reason.to_owned();
    app.connect_activate(move |app| {
        let dialog = adw::AlertDialog::new(Some(tr("Could Not Take Screenshot")), Some(&reason));
        dialog.add_response("close", tr("_Close"));
        // Without a parent the dialog has a window of its own.
        let hold = std::cell::RefCell::new(Some(app.hold()));
        dialog.connect_closed(move |_| drop(hold.borrow_mut().take()));
        dialog.present(None::<&gtk::Widget>);
    });
    app.run_with_args::<&str>(&[]);
}
