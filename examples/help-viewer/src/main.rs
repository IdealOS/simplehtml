//! `help-viewer`: a help or docs viewer built on simplehtml. It shows a
//! folder of HTML and Markdown pages with a contents list, back and
//! forward, find in page, search across pages and dark mode, and hands
//! `app:` and `settings:` links to the program, as IdealOS's Help does.
//!
//! Run `help-viewer --help` for its options.

mod help;
mod library;

use std::path::PathBuf;
use std::process::ExitCode;

use help::Help;
use library::Library;

const HELP: &str = "\
help-viewer: show a folder of HTML and Markdown help pages.

Usage: help-viewer [options] [FOLDER]

FOLDER holds .html, .htm and .md pages, and maybe a `toc` file giving their
order and titles (one `path | Title` a line, indented two spaces a level).
Without one, the example docs that come with it are shown.

Options:
  --page PATH       Open this page (relative to FOLDER, with any #fragment)
  --dark            Start in dark mode
  --find WORDS      Find WORDS in the page
  --search WORDS    Search every page for WORDS
  --png FILE        Draw the window to FILE, a PNG, instead of opening it
  --size WxH        The window's size in CSS pixels (default 960x660)
  --scale N         Device pixels per CSS pixel for --png (default 2)
  -h, --help        This help

In the window: click or Tab and Enter to follow links; Cmd-[ and Cmd-] (or
Alt-Left and Alt-Right) for back and forward; Cmd-F to find in the page,
Enter for the next match; Cmd-K or Cmd-Shift-F to search every page; Cmd-D
for dark mode; Esc to close a field. (Ctrl instead of Cmd off macOS.)
";

#[derive(Debug, Default)]
struct Options {
    folder: Option<PathBuf>,
    page: Option<String>,
    dark: bool,
    find: Option<String>,
    search: Option<String>,
    png: Option<PathBuf>,
    size: Option<(f32, f32)>,
    scale: Option<f32>,
}

fn options(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut o = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Err(String::new()),
            "--page" => o.page = Some(value("--page")?),
            "--dark" => o.dark = true,
            "--find" => o.find = Some(value("--find")?),
            "--search" => o.search = Some(value("--search")?),
            "--png" => o.png = Some(value("--png")?.into()),
            "--size" => {
                let v = value("--size")?;
                let size = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                o.size = Some(
                    size.filter(|&(w, h): &(f32, f32)| {
                        w >= 300.0 && h >= 200.0 && w <= 8000.0 && h <= 8000.0
                    })
                    .ok_or(format!("--size {v}: give WxH, like 960x660"))?,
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
            _ if o.folder.is_some() => return Err(format!("one folder only, not also {arg}")),
            _ => o.folder = Some(arg.into()),
        }
    }
    Ok(o)
}

/// What the example does with `app:` and `settings:` links: a real program
/// would open the app or the setting.
fn open_scheme(href: &str) -> String {
    eprintln!("help-viewer: the program would open {href}");
    format!("The program would open {href}")
}

fn main() -> ExitCode {
    let o = match options(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) if e.is_empty() => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("help-viewer: {e}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    let folder = o.folder.clone().unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs"));
    let library = match Library::open(&folder) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("help-viewer: {e}");
            return ExitCode::FAILURE;
        }
    };
    let make = |library: Library| -> Result<Help, String> {
        let mut help = Help::new(library, Box::new(open_scheme));
        if o.dark {
            help.set_dark(true);
        }
        if let Some(page) = &o.page
            && !help.open(page)
        {
            return Err(format!("no page {page} in {}", folder.display()));
        }
        if let Some(words) = &o.search {
            help.search(words);
        }
        if let Some(words) = &o.find {
            help.find(words);
        }
        Ok(help)
    };
    let (width, height) = o.size.unwrap_or((960.0, 660.0));
    let result = match &o.png {
        Some(png) => make(library).and_then(|mut help| {
            let pixmap = simplehtml_viewer::screenshot(&mut help, width, height, o.scale.unwrap_or(2.0))
                .ok_or("the window is too big to draw")?;
            std::fs::write(png, simplehtml_paint::encode_png(pixmap.as_ref()))
                .map_err(|e| format!("{}: {e}", png.display()))
        }),
        None => match make(library) {
            Ok(help) => simplehtml_viewer::run(width, height, |_| help),
            Err(e) => Err(e),
        },
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("help-viewer: {e}");
            ExitCode::FAILURE
        }
    }
}
