//! The annotator's keys and its Keyboard Shortcuts window (Ctrl+?).

use helix_app_common::i18n::n_;
use helix_app_common::shortcuts::{
    Group,
    Item::{Keys, Pointer},
    GENERAL,
};

/// Accelerators registered on the application.
pub const ACCELS: &[(&str, &[&str])] = &[
    ("win.undo", &["<Control>z"]),
    ("win.redo", &["<Control><Shift>z", "<Control>y"]),
    ("win.save", &["<Control>s"]),
    ("win.save-as", &["<Control><Shift>s"]),
    ("win.copy", &["<Control>c"]),
    (
        "win.zoom-in",
        &["<Control>plus", "<Control>equal", "<Control>KP_Add"],
    ),
    ("win.zoom-out", &["<Control>minus", "<Control>KP_Subtract"]),
    ("win.zoom-fit", &["<Control>0"]),
];

pub const GROUPS: &[Group] = &[
    (
        n_("Tools"),
        &[
            Keys(n_("Select"), "s"),
            Keys(n_("Pen"), "p"),
            Keys(n_("Highlighter"), "h"),
            Keys(n_("Line"), "l"),
            Keys(n_("Arrow"), "a"),
            Keys(n_("Rectangle"), "r"),
            Keys(n_("Ellipse"), "e"),
            Keys(n_("Text"), "t"),
            Keys(n_("Numbered Marker"), "n"),
            Keys(n_("Blur"), "b"),
            Keys(n_("Pixelate"), "x"),
            Keys(n_("Crop"), "c"),
            Keys(n_("Fill Shapes"), "f"),
        ],
    ),
    (
        n_("Marks"),
        &[
            Keys(n_("Undo"), "<Control>z"),
            Keys(n_("Redo"), "<Control><Shift>z <Control>y"),
            Keys(n_("Select the Next or Previous Mark"), "Tab <Shift>Tab"),
            Keys(n_("Move the Selected Mark"), "Left Right Up Down"),
            Keys(
                n_("Move the Selected Mark Further"),
                "<Shift>Left <Shift>Right <Shift>Up <Shift>Down",
            ),
            Keys(n_("Delete the Selected Mark"), "Delete"),
            Keys(n_("Edit the Selected Text"), "Return"),
            Keys(n_("Finish the Mark, Deselect or Close"), "Escape"),
        ],
    ),
    (
        n_("Image"),
        &[
            Keys(n_("Save"), "<Control>s"),
            Keys(n_("Save As"), "<Control><Shift>s"),
            Keys(n_("Copy"), "<Control>c"),
            Keys(
                n_("Zoom In"),
                "<Control>plus <Control>equal <Control>KP_Add",
            ),
            Keys(n_("Zoom Out"), "<Control>minus <Control>KP_Subtract"),
            Keys(n_("Best Fit"), "<Control>0"),
            Pointer(n_("Zoom"), n_("Ctrl+scroll or pinch"), "zoom-in-symbolic"),
            Pointer(
                n_("Move Around a Zoomed Image"),
                n_("Scroll or drag with the middle button"),
                "input-mouse-symbolic",
            ),
        ],
    ),
    GENERAL,
];

#[cfg(test)]
mod tests {
    #[test]
    fn every_accelerator_is_listed() {
        helix_app_common::shortcuts::assert_all_listed(super::GROUPS, super::ACCELS);
    }
}
