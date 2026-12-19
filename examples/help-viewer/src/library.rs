//! A folder of help pages: their contents (from a `toc` file, or the
//! folder), reading one as a simplehtml page, following links between them,
//! and searching them all.

use std::path::{Component, Path, PathBuf};

use simplehtml::pictures::load_all;
use simplehtml::{Doc, Limits, Profile};
use simplehtml_pictures::{Loader, MOST_PICTURES};
use simplehtml_viewer::markdown;

/// The schemes a help page's links may use beyond the web's, for the
/// program showing it: `app:mail` opens Mail, `settings:display` a
/// Settings pane. The viewer hands them to its [`crate::help::Schemes`].
pub const SCHEMES: &[&str] = &["app:", "settings:"];

/// One page in the contents.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Its file, relative to the folder, with `/` between parts.
    pub path: String,
    /// Its title in the contents.
    pub title: String,
    /// How deep it sits in the contents: 0 at the top.
    pub depth: usize,
}

/// A folder of pages.
pub struct Library {
    /// The folder.
    pub root: PathBuf,
    /// Its contents, in order.
    pub pages: Vec<Entry>,
    /// Each page's text, for search (in `pages`' order), and the same
    /// lower-cased.
    text: Vec<(String, String)>,
}

/// A page read and normalized, with its pictures.
pub struct Page {
    pub doc: Doc,
    pub pictures:
        std::collections::HashMap<simplehtml::NodeId, std::sync::Arc<simplehtml::pictures::Picture>>,
}

/// One page that matched a search.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Which page, in [`Library::pages`].
    pub page: usize,
    /// How many times the words are in it.
    pub count: usize,
    /// Some text around the first.
    pub snippet: String,
}

fn is_page(path: &Path) -> bool {
    matches!(path.extension().and_then(|e| e.to_str()), Some("html" | "htm" | "md"))
}

impl Library {
    /// The pages in `root`: in the order and with the titles its `toc` file
    /// gives, or else every `.html`, `.htm` and `.md` file under it, sorted,
    /// titled by their `<title>` or first heading.
    pub fn open(root: &Path) -> Result<Library, String> {
        let toc = root.join("toc");
        let pages = if toc.is_file() {
            let text = std::fs::read_to_string(&toc).map_err(|e| format!("{}: {e}", toc.display()))?;
            parse_toc(&text)
        } else {
            let mut files = Vec::new();
            walk(root, root, &mut files).map_err(|e| format!("{}: {e}", root.display()))?;
            files.sort();
            files
                .into_iter()
                .map(|path| {
                    let depth = path.matches('/').count();
                    Entry { title: String::new(), path, depth }
                })
                .collect()
        };
        if pages.is_empty() {
            return Err(format!("{}: no .html or .md pages", root.display()));
        }
        let mut library = Library { root: root.to_path_buf(), pages, text: Vec::new() };
        for i in 0..library.pages.len() {
            let doc = library.read(i).map(|p| p.doc);
            let entry = &mut library.pages[i];
            if entry.title.is_empty() {
                entry.title = doc.as_ref().ok().and_then(|d| d.title.clone()).unwrap_or_else(|| {
                    Path::new(&entry.path)
                        .file_stem()
                        .map_or(entry.path.clone(), |s| s.to_string_lossy().into())
                });
            }
            let text = doc.map(|d| simplehtml::text::plain_text(&d)).unwrap_or_default();
            let lower = text.to_lowercase();
            library.text.push((text, lower));
        }
        Ok(library)
    }

    /// Page `i`, read, normalized as first-party and with its pictures.
    pub fn read(&self, i: usize) -> Result<Page, String> {
        let entry = &self.pages[i];
        let file = self.root.join(&entry.path);
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let html = if entry.path.ends_with(".md") { markdown(&text) } else { text };
        let doc = normalize(&html);
        let loader = Loader { base: file.parent().map(Path::to_path_buf), ..Loader::default() };
        let pictures = load_all(&doc, &loader, MOST_PICTURES);
        Ok(Page { doc, pictures })
    }

    /// The page and fragment a link on page `from` leads to, if it's one of
    /// the library's: `other.md`, `../guide/setup.html#wifi` and `#top`
    /// (the same page) are.
    pub fn resolve(&self, from: usize, href: &str) -> Option<(usize, Option<String>)> {
        let (path, fragment) = match href.split_once('#') {
            Some((p, f)) => (p, Some(f.to_string()).filter(|f| !f.is_empty())),
            None => (href, None),
        };
        if path.is_empty() {
            return Some((from, fragment));
        }
        if path.contains(':') {
            return None;
        }
        let here = Path::new(&self.pages[from].path).parent().unwrap_or(Path::new(""));
        let mut parts: Vec<String> = Vec::new();
        for c in here.join(path).components() {
            match c {
                Component::Normal(p) => parts.push(p.to_string_lossy().into()),
                Component::ParentDir => {
                    parts.pop()?;
                }
                Component::CurDir => {}
                // An absolute path, from the library's root.
                Component::RootDir | Component::Prefix(_) => parts.clear(),
            }
        }
        let path = parts.join("/");
        self.pages.iter().position(|p| p.path == path).map(|i| (i, fragment))
    }

