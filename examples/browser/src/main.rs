//! `browser`: a small web browser built on simplehtml, to show it embedded
//! in an interactive program. It fetches pages with ureq on threads of
//! their own, and shows them with links, history, find, pictures and dark
//! mode. It runs no JavaScript and sends no forms: it's a demo.
//!
//! Run `browser --help` for its options.

mod browser;
mod fetch;

use std::process::ExitCode;
use std::time::Duration;

use browser::Browser;

const HELP: &str = "\
browser: a small web browser built on simplehtml.

Usage: browser [options] [URL]

URL is an http: or https: address, a file, or about:start (the default).

Options:
  --dark          Start in dark mode
  --find WORDS    Find WORDS in the page
  --png FILE      Load the page, draw the window to FILE (a PNG) and quit
  --size WxH      The window's size in CSS pixels (default 1000x720)
  --scale N       Device pixels per CSS pixel for --png (default 2)
  -h, --help      This help

In the window: Cmd-L to type an address; Cmd-[ and Cmd-] for back and
forward; Cmd-R to reload; Cmd-F to find, Enter for the next match; Tab and
Enter to follow links; Cmd-D for dark mode. (Ctrl instead of Cmd off macOS.)
";

#[derive(Debug, Default)]
struct Options {
    url: Option<String>,
    dark: bool,
    find: Option<String>,
    png: Option<String>,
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
            "--dark" => o.dark = true,
            "--find" => o.find = Some(value("--find")?),
            "--png" => o.png = Some(value("--png")?),
            "--size" => {
                let v = value("--size")?;
                let size = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                let ok =
                    |&(w, h): &(f32, f32)| (320.0..=8000.0).contains(&w) && (200.0..=8000.0).contains(&h);
                o.size = Some(size.filter(ok).ok_or(format!("--size {v}: give WxH, like 1000x720"))?);
            }
            "--scale" => {
                let v = value("--scale")?;
                let ok = |s: &f32| (0.5..=4.0).contains(s);
                o.scale = Some(v.parse().ok().filter(ok).ok_or(format!("--scale {v}: from 0.5 to 4"))?);
            }
            a if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ if o.url.is_some() => return Err(format!("one address only, not also {arg}")),
            _ => o.url = Some(arg),
        }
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
            eprintln!("browser: {e}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    let url = o.url.clone().unwrap_or_else(|| fetch::START.to_string());
    let (width, height) = o.size.unwrap_or((1000.0, 720.0));
    let set_up = |browser: &mut Browser| {
        if o.dark {
            browser.set_dark(true);
        }
    };
    let result = match &o.png {
        Some(png) => {
            let mut browser = Browser::new(simplehtml_viewer::Waker::none(), &url);
            set_up(&mut browser);
            simplehtml_viewer::screenshot(&mut browser, width, height, 1.0);
            browser.settle(Duration::from_secs(60));
            if let Some(words) = &o.find {
                browser.find(words);
            }
            simplehtml_viewer::screenshot(&mut browser, width, height, o.scale.unwrap_or(2.0))
                .ok_or("the window is too big to draw".to_string())
                .and_then(|p| {
                    std::fs::write(png, simplehtml_paint::encode_png(p.as_ref()))
                        .map_err(|e| format!("{png}: {e}"))
                })
        }
        None => simplehtml_viewer::run(width, height, |waker| {
            let mut browser = Browser::new(waker, &url);
            set_up(&mut browser);
            browser
        }),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("browser: {e}");
            ExitCode::FAILURE
        }
    }
}
