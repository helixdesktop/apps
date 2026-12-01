//! Captures through the shell's Helix-private `org.helixdesktop.Screenshot`
//! (helixdesktop/spec `contracts/dbus/org.helixdesktop.Screenshot.md`).
//!
//! The shell answers only callers that own `org.gnome.Screenshot`, so each
//! capture opens its own session-bus connection, claims that name, makes
//! the call on that connection, and closes it afterwards. The shell does
//! the rest: picking over the frozen screen, saving, copying and the
//! notification. Everything here blocks.

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::os::fd::AsFd;
use std::path::PathBuf;

use zbus::blocking::Connection;
use zbus::zvariant::{OwnedValue, Value};

use crate::args::Args;
use helix_app_common::i18n::{n_, tr};
use helix_app_common::trf;

const SHELL_NAME: &str = "org.gnome.Shell";
const SHELL_PATH: &str = "/org/gnome/Shell/Screenshot";
const SHELL_IFACE: &str = "org.helixdesktop.Screenshot";
/// The name the shell requires its callers to own.
pub const CALLER_NAME: &str = "org.gnome.Screenshot";

const NO_SHELL: &str =
    n_("The desktop shell does not offer screenshots. Screenshot needs the Helix desktop.");
const OLD_SHELL: &str = n_(
    "The desktop shell does not offer Helix screenshots (org.helixdesktop.Screenshot). Screenshot needs a newer Helix desktop.",
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    /// The user cancelled; not an error to report.
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::Cancelled => f.write_str(tr("Cancelled")),
            CaptureError::Failed(reason) => f.write_str(reason),
        }
    }
}

type Result<T> = std::result::Result<T, CaptureError>;

/// A screenshot taken.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Taken {
    /// The file saved, if one was.
    pub path: Option<PathBuf>,
    /// The PNG image, with `--raw`.
    pub raw: Option<Vec<u8>>,
}

/// `Capture`'s options for `args` (`cwd`: the working directory, for
/// relative paths).
pub fn options(args: &Args, cwd: &std::path::Path) -> HashMap<&'static str, Value<'static>> {
    let mut o: HashMap<&'static str, Value<'static>> = HashMap::new();
    o.insert("mode", Value::from(args.mode.dbus_name()));
    if args.active {
        o.insert("active", Value::from(true));
    }
    o.insert("freeze", Value::from(args.freeze));
    o.insert("pointer", Value::from(args.pointer));
    o.insert("frame", Value::from(args.frame));
    o.insert("delay", Value::from(args.delay));
    let save = !args.clipboard_only && !args.raw;
    o.insert("save", Value::from(save));
    if save {
        if let Some(path) = args.save_path(cwd) {
            o.insert("path", Value::from(path.to_string_lossy().into_owned()));
            // gnome-screenshot's -f and Hyprshot's -f replace the file.
            o.insert("overwrite", Value::from(args.file_name.is_some()));
        }
    }
    o.insert("copy", Value::from(!args.raw));
    o.insert("notify", Value::from(!args.silent && !args.raw));
    if let Some(t) = args.notif_timeout {
        o.insert("notify-timeout", Value::from(t));
    }
    o
}

/// Takes a screenshot on a new session-bus connection.
pub fn take(args: &Args) -> Result<Taken> {
    let conn = Connection::session().map_err(|e| {
        CaptureError::Failed(trf!("Could not connect to the session bus: {e}", e = e))
    })?;
    take_on(&conn, args)
}

/// Takes a screenshot on `conn`, owning [`CALLER_NAME`] for the duration.
pub fn take_on(conn: &Connection, args: &Args) -> Result<Taken> {
    // Never queue: a queued request does not own the name, and the shell
    // would refuse the call.
    let flags = zbus::fdo::RequestNameFlags::DoNotQueue.into();
    match conn.request_name_with_flags(CALLER_NAME, flags) {
        Ok(
            zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner,
        ) => {}
        Ok(_) | Err(zbus::Error::NameTaken) => {
            return Err(CaptureError::Failed(
                tr("Another screenshot is already being taken.").into(),
            ))
        }
        Err(e) => {
            return Err(CaptureError::Failed(trf!(
                "Could not register as a screenshot tool on the session bus: {e}",
                e = e
            )))
        }
    }
    let result = capture(conn, args);
    let _ = conn.release_name(CALLER_NAME);
    result
}

