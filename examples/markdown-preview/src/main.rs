//! `markdown-preview`: a Markdown file in a window, drawn again whenever
//! it's saved, with simplehtml. Markdown becomes HTML with pulldown-cmark,
//! styled like the IdealOS Editor's preview; pictures load from beside the
//! file. `--png` writes the page to a PNG instead.
//!
//! Run `markdown-preview --help` for its options.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use simplehtml::pictures::load_all;
use simplehtml_paint::Painter;
use simplehtml_paint::tiny_skia::{Color, PixmapMut};
use simplehtml_pictures::{Loader, MOST_PICTURES};
use simplehtml_viewer::{Event, Hit, Key, Pane, Response, Ui, Waker, escape, markdown};

const HELP: &str = "\
markdown-preview: show a Markdown file, live.

Usage: markdown-preview [options] FILE.md

The window draws the file again each time it's saved. Links to other .md
files open them; #links jump in the page.

Options:
  --png OUT       Write the page to OUT, a PNG, and quit (its whole height,
                  up to 16384 CSS pixels)
  --width PX      The window's or the PNG's width in CSS pixels (default 760)
  --scale N       Device pixels per CSS pixel for --png (default 2)
  --dark          Dark mode
  -h, --help      This help

In the window: Cmd-F to find, Enter for the next match; Cmd-D for dark
mode; Cmd-[ to go back after following a link; the wheel and keys scroll.
(Ctrl instead of Cmd off macOS.)
";

/// How often the file is looked at for changes.
const POLL: Duration = Duration::from_millis(250);
const LINE: f32 = 40.0;
/// The tallest PNG, in CSS pixels.
const MOST_HEIGHT: f32 = 16384.0;

/// The file's page, read and normalized as first-party, with its pictures
/// from its folder. A file that can't be read makes a page that says so.
fn read(
    file: &Path,
) -> (
    simplehtml::Doc,
    std::collections::HashMap<simplehtml::NodeId, std::sync::Arc<simplehtml::pictures::Picture>>,
) {
    let html = match std::fs::read_to_string(file) {
        Ok(text) => markdown(&text),
        Err(e) => format!(
            "<h1>Can't read the file</h1><p>{}</p><p>{}</p>",
            escape(&file.display().to_string()),
            escape(&e.to_string())
        ),
    };
    let doc = simplehtml::normalize_first_party(&html);
    let loader = Loader { base: file.parent().map(Path::to_path_buf), ..Loader::default() };
    let pictures = load_all(&doc, &loader, MOST_PICTURES);
    (doc, pictures)
}

/// When `file` last changed, if it can be told.
fn changed(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).and_then(|m| m.modified()).ok()
}

/// Wakes the window when `file` changes, from a thread that looks every
/// [`POLL`]: simple, and the same on every system.
fn watch(file: PathBuf, waker: Waker) {
    std::thread::spawn(move || {
        let mut last = changed(&file);
        loop {
            std::thread::sleep(POLL);
            let now = changed(&file);
            if now != last {
                last = now;
                waker.wake();
            }
        }
    });
}

/// The preview, as a [`Ui`].
struct Preview {
    file: PathBuf,
    seen: Option<SystemTime>,
    back: Vec<(PathBuf, f32)>,
    painter: Painter,
    page: Pane,
    find: Option<String>,
    dark: bool,
    size: (f32, f32),
    hand: bool,
}

impl Preview {
    fn new(file: PathBuf) -> Preview {
        let (doc, pictures) = read(&file);
        let mut page = Pane::new(simplehtml::normalize(""));
        page.set_doc(doc, &pictures);
        Preview {
            seen: changed(&file),
            file,
            back: Vec::new(),
            painter: Painter::new(),
            page,
            find: None,
            dark: false,
            size: (760.0, 900.0),
            hand: false,
        }
    }

    /// Reads the file again, keeping where the page was scrolled to and
    /// what's being found.
    fn reload(&mut self) {
        self.seen = changed(&self.file);
        let scroll = self.page.scroll();
        let (doc, pictures) = read(&self.file);
        self.page.set_doc(doc, &pictures);
        self.page.resize(&mut self.painter, self.size.0, self.size.1);
        self.page.scroll_by(scroll);
        if let Some(q) = &self.find {
            self.page.find(&mut self.painter, q);
            self.page.scroll_to(0.0);
            self.page.scroll_by(scroll);
        }
    }

    /// Opens another file, keeping this one for Back.
    fn open(&mut self, file: PathBuf, fragment: Option<&str>) {
        self.back.push((std::mem::replace(&mut self.file, file), self.page.scroll()));
        self.reload();
        self.page.scroll_to(0.0);
        if let Some(f) = fragment {
            self.page.jump(f);
        }
    }

