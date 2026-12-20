//! The painter's drawing compared with Chrome's: each page in
//! `tests/chromium/` (`NAME.html`, first-party, with no text) laid out and
//! drawn at the size its first line gives, and compared with what headless
//! Chrome drew (`NAME.png`, written by `node tools/paint-references.ts`, so
//! this test needs no browser).
//!
//! Blurs and gradients are worked out a little differently in each, so a
//! pixel may be off by [`TOLERANCE`] in a channel, and up to [`SHARE`] of
//! the pixels by more; hard edges, which either may round the other way, are
//! left out. `expectations.txt` says which pages match, as `tests/ahem` does
//! for layout: a page marked `pass` that stops matching, or one marked
//! `fail` that starts to, fails the test, so the count can only go up.
//!
//! Every picture on a page is `picture.png`, beside the pages (200 x 100:
//! red to blue, a yellow circle in the middle).

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::{Picture, differences};
use simplehtml::NodeId;
use simplehtml_paint::tiny_skia::{ColorU8, Pixmap, PixmapRef};
use simplehtml_paint::{Images, Painter, View};

/// `picture.png`, for every image node.
struct OnePicture(Pixmap);

impl OnePicture {
    fn read() -> OnePicture {
        let p = Picture::read(&here().join("picture.png")).expect("tests/chromium/picture.png");
        let mut pixmap = Pixmap::new(p.width, p.height).unwrap();
        for (out, px) in pixmap.pixels_mut().iter_mut().zip(p.pixels.as_chunks::<4>().0) {
            *out = ColorU8::from_rgba(px[0], px[1], px[2], px[3]).premultiply();
        }
        OnePicture(pixmap)
    }
}

impl Images for OnePicture {
    fn picture(&self, _: NodeId) -> Option<PixmapRef<'_>> {
        Some(self.0.as_ref())
    }
}

const TOLERANCE: u8 = 12;
const EDGE: u8 = 48;
/// The most pixels, as a share of the page's, that may be off by more.
const SHARE: f32 = 0.005;

fn here() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/chromium")
}

fn size_of(html: &str) -> (u32, u32) {
    let first = html.lines().next().unwrap_or("");
    let size = first.trim().strip_prefix("<!--").and_then(|s| s.strip_suffix("-->")).map(str::trim);
    let (w, h) = size.and_then(|s| s.split_once('x')).expect("a page starts with <!-- WIDTHxHEIGHT -->");
    (w.parse().unwrap(), h.parse().unwrap())
}

/// None if page `name` draws as Chrome does, or how it doesn't.
fn compare(name: &str) -> Option<String> {
    let html = std::fs::read_to_string(here().join(format!("{name}.html"))).unwrap();
    let (w, h) = size_of(&html);
    let doc = simplehtml::normalize_first_party(&html);
    let mut painter = Painter::new();
    let pictures = OnePicture::read();
    let laid = painter.layout(&doc, w as f32, &pictures);
    let mut pixmap = Pixmap::new(w, h).unwrap();
    painter.paint(&laid, &pictures, View::default(), &mut pixmap.as_mut());
    let actual = Picture::of(&pixmap);
    let Some(expected) = Picture::read(&here().join(format!("{name}.png"))) else {
        return Some("no reference: run node tools/paint-references.ts".into());
    };
    let Some((bad, diff)) = differences(&expected, &actual, TOLERANCE, EDGE) else {
        return Some("another size".into());
    };
    if bad as f32 <= SHARE * (w * h) as f32 {
        return None;
    }
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/paint-chromium");
    std::fs::create_dir_all(&out).unwrap();
    actual.save(&out.join(format!("{name}-actual.png")));
    diff.save(&out.join(format!("{name}-diff.png")));
    Some(format!("{bad} pixels differ (pictures in target/paint-chromium/)"))
}

#[test]
fn pages_draw_as_chrome_does_as_expected() {
    let text = std::fs::read_to_string(here().join("expectations.txt")).unwrap();
    let expected: BTreeMap<&str, Option<&str>> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (name, outcome) = l.split_once(": ").unwrap_or_else(|| panic!("expectations.txt: {l:?}"));
            (name, outcome.strip_prefix("fail: ").or((outcome != "pass").then_some(outcome)))
        })
        .collect();
    let mut names: Vec<String> = std::fs::read_dir(here())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "html"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut wrong = Vec::new();
    for name in &names {
        let result = compare(name);
        match (expected.get(name.as_str()), result) {
            (None, _) => wrong.push(format!("{name}: not in expectations.txt")),
            (Some(None), Some(why)) => wrong.push(format!("{name}: passed, now differs from Chrome: {why}")),
            (Some(Some(_)), None) => wrong.push(format!("{name}: now draws as Chrome does; mark it pass")),
            _ => {}
        }
    }
    for name in expected.keys().filter(|n| !names.iter().any(|m| m == *n)) {
        wrong.push(format!("{name}: in expectations.txt, but there's no {name}.html"));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