/// An unnamed file in the runtime directory for `--raw`, which the
/// shell writes the image into.
fn raw_file() -> Result<std::fs::File> {
    let dir = gtk::glib::user_runtime_dir();
    let path = dir.join(format!("helix-screenshot-raw-{}.png", std::process::id()));
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| {
            CaptureError::Failed(trf!("Could not make a file for the image: {e}", e = e))
        })?;
    let _ = std::fs::remove_file(&path);
    Ok(file)
}

fn capture(conn: &Connection, args: &Args) -> Result<Taken> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let mut options = options(args, &cwd);
    let mut raw = if args.raw { Some(raw_file()?) } else { None };
    if let Some(file) = &raw {
        options.insert(
            "raw-fd",
            Value::from(zbus::zvariant::Fd::from(file.as_fd())),
        );
    }
    let reply = conn
        .call_method(
            Some(SHELL_NAME),
            SHELL_PATH,
            Some(SHELL_IFACE),
            "Capture",
            &(options,),
        )
        .map_err(describe)?;
    let result: HashMap<String, OwnedValue> = reply.body().deserialize().map_err(describe)?;
    let path = result
        .get("path")
        .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
        .map(PathBuf::from);
    let raw = match raw.as_mut() {
        Some(file) => {
            let mut bytes = Vec::new();
            file.rewind()
                .and_then(|_| file.read_to_end(&mut bytes))
                .map_err(|e| CaptureError::Failed(trf!("Could not read the image: {e}", e = e)))?;
            if !is_png(&bytes) {
                return Err(CaptureError::Failed(
                    tr("The shell did not write a PNG image.").into(),
                ));
            }
            Some(bytes)
        }
        None => None,
    };
    Ok(Taken { path, raw })
}

pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// Turns a D-Bus failure into what the user is told.
fn describe(e: zbus::Error) -> CaptureError {
    match &e {
        zbus::Error::MethodError(name, detail, _) => {
            let detail = detail.as_deref().unwrap_or("");
            match name.as_str() {
                "org.freedesktop.DBus.Error.Failed"
                    if detail.to_ascii_lowercase().contains("cancel") =>
                {
                    CaptureError::Cancelled
                }
                "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner" => {
                    CaptureError::Failed(tr(NO_SHELL).into())
                }
                "org.freedesktop.DBus.Error.UnknownMethod"
                | "org.freedesktop.DBus.Error.UnknownInterface"
                | "org.freedesktop.DBus.Error.UnknownObject" => {
                    CaptureError::Failed(tr(OLD_SHELL).into())
                }
                "org.freedesktop.DBus.Error.AccessDenied" => CaptureError::Failed(trf!(
                    "The desktop shell refused the screenshot: {detail}",
                    detail = detail
                )),
                _ if !detail.is_empty() => CaptureError::Failed(detail.to_string()),
                _ => {
                    CaptureError::Failed(trf!("The shell reported an error ({name}).", name = name))
                }
            }
        }
        _ => CaptureError::Failed(trf!("D-Bus error: {e}", e = e)),
    }
}