    /// The pages with every word of `query` in them, most matches first.
    pub fn search(&self, query: &str) -> Vec<Found> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<Found> = (self.text.iter().enumerate())
            .filter(|(_, (_, lower))| words.iter().all(|w| lower.contains(w.as_str())))
            .map(|(page, (text, lower))| {
                let count = words.iter().map(|w| lower.matches(w.as_str()).count()).sum();
                let at = lower.find(words[0].as_str()).unwrap_or(0);
                // Shown as written, where lower-casing kept every length.
                let shown = if text.len() == lower.len() { text } else { lower };
                Found { page, count, snippet: snippet(shown, at, words[0].len()) }
            })
            .collect();
        found.sort_by(|a, b| b.count.cmp(&a.count).then(a.page.cmp(&b.page)));
        found
    }
}

/// A help page, normalized as first-party with the help schemes allowed.
pub fn normalize(html: &str) -> Doc {
    let limits = Limits { link_schemes: SCHEMES, ..Limits::of(Profile::FirstParty) };
    simplehtml::normalize_profile_with(html, Profile::FirstParty, &limits)
}

/// About 60 characters either side of `at`, on one line, with ellipses
/// where it's cut.
fn snippet(text: &str, at: usize, len: usize) -> String {
    let mut start = at.saturating_sub(60);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (at + len + 60).min(text.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    let mut s: String = text[start..end].split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 {
        s.insert(0, '…');
    }
    if end < text.len() {
        s.push('…');
    }
    s
}

/// A `toc` file: one page a line, `path` then its title after a `|`,
/// indented two spaces a level. Blank lines and `#` comments are skipped.
pub fn parse_toc(text: &str) -> Vec<Entry> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|line| {
            let depth = (line.len() - line.trim_start().len()) / 2;
            let (path, title) = line.trim().split_once('|').unwrap_or((line.trim(), ""));
            Entry { path: path.trim().to_string(), title: title.trim().to_string(), depth }
        })
        .collect()
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            walk(root, &path, out)?;
        } else if is_page(&path)
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs() -> Library {
        Library::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("docs")).unwrap()
    }

    #[test]
    fn a_toc_file_gives_the_order_titles_and_depths() {
        let toc = parse_toc("# contents\nindex.md | Welcome\n  guide/a.html | A\n\n  guide/b.md\n");
        assert_eq!(toc.len(), 3);
        assert_eq!((toc[0].path.as_str(), toc[0].title.as_str(), toc[0].depth), ("index.md", "Welcome", 0));
        assert_eq!((toc[2].path.as_str(), toc[2].title.as_str(), toc[2].depth), ("guide/b.md", "", 1));
    }

    #[test]
    fn the_sample_docs_open_with_a_title_for_every_page() {
        let library = docs();
        assert!(library.pages.len() >= 5);
        assert!(library.pages.iter().all(|p| !p.title.is_empty()));
        for i in 0..library.pages.len() {
            let page = library.read(i).unwrap();
            assert!(!page.doc.truncated, "{}", library.pages[i].path);
        }
    }

    #[test]
    fn links_resolve_to_pages_and_fragments() {
        let library = Library {
            root: PathBuf::new(),
            pages: parse_toc("index.md\nguide/a.html\nguide/b.md\n"),
            text: Vec::new(),
        };
        assert_eq!(library.resolve(0, "guide/a.html"), Some((1, None)));
        assert_eq!(library.resolve(1, "b.md#setup"), Some((2, Some("setup".into()))));
        assert_eq!(library.resolve(1, "../index.md"), Some((0, None)));
        assert_eq!(library.resolve(1, "/guide/b.md"), Some((2, None)));
        assert_eq!(library.resolve(2, "#top"), Some((2, Some("top".into()))));
        assert_eq!(library.resolve(0, "../../etc/passwd"), None);
        assert_eq!(library.resolve(0, "https://example.com/"), None);
        assert_eq!(library.resolve(0, "missing.md"), None);
    }

    #[test]
    fn search_finds_pages_with_every_word() {
        let library = docs();
        let found = library.search("details summary");
        assert!(!found.is_empty());
        assert!(library.pages[found[0].page].path.contains("details"), "{found:?}");
        assert!(found[0].snippet.contains("<details>"), "{found:?}");
        assert!(found[0].snippet.contains(char::is_uppercase), "as written: {found:?}");
        assert!(library.search("zzzz nothing here").is_empty());
    }

    #[test]
    fn app_and_settings_links_are_kept_for_the_program() {
        let doc = normalize(
            "<a href='app:mail'>Mail</a> <a href='settings:display'>Display</a> <a href='file:x'>x</a>",
        );
        assert_eq!(doc.links, ["app:mail", "settings:display"]);
    }
}
