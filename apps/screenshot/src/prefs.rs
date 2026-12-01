//! The preferences window (`helix-screenshot --preferences`, the app's
//! "Preferences" action): which app the screenshot notification's "Edit
//! with …" button opens, kept in the shell's
//! `org.helixdesktop.shell screenshot-edit-command`
//! (helixdesktop/spec `contracts/gsettings/org.helixdesktop.shell.md`).

use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

use helix_app_common::i18n::{n_, tr};

pub const APP_ID: &str = "org.helixdesktop.Screenshot";
const APP_NAME: &str = n_("Screenshot");
const COMMENTS: &str = n_("Take screenshots of a region, a window or a screen");

const SHELL: &str = "org.helixdesktop.shell";
pub const KEY: &str = "screenshot-edit-command";

/// What "Edit With" offers: none, an app, or a command typed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    None,
    /// An installed app's command line.
    App(String),
    Custom(String),
}

/// The apps that open PNG images (not this one), as (name, command line).
pub fn image_apps() -> Vec<(String, String)> {
    let mut apps: Vec<(String, String)> = gio::AppInfo::all_for_type("image/png")
        .into_iter()
        .filter(|a| a.should_show())
        .filter(|a| a.id().is_none_or(|id| !id.starts_with(APP_ID)))
        .filter_map(|a| {
            let line = a.commandline()?.to_string_lossy().into_owned();
            Some((a.name().to_string(), line))
        })
        .collect();
    apps.sort_by_key(|(name, _)| name.to_lowercase());
    apps.dedup_by(|a, b| a.1 == b.1);
    apps
}

/// The choice a stored `command` is, among `apps`.
pub fn choice_of(command: &str, apps: &[(String, String)]) -> Choice {
    let command = command.trim();
    if command.is_empty() {
        Choice::None
    } else if apps.iter().any(|(_, line)| line == command) {
        Choice::App(command.to_owned())
    } else {
        Choice::Custom(command.to_owned())
    }
}

/// The shell's settings, if its installed schema has the key.
fn shell_settings() -> Option<gio::Settings> {
    let schema = helix_app_common::lookup_schema(SHELL)?;
    if !schema.has_key(KEY) {
        return None;
    }
    helix_app_common::settings(SHELL)
}

pub fn run() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    helix_app_common::install_standard_actions(&app, tr(APP_NAME), tr(COMMENTS));
    app.connect_activate(|app| build(app).present());
    app.run_with_args::<&str>(&[])
}

/// The window's widgets (the rows for tests).
#[cfg_attr(not(test), allow(dead_code))]
pub struct Prefs {
    pub window: adw::ApplicationWindow,
    pub editor: adw::ComboRow,
    pub command: adw::EntryRow,
}

pub fn build(app: &adw::Application) -> adw::ApplicationWindow {
    build_parts(app).window
}

