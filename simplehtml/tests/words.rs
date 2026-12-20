//! `layout::words`, which lists a page's words for a host to measure ahead
//! of layout: on every corpus page, at three widths, it must list nearly
//! every word layout then measures, and few it doesn't.

mod common;

use std::collections::HashSet;

use simplehtml::layout::{Font, Measure, layout, words};

/// The words layout asks to measure, with their fonts.
#[derive(Default)]
struct Recorder(HashSet<(String, u8, u32, u16, bool)>);

fn key(text: &str, f: &Font) -> (String, u8, u32, u16, bool) {
    (text.to_owned(), f.family as u8, f.size.to_bits(), f.weight, f.italic)
}

impl Measure for Recorder {
    fn width(&mut self, text: &str, font: &Font) -> f32 {
        self.0.insert(key(text, font));
        font.size * 0.5 * text.chars().count() as f32
    }
}

#[test]
fn words_lists_what_layout_measures() {
    let (mut measured, mut listed, mut found, mut unused) = (0, 0, 0, 0);
    let mut worst: Vec<(f64, String)> = Vec::new();
    for page in common::pages() {
        for width in [360.0, 600.0, 900.0] {
            let mut r = Recorder::default();
            drop(layout(&page.doc, width, &mut r, &|_| None));
            let list = words(&page.doc, width);
            let keys: HashSet<_> = list.iter().map(|(w, f)| key(w, f)).collect();
            assert_eq!(keys.len(), list.len(), "{}: a word listed twice", page.name);
            // What layout measured that isn't a word of the text: spaces,
            // pieces of broken words, markers and the like.
            let words_measured: HashSet<_> =
                r.0.iter().filter(|k| !k.0.contains([' ', '\t', '\n'])).cloned().collect();
            let hit = words_measured.intersection(&keys).count();
            measured += words_measured.len();
            listed += keys.len();
            found += hit;
            unused += keys.difference(&r.0).count();
            if !words_measured.is_empty() {
                worst.push((hit as f64 / words_measured.len() as f64, format!("{} at {width}", page.name)));
            }
        }
    }
    worst.sort_by(|a, b| a.0.total_cmp(&b.0));
    let recall = found as f64 / measured as f64;
    let waste = unused as f64 / listed as f64;
    eprintln!(
        "words: {found} of {measured} measured words listed ({recall:.3}); {unused} of {listed} listed unused ({waste:.3})"
    );
    eprintln!("lowest: {:?}", &worst[..worst.len().min(5)]);
    assert!(recall > 0.95, "listed only {recall:.3} of the words layout measures");
    assert!(waste < 0.05, "{waste:.3} of the words listed weren't measured");
}

#[test]
fn words_follow_text_transform_and_fonts() {
    let doc = simplehtml::normalize(
        "<p>one two one</p><p style='text-transform: uppercase'>one</p><p style='font-size: 20px'>two</p>\
         <p style='font-size: 0'>gone</p><pre>a\tb\nc</pre>",
    );
    let list: Vec<(String, f32)> = words(&doc, 600.0).into_iter().map(|(w, f)| (w, f.size)).collect();
    let names: Vec<&str> = list.iter().map(|(w, _)| w.as_str()).collect();
    assert_eq!(names, ["one", "two", "ONE", "two", "a", "b", "c"]);
    assert_eq!(list[3].1, 20.0, "the same word in another font is listed again");
}
