//! GitHub Flavored Markdown to the HTML of the preview page.
//!
//! [`render`] parses with comrak (a port of GitHub's cmark-gfm) and then
//! reduces the result to the tags and attributes GitHub allows, so raw
//! HTML in a document works as it does there but can't run or load
//! anything else. The page's content security policy ([`shell`]) is the
//! second fence: no scripts, no frames, and pictures from the web only
//! when asked for.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Scheme of the preview page and the pictures beside the document; its
/// paths are those of files.
pub const SCHEME: &str = "helix-markdown";

/// Put before every `id` from a document, as GitHub does.
const ID_PREFIX: &str = "user-content-";

const EXTENSIONS: &[&str] = &["md", "markdown", "mdown", "mkd", "mkdn", "mdwn", "markdn"];

/// Largest picture the preview loads.
const MAX_PICTURE: u64 = 64 << 20;

const CSS: &str = include_str!("markdown.css");

/// Whether a file called `name` is Markdown.
pub fn is_markdown_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty() && EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e))
    })
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rendered {
    /// Sanitized markup for the page's `<main>`.
    pub html: String,
    /// It shows pictures from the web.
    pub remote_pictures: bool,
}

fn options() -> comrak::Options<'static> {
    let mut o = comrak::Options::default();
    let e = &mut o.extension;
    e.strikethrough = true;
    e.table = true;
    e.autolink = true;
    e.tasklist = true;
    e.footnotes = true;
    e.alerts = true;
    e.shortcodes = true;
    e.header_id_prefix = Some(String::new());
    e.front_matter_delimiter = Some("---".into());
    o.render.gfm_quirks = true;
    o.render.tasklist_classes = true;
    // Lines of the source, to scroll the page with the editor.
    o.render.sourcepos = true;
    // Raw HTML: sanitized below.
    o.render.r#unsafe = true;
    o
}

fn is_remote(url: &str) -> bool {
    url.starts_with("//")
        || url
            .split_once(':')
            .is_some_and(|(s, _)| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https"))
}

/// Renders `text`. Slow for long documents: run it on a worker thread.
pub fn render(text: &str) -> Rendered {
    let raw = comrak::markdown_to_html(text, &options());
    let remote = Arc::new(AtomicBool::new(false));
    let seen = remote.clone();
    let mut b = ammonia::Builder::default();
    b.add_tags(["input", "picture", "source", "section"])
        .add_generic_attributes(["id", "data-sourcepos", "align", "dir"])
        .add_tag_attributes("img", ["width", "height"])
        .add_tag_attributes("source", ["media", "srcset", "type"])
        .add_tag_attributes("table", ["width"])
        .add_tag_attributes("details", ["open"])
        .add_tag_attributes("a", ["aria-label"])
        .add_tag_attributes("input", ["checked"])
        // Only ever a task's check box that can't be changed.
        .set_tag_attribute_value("input", "type", "checkbox")
        .set_tag_attribute_value("input", "disabled", "")
        .add_allowed_classes("a", ["anchor", "footnote-backref"])
        .add_allowed_classes("ul", ["contains-task-list"])
        .add_allowed_classes("ol", ["contains-task-list"])
        .add_allowed_classes("li", ["task-list-item"])
        .add_allowed_classes("sup", ["footnote-ref"])
        .add_allowed_classes("section", ["footnotes"])
        .add_allowed_classes("p", ["markdown-alert-title"])
        .add_allowed_classes(
            "div",
            [
                "markdown-alert",
                "markdown-alert-note",
                "markdown-alert-tip",
                "markdown-alert-important",
                "markdown-alert-warning",
                "markdown-alert-caution",
            ],
        )
        .id_prefix(Some(ID_PREFIX))
        .attribute_filter(move |element, attribute, value| {
            match (element, attribute) {
                ("img", "src") if is_remote(value) => {
                    seen.store(true, Ordering::Relaxed);
                    // The page's own scheme is not the web's.
                    if value.starts_with("//") {
                        return Some(format!("https:{value}").into());
                    }
                }
                ("source", "srcset") if value.contains("//") => {
                    seen.store(true, Ordering::Relaxed);
                }
                ("a", "href") => {
                    if let Some(id) = value.strip_prefix('#').filter(|i| !i.is_empty()) {
                        if !id.starts_with(ID_PREFIX) {
                            return Some(format!("#{ID_PREFIX}{id}").into());
                        }
                    } else if value.starts_with("//") {
                        return Some(format!("https:{value}").into());
                    }
                }
                _ => {}
            }
            Some(Cow::Borrowed(value))
        });
    let html = b.clean(&raw).to_string();
    Rendered {
        html,
        remote_pictures: remote.load(Ordering::Relaxed),
    }
}

/// The content security policy of the page.
pub fn csp(remote_pictures: bool) -> String {
    let web = if remote_pictures { " https: http:" } else { "" };
    format!(
        "default-src 'none'; img-src {SCHEME}:{web}; style-src 'unsafe-inline'; \
         form-action 'none'; base-uri 'none'"
    )
}

/// The whole page around `body` (from [`render`]).
pub fn shell(body: &str, remote_pictures: bool) -> String {
    format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"{}\">\
         <meta name=\"color-scheme\" content=\"light dark\">\
         <style>{CSS}</style></head><body><main dir=\"auto\">{body}</main></body></html>",
        csp(remote_pictures)
    )
}

