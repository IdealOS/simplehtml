//! Pixel snapshots of corpus pages: each page listed in
//! `tests/snapshots/pages.txt` laid out for a view 600 px wide with the
//! built-in fonts, its top 800 px drawn, and compared with
//! `tests/snapshots/EMBEDDER--NAME.png`. This catches what the layout dumps
//! can't see: clipping, borders, baselines, pictures' places, fitting.
//!
//! Each channel may be off by [`TOLERANCE`], and pixels at a hard edge in
//! either picture are masked, where another CPU may round a pixel the other
//! way. On a mismatch the pictures go to `target/paint-snapshots/`. To accept
//! a change, run with `UPDATE_SNAPSHOTS=1`.

mod common;

use std::path::{Path, PathBuf};

use common::{Picture, differences};
use simplehtml_paint::{NoImages, Painter, View};

const WIDTH: f32 = 600.0;
const HEIGHT: f32 = 800.0;
const TOLERANCE: u8 = 2;
const EDGE: u8 = 24;

fn here() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

#[test]
fn corpus_pages_draw_as_their_snapshots() {
    let snapshots = here().join("tests/snapshots");
    let corpus = here().join("../simplehtml/tests/corpus");
    let out = here().join("../target/paint-snapshots");
    let update = std::env::var_os("UPDATE_SNAPSHOTS").is_some();
    let list = std::fs::read_to_string(snapshots.join("pages.txt")).unwrap();
    let pages = list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let mut painter = Painter::new();
    let mut wrong = Vec::new();
    for page in pages {
        let html = std::fs::read_to_string(corpus.join(format!("{page}.html")))
            .unwrap_or_else(|e| panic!("pages.txt names {page}: {e}"));
        // Help pages, store listings and Markdown previews are first-party.
        let first_party = ["help/", "store/", "editor/"].iter().any(|e| page.starts_with(e));
        let profile =
            if first_party { simplehtml::Profile::FirstParty } else { simplehtml::Profile::Untrusted };
        let limits = simplehtml::Limits {
            link_schemes: &["app:", "settings:", "doc:"],
            image_schemes: &["blob:"],
            ..simplehtml::Limits::of(profile)
        };
        let doc = simplehtml::normalize_profile_with(&html, profile, &limits);
        let pixmap = painter.render(&doc, WIDTH, HEIGHT, &NoImages, View::default()).unwrap();
        let actual = Picture::of(&pixmap);
        let file = page.replace('/', "--");
        let path = snapshots.join(format!("{file}.png"));
        if update {
            actual.save(&path);
            continue;
        }
        let why = match Picture::read(&path).map(|e| differences(&e, &actual, TOLERANCE, EDGE)) {
            None => "no snapshot".to_string(),
            Some(None) => "another size".to_string(),
            Some(Some((0, _))) => continue,
            Some(Some((n, diff))) => {
                std::fs::create_dir_all(&out).unwrap();
                diff.save(&out.join(format!("{file}-diff.png")));
                format!("{n} pixels differ")
            }
        };
        std::fs::create_dir_all(&out).unwrap();
        actual.save(&out.join(format!("{file}-actual.png")));
        wrong.push(format!("{page}: {why}"));
    }
    assert!(
        wrong.is_empty(),
        "{} pages differ (pictures in target/paint-snapshots/):\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
