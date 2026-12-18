//! The friendly failure page for when WebKit's sandbox cannot start. The
//! check itself is shared: [`helix_app_common::webkit_sandbox`].

use adw::prelude::*;
use gtk::glib;
use helix_app_common::i18n::tr;
use helix_app_common::trf;
pub use helix_app_common::webkit_sandbox::{
    check, default_attachments, probe_if_requested, profile_text, Cause,
};
use std::path::Path;

/// Shell commands that install and load `profile_path`.
pub fn fix_commands(binary: &str, profile_installed: bool) -> String {
    let target = format!("/etc/apparmor.d/{binary}");
    if profile_installed {
        format!("sudo apparmor_parser -r {target}")
    } else {
        format!(
            "sudo tee {target} < {binary}.apparmor >/dev/null\nsudo apparmor_parser -r {target}"
        )
    }
}

/// Body text for the status page.
pub fn explanation(app_name: &str, cause: Cause, exe: &str, profile_installed: bool) -> String {
    let lead = trf!("{app_name} shows web content only inside WebKit’s sandbox, which needs unprivileged user namespaces.", app_name = app_name);
    let rest = match cause {
        Cause::AppArmor if profile_installed => trf!(
            "This system’s AppArmor policy restricts them (kernel.apparmor_restrict_unprivileged_userns = 1). \
             An AppArmor profile for {app_name} is installed but does not apply to this program ({exe}): \
             load it, or add this path to it, then start {app_name} again.",
            app_name = app_name,
            exe = exe
        ),
        Cause::AppArmor => trf!(
            "This system’s AppArmor policy restricts them (kernel.apparmor_restrict_unprivileged_userns = 1), \
             and no AppArmor profile grants them to {app_name}. Save the profile below as a file, install it \
             with the commands shown, then start {app_name} again.",
            app_name = app_name
        ),
        Cause::Disabled => trf!(
            "They are disabled on this system (kernel.unprivileged_userns_clone or \
             user.max_user_namespaces is 0). Ask your administrator to enable them, then start {app_name} again.",
            app_name = app_name
        ),
        Cause::Unknown => trf!(
            "Creating one failed on this system, so web content cannot be shown safely. \
             Check your security policy (AppArmor, SELinux, seccomp), then start {app_name} again.",
            app_name = app_name
        ),
    };
    // Translators: two sentences of the sandbox explanation; swap them if your language needs it.
    trf!("{lead} {rest}", lead = lead, rest = rest)
}

fn mono_box(text: &str) -> gtk::Widget {
    let label = gtk::Label::builder()
        .label(text)
        .selectable(true)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .margin_start(12)
        .margin_end(12)
        .margin_top(8)
        .margin_bottom(8)
        .build();
    label.add_css_class("monospace");
    let frame = gtk::Frame::new(None);
    frame.add_css_class("view");
    frame.set_child(Some(&label));
    frame.upcast()
}

fn copy_button(label: &str, text: String) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.add_css_class("pill");
    b.connect_clicked(move |b| {
        b.clipboard().set_text(&text);
        b.set_label(tr("Copied"));
    });
    b
}

/// A window explaining why web content cannot be shown and how to fix it.
pub fn failure_window(
    app: &adw::Application,
    app_name: &str,
    binary: &str,
    cause: Cause,
) -> adw::ApplicationWindow {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| format!("/usr/bin/{binary}"));
    let installed = Path::new("/etc/apparmor.d").join(binary).exists();
    let page = adw::StatusPage::builder()
        .icon_name("computer-fail-symbolic")
        .title(tr("Web Content Sandbox Unavailable"))
        .description(
            glib::markup_escape_text(&explanation(app_name, cause, &exe, installed)).as_str(),
        )
        .build();

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    if cause == Cause::AppArmor {
        let mut paths = default_attachments(binary);
        if !paths.contains(&exe) {
            paths.push(exe.clone());
        }
        let profile = profile_text(binary, &paths);
        if !installed {
            let heading = gtk::Label::builder()
                .label(trf!("Profile ({binary}.apparmor)", binary = binary))
                .xalign(0.0)
                .build();
            heading.add_css_class("heading");
            content.append(&heading);
            let expander = gtk::Expander::builder()
                .label(tr("Show profile"))
                .child(&mono_box(&profile))
                .build();
            content.append(&expander);
        }
        let heading = gtk::Label::builder()
            .label(tr("Commands"))
            .xalign(0.0)
            .build();
        heading.add_css_class("heading");
        content.append(&heading);
        let commands = fix_commands(binary, installed);
        content.append(&mono_box(&commands));
        let buttons = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::Center)
            .margin_top(6)
            .build();
        if !installed {
            buttons.append(&copy_button(tr("Copy Profile"), profile));
        }
        buttons.append(&copy_button(tr("Copy Commands"), commands));
        content.append(&buttons);
    }
    let quit = gtk::Button::builder()
        .label(tr("_Quit"))
        .use_underline(true)
        .halign(gtk::Align::Center)
        .margin_top(12)
        .build();
    quit.add_css_class("pill");
    quit.add_css_class("suggested-action");
    let a = app.clone();
    quit.connect_clicked(move |_| a.quit());
    content.append(&quit);
    let clamp = adw::Clamp::builder()
        .maximum_size(560)
        .child(&content)
        .build();
    page.set_child(Some(&clamp));

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&page)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&scroller));
    adw::ApplicationWindow::builder()
        .application(app)
        .title(app_name)
        .default_width(680)
        .default_height(640)
        .width_request(helix_app_common::MIN_WIDTH)
        .height_request(helix_app_common::MIN_HEIGHT)
        .content(&view)
        .build()
}

/// A page shown inside a view whose web process terminated.
pub fn crashed_page(reason: webkit6::WebProcessTerminationReason) -> adw::StatusPage {
    let description = match reason {
        webkit6::WebProcessTerminationReason::ExceededMemoryLimit => {
            tr("The page used too much memory and was stopped.")
        }
        _ => tr("The process showing this page stopped unexpectedly."),
    };
    adw::StatusPage::builder()
        .icon_name("computer-fail-symbolic")
        .title(tr("Page Crashed"))
        .description(description)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_profile_matches_generator() {
        let shipped = include_str!("../data/apparmor.d/helix-web");
        assert_eq!(
            shipped,
            profile_text("helix-web", &default_attachments("helix-web"))
        );
    }

    #[test]
    fn texts() {
        assert!(fix_commands("helix-web", true)
            .starts_with("sudo apparmor_parser -r /etc/apparmor.d/helix-web"));
        assert!(fix_commands("helix-web", false).contains("sudo tee /etc/apparmor.d/helix-web"));
        let t = explanation("Web", Cause::AppArmor, "/x", false);
        assert!(t.contains("apparmor_restrict_unprivileged_userns"));
        assert!(explanation("Web", Cause::AppArmor, "/x/helix-web", true).contains("/x/helix-web"));
        assert!(explanation("Web", Cause::Disabled, "/x", false).contains("max_user_namespaces"));
    }
}
