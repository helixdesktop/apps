# Screenshot

Screenshots the way [Hyprshot](https://github.com/Gustash/Hyprshot)
takes them (helixdesktop/apps#217): press a key or run a command, pick a
region, a window or a screen with the mouse, and the image is saved,
copied and announced. It replaces the classic GNOME Screenshot app
(`gnome-screenshot`), whose command-line options still work.

- **App ID**: `org.helixdesktop.Screenshot`
- **Binary**: `helix-screenshot`
- **Crate**: `apps/screenshot`

## Purpose
Wayland does not let ordinary clients read the screen, so every capture
is made by the desktop shell. The shell does all of it: freezing the
screen, the picker, the capture overlay, saving, the clipboard and the
notification (helixdesktop/desktop#313). This program asks for a
screenshot with the options it was given, waits for it, and then writes
the image to standard output (`--raw`) or runs a command with the file.
It has no window of its own except its preferences.

## Contracts used
- D-Bus `org.helixdesktop.Screenshot` (bus `org.gnome.Shell`, object
  `/org/gnome/Shell/Screenshot`), Helix-private: `Capture(a{sv}) → a{sv}`
  (`helixdesktop/spec/contracts/dbus/org.helixdesktop.Screenshot.md`).
- D-Bus well-known name `org.gnome.Screenshot` on the session bus, owned
  while a capture runs: the shell only answers callers that own it.
- GSettings `org.helixdesktop.shell` `screenshot-edit-command` (the
  preferences; `contracts/gsettings/org.helixdesktop.shell.md`), when
  the installed shell schema has it.
- XDG user directories (`XDG_PICTURES_DIR`, through the shell),
  `XDG_RUNTIME_DIR`.

## Non-goals
- File formats other than PNG (the shell always writes PNG).
- Taking screenshots without a shell that implements
  `org.helixdesktop.Screenshot` (GNOME Shell, older Helix, other
  compositors): the app says so and exits (below).
- Drawing on screenshots: the annotator is helixdesktop/apps#218.
- The `org.gnome.gnome-screenshot` GSettings schema (not installed on
  GNOME 51 systems).

---

## Behaviour (derived spec)

### Starting it
- **From the app grid, or with no options** (`-i` too): the shell's
  capture overlay opens over the frozen screen, with its toolbar (Region,
  Window, Screen; Show Pointer; a timer menu of 3, 5 and 10 seconds;
  Capture; Close), fully usable with the keyboard
  (`contracts/dbus/org.gnome.Shell.Screenshot.md`, "Capture overlay").
  The old options and preview window are gone; the notification's
  buttons replace the preview.
- **With a mode** (`--mode`, `-a`, `-w`): that capture at once, with no
  toolbar.
- **`--preferences`** (also the launcher's *Preferences* action): the
  preferences window.

### Command line
`helix-screenshot [OPTION…] [-- COMMAND [ARG…]]`

| Option | Meaning |
|---|---|
| `-m MODE`, `--mode MODE`, `--mode=MODE` | `region` (drag out a rectangle, taken when the drag ends), `window` (click a window, highlighted under the pointer), `output` (click a screen, highlighted under the pointer); `active` makes `window` or `output` take the focused window or the screen under the pointer without picking (`-m window -m active`, as Hyprshot) |
| `--active` | the same as `--mode active` |
| `-z`, `--freeze` | pick over the frozen screen (the default) |
| `--no-freeze` | pick over the live screen; the capture is taken when the pick ends (e.g. to take a playing video afterwards) |
| `-d N`, `--delay N`, `--delay=N` | count down N seconds first (0–99; a small countdown that is never in the image); picking starts, and the screen freezes, when it ends |
| `-p`, `--include-pointer` | draw the pointer into the image |
| `-b`, `--include-border` / `-B`, `--remove-border` | the active window with or without the title bar Helix draws for X11 windows (default: with) |
| `-o DIR`, `--output-folder DIR` | save in DIR (relative to the working directory), named `Screenshot From YYYY-MM-DD HH-MM-SS.png`; default: the `Screenshots` folder of the pictures directory |
| `-f NAME`, `--filename NAME`, `--file NAME` | save as NAME, in DIR with `-o`, else relative to the working directory (as gnome-screenshot did); an existing file is replaced |
| `--clipboard-only`, `-c`, `--clipboard` | copy only, save no file |
| `-r`, `--raw` | write the PNG image to standard output only (not saved, copied or announced) |
| `-s`, `--silent` | no notification |
| `-t MS`, `--notif-timeout MS` | the notification's time on screen in milliseconds (0: until dismissed) |
| `-- COMMAND [ARG…]` | after saving, run COMMAND with its arguments and the file's path, and wait for it |
| `-w`, `--window` | gnome-screenshot's: the focused window (`--mode window --active`) |
| `-a`, `--area` | gnome-screenshot's: `--mode region` |
| `-i`, `--interactive` | the capture overlay |
| `--preferences` | the preferences window |
| `-h`, `--help` / `--version` | usage / version |

- Short options can be grouped and take values attached or apart
  (`-ac`, `-d5`, `-mregion`, `-pfout.png`). The last mode given wins.
- **gnome-screenshot's default.** With none of `--mode`, `-a`, `-w` and
  `-i`, any of `-c`, `-f`, `-d`, `-p`, `-b` or `-B` takes every screen at
  once (no picking), as `gnome-screenshot` did, so existing shortcuts
  and scripts keep working; `-i` with them opens the overlay with those
  choices (the timer set to the delay).
- **Always saved and copied.** Every screenshot is saved and put on the
  clipboard (`image/png`); there is no setting for it. `--clipboard-only`
  and `--raw` are for scripts.
- Errors: an unknown option, a bad value, `--active` without `window` or
  `output`, `--clipboard-only` or `--raw` with `-- COMMAND`, or `--`
  without a command print the usage to standard error and exit with
  status 2.

### What happens
1. The program opens its own session-bus connection, claims
   `org.gnome.Screenshot` (never queued: "Another screenshot is already
   being taken." when another tool holds it) and calls `Capture` with:
   `mode` (`overlay`, `screen`, `region`, `window`, `output`), `active`,
   `freeze`, `pointer`, `frame`, `delay`; `save` (false with
   `--clipboard-only` or `--raw`), `path` (absolute, from `-o`/`-f`)
   with `overwrite` (true with `-f`); `copy` (false with `--raw`),
   `notify` (false with `--silent` or `--raw`), `notify-timeout`; and
   with `--raw` `raw-fd`, an unnamed file in `XDG_RUNTIME_DIR` the shell
   writes the image into. The name is released afterwards.
2. The shell picks, freezes, captures, saves, copies and announces.
3. `--raw`: the image (checked to be a PNG) goes to standard output.
   `-- COMMAND`: COMMAND runs with the saved file's path as its last
   argument; its failure is the program's.
- Exit status: 0 done; 1 cancelled (Escape, right click, Close; nothing
  is printed) or failed; 2 a usage error.

### Errors
The reason goes to standard error. When standard error is not a
terminal (started from the app grid or a shortcut) a dialog "Could Not
Take Screenshot" also shows it. Reasons:
- no session bus;
- no shell: "The desktop shell does not offer screenshots. Screenshot
  needs the Helix desktop.";
- a shell without `org.helixdesktop.Screenshot`: "The desktop shell does
  not offer Helix screenshots (org.helixdesktop.Screenshot). Screenshot
  needs a newer Helix desktop.";
- access denied by the shell (its message is shown);
- the shell's failure (locked session, no focused window, a file that
  could not be written: its message);
- with `--raw`, an image that is not a PNG, or standard output that
  cannot be written; with `-- COMMAND`, a command that cannot be started
  or fails.

### The notification (the shell's)
"Screenshot captured", with the image as icon and a preview; clicking it
opens the image; buttons **Show in Files**, **Copy**, **Delete** (to the
trash) and, when an editor is set (below), **Edit with APP**. An
**Annotate** button for helixdesktop/apps#218 stays hidden until the
annotator exists.

### Preferences
- One `AdwApplicationWindow` ("Screenshot Preferences", default
  520×360) with a header bar and one group, **Editing**: "Screenshots are
  saved and copied at once. The notification that says so can open them
  in this app."
  - **Edit With** (`AdwComboRow`): *None*, the installed apps that open
    PNG images (by name, sorted, this app left out), *Custom Command*.
    Choosing *None* or an app stores it at once: an empty string, or the
    app's command line (`gimp-2.10 %U`).
  - **Command** (`AdwEntryRow`, shown for *Custom Command*), stored when
    applied (its apply button or Enter). Its tooltip: "%f is replaced by
    the screenshot’s file; without it, the file is added at the end".
- The window opens on what is stored: *None* for an empty value, the app
  whose command line it is, else *Custom Command* with the command.
- When the installed `org.helixdesktop.shell` lacks the key (an older
  shell, or none), the rows are insensitive and the group says "The
  desktop shell does not offer this setting. It needs a newer Helix
  desktop."
- `Ctrl+W` closes the window, `Ctrl+Q` quits.

### Process model
- `NON_UNIQUE`: every invocation is its own process; a capture never
  starts GTK (only the error dialog and the preferences do). The shell
  owns the clipboard's image (through the compositor), so the program
  exits as soon as the capture is done.

### Shortcuts (the shell's)
Print opens the overlay, Shift+Print takes every screen, Alt+Print the
focused window (GNOME's keys, GNOME's meanings); Helix adds Ctrl+Print
(click a screen) and Ctrl+Alt+Print (click a window)
(`contracts/gsettings/shell-keys.md`). For other bindings, a custom
shortcut can run `helix-screenshot --mode …`.

## Decisions
- Capture through the shell's Helix-private interface rather than the
  Screenshot portal (which asks for permission and has no picker of its
  own) or `org.gnome.Shell.Screenshot` (no freeze, no modes, no
  overlay).
- Always save and copy (Hyprshot's default); no setting.
- No options window: the shell's overlay is the one UI, reachable from
  the app grid, for touch and for screen readers.
- Freeze on by default; `--no-freeze` to pick over live content.
- A delay counts down before the freeze, so hover states and menus
  opened meanwhile are in the image.
- Editing in an external app ("Edit with"); the built-in annotator is
  helixdesktop/apps#218.
