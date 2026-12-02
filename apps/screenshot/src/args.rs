//! Command-line parsing: Hyprshot's options, with `gnome-screenshot`'s as
//! aliases (helixdesktop/apps#217).

use std::path::PathBuf;

use helix_app_common::i18n::tr;
use helix_app_common::trf;

pub const MAX_DELAY: u32 = 99;

pub const USAGE: &str = "\
Usage: helix-screenshot [OPTION…] [-- COMMAND [ARG…]]

Take a screenshot: pick a region, a window or a screen with the mouse
(over the frozen screen), then it is saved, copied and announced.
Without a mode the capture overlay opens.

  -m, --mode=MODE         region, window or output (a screen); active
                          with window or output takes the focused window
                          or the screen under the pointer without picking
      --active            The same as --mode=active
  -z, --freeze            Pick over the frozen screen (the default)
      --no-freeze         Pick over the live screen
  -d, --delay=SECONDS     Count down first (0-99)
  -p, --include-pointer   Include the pointer
  -b, --include-border    Include the window frame (default)
  -B, --remove-border     Leave out the window frame
  -o, --output-folder=DIR Save in DIR (default: Pictures/Screenshots)
  -f, --filename=NAME     Save as NAME (in DIR with -o; otherwise relative
                          to the working directory), replacing it
      --clipboard-only    Copy it, save no file
  -r, --raw               Write the PNG image to standard output only
  -s, --silent            No notification
  -t, --notif-timeout=MS  How long the notification shows (milliseconds)
  -- COMMAND [ARG…]       Run COMMAND with the saved file afterwards

gnome-screenshot's options also work:

  -w, --window            The focused window (--mode=window --active)
  -a, --area              A region (--mode=region)
  -c, --clipboard         The same as --clipboard-only
  -f, --file=PATH         The same as --filename
  -i, --interactive       The capture overlay

  Given alone, -c, -f, -d, -p, -b or -B take every screen at once, as
  gnome-screenshot did.

      --annotate [FILE]   Draw on FILE (a PNG image), or on one chosen
      --preferences       Choose the app that edits screenshots
  -h, --help              Show this help
      --version           Show the version";

/// What to capture (Hyprshot's modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The capture overlay, with its toolbar.
    Overlay,
    /// Every screen at once, no picking.
    Screen,
    Region,
    Window,
    Output,
}

impl Mode {
    /// The shell's name for it (`org.helixdesktop.Screenshot` `mode`).
    pub fn dbus_name(self) -> &'static str {
        match self {
            Mode::Overlay => "overlay",
            Mode::Screen => "screen",
            Mode::Region => "region",
            Mode::Window => "window",
            Mode::Output => "output",
        }
    }
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub mode: Mode,
    pub active: bool,
    pub freeze: bool,
    pub pointer: bool,
    pub frame: bool,
    pub delay: u32,
    pub output_dir: Option<PathBuf>,
    pub file_name: Option<PathBuf>,
    pub clipboard_only: bool,
    pub raw: bool,
    pub silent: bool,
    pub notif_timeout: Option<i32>,
    /// Run with the saved file afterwards (after `--`).
    pub command: Vec<String>,
}

impl Default for Args {
    fn default() -> Self {
        Args {
            mode: Mode::Overlay,
            active: false,
            freeze: true,
            pointer: false,
            frame: true,
            delay: 0,
            output_dir: None,
            file_name: None,
            clipboard_only: false,
            raw: false,
            silent: false,
            notif_timeout: None,
            command: Vec::new(),
        }
    }
}

impl Args {
    /// The file to save into (absolute), or `None` for the shell's
    /// default (`Screenshots` in the pictures folder). `cwd` is the
    /// working directory.
    pub fn save_path(&self, cwd: &std::path::Path) -> Option<PathBuf> {
        let base = self.output_dir.as_ref().map(|d| cwd.join(d));
        match (&self.file_name, base) {
            (Some(name), Some(dir)) => Some(dir.join(name)),
            (Some(name), None) => Some(cwd.join(name)),
            // A folder alone: a timestamped name in it.
            (None, Some(dir)) => Some(dir.join(default_name())),
            (None, None) => None,
        }
    }
}

/// `Screenshot From YYYY-MM-DD HH-MM-SS.png` (local time), as the shell
/// names them.
pub fn default_name() -> String {
    let stamp = gtk::glib::DateTime::now_local()
        .and_then(|now| now.format("%Y-%m-%d %H-%M-%S"))
        .map(|s| s.to_string())
        .unwrap_or_else(|_| "unknown time".into());
    // Translators: a screenshot's file name; {stamp} is its date and time.
    trf!("Screenshot From {stamp}.png", stamp = stamp)
}