/// Page background, as `markdown.css` has it: RGB, 0–1.
pub fn background(dark: bool, high_contrast: bool) -> [f32; 3] {
    match (dark, high_contrast) {
        (true, true) => [0.0; 3],
        (true, false) => [13.0 / 255.0, 17.0 / 255.0, 23.0 / 255.0],
        (false, _) => [1.0; 3],
    }
}

/// Style sheet selecting the palette of the app's style.
pub fn palette(dark: bool, high_contrast: bool) -> String {
    let scheme = if dark { "dark" } else { "light" };
    let mut css = format!("html:root {{ color-scheme: {scheme}; ");
    let vars: &[(&str, &str)] = match (dark, high_contrast) {
        (false, false) => &[
            ("bg", "#ffffff"),
            ("fg", "#1f2328"),
            ("muted", "#59636e"),
            ("link", "#0969da"),
            ("rule", "#d1d9e0"),
            ("subtle", "#f6f8fa"),
            ("code", "#818b981f"),
            ("note", "#0969da"),
            ("tip", "#1a7f37"),
            ("important", "#8250df"),
            ("warning", "#9a6700"),
            ("caution", "#cf222e"),
        ],
        (true, false) => &[
            ("bg", "#0d1117"),
            ("fg", "#f0f6fc"),
            ("muted", "#9198a1"),
            ("link", "#4493f8"),
            ("rule", "#3d444d"),
            ("subtle", "#151b23"),
            ("code", "#656c7633"),
            ("note", "#4493f8"),
            ("tip", "#3fb950"),
            ("important", "#ab7df8"),
            ("warning", "#d29922"),
            ("caution", "#f85149"),
        ],
        (false, true) => &[
            ("bg", "#ffffff"),
            ("fg", "#000000"),
            ("muted", "#000000"),
            ("link", "#023b95"),
            ("rule", "#000000"),
            ("subtle", "#ffffff"),
            ("code", "transparent"),
            ("note", "#023b95"),
            ("tip", "#024c1a"),
            ("important", "#512598"),
            ("warning", "#603700"),
            ("caution", "#86061d"),
        ],
        (true, true) => &[
            ("bg", "#000000"),
            ("fg", "#ffffff"),
            ("muted", "#ffffff"),
            ("link", "#91cbff"),
            ("rule", "#ffffff"),
            ("subtle", "#000000"),
            ("code", "transparent"),
            ("note", "#91cbff"),
            ("tip", "#4ae168"),
            ("important", "#dbb7ff"),
            ("warning", "#f7c843"),
            ("caution", "#ffb1af"),
        ],
    };
    for (name, value) in vars {
        css.push_str(&format!("--{name}: {value}; "));
    }
    css.push_str("}\n");
    if high_contrast {
        css.push_str(
            "html a { text-decoration: underline; }\n\
             html code, html pre { border: 1px solid var(--rule); }\n\
             html pre code { border: none; }\n",
        );
    }
    css
}

/// Address of the preview page of the file at `path` (its relative links
/// and pictures resolve against it), or of a document without one.
pub fn page_uri(path: Option<&Path>) -> String {
    path.and_then(|p| gtk::glib::filename_to_uri(p, None).ok())
        .and_then(|u| {
            u.strip_prefix("file://")
                .map(|rest| format!("{SCHEME}://{rest}"))
        })
        .unwrap_or_else(|| format!("{SCHEME}:///"))
}

