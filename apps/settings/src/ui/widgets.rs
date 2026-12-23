//! Rows bound to GSettings keys through `Prefs`.

use adw::prelude::*;
use gtk::glib;
use helix_app_common::Prefs;
use std::cell::Cell;
use std::rc::Rc;

use crate::values::{self, Choice};
use helix_app_common::i18n::{n_, tr};
use helix_app_common::trnf;

pub const UNSUPPORTED: &str = n_("Not supported by this system");

/// Whether `key` is stored in an installed schema (vs. memory only).
pub fn has_key(prefs: &Prefs, key: &str) -> bool {
    prefs
        .gsettings()
        .and_then(|s| s.settings_schema())
        .is_some_and(|s| s.has_key(key))
}

/// Calls `f` whenever `key` changes in GSettings (no-op for memory keys).
pub fn watch(prefs: &Prefs, key: &str, f: impl Fn() + 'static) {
    if has_key(prefs, key) {
        if let Some(s) = prefs.gsettings() {
            s.connect_changed(Some(key), move |_, _| f());
        }
    }
}

fn mark(row: &impl IsA<adw::ActionRow>, prefs: &Prefs, key: &str) {
    if !has_key(prefs, key) {
        row.as_ref().set_subtitle(tr(UNSUPPORTED));
    }
}

pub fn group(title: &str) -> adw::PreferencesGroup {
    adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(title))
        .build()
}

/// Switch bound to a boolean key; `invert` shows the negated value.
pub fn switch(
    prefs: &Prefs,
    key: &'static str,
    default: bool,
    invert: bool,
    title: &str,
    subtitle: &str,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .use_markup(false)
        .title(title)
        .build();
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    mark(&row, prefs, key);
    row.set_active(prefs.get::<bool>(key, default) != invert);
    row.connect_active_notify(glib::clone!(
        #[strong]
        prefs,
        move |r| {
            let v = r.is_active() != invert;
            if prefs.get::<bool>(key, default) != v {
                prefs.set(key, v);
            }
        }
    ));
    let weak = row.downgrade();
    let p = prefs.clone();
    watch(prefs, key, move || {
        if let Some(r) = weak.upgrade() {
            r.set_active(p.get::<bool>(key, default) != invert);
        }
    });
    row
}

/// Expander row whose enable switch is bound to a boolean key; the rows
/// added to it are the feature's parameters.
pub fn expander(
    prefs: &Prefs,
    key: &'static str,
    default: bool,
    title: &str,
    subtitle: &str,
) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder()
        .title(glib::markup_escape_text(title))
        .show_enable_switch(true)
        .build();
    if !subtitle.is_empty() {
        row.set_subtitle(&glib::markup_escape_text(subtitle));
    }
    if !has_key(prefs, key) {
        row.set_subtitle(tr(UNSUPPORTED));
    }
    row.set_enable_expansion(prefs.get::<bool>(key, default));
    row.connect_enable_expansion_notify(glib::clone!(
        #[strong]
        prefs,
        move |r| {
            if prefs.get::<bool>(key, default) != r.enables_expansion() {
                prefs.set(key, r.enables_expansion());
            }
        }
    ));
    let (weak, p) = (row.downgrade(), prefs.clone());
    watch(prefs, key, move || {
        if let Some(r) = weak.upgrade() {
            r.set_enable_expansion(p.get::<bool>(key, default));
        }
    });
    row
}

/// Spin row bound to a `d` key.
pub fn spin_row(
    prefs: &Prefs,
    key: &'static str,
    default: f64,
    (min, max, step): (f64, f64, f64),
    title: &str,
) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(min, max, step);
    row.set_title(&glib::markup_escape_text(title));
    row.set_digits(2);
    mark(&row, prefs, key);
    row.set_value(prefs.get::<f64>(key, default));
    row.connect_value_notify(glib::clone!(
        #[strong]
        prefs,
        move |r| set_num(&prefs, key, Num::F64, r.value())
    ));
    let (weak, p) = (row.downgrade(), prefs.clone());
    watch(prefs, key, move || {
        if let Some(r) = weak.upgrade() {
            let v = p.get::<f64>(key, default);
            if (r.value() - v).abs() > 1e-9 {
                r.set_value(v);
            }
        }
    });
    row
}

