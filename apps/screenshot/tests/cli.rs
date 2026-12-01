//! `helix-screenshot` itself against a fake shell on a private bus (never
//! the session bus): `--raw` writes a valid PNG image to standard output,
//! `-- COMMAND` runs with the saved file, a cancelled pick exits 1 quietly,
//! a shell without `org.helixdesktop.Screenshot` is reported, and a bad
//! option prints the usage with status 2.

use std::collections::HashMap;
use std::io::Write;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use helix_app_common::test_bus::TestBus;
use zbus::zvariant::{OwnedValue, Value};

const BIN: &str = env!("CARGO_BIN_EXE_helix-screenshot");

/// A 2×1 PNG image (red, blue).
fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[255, 0, 0, 255, 0, 0, 255, 255])
            .unwrap();
    }
    bytes
}

#[derive(Default)]
struct State {
    /// The `mode` of each call.
    modes: Vec<String>,
    cancel: bool,
    dir: PathBuf,
}

struct Shell(Arc<Mutex<State>>);

#[zbus::interface(name = "org.helixdesktop.Screenshot")]
impl Shell {
    async fn capture(
        &self,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<HashMap<String, OwnedValue>> {
        let mut st = self.0.lock().unwrap();
        let mode: String = options
            .get("mode")
            .and_then(|v| <&str>::try_from(v).ok())
            .unwrap_or("")
            .to_owned();
        st.modes.push(mode);
        if st.cancel {
            return Err(zbus::fdo::Error::Failed("Operation was cancelled".into()));
        }
        if let Some(Value::Fd(fd)) = options.get("raw-fd").map(|v| &**v) {
            let owned = fd.as_fd().try_clone_to_owned().unwrap();
            std::fs::File::from(owned).write_all(&png()).unwrap();
        }
        let mut out = HashMap::new();
        if options
            .get("save")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(true)
        {
            let path = st.dir.join("Screenshot From now.png");
            std::fs::write(&path, png()).unwrap();
            out.insert(
                "path".to_owned(),
                OwnedValue::try_from(Value::from(path.to_string_lossy().into_owned())).unwrap(),
            );
        }
        Ok(out)
    }
}

fn run(bus: &TestBus, args: &[&str]) -> Output {
    let runtime = std::env::temp_dir().join(format!("helix-screenshot-cli-{}", std::process::id()));
    std::fs::create_dir_all(&runtime).unwrap();
    Command::new(BIN)
        .args(args)
        .env("DBUS_SESSION_BUS_ADDRESS", bus.address())
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("LANG", "C.UTF-8")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("run helix-screenshot")
}

#[test]
fn the_command_line() {
    let Some(bus) = TestBus::start() else { return };
    let dir = std::env::temp_dir().join(format!("helix-screenshot-cli-out-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // Without a shell: a clear reason, status 1.
    let out = run(&bus, &["-m", "region"]);
    assert_eq!(out.status.code(), Some(1));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("does not offer screenshots"), "{said}");

    let state = Arc::new(Mutex::new(State {
        dir: dir.clone(),
        ..State::default()
    }));
    let _shell = zbus::blocking::connection::Builder::address(bus.address())
        .unwrap()
        .name("org.gnome.Shell")
        .unwrap()
        .serve_at("/org/gnome/Shell/Screenshot", Shell(state.clone()))
        .unwrap()
        .build()
        .unwrap();

    // --raw: a PNG image on standard output, and nothing else.
    let out = run(&bus, &["--mode", "output", "--active", "--raw"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let decoder = png::Decoder::new(std::io::Cursor::new(&out.stdout));
    let reader = decoder.read_info().expect("a PNG image on stdout");
    assert_eq!((reader.info().width, reader.info().height), (2, 1));
    assert_eq!(out.stdout, png());

    // -- COMMAND: run with the saved file.
    let marker = dir.join("ran");
    let script = format!("echo \"$1\" > '{}'", marker.display());
    let out = run(&bus, &["-m", "window", "--", "sh", "-c", &script, "sh"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ran = std::fs::read_to_string(&marker).unwrap();
    assert_eq!(
        ran.trim(),
        dir.join("Screenshot From now.png").to_string_lossy()
    );

    // Cancelled: status 1, nothing said.
    state.lock().unwrap().cancel = true;
    let out = run(&bus, &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.is_empty() && out.stdout.is_empty());
    assert_eq!(state.lock().unwrap().modes, ["output", "window", "overlay"]);

    // A bad option: the usage, status 2.
    let out = run(&bus, &["--bogus"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Usage: helix-screenshot"));
    std::fs::remove_dir_all(&dir).ok();
}