pub fn build_parts(app: &adw::Application) -> Prefs {
    let settings = shell_settings();
    let apps = Rc::new(image_apps());

    let group = adw::PreferencesGroup::builder()
        .title(tr("Editing"))
        .description(tr(
            "Screenshots are saved and copied at once. The notification that says so can open them in this app.",
        ))
        .build();
    let mut names: Vec<String> = vec![tr("None").to_string()];
    names.extend(apps.iter().map(|(name, _)| name.clone()));
    names.push(tr("Custom Command").to_string());
    let model = gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let editor = adw::ComboRow::builder()
        .title(tr("Edit With"))
        .model(&model)
        .build();
    let command = adw::EntryRow::builder()
        .title(tr("Command"))
        .show_apply_button(true)
        .build();
    command.set_tooltip_text(Some(tr(
        "%f is replaced by the screenshot’s file; without it, the file is added at the end",
    )));
    group.add(&editor);
    group.add(&command);

    let stored = settings
        .as_ref()
        .map(|s| s.string(KEY).to_string())
        .unwrap_or_default();
    let custom_index = (names.len() - 1) as u32;
    match choice_of(&stored, &apps) {
        Choice::None => editor.set_selected(0),
        Choice::App(line) => {
            let i = apps.iter().position(|(_, l)| *l == line).unwrap_or(0);
            editor.set_selected(i as u32 + 1);
        }
        Choice::Custom(line) => {
            editor.set_selected(custom_index);
            command.set_text(&line);
        }
    }
    command.set_visible(editor.selected() == custom_index);

    match &settings {
        Some(settings) => {
            let (settings_c, apps_c, command_c) = (settings.clone(), apps.clone(), command.clone());
            editor.connect_selected_notify(move |row| {
                let i = row.selected();
                command_c.set_visible(i == custom_index);
                let value = if i == 0 {
                    String::new()
                } else if i == custom_index {
                    command_c.text().trim().to_owned()
                } else {
                    apps_c[i as usize - 1].1.clone()
                };
                if i != custom_index || !value.is_empty() {
                    let _ = settings_c.set_string(KEY, &value);
                }
            });
            let settings_c = settings.clone();
            command.connect_apply(move |row| {
                let _ = settings_c.set_string(KEY, row.text().trim());
            });
        }
        None => {
            // An older shell (or none): nothing to set.
            group.set_description(Some(tr(
                "The desktop shell does not offer this setting. It needs a newer Helix desktop.",
            )));
            editor.set_sensitive(false);
            command.set_sensitive(false);
        }
    }

    let page = adw::PreferencesPage::new();
    page.add(&group);
    let header = adw::HeaderBar::new();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&page));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(tr("Screenshot Preferences"))
        .default_width(520)
        .default_height(360)
        .width_request(helix_app_common::MIN_WIDTH)
        .height_request(helix_app_common::MIN_HEIGHT)
        .content(&view)
        .build();
    Prefs {
        window,
        editor,
        command,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_commands() {
        let apps = vec![
            ("GIMP".to_owned(), "gimp-2.10 %U".to_owned()),
            ("Krita".to_owned(), "krita %F".to_owned()),
        ];
        assert_eq!(choice_of("", &apps), Choice::None);
        assert_eq!(choice_of("  ", &apps), Choice::None);
        assert_eq!(choice_of("krita %F", &apps), Choice::App("krita %F".into()));
        assert_eq!(
            choice_of("satty --filename %f", &apps),
            Choice::Custom("satty --filename %f".into())
        );
    }

    /// The window with the shell's schema (compiled into a scratch
    /// directory): choosing an app, a command and None write the key; on
    /// a shell without it the rows are off and say why.
    #[test]
    fn edit_with() {
        let dir =
            std::env::temp_dir().join(format!("helix-screenshot-prefs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("org.helixdesktop.shell.gschema.xml"),
            r#"<schemalist><schema id="org.helixdesktop.shell" path="/org/helixdesktop/shell/"><key name="screenshot-edit-command" type="s"><default>''</default></key></schema></schemalist>"#,
        )
        .unwrap();
        let compiled = std::process::Command::new("glib-compile-schemas")
            .arg(&dir)
            .env("PATH", "/usr/bin:/bin")
            .status();
        if !compiled.is_ok_and(|s| s.success()) {
            helix_app_common::testing::skip_gtk_test("glib-compile-schemas is missing");
            return;
        }
        // Before GTK or GIO read them.
        std::env::set_var("GSETTINGS_SCHEMA_DIR", &dir);
        std::env::set_var("GSETTINGS_BACKEND", "memory");
        std::env::set_var("GDK_DEBUG", "no-portals");
        let Some(_display) = helix_app_common::testing::headless_gtk() else {
            return;
        };
        adw::init().unwrap();
        let app = adw::Application::builder()
            .application_id("org.helixdesktop.Screenshot.Test")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let p = build_parts(&app);
        p.window.present();
        let settings = gio::Settings::new(SHELL);
        assert_eq!(p.editor.selected(), 0, "None at first");
        assert!(!p.command.get_visible());
        let custom = p.editor.model().unwrap().n_items() - 1;

        // A command typed in, applied.
        p.editor.set_selected(custom);
        assert!(p.command.get_visible());
        assert_eq!(settings.string(KEY), "", "nothing until a command is given");
        p.command.set_text("satty --filename %f");
        p.command.emit_by_name::<()>("apply", &[]);
        assert_eq!(settings.string(KEY), "satty --filename %f");

        // An app, then None.
        if custom > 1 {
            p.editor.set_selected(1);
            let first = image_apps().remove(0).1;
            assert_eq!(settings.string(KEY), first.as_str());
        }
        p.editor.set_selected(0);
        assert_eq!(settings.string(KEY), "");

        // Opened again with a stored command: Custom, with it filled in.
        settings.set_string(KEY, "my-editor %f").unwrap();
        let q = build_parts(&app);
        assert_eq!(q.editor.selected(), custom);
        assert_eq!(q.command.text(), "my-editor %f");
        assert!(q.command.get_visible());
        p.window.destroy();
        q.window.destroy();
        std::fs::remove_dir_all(&dir).ok();
    }
}