/// A row that opens a sub-page (chevron, activatable).
pub fn subpage_row(title: &str, subtitle: &str, icon: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(title))
        .activatable(true)
        .build();
    if !subtitle.is_empty() {
        row.set_subtitle(&glib::markup_escape_text(subtitle));
    }
    row.add_prefix(
        &gtk::Image::builder()
            .icon_name(icon)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    row.add_suffix(
        &gtk::Image::builder()
            .icon_name("go-next-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    row
}

fn string_list(labels: impl IntoIterator<Item = String>) -> gtk::StringList {
    let list = gtk::StringList::new(&[]);
    for l in labels {
        list.append(&l);
    }
    list
}

/// Switch mapping a string/enum key to two nicks (`on`, `off`).
pub fn nick_switch(
    prefs: &Prefs,
    key: &'static str,
    (on, off): (&'static str, &'static str),
    default: &'static str,
    title: &str,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .use_markup(false)
        .title(title)
        .build();
    row.set_active(prefs.get_enum_nick(key, default) != off);
    row.connect_active_notify(glib::clone!(
        #[strong]
        prefs,
        move |r| {
            let nick = if r.is_active() { on } else { off };
            if prefs.get_enum_nick(key, default) != nick {
                prefs.set_enum_nick(key, nick);
            }
        }
    ));
    let (weak, p) = (row.downgrade(), prefs.clone());
    watch(prefs, key, move || {
        if let Some(r) = weak.upgrade() {
            r.set_active(p.get_enum_nick(key, default) != off);
        }
    });
    row
}

/// Combo over enum/string nicks.
pub fn nick_combo(
    prefs: &Prefs,
    key: &'static str,
    default: &'static str,
    choices: &'static [(&'static str, &'static str)],
    title: &str,
) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&string_list(
            choices.iter().map(|c| helix_app_common::i18n::tr_dyn(c.1)),
        ))
        .build();
    mark(&row, prefs, key);
    let index = move |p: &Prefs| {
        let nick = p.get_enum_nick(key, default);
        choices.iter().position(|c| c.0 == nick).unwrap_or(0) as u32
    };
    row.set_selected(index(prefs));
    row.connect_selected_notify(glib::clone!(
        #[strong]
        prefs,
        move |r| {
            if let Some(c) = choices.get(r.selected() as usize) {
                if prefs.get_enum_nick(key, default) != c.0 {
                    prefs.set_enum_nick(key, c.0);
                }
            }
        }
    ));
    let weak = row.downgrade();
    let p = prefs.clone();
    watch(prefs, key, move || {
        if let Some(r) = weak.upgrade() {
            r.set_selected(index(&p));
        }
    });
    row
}

/// Numeric GVariant type of a key.
#[derive(Clone, Copy, Debug)]
pub enum Num {
    U32,
    I32,
    F64,
}

pub fn get_num(prefs: &Prefs, key: &str, kind: Num, default: f64) -> f64 {
    match kind {
        Num::U32 => prefs.get::<u32>(key, default as u32) as f64,
        Num::I32 => prefs.get::<i32>(key, default as i32) as f64,
        Num::F64 => prefs.get::<f64>(key, default),
    }
}

pub fn set_num(prefs: &Prefs, key: &str, kind: Num, v: f64) {
    if (get_num(prefs, key, kind, f64::NAN) - v).abs() < 1e-9 {
        return;
    }
    match kind {
        Num::U32 => prefs.set(key, v.max(0.0).round() as u32),
        Num::I32 => prefs.set(key, v.round() as i32),
        Num::F64 => prefs.set(key, v),
    }
}

/// Combo over numeric presets; a non-preset stored value is shown as an
/// extra entry.
pub fn preset_combo(
    prefs: &Prefs,
    key: &'static str,
    kind: Num,
    default: i64,
    presets: fn() -> Vec<Choice<i64>>,
    custom_label: fn(i64) -> String,
    title: &str,
) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .use_markup(false)
        .title(title)
        .build();
    mark(&row, prefs, key);
    let choices: Rc<std::cell::RefCell<Vec<Choice<i64>>>> = Rc::default();
    let updating = Rc::new(Cell::new(false));
    // Set while the row saves a pick: GSettings reports the change at
    // once, inside GTK's notification of the pick, and replacing the row's
    // model there frees the selection GTK is still notifying from
    // (apps#231). The row reloads once GTK is done instead.
    let saving = Rc::new(Cell::new(false));
    let load = {
        let row = row.downgrade();
        let choices = choices.clone();
        let updating = updating.clone();
        let prefs = prefs.clone();
        move || {
            let Some(row) = row.upgrade() else { return };
            let current = get_num(&prefs, key, kind, default as f64) as i64;
            let (list, idx) = values::with_current(presets(), current, custom_label);
            updating.set(true);
            let same = row.model().is_some()
                && choices
                    .borrow()
                    .iter()
                    .map(|c| c.value)
                    .eq(list.iter().map(|c| c.value));
            if !same {
                row.set_model(Some(&string_list(list.iter().map(|c| c.label.clone()))));
            }
            row.set_selected(idx as u32);
            updating.set(false);
            *choices.borrow_mut() = list;
        }
    };
    load();
    row.connect_selected_notify(glib::clone!(
        #[strong]
        prefs,
        #[strong]
        choices,
        #[strong]
        updating,
        #[strong]
        saving,
        #[strong]
        load,
        move |r| {
            if updating.get() {
                return;
            }
            let value = choices.borrow().get(r.selected() as usize).map(|c| c.value);
            if let Some(value) = value {
                saving.set(true);
                set_num(&prefs, key, kind, value as f64);
                saving.set(false);
                glib::idle_add_local_once(load.clone());
            }
        }
    ));
    watch(prefs, key, move || {
        if !saving.get() {
            load();
        }
    });
    row
}

