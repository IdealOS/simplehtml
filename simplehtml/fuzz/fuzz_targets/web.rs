//! Web pages from a grammar ([`simplehtml_fuzz::email::web`]): flexbox, grid
//! and positioning on anything, nested in each other and in tables.
#![no_main]

use libfuzzer_sys::arbitrary::Unstructured;
use libfuzzer_sys::fuzz_target;
use simplehtml::Limits;

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let widths = simplehtml_fuzz::widths(&mut u);
    let Ok(html) = simplehtml_fuzz::email::web(&mut u) else { return };
    simplehtml_fuzz::show(|| html.clone());
    simplehtml_fuzz::save_html("web", &html, &widths);
    let doc = simplehtml::normalize_web(&html, None, &Limits::of(simplehtml::Profile::Web));
    doc.validate(&Limits::of(simplehtml::Profile::Web)).expect("a web page's tree");
    simplehtml_fuzz::check(&doc, &widths, &|_| None);
});
