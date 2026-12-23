//! Any bytes as HTML: normalized, then laid out and checked.
#![no_main]

use libfuzzer_sys::fuzz_target;

const WIDTHS: [f32; 3] = [1.0, 360.0, 600.0];

fuzz_target!(|data: &[u8]| {
    let html = String::from_utf8_lossy(data);
    simplehtml_fuzz::show(|| html.to_string());
    simplehtml_fuzz::save_html("normalize", &html, &WIDTHS);
    let doc = simplehtml::normalize(&html);
    simplehtml_fuzz::check(&doc, &WIDTHS, &|_| None);
    // And as a web page, which reads more CSS, and keeps drawings as pictures.
    let limits = simplehtml::Limits { inline_svg: 4096, ..simplehtml::Limits::of(simplehtml::Profile::Web) };
    let doc = simplehtml::normalize_web(&html, None, &limits);
    doc.validate(&limits).expect("a web page's tree");
    simplehtml_fuzz::check(&doc, &WIDTHS, &|_| None);
});