pub fn seconds_label(v: i64) -> String {
    values::format_duration(v.max(0) as u32)
}

pub fn days_label(v: i64) -> String {
    if v < 0 {
        tr("Forever").into()
    } else {
        trnf!("{n} day", "{n} days", v)
    }
}

/// Row with a horizontal slider. `to_ui`/`from_ui` convert between the
/// stored value and the slider position.
#[allow(clippy::too_many_arguments)]
pub fn scale_row(
    prefs: &Prefs,
    key: &'static str,
    kind: Num,
    default: f64,
    (min, max, step): (f64, f64, f64),
    to_ui: fn(f64) -> f64,
    from_ui: fn(f64) -> f64,
    title: &str,
    marks: Option<(&str, &str)>,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(title)
        .build();
    mark(&row, prefs, key);
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
    scale.set_hexpand(true);
    scale.set_valign(gtk::Align::Center);
    scale.set_draw_value(false);
    scale.set_width_request(150);
    helix_app_common::set_accessible_label(&scale, title);
    if let Some((lo, hi)) = marks {
        scale.add_mark(min, gtk::PositionType::Bottom, Some(lo));
        scale.add_mark(max, gtk::PositionType::Bottom, Some(hi));
    }
    scale.set_value(to_ui(get_num(prefs, key, kind, default)));
    scale.connect_value_changed(glib::clone!(
        #[strong]
        prefs,
        move |s| set_num(&prefs, key, kind, from_ui(s.value()))
    ));
    let weak = scale.downgrade();
    let p = prefs.clone();
    watch(prefs, key, move || {
        if let Some(s) = weak.upgrade() {
            let v = to_ui(get_num(&p, key, kind, default));
            if (s.value() - v).abs() > 1e-6 {
                s.set_value(v);
            }
        }
    });
    row.add_suffix(&scale);
    row
}

pub fn identity(v: f64) -> f64 {
    v
}

/// Read-only value label for info rows (selectable).
pub fn value_label(value: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(value)
        .selectable(true)
        .wrap(true)
        .xalign(1.0)
        .justify(helix_app_common::i18n::justify_end())
        .css_classes(["dim-label"])
        .build()
}

/// A navigation page with a header bar around `content` (sub-pages of
/// panels that bring their own `AdwNavigationView`).
pub fn nav_page(
    title: &str,
    content: &impl IsA<gtk::Widget>,
    tag: Option<&str>,
) -> adw::NavigationPage {
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(content));
    let page = adw::NavigationPage::builder()
        .title(title)
        .child(&view)
        .build();
    if let Some(tag) = tag {
        page.set_tag(Some(tag));
    }
    page
}

/// A scrolled preferences page.
pub fn page() -> adw::PreferencesPage {
    adw::PreferencesPage::new()
}

/// A spinner with a visible label (also its accessible name), shown
/// while a service is first read.
pub fn loading(label: &str) -> gtk::Widget {
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .width_request(32)
        .height_request(32)
        .build();
    let label = gtk::Label::builder()
        .label(label)
        .css_classes(["dim-label"])
        .build();
    helix_app_common::label_widget(&spinner, &label);
    let bx = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    bx.append(&spinner);
    bx.append(&label);
    bx.upcast()
}

/// A status page (a service or device that is not there).
pub fn status(icon: &str, title: &str, description: &str) -> adw::StatusPage {
    adw::StatusPage::builder()
        .icon_name(icon)
        .title(glib::markup_escape_text(title))
        .description(glib::markup_escape_text(description))
        .build()
}

/// A row showing a read-only value (selectable, so it can be copied);
/// [`InfoRow::set`] changes it.
#[derive(Clone)]
pub struct InfoRow {
    pub row: adw::ActionRow,
    pub value: gtk::Label,
}

impl InfoRow {
    pub fn new(title: &str, value: &str) -> Self {
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .title(title)
            .build();
        let label = value_label(value);
        helix_app_common::set_accessible_label(&label, title);
        row.add_suffix(&label);
        InfoRow { row, value: label }
    }