/// A fake shell on a private `dbus-daemon`, for tests (never the session
/// bus).
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    /// A 1×1 PNG.
    pub const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8,
        0xcf, 0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    #[derive(Default)]
    pub struct State {
        /// The options of each call, as "key=value" sorted.
        pub calls: Vec<Vec<String>>,
        pub cancel: bool,
        /// Where a saved screenshot goes when no path is given.
        pub dir: PathBuf,
    }

    struct FakeShell(Arc<Mutex<State>>);

    async fn caller_allowed(conn: &zbus::Connection, hdr: &zbus::message::Header<'_>) -> bool {
        let Some(sender) = hdr.sender() else {
            return false;
        };
        let Ok(proxy) = zbus::fdo::DBusProxy::new(conn).await else {
            return false;
        };
        let name = zbus::names::BusName::try_from(CALLER_NAME).unwrap();
        matches!(proxy.get_name_owner(name).await, Ok(owner) if owner.as_str() == sender.as_str())
    }

    #[zbus::interface(name = "org.helixdesktop.Screenshot")]
    impl FakeShell {
        async fn capture(
            &self,
            options: HashMap<String, OwnedValue>,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
            #[zbus(connection)] conn: &zbus::Connection,
        ) -> zbus::fdo::Result<HashMap<String, OwnedValue>> {
            if !caller_allowed(conn, &hdr).await {
                return Err(zbus::fdo::Error::AccessDenied("not allowed".into()));
            }
            let mut st = self.0.lock().unwrap();
            let mut seen: Vec<String> = options
                .iter()
                .filter(|(k, _)| k.as_str() != "raw-fd")
                .map(|(k, v)| format!("{k}={}", **v))
                .collect();
            if options.contains_key("raw-fd") {
                seen.push("raw-fd".into());
            }
            seen.sort();
            st.calls.push(seen);
            if st.cancel {
                return Err(zbus::fdo::Error::Failed("Operation was cancelled".into()));
            }
            if let Some(Value::Fd(fd)) = options.get("raw-fd").map(|v| &**v) {
                let owned = fd.as_fd().try_clone_to_owned().unwrap();
                std::fs::File::from(owned).write_all(PNG).unwrap();
            }
            let mut out = HashMap::new();
            let save = options
                .get("save")
                .and_then(|v| bool::try_from(v).ok())
                .unwrap_or(true);
            if save {
                let path = options
                    .get("path")
                    .and_then(|v| <&str>::try_from(v).ok())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| st.dir.join("Screenshot From now.png"));
                std::fs::write(&path, PNG).unwrap();
                out.insert(
                    "path".to_owned(),
                    OwnedValue::try_from(Value::from(path.to_string_lossy().into_owned())).unwrap(),
                );
            }
            out.insert(
                "area".to_owned(),
                OwnedValue::try_from(Value::from((0, 0, 1, 1))).unwrap(),
            );
            Ok(out)
        }
    }

    pub use helix_app_common::test_bus::TestBus as Bus;

    /// A private bus that starts no services.
    pub fn private_bus() -> Option<Bus> {
        Bus::start()
    }

    pub fn connect(bus: &Bus) -> Connection {
        zbus::blocking::connection::Builder::address(bus.address())
            .unwrap()
            .build()
            .unwrap()
    }

    pub fn serve(bus: &Bus, state: &Arc<Mutex<State>>) -> Connection {
        zbus::blocking::connection::Builder::address(bus.address())
            .unwrap()
            .name(SHELL_NAME)
            .unwrap()
            .serve_at(SHELL_PATH, FakeShell(state.clone()))
            .unwrap()
            .build()
            .unwrap()
    }

    /// An older shell: only `org.gnome.Shell.Screenshot`.
    pub fn serve_old(bus: &Bus) -> Connection {
        struct Old;
        #[zbus::interface(name = "org.gnome.Shell.Screenshot")]
        impl Old {
            async fn select_area(&self) -> (i32, i32, i32, i32) {
                (0, 0, 1, 1)
            }
        }
        zbus::blocking::connection::Builder::address(bus.address())
            .unwrap()
            .name(SHELL_NAME)
            .unwrap()
            .serve_at(SHELL_PATH, Old)
            .unwrap()
            .build()
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;
    use crate::args::{parse, Command};
    use std::sync::{Arc, Mutex};

    fn args(argv: &[&str]) -> Args {
        match parse(argv.iter().copied()) {
            Ok(Command::Run(a)) => a,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn options_for_the_shell() {
        let cwd = std::path::Path::new("/work");
        let o = options(&args(&[]), cwd);
        assert_eq!(o["mode"], Value::from("overlay"));
        assert_eq!(o["save"], Value::from(true));
        assert_eq!(o["copy"], Value::from(true));
        assert_eq!(o["notify"], Value::from(true));
        assert_eq!(o["freeze"], Value::from(true));
        assert!(!o.contains_key("path") && !o.contains_key("active"));

        let o = options(&args(&["-w", "-B", "-p", "-s", "-t", "500"]), cwd);
        assert_eq!(o["mode"], Value::from("window"));
        assert_eq!(o["active"], Value::from(true));
        assert_eq!(o["frame"], Value::from(false));
        assert_eq!(o["pointer"], Value::from(true));
        assert_eq!(o["notify"], Value::from(false));
        assert_eq!(o["notify-timeout"], Value::from(500i32));

        let o = options(&args(&["-f", "a.png"]), cwd);
        assert_eq!(o["mode"], Value::from("screen"));
        assert_eq!(o["path"], Value::from("/work/a.png"));
        assert_eq!(o["overwrite"], Value::from(true));

        let o = options(&args(&["-m", "region", "-o", "/shots"]), cwd);
        assert_eq!(
            o["overwrite"],
            Value::from(false),
            "a fresh name is never replaced"
        );

        let o = options(&args(&["-c", "-a", "--no-freeze", "-d", "4"]), cwd);
        assert_eq!(o["mode"], Value::from("region"));
        assert_eq!(o["save"], Value::from(false));
        assert_eq!(o["copy"], Value::from(true));
        assert_eq!(o["freeze"], Value::from(false));
        assert_eq!(o["delay"], Value::from(4u32));

        // --raw: the image only, nothing saved, copied or announced.
        let o = options(&args(&["-m", "output", "--active", "--raw"]), cwd);
        assert_eq!(
            (&o["save"], &o["copy"], &o["notify"]),
            (
                &Value::from(false),
                &Value::from(false),
                &Value::from(false)
            )
        );
    }

    #[test]
    fn captures_through_a_fake_shell() {
        let Some(bus) = private_bus() else { return };
        let dir =
            std::env::temp_dir().join(format!("helix-screenshot-fake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = Arc::new(Mutex::new(State {
            dir: dir.clone(),
            ..State::default()
        }));
        let _shell = serve(&bus, &state);
        let app = connect(&bus);

        // The overlay: saved where the shell says.
        let taken = take_on(&app, &args(&[])).unwrap();
        assert_eq!(taken.path, Some(dir.join("Screenshot From now.png")));
        assert_eq!(taken.raw, None);

        // --raw: the PNG image comes back through the file passed.
        let taken = take_on(&app, &args(&["-m", "region", "-r"])).unwrap();
        assert_eq!(taken.raw.as_deref(), Some(PNG));
        assert_eq!(taken.path, None);

        // A cancelled pick.
        state.lock().unwrap().cancel = true;
        assert_eq!(
            take_on(&app, &args(&["-m", "window"])),
            Err(CaptureError::Cancelled)
        );

        let calls = std::mem::take(&mut state.lock().unwrap().calls);
        assert_eq!(calls.len(), 3);
        assert!(calls[1].contains(&"raw-fd".to_owned()), "{calls:?}");
        assert!(calls[1].contains(&"save=false".to_owned()), "{calls:?}");
        assert!(
            calls[2].contains(&"mode=\"window\"".to_owned()),
            "{calls:?}"
        );

        // The name is released after each capture.
        let dbus = zbus::blocking::fdo::DBusProxy::new(&app).unwrap();
        let name = zbus::names::BusName::try_from(CALLER_NAME).unwrap();
        assert!(!dbus.name_has_owner(name).unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn without_the_helix_shell() {
        let Some(bus) = private_bus() else { return };
        let app = connect(&bus);
        // No shell on the bus.
        assert_eq!(
            take_on(&app, &args(&[])),
            Err(CaptureError::Failed(NO_SHELL.into()))
        );
        // A shell without org.helixdesktop.Screenshot: a clear reason.
        let _old = serve_old(&bus);
        assert_eq!(
            take_on(&app, &args(&["-a"])),
            Err(CaptureError::Failed(OLD_SHELL.into()))
        );
        // Another tool owns the caller name.
        let other = connect(&bus);
        other.request_name(CALLER_NAME).unwrap();
        match take_on(&app, &args(&[])) {
            Err(CaptureError::Failed(reason)) => assert!(reason.contains("Another"), "{reason}"),
            r => panic!("{r:?}"),
        }
    }

    #[test]
    fn png_signature() {
        assert!(is_png(PNG));
        assert!(!is_png(b"GIF89a"));
        assert!(!is_png(b""));
    }
}