    fn follow(&mut self, href: &str) {
        let (path, fragment) = match href.split_once('#') {
            Some((p, f)) => (p, Some(f)),
            None => (href, None),
        };
        if path.is_empty() {
            if let Some(f) = fragment {
                self.page.jump(f);
            }
        } else if !path.contains(':') && path.ends_with(".md") {
            let to = self.file.parent().unwrap_or(Path::new(".")).join(path);
            if to.is_file() {
                self.open(to, fragment);
            }
        } else {
            eprintln!("markdown-preview: not followed: {href}");
        }
    }

    fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
        self.page.set_dark(dark);
        self.page.resize(&mut self.painter, self.size.0, self.size.1);
    }
}

impl Ui for Preview {
    fn title(&self) -> String {
        let name = self.file.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        match (&self.find, self.page.doc().title.as_deref().filter(|t| !t.is_empty())) {
            (Some(q), _) => {
                let (at, n) = self.page.found();
                format!("Find: {q} ({at} of {n}) — {name}")
            }
            (None, Some(title)) => format!("{title} — {name}"),
            (None, None) => name,
        }
    }

    fn hand(&self) -> bool {
        self.hand
    }

    fn event(&mut self, event: Event) -> Response {
        let page = self.size.1 - LINE;
        match event {
            Event::Resize { width, height } => {
                self.size = (width.max(200.0), height.max(100.0));
                self.page.resize(&mut self.painter, self.size.0, self.size.1);
            }
            Event::Wake => {
                if changed(&self.file) == self.seen {
                    return Response::NOTHING;
                }
                self.reload();
            }
            Event::Scroll { dy, .. } => return Response::redraw_if(self.page.scroll_by(dy)),
            Event::Move { x, y } => {
                let before = self.page.hovered().map(String::from);
                self.hand = self.page.hover(x, y);
                return Response::redraw_if(before.as_deref() != self.page.hovered());
            }
            Event::Leave => self.page.leave(),
            Event::Click { x, y } => match self.page.click(x, y) {
                Hit::Link(href) => self.follow(&href),
                Hit::Toggled => self.page.resize(&mut self.painter, self.size.0, self.size.1),
                Hit::Nothing => {}
            },
            Event::Text(t) => match &mut self.find {
                Some(q) => {
                    q.push_str(&t);
                    let q = q.clone();
                    self.page.find(&mut self.painter, &q);
                }
                None => return Response::NOTHING,
            },
            Event::Key { key, shift, command, alt } => match (key, command, alt) {
                (Key::Char('q' | 'w'), true, _) => return Response::QUIT,
                (Key::Char('f'), true, _) => self.find = Some(String::new()),
                (Key::Char('g'), true, _) => _ = self.page.find_next(shift),
                (Key::Char('d'), true, _) => self.set_dark(!self.dark),
                (Key::Char('r'), true, _) => self.reload(),
                (Key::Char('['), true, _) | (Key::Left, _, true) => {
                    if let Some((file, scroll)) = self.back.pop() {
                        self.file = file;
                        self.reload();
                        self.page.scroll_to(0.0);
                        self.page.scroll_by(scroll);
                    }
                }
                (Key::Escape, _, _) => {
                    if self.find.take().is_some() {
                        self.page.find(&mut self.painter, "");
                    }
                    self.page.blur();
                }
                (Key::Backspace, _, _) => {
                    if let Some(q) = &mut self.find {
                        q.pop();
                        let q = q.clone();
                        self.page.find(&mut self.painter, &q);
                    }
                }
                (Key::Enter, _, _) if self.find.is_some() => _ = self.page.find_next(shift),
                (Key::Enter, _, _) => match self.page.activate() {
                    Hit::Link(href) => self.follow(&href),
                    Hit::Toggled => self.page.resize(&mut self.painter, self.size.0, self.size.1),
                    Hit::Nothing => {}
                },
                (Key::Space, _, _) if self.find.is_some() => return Response::NOTHING,
                (Key::Tab, _, _) => _ = self.page.tab(shift),
                (Key::Up, _, _) => _ = self.page.scroll_by(-LINE),
                (Key::Down, _, _) => _ = self.page.scroll_by(LINE),
                (Key::PageUp, _, _) => _ = self.page.scroll_by(-page),
                (Key::PageDown, _, _) => _ = self.page.scroll_by(page),
                (Key::Space, _, _) => _ = self.page.scroll_by(if shift { -page } else { page }),
                (Key::Home, _, _) => self.page.scroll_to(0.0),
                (Key::End, _, _) => _ = self.page.scroll_by(f32::MAX),
                _ => return Response::NOTHING,
            },
        }
        Response::REDRAW
    }