    pub fn set(&self, value: &str) {
        self.value.set_label(value);
    }
}

/// A dialog with a header bar around `content`.
pub fn dialog(title: &str, content: &impl IsA<gtk::Widget>) -> adw::Dialog {
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(content));
    adw::Dialog::builder()
        .title(title)
        .content_width(460)
        .child(&view)
        .build()
}

/// A row with one button at its end, named after the row.
pub fn action_row(
    title: &str,
    subtitle: &str,
    button: &str,
    css: Option<&str>,
) -> (adw::ActionRow, gtk::Button) {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(title)
        .build();
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    let b = gtk::Button::builder()
        .label(button)
        .valign(gtk::Align::Center)
        .build();
    if let Some(c) = css {
        b.add_css_class(c);
    }
    helix_app_common::set_accessible_label(&b, title);
    row.add_suffix(&b);
    row.set_activatable_widget(Some(&b));
    (row, b)
}

/// Replaces `rows` (previously added to `group`) with `new`.
pub fn replace_rows(
    group: &adw::PreferencesGroup,
    rows: &std::cell::RefCell<Vec<gtk::Widget>>,
    new: Vec<gtk::Widget>,
) {
    for r in rows.borrow_mut().drain(..) {
        group.remove(&r);
    }
    for r in &new {
        group.add(r);
    }
    *rows.borrow_mut() = new;
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gio;

    const SCHEMA: &str = r#"<schemalist><schema id="org.helixdesktop.SettingsTest" path="/org/helixdesktop/settings-test/">
        <key name="delay" type="u"><default>300</default></key>
        </schema></schemalist>"#;

    /// The test schema, compiled in a scratch directory, on a memory
    /// backend; `None` when glib-compile-schemas is unavailable.
    fn test_prefs() -> Option<Prefs> {
        let dir =
            std::env::temp_dir().join(format!("helix-settings-widgets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("org.helixdesktop.SettingsTest.gschema.xml"),
            SCHEMA,
        )
        .unwrap();
        let compiled = std::process::Command::new("glib-compile-schemas")
            .arg("--strict")
            .arg(&dir)
            .status();
        let source = matches!(compiled, Ok(s) if s.success())
            .then(|| gio::SettingsSchemaSource::from_directory(&dir, None, false).ok())
            .flatten();
        std::fs::remove_dir_all(&dir).ok();
        let Some(schema) = source.and_then(|s| s.lookup("org.helixdesktop.SettingsTest", false))
        else {
            eprintln!("glib-compile-schemas unavailable; skipping");
            return None;
        };
        let backend = gio::memory_settings_backend_new();
        let settings = gio::Settings::new_full(&schema, Some(&backend), None);
        Some(Prefs::from_settings(settings))
    }

    fn presets() -> Vec<Choice<i64>> {
        [60, 300, 600]
            .into_iter()
            .map(|value| Choice {
                value,
                label: format!("{value} s"),
            })
            .collect()
    }

    /// Picking a preset saves it; GSettings reports the change at once,
    /// while the row is still handling the pick (apps#231: this aborted
    /// with "RefCell already borrowed"). Values set elsewhere show up in
    /// the row, a non-preset one as an extra entry.
    #[test]
    fn preset_combo_saves_and_follows_the_key() {
        let Some(_display) = helix_app_common::testing::headless_gtk() else {
            return;
        };
        adw::init().unwrap();
        let Some(prefs) = test_prefs() else {
            return;
        };
        let s = prefs.gsettings().unwrap().clone();
        let row = preset_combo(
            &prefs,
            "delay",
            Num::U32,
            300,
            presets,
            |v| format!("{v} custom"),
            "Delay",
        );
        assert_eq!(row.selected(), 1);

        row.set_selected(2);
        assert_eq!(s.uint("delay"), 600);
        assert_eq!(row.selected(), 2);
        row.set_selected(0);
        assert_eq!(s.uint("delay"), 60);

        s.set_uint("delay", 450).unwrap();
        let labels = |row: &adw::ComboRow| {
            let model = row.model().unwrap();
            (0..model.n_items())
                .map(|i| {
                    model
                        .item(i)
                        .and_downcast::<gtk::StringObject>()
                        .unwrap()
                        .string()
                        .to_string()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&row), ["60 s", "300 s", "450 custom", "600 s"]);
        assert_eq!(row.selected(), 2);
        // Picking a preset again drops the extra entry.
        row.set_selected(3);
        assert_eq!(s.uint("delay"), 600);
        while glib::MainContext::default().iteration(false) {}
        assert_eq!(labels(&row), ["60 s", "300 s", "600 s"]);
        assert_eq!(row.selected(), 2);
    }
}