/// What the program should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Run(Args),
    /// `--annotate [FILE]`: the annotator, on FILE or a file chosen.
    Annotate(Option<PathBuf>),
    Preferences,
    Help,
    Version,
}

fn parse_delay(value: &str) -> Result<u32, String> {
    match value.trim().parse::<u32>() {
        Ok(d) if d <= MAX_DELAY => Ok(d),
        _ => Err(trf!(
            "invalid delay “{value}”: expected a number of seconds from 0 to {MAX_DELAY}",
            value = value,
            MAX_DELAY = MAX_DELAY
        )),
    }
}

fn parse_timeout(value: &str) -> Result<i32, String> {
    value
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|t| *t >= 0)
        .ok_or_else(|| {
            trf!(
                "invalid notification timeout “{value}”: expected milliseconds",
                value = value
            )
        })
}

/// What was asked for, before the defaults are settled.
#[derive(Default)]
struct Seen {
    mode: Option<Mode>,
    active: bool,
    interactive: bool,
    /// A gnome-screenshot option that took the whole screen by default.
    gnome: bool,
    preferences: bool,
}

fn set_mode(seen: &mut Seen, value: &str) -> Result<(), String> {
    match value {
        "active" => seen.active = true,
        "region" | "area" => seen.mode = Some(Mode::Region),
        "window" => seen.mode = Some(Mode::Window),
        "output" | "screen" | "monitor" => seen.mode = Some(Mode::Output),
        other => {
            return Err(trf!(
                "unknown mode “{mode}”: expected region, window, output or active",
                mode = other
            ))
        }
    }
    Ok(())
}