/// The file a preview address means, `None` for other addresses.
pub fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix(SCHEME)?.strip_prefix("://")?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    gtk::glib::filename_from_uri(&format!("file://{rest}"))
        .ok()
        .map(|(path, _)| path)
}

fn picture_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        _ => return None,
    })
}

/// The picture at a preview address with its media type. Only regular
/// files named like pictures are read.
pub fn picture(uri: &str) -> Option<(&'static str, Vec<u8>)> {
    let path = uri_path(uri)?;
    let mime = picture_type(&path)?;
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_PICTURE {
        return None;
    }
    Some((mime, std::fs::read(&path).ok()?))
}

/// What following a link in the preview does.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// A place in the page itself.
    Here,
    /// A web or mail address, for another application.
    Web(String),
    /// A file.
    File(PathBuf),
    /// Nothing: an address of another kind.
    Refused,
}

/// Classifies the link to `uri` in the page at `page`.
pub fn link(page: &str, uri: &str) -> Link {
    let bare = |u: &str| u.split('#').next().unwrap_or(u).to_string();
    if uri.contains('#') && bare(uri) == bare(page) {
        return Link::Here;
    }
    if let Some(path) = uri_path(uri) {
        return Link::File(path);
    }
    let scheme = uri.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
    match scheme.as_deref() {
        Some("http" | "https" | "mailto") => Link::Web(uri.into()),
        _ => Link::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(md: &str) -> String {
        render(md).html
    }

    /// `html` without the source positions.
    fn plain(md: &str) -> String {
        regex::Regex::new(r#" data-sourcepos="[^"]*""#)
            .unwrap()
            .replace_all(&html(md), "")
            .into_owned()
    }

    #[test]
    fn markdown_names() {
        for yes in ["README.md", "a.MD", "notes.markdown", "x.y.mkd"] {
            assert!(is_markdown_name(yes), "{yes}");
        }
        for no in ["README", "md", ".md", "a.md.txt", "a.mdx", "New Document"] {
            assert!(!is_markdown_name(no), "{no}");
        }
    }

    #[test]
    fn github_extensions() {
        let t = plain("| a | b |\n|:--|--:|\n| 1 | ~~2~~ |\n");
        assert!(t.contains("<table>"), "{t}");
        assert!(t.contains("<td align=\"right\"><del>2</del></td>"), "{t}");

        let t = plain("- [ ] todo\n- [x] done\n");
        assert!(t.contains("class=\"contains-task-list\""), "{t}");
        assert_eq!(t.matches("type=\"checkbox\"").count(), 2, "{t}");
        assert_eq!(t.matches("disabled=\"\"").count(), 2, "{t}");
        assert_eq!(t.matches("checked=\"\"").count(), 1, "{t}");

        let t = plain("See https://example.org/a and www.example.org.\n");
        assert!(t.contains("href=\"https://example.org/a\""), "{t}");
        assert!(t.contains("href=\"http://www.example.org\""), "{t}");

        for kind in ["note", "tip", "important", "warning", "caution"] {
            let t = plain(&format!("> [!{}]\n> Body\n", kind.to_uppercase()));
            assert!(
                t.contains(&format!("markdown-alert markdown-alert-{kind}")),
                "{t}"
            );
            assert!(t.contains("markdown-alert-title"), "{t}");
        }

        assert!(plain(":rocket: :not_one:").contains("🚀 :not_one:"));
        assert!(plain("```rust\nfn a<T>() {}\n```\n").contains("fn a&lt;T&gt;() {}"));
        assert!(!plain("---\ntitle: x\n---\n# Hi\n").contains("title: x"));
    }

    #[test]
    fn links_within_the_page() {
        let t = plain("# Some *Title*!\n\n[go](#some-title)\n");
        assert!(t.contains("id=\"user-content-some-title\""), "{t}");
        assert!(t.contains("href=\"#user-content-some-title\""), "{t}");

        // Footnotes: every reference and its way back have a target.
        let t = plain("One[^a].\n\n[^a]: Note.\n");
        let targets = regex::Regex::new("href=\"#([^\"]+)\"").unwrap();
        let mut n = 0;
        for c in targets.captures_iter(&t) {
            assert!(t.contains(&format!("id=\"{}\"", &c[1])), "{} in {t}", &c[1]);
            n += 1;
        }
        assert_eq!(n, 2, "{t}");
    }

    #[test]
    fn source_lines_survive() {
        let t = html("# a\n\npara\n\n- x\n");
        for line in ["1:1-", "3:1-", "5:1-"] {
            assert!(t.contains(&format!("data-sourcepos=\"{line}")), "{t}");
        }
    }

    #[test]
    fn raw_html_as_on_github() {
        let t = plain(
            "<details open><summary>More</summary>\n\n**bold**\n\n</details>\n\n\
             <p align=\"center\"><img src=\"a.png\" width=\"40\"></p>\n\n<kbd>Ctrl</kbd> x<sub>2</sub>\n",
        );
        for keep in [
            "<details open",
            "<summary>More</summary>",
            "<strong>bold</strong>",
            "<p align=\"center\">",
            "width=\"40\"",
            "<kbd>Ctrl</kbd>",
            "<sub>2</sub>",
        ] {
            assert!(t.contains(keep), "{keep} in {t}");
        }
    }

    #[test]
    fn unsafe_html_is_removed() {
        let t = plain(
            "<script>alert(1)</script>\n\n<img src=x onerror=alert(2)>\n\n\
             <iframe src=\"https://evil.example\"></iframe>\n\n\
             <a href=\"javascript:alert(3)\">x</a> [y](javascript:alert(4))\n\n\
             <p style=\"position:fixed\" class=\"evil\">p</p>\n\n\
             <form action=\"https://evil.example\"><input type=\"password\" name=\"p\"></form>\n\n\
             <style>main{display:none}</style><base href=\"https://evil.example\">\n\n\
             <meta http-equiv=\"refresh\" content=\"0;url=https://evil.example\">\n",
        );
        for gone in [
            "<script",
            "alert(",
            "onerror",
            "<iframe",
            "javascript:",
            "style",
            "evil",
            "<form",
            "password",
            "name=",
            "<base",
            "<meta",
        ] {
            assert!(!t.contains(gone), "{gone} in {t}");
        }
    }

    #[test]
    fn pictures_from_the_web_are_noticed() {
        assert!(!render("![a](b.png) [l](https://example.org)").remote_pictures);
        assert!(render("![a](https://example.org/b.png)").remote_pictures);
        assert!(render("<img src=\"HTTP://example.org/b.png\">").remote_pictures);
        let r = render("![a](//example.org/b.png)");
        assert!(r.remote_pictures && r.html.contains("https://example.org/b.png"));
        assert!(
            render("<picture><source srcset=\"https://e.org/a 2x\"></picture>").remote_pictures
        );
        assert!(!csp(false).contains("http"));
        assert!(csp(true).contains("https:"));
    }

    #[test]
    fn addresses() {
        let page = page_uri(Some(Path::new("/home/u/my docs/a#b.md")));
        assert_eq!(page, "helix-markdown:///home/u/my%20docs/a%23b.md");
        assert_eq!(
            uri_path(&page).unwrap(),
            Path::new("/home/u/my docs/a#b.md")
        );
        assert_eq!(uri_path("helix-markdown://host/etc/x.png"), None);
        assert_eq!(uri_path("file:///etc/passwd"), None);

        assert_eq!(link(&page, &format!("{page}#user-content-x")), Link::Here);
        assert_eq!(
            link(&page, "helix-markdown:///home/u/other.md#part"),
            Link::File("/home/u/other.md".into())
        );
        assert_eq!(
            link(&page, "https://example.org/#x"),
            Link::Web("https://example.org/#x".into())
        );
        for no in ["file:///etc/passwd", "data:text/html,x", "ssh://host"] {
            assert_eq!(link(&page, no), Link::Refused, "{no}");
        }
    }

    #[test]
    fn only_pictures_are_served() {
        let dir = std::env::temp_dir().join(format!("helix-md-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("d.png")).unwrap();
        std::fs::write(dir.join("a b.PNG"), b"png").unwrap();
        std::fs::write(dir.join("notes.txt"), b"secret").unwrap();
        let uri = |n: &str| page_uri(Some(&dir.join(n)));
        assert_eq!(
            picture(&uri("a b.PNG")),
            Some(("image/png", b"png".to_vec()))
        );
        assert_eq!(picture(&uri("notes.txt")), None);
        assert_eq!(picture(&uri("d.png")), None);
        assert_eq!(picture(&uri("missing.png")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