    fn draw(&mut self, pixmap: &mut PixmapMut, scale: f32) {
        pixmap.fill(Color::WHITE);
        self.page.draw(&mut self.painter, pixmap, 0.0, 0.0, scale);
    }
}

#[derive(Debug, Default)]
struct Options {
    file: Option<PathBuf>,
    png: Option<PathBuf>,
    width: Option<f32>,
    scale: Option<f32>,
    dark: bool,
}

fn options(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut o = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Err(String::new()),
            "--dark" => o.dark = true,
            "--png" => o.png = Some(value("--png")?.into()),
            "--width" => {
                let v = value("--width")?;
                o.width = Some(
                    v.parse()
                        .ok()
                        .filter(|w: &f32| (200.0..=4000.0).contains(w))
                        .ok_or(format!("--width {v}: from 200 to 4000"))?,
                );
            }
            "--scale" => {
                let v = value("--scale")?;
                o.scale = Some(
                    v.parse()
                        .ok()
                        .filter(|s: &f32| (0.5..=4.0).contains(s))
                        .ok_or(format!("--scale {v}: from 0.5 to 4"))?,
                );
            }
            a if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ if o.file.is_some() => return Err(format!("one file only, not also {arg}")),
            _ => o.file = Some(arg.into()),
        }
    }
    if o.file.is_none() {
        return Err("which file?".into());
    }
    Ok(o)
}

fn main() -> ExitCode {
    let o = match options(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) if e.is_empty() => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("markdown-preview: {e}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    let file = o.file.clone().unwrap_or_default();
    if !file.is_file() {
        eprintln!("markdown-preview: {}: no such file", file.display());
        return ExitCode::FAILURE;
    }
    let width = o.width.unwrap_or(760.0);
    let result = match &o.png {
        Some(png) => {
            let mut preview = Preview::new(file);
            preview.set_dark(o.dark);
            // As tall as the page.
            preview.event(Event::Resize { width, height: 100.0 });
            let height = preview.page.content_height().clamp(100.0, MOST_HEIGHT);
            simplehtml_viewer::screenshot(&mut preview, width, height, o.scale.unwrap_or(2.0))
                .ok_or("the page is too big to draw".to_string())
                .and_then(|p| {
                    std::fs::write(png, simplehtml_paint::encode_png(p.as_ref()))
                        .map_err(|e| format!("{}: {e}", png.display()))
                })
        }
        None => simplehtml_viewer::run(width, 900.0, |waker| {
            watch(file.clone(), waker);
            let mut preview = Preview::new(file);
            preview.set_dark(o.dark);
            preview
        }),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("markdown-preview: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("markdown-preview-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("doc.md");
        std::fs::write(&file, text).unwrap();
        file
    }

    #[test]
    fn a_saved_change_is_drawn_again_where_it_was_scrolled() {
        let long: String = (1..80).map(|i| format!("Paragraph {i}\n\n")).collect();
        let file = temp("reload", &format!("# First\n\n{long}"));
        let mut p = Preview::new(file.clone());
        p.event(Event::Resize { width: 600.0, height: 400.0 });
        p.page.scroll_by(500.0);
        assert_eq!(p.event(Event::Wake), Response::NOTHING, "nothing changed yet");
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&file, format!("# Second\n\n{long}")).unwrap();
        // Some file systems keep times in whole seconds: make sure it's seen.
        p.seen = None;
        assert_eq!(p.event(Event::Wake), Response::REDRAW);
        assert_eq!(p.page.doc().title.as_deref(), Some("Second"));
        assert_eq!(p.page.scroll(), 500.0, "kept where it was");
    }

    #[test]
    fn links_to_other_files_open_them_and_back_returns() {
        let file = temp("links", "# One\n\n[two](two.md#end) [web](https://example.com/)");
        std::fs::write(file.with_file_name("two.md"), "# Two\n\ntext\n\n## End {#end}\n").unwrap();
        let mut p = Preview::new(file.clone());
        p.event(Event::Resize { width: 600.0, height: 400.0 });
        p.follow("two.md#end");
        assert_eq!(p.page.doc().title.as_deref(), Some("Two"));
        p.event(Event::Key { key: Key::Char('['), shift: false, command: true, alt: false });
        assert_eq!(p.page.doc().title.as_deref(), Some("One"));
        p.follow("../../etc/passwd.txt");
        assert_eq!(p.file, file, "only .md files are opened");
    }
}