/// Parses the arguments after the program name.
pub fn parse<I, S>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut out = Args::default();
    let mut seen = Seen::default();
    let mut iter = args.into_iter().map(Into::into).peekable();
    // `--annotate [FILE]` (or `--annotate=FILE`) stands alone.
    if let Some(first) = iter.peek() {
        if first == "--annotate" || first.starts_with("--annotate=") {
            let first = iter.next().unwrap_or_default();
            let mut file = first.strip_prefix("--annotate=").map(PathBuf::from);
            for arg in iter {
                if file.is_some() {
                    return Err(trf!("unexpected argument “{arg}”", arg = arg));
                }
                file = Some(PathBuf::from(arg));
            }
            return Ok(Command::Annotate(
                file.filter(|f| !f.as_os_str().is_empty()),
            ));
        }
    }
    while let Some(arg) = iter.next() {
        if arg == "--" {
            out.command = iter.by_ref().collect();
            if out.command.is_empty() {
                return Err(tr("-- needs a command after it").into());
            }
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            return Err(trf!("unexpected argument “{arg}”", arg = arg));
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            let mut value = |what: &str| -> Result<String, String> {
                inline
                    .clone()
                    .or_else(|| iter.next())
                    .ok_or_else(|| trf!("option --{what} needs a value", what = what))
            };
            let takes_value = matches!(
                name,
                "mode" | "delay" | "file" | "filename" | "output-folder" | "notif-timeout"
            );
            if inline.is_some() && !takes_value {
                return Err(trf!("option --{name} takes no value", name = name));
            }
            match name {
                "mode" => set_mode(&mut seen, &value("mode")?)?,
                "active" => seen.active = true,
                "freeze" => out.freeze = true,
                "no-freeze" => out.freeze = false,
                "delay" => {
                    out.delay = parse_delay(&value("delay")?)?;
                    seen.gnome = true;
                }
                "include-pointer" => {
                    out.pointer = true;
                    seen.gnome = true;
                }
                "include-border" => {
                    out.frame = true;
                    seen.gnome = true;
                }
                "remove-border" => {
                    out.frame = false;
                    seen.gnome = true;
                }
                "output-folder" => out.output_dir = Some(PathBuf::from(value("output-folder")?)),
                "filename" | "file" => {
                    out.file_name = Some(PathBuf::from(value(name)?));
                    seen.gnome = true;
                }
                "clipboard-only" | "clipboard" => {
                    out.clipboard_only = true;
                    seen.gnome = true;
                }
                "raw" => out.raw = true,
                "silent" => out.silent = true,
                "notif-timeout" => {
                    out.notif_timeout = Some(parse_timeout(&value("notif-timeout")?)?)
                }
                "window" => {
                    seen.mode = Some(Mode::Window);
                    seen.active = true;
                }
                "area" => seen.mode = Some(Mode::Region),
                "interactive" => seen.interactive = true,
                "preferences" => seen.preferences = true,
                "help" => return Ok(Command::Help),
                "version" => return Ok(Command::Version),
                _ => return Err(trf!("unknown option --{name}", name = name)),
            }
            continue;
        }
        // A group of short options: `-ac`, `-d5`, `-d 5`, `-fpath`.
        let shorts: Vec<char> = arg[1..].chars().collect();
        let mut i = 0;
        while i < shorts.len() {
            let c = shorts[i];
            i += 1;
            match c {
                'w' => {
                    seen.mode = Some(Mode::Window);
                    seen.active = true;
                }
                'a' => seen.mode = Some(Mode::Region),
                'p' => {
                    out.pointer = true;
                    seen.gnome = true;
                }
                'b' => {
                    out.frame = true;
                    seen.gnome = true;
                }
                'B' => {
                    out.frame = false;
                    seen.gnome = true;
                }
                'c' => {
                    out.clipboard_only = true;
                    seen.gnome = true;
                }
                'i' => seen.interactive = true,
                'z' => out.freeze = true,
                'r' => out.raw = true,
                's' => out.silent = true,
                'h' => return Ok(Command::Help),
                'd' | 'f' | 'm' | 'o' | 't' => {
                    let rest: String = shorts[i..].iter().collect();
                    i = shorts.len();
                    let v = if rest.is_empty() {
                        iter.next()
                            .ok_or_else(|| trf!("option -{c} needs a value", c = c))?
                    } else {
                        rest
                    };
                    match c {
                        'd' => {
                            out.delay = parse_delay(&v)?;
                            seen.gnome = true;
                        }
                        'f' => {
                            out.file_name = Some(PathBuf::from(v));
                            seen.gnome = true;
                        }
                        'm' => set_mode(&mut seen, &v)?,
                        'o' => out.output_dir = Some(PathBuf::from(v)),
                        _ => out.notif_timeout = Some(parse_timeout(&v)?),
                    }
                }
                _ => return Err(trf!("unknown option -{c}", c = c)),
            }
        }
    }
    if out
        .file_name
        .as_ref()
        .is_some_and(|f| f.as_os_str().is_empty())
    {
        return Err(tr("option --filename needs a file name").into());
    }
    if out
        .output_dir
        .as_ref()
        .is_some_and(|f| f.as_os_str().is_empty())
    {
        return Err(tr("option --output-folder needs a folder").into());
    }
    if seen.preferences {
        return Ok(Command::Preferences);
    }
    out.mode = match (seen.mode, seen.interactive, seen.gnome) {
        (Some(mode), _, _) => mode,
        (None, true, _) => Mode::Overlay,
        // gnome-screenshot's default: the whole screen.
        (None, false, true) if !seen.active => Mode::Screen,
        (None, _, _) => Mode::Overlay,
    };
    out.active = seen.active;
    if out.active && !matches!(out.mode, Mode::Window | Mode::Output) {
        return Err(tr("active needs --mode=window or --mode=output").into());
    }
    if out.clipboard_only && !out.command.is_empty() {
        return Err(tr("-- COMMAND needs a saved file, not --clipboard-only").into());
    }
    if out.raw && !out.command.is_empty() {
        return Err(tr("-- COMMAND needs a saved file, not --raw").into());
    }
    Ok(Command::Run(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn run(args: &[&str]) -> Args {
        match parse(args.iter().copied()) {
            Ok(Command::Run(a)) => a,
            other => panic!("{args:?} gave {other:?}"),
        }
    }

    #[test]
    fn annotate() {
        let parse = |a: &[&str]| parse(a.iter().copied());
        assert_eq!(
            parse(&["--annotate", "/tmp/a b.png"]),
            Ok(Command::Annotate(Some("/tmp/a b.png".into())))
        );
        assert_eq!(
            parse(&["--annotate=shot.png"]),
            Ok(Command::Annotate(Some("shot.png".into())))
        );
        assert_eq!(parse(&["--annotate"]), Ok(Command::Annotate(None)));
        assert!(parse(&["--annotate", "a.png", "b.png"]).is_err());
        assert!(parse(&["-m", "region", "--annotate"]).is_err());
    }

    #[test]
    fn no_arguments_open_the_overlay() {
        let a = run(&[]);
        assert_eq!(a, Args::default());
        assert_eq!(a.mode, Mode::Overlay);
        assert!(a.freeze && a.frame && !a.active && !a.raw && !a.clipboard_only && !a.silent);
        assert_eq!(run(&["-i"]).mode, Mode::Overlay);
        assert_eq!(run(&["--interactive", "-d", "5"]).delay, 5);
        assert_eq!(run(&["-i", "-c"]).mode, Mode::Overlay);
    }

    #[test]
    fn hyprshot_options() {
        let a = run(&[
            "-m",
            "window",
            "-m",
            "active",
            "--no-freeze",
            "-s",
            "-t",
            "3000",
            "-o",
            "/tmp/shots",
            "-f",
            "x.png",
        ]);
        assert_eq!(a.mode, Mode::Window);
        assert!(a.active && !a.freeze && a.silent);
        assert_eq!(a.notif_timeout, Some(3000));
        assert_eq!(a.output_dir, Some(PathBuf::from("/tmp/shots")));
        assert_eq!(a.file_name, Some(PathBuf::from("x.png")));
        assert_eq!(
            a.save_path(Path::new("/home/u")),
            Some(PathBuf::from("/tmp/shots/x.png"))
        );

        let a = run(&["--mode=output", "--active", "--freeze", "--clipboard-only"]);
        assert_eq!(
            (a.mode, a.active, a.freeze, a.clipboard_only),
            (Mode::Output, true, true, true)
        );
        assert_eq!(run(&["--mode", "region"]).mode, Mode::Region);
        assert_eq!(run(&["-mregion", "-z"]).mode, Mode::Region);
        assert!(run(&["-m", "output", "-r"]).raw);
        assert_eq!(run(&["--notif-timeout=0"]).notif_timeout, Some(0));
        assert_eq!(run(&["-m", "region", "--delay=3"]).delay, 3);
        // A folder alone: a timestamped name in it; relative to the
        // working directory.
        let a = run(&["-m", "region", "-o", "shots"]);
        let path = a.save_path(Path::new("/home/u")).unwrap();
        assert!(
            path.to_string_lossy()
                .starts_with("/home/u/shots/Screenshot From "),
            "{}",
            path.display()
        );
        assert_eq!(run(&["-m", "region"]).save_path(Path::new("/home/u")), None);
    }

    #[test]
    fn a_command_after_dashes() {
        let a = run(&["-m", "region", "--", "gimp", "--new-instance"]);
        assert_eq!(a.command, ["gimp", "--new-instance"]);
        let a = run(&["--", "satty", "-m"]);
        assert_eq!(a.mode, Mode::Overlay, "options after -- are the command's");
        assert_eq!(a.command, ["satty", "-m"]);
    }

    #[test]
    fn gnome_screenshot_aliases() {
        let a = run(&["-w"]);
        assert_eq!((a.mode, a.active), (Mode::Window, true));
        let a = run(&["--window", "--remove-border", "-p"]);
        assert_eq!(
            (a.mode, a.active, a.frame, a.pointer),
            (Mode::Window, true, false, true)
        );
        assert_eq!(run(&["-a"]).mode, Mode::Region);
        assert_eq!(run(&["--area"]).mode, Mode::Region);
        // -c, -f, -d, -p alone: every screen, as gnome-screenshot did.
        let a = run(&["-c"]);
        assert_eq!((a.mode, a.clipboard_only), (Mode::Screen, true));
        assert_eq!(run(&["-d", "2"]).mode, Mode::Screen);
        assert_eq!(run(&["-p"]).mode, Mode::Screen);
        let a = run(&["--file", "/tmp/x.png"]);
        assert_eq!(a.mode, Mode::Screen);
        assert_eq!(
            a.save_path(Path::new("/w")),
            Some(PathBuf::from("/tmp/x.png"))
        );
        assert_eq!(
            run(&["-f", "shot.png"]).save_path(Path::new("/w")),
            Some(PathBuf::from("/w/shot.png")),
            "relative to the working directory"
        );
        // Grouped short options, values attached or apart.
        let a = run(&["-ac", "-d3"]);
        assert_eq!((a.mode, a.clipboard_only, a.delay), (Mode::Region, true, 3));
        let a = run(&["-pfout.png", "-wB"]);
        assert_eq!((a.mode, a.pointer, a.frame), (Mode::Window, true, false));
        assert_eq!(a.file_name, Some(PathBuf::from("out.png")));
        assert_eq!(run(&["--delay=12", "-a"]).delay, 12);
        // The last mode wins.
        assert_eq!(run(&["-a", "-m", "output"]).mode, Mode::Output);
    }

    #[test]
    fn help_version_and_preferences() {
        assert_eq!(parse(["-h"]), Ok(Command::Help));
        assert_eq!(parse(["--help"]), Ok(Command::Help));
        assert_eq!(parse(["-a", "--version"]), Ok(Command::Version));
        assert_eq!(parse(["--preferences"]), Ok(Command::Preferences));
    }

    #[test]
    fn errors() {
        for bad in [
            &["--delay"][..],
            &["-d"],
            &["-d", "100"],
            &["-d", "-1"],
            &["--delay=abc"],
            &["-x"],
            &["--bogus"],
            &["picture.png"],
            &["-f"],
            &["--file="],
            &["--area=1"],
            &["-m", "everything"],
            &["--active"],
            &["-m", "region", "--active"],
            &["-t", "soon"],
            &["-o", ""],
            &["--"],
            &["-c", "--", "gimp"],
            &["-r", "-m", "region", "--", "gimp"],
        ] {
            assert!(parse(bad.iter().copied()).is_err(), "{bad:?} should fail");
        }
        assert_eq!(run(&["-d", "99"]).delay, 99);
    }
}
