//! WebKit sandbox pre-flight check, shared by the apps that show web
//! content (Web, Help, Text Editor's Markdown preview).
//!
//! WebKitGTK sandboxes web content with bubblewrap, which needs
//! unprivileged user namespaces. When the kernel or AppArmor forbids them
//! (`kernel.apparmor_restrict_unprivileged_userns = 1` on Ubuntu 24.04+),
//! WebKit aborts the whole UI process the moment the first web process is
//! launched. So before creating any WebView, the app re-executes itself with
//! [`PROBE_ARG`]; that child (running under the same AppArmor profile as the
//! app would) tries to create a user namespace the way bubblewrap does.
//! If it fails, the app explains why instead of showing web content.
//! The sandbox itself is never disabled or weakened.

use std::path::Path;
use std::process::{Command, Stdio};

/// Hidden argument: run the user-namespace probe and exit.
pub const PROBE_ARG: &str = "--helix-probe-userns";

const RESTRICT_SYSCTL: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
const CLONE_SYSCTL: &str = "/proc/sys/kernel/unprivileged_userns_clone";
const MAX_USERNS: &str = "/proc/sys/user/max_user_namespaces";

/// Why the sandbox cannot start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// AppArmor restricts unprivileged user namespaces and no profile
    /// grants `userns` to this binary.
    AppArmor,
    /// User namespaces are disabled by sysctl.
    Disabled,
    /// The probe failed for another reason.
    Unknown,
}

/// Runs the probe when invoked with [`PROBE_ARG`]; returns its exit code.
/// Must be called first thing in `main`, while the process is still
/// single-threaded (a requirement of `unshare(CLONE_NEWUSER)`).
pub fn probe_if_requested() -> Option<i32> {
    (std::env::args().nth(1).as_deref() == Some(PROBE_ARG)).then(probe_userns)
}

fn probe_userns() -> i32 {
    // SAFETY: plain syscalls in a fresh single-threaded process.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    if unsafe { libc::unshare(libc::CLONE_NEWUSER) } != 0 {
        return 1;
    }
    let _ = std::fs::write("/proc/self/setgroups", "deny");
    if std::fs::write("/proc/self/uid_map", format!("{uid} {uid} 1")).is_err() {
        return 2;
    }
    if std::fs::write("/proc/self/gid_map", format!("{gid} {gid} 1")).is_err() {
        return 3;
    }
    0
}

fn read_flag(path: &str) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Decides the cause from the probe result and the relevant sysctls.
pub fn diagnose(
    probe_ok: bool,
    apparmor_restrict: Option<u64>,
    userns_clone: Option<u64>,
    max_userns: Option<u64>,
) -> Option<Cause> {
    if probe_ok {
        return None;
    }
    Some(if userns_clone == Some(0) || max_userns == Some(0) {
        Cause::Disabled
    } else if apparmor_restrict == Some(1) {
        Cause::AppArmor
    } else {
        Cause::Unknown
    })
}

/// Checks whether WebKit's sandbox can start. `None` means it can (or the
/// check does not apply, e.g. inside Flatpak where WebKit uses the Flatpak
/// sandbox instead).
pub fn check() -> Option<Cause> {
    if Path::new("/.flatpak-info").exists() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let probe_ok = Command::new(exe)
        .arg(PROBE_ARG)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        // If we cannot even run the probe, let WebKit try.
        .unwrap_or(true);
    diagnose(
        probe_ok,
        read_flag(RESTRICT_SYSCTL),
        read_flag(CLONE_SYSCTL),
        read_flag(MAX_USERNS),
    )
}

/// Standard locations the packaged profile attaches to.
pub fn default_attachments(binary: &str) -> Vec<String> {
    vec![
        format!("/usr/bin/{binary}"),
        format!("/usr/local/bin/{binary}"),
    ]
}

fn safe_profile_path(p: &str) -> bool {
    p.starts_with('/')
        && !p.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(
                    c,
                    '"' | '{' | '}' | '[' | ']' | '*' | '?' | ',' | '^' | '\\' | '#'
                )
        })
}

/// AppArmor profile text granting `userns` to `binary` at `paths`.
/// Unusual paths (globbing characters) are skipped.
pub fn profile_text(binary: &str, paths: &[String]) -> String {
    let paths: Vec<&String> = paths.iter().filter(|p| safe_profile_path(p)).collect();
    // An attachment must start with '/', so alternatives go after it.
    let attach = match paths.as_slice() {
        [one] => one.to_string(),
        many => format!(
            "/{{{}}}",
            many.iter()
                .map(|s| s.trim_start_matches('/'))
                .collect::<Vec<_>>()
                .join(",")
        ),
    };
    format!(
        "# AppArmor profile for {binary}.\n\
         #\n\
         # WebKitGTK sandboxes web content with bubblewrap, which needs\n\
         # unprivileged user namespaces. Systems that restrict them\n\
         # (kernel.apparmor_restrict_unprivileged_userns = 1) must grant\n\
         # `userns` to the application. WebKit's helper processes\n\
         # (WebKitWebProcess, WebKitNetworkProcess) and bwrap are started by\n\
         # {binary} and inherit this profile. The profile confines nothing\n\
         # else; it only names the application and allows user namespaces.\n\
         \n\
         abi <abi/4.0>,\n\
         include <tunables/global>\n\
         \n\
         profile {binary} {attach} flags=(unconfined) {{\n\
         \x20 userns,\n\
         \n\
         \x20 # Site-specific additions and overrides. See local/README for details.\n\
         \x20 include if exists <local/{binary}>\n\
         }}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnoses() {
        assert_eq!(diagnose(true, Some(1), None, None), None);
        assert_eq!(
            diagnose(false, Some(1), None, Some(1000)),
            Some(Cause::AppArmor)
        );
        assert_eq!(
            diagnose(false, Some(1), Some(0), None),
            Some(Cause::Disabled)
        );
        assert_eq!(diagnose(false, None, None, Some(0)), Some(Cause::Disabled));
        assert_eq!(
            diagnose(false, Some(0), Some(1), Some(10)),
            Some(Cause::Unknown)
        );
        assert_eq!(diagnose(false, None, None, None), Some(Cause::Unknown));
    }

    #[test]
    fn profile_paths() {
        let p = profile_text("helix-help", &["/opt/x/helix-help".into()]);
        assert!(p.contains("profile helix-help /opt/x/helix-help flags=(unconfined) {"));
        assert!(p.contains("  userns,"));
        let p = profile_text(
            "helix-help",
            &[
                "/usr/bin/helix-help".into(),
                "/tmp/a*b/helix-help".into(),
                "/home/u/t/helix-help".into(),
            ],
        );
        assert!(p.contains(" /{usr/bin/helix-help,home/u/t/helix-help} "));
        assert!(!p.contains("a*b"));
    }
}
