//! Saving over the opened file: its original is kept beside it as
//! `NAME (original).png` until the annotator closes, then removed unless
//! the user keeps originals.

use std::path::{Path, PathBuf};

use super::render::write_atomically;

/// The original's file name for `path`, one that does not exist yet:
/// `NAME (original).png`, else `NAME (original 2).png` and so on.
pub fn original_path(path: &Path) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new(""));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "png".into());
    for n in 1.. {
        let name = if n == 1 {
            format!("{stem} (original).{ext}")
        } else {
            format!("{stem} (original {n}).{ext}")
        };
        let candidate = dir.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

/// The originals this annotator kept.
#[derive(Debug, Default)]
pub struct Originals {
    /// (the file saved over, its original)
    kept: Vec<(PathBuf, PathBuf)>,
}

impl Originals {
    /// Writes `png` over `path`, first copying the file there (the first
    /// time only) to its original's name.
    pub fn save_over(&mut self, path: &Path, png: &[u8]) -> std::io::Result<()> {
        if path.exists() && !self.kept.iter().any(|(p, _)| p == path) {
            let original = original_path(path);
            std::fs::copy(path, &original)?;
            self.kept.push((path.to_owned(), original));
        }
        write_atomically(path, png)
    }

    /// Where `path`'s original is, if it was saved over.
    pub fn original_of(&self, path: &Path) -> Option<&Path> {
        self.kept
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, o)| o.as_path())
    }

    /// The annotator is closing: the originals go unless `keep`.
    pub fn finish(&mut self, keep: bool) {
        for (_, original) in self.kept.drain(..) {
            if !keep {
                if let Err(e) = std::fs::remove_file(&original) {
                    eprintln!(
                        "helix-screenshot: cannot remove {}: {e}",
                        original.display()
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_until_finished() {
        let dir =
            std::env::temp_dir().join(format!("helix-annotate-originals-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Screenshot From now.png");
        std::fs::write(&path, b"first").unwrap();
        // Something already has the plain name.
        std::fs::write(dir.join("Screenshot From now (original).png"), b"other").unwrap();

        let mut originals = Originals::default();
        originals.save_over(&path, b"second").unwrap();
        originals.save_over(&path, b"third").unwrap();
        let original = dir.join("Screenshot From now (original 2).png");
        assert_eq!(originals.original_of(&path), Some(original.as_path()));
        assert_eq!(std::fs::read(&path).unwrap(), b"third");
        assert_eq!(
            std::fs::read(&original).unwrap(),
            b"first",
            "the first version, kept once"
        );
        originals.finish(false);
        assert!(!original.exists());
        assert_eq!(
            std::fs::read(dir.join("Screenshot From now (original).png")).unwrap(),
            b"other"
        );

        // Kept when asked.
        let mut originals = Originals::default();
        originals.save_over(&path, b"fourth").unwrap();
        originals.finish(true);
        assert_eq!(std::fs::read(&original).unwrap(), b"third");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
