//! Times normalizing each HTML page of the perf corpus (tests/perf), and the
//! cascade inside it (the `normalize.cascade` span), as the median and the
//! fastest of several runs, in wall-clock milliseconds (on a busy machine,
//! the fastest is the steadier):
//!
//! `cargo run --release -p simplehtml --example cascade [-- --runs N] [PAGE...]`
//!
//! Unlike the instruction counts of `bench/` (Linux only), this runs anywhere,
//! a device included: build it for the device and copy it over with the pages.
//! `--dir DIR` reads the pages from DIR instead of tests/perf; `--profile S`
//! normalizes the first page over and over for S seconds, for a sampling
//! profiler to watch.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// A subscriber that adds up the time spent in each span, by name.
#[derive(Default)]
struct SpanTimes {
    next: AtomicU64,
    names: Mutex<HashMap<u64, &'static str>>,
    entered: Mutex<HashMap<u64, Instant>>,
    totals: Arc<Mutex<HashMap<&'static str, Duration>>>,
}

impl Subscriber for SpanTimes {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.names.lock().unwrap().insert(id, span.metadata().name());
        Id::from_u64(id)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, _: &Event<'_>) {}
    fn enter(&self, span: &Id) {
        self.entered.lock().unwrap().insert(span.into_u64(), Instant::now());
    }
    fn exit(&self, span: &Id) {
        let id = span.into_u64();
        let Some(start) = self.entered.lock().unwrap().remove(&id) else { return };
        let name = self.names.lock().unwrap()[&id];
        *self.totals.lock().unwrap().entry(name).or_default() += start.elapsed();
    }
    fn try_close(&self, span: Id) -> bool {
        self.names.lock().unwrap().remove(&span.into_u64());
        true
    }
}

const PAGES: [&str; 10] = [
    "stories-400",
    "statement",
    "marketing",
    "digest",
    "responsive",
    "reply-chain",
    "stories-40",
    "photos",
    "nested",
    "mixed",
];

/// The median and the fastest.
fn median_min(mut v: Vec<Duration>) -> (Duration, Duration) {
    v.sort();
    (v[v.len() / 2], v[0])
}

fn ms(d: Duration) -> String {
    format!("{:.2}", d.as_secs_f64() * 1000.0)
}

fn main() {
    let mut runs = 15;
    let mut dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/perf").to_string();
    let mut profile: Option<f64> = None;
    let mut names: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--runs" => runs = args.next().and_then(|n| n.parse().ok()).expect("--runs N"),
            "--dir" => dir = args.next().expect("--dir DIR"),
            "--profile" => profile = args.next().and_then(|n| n.parse().ok()),
            _ => names.push(a),
        }
    }
    if names.is_empty() {
        names = PAGES.iter().map(|s| s.to_string()).collect();
    }
    let pages: Vec<(String, String)> = names
        .iter()
        .map(|n| {
            let path = format!("{dir}/{n}.html");
            (n.clone(), std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")))
        })
        .collect();
    if let Some(secs) = profile {
        let until = Instant::now() + Duration::from_secs_f64(secs);
        let mut n = 0;
        while Instant::now() < until {
            std::hint::black_box(simplehtml::normalize(&pages[0].1));
            n += 1;
        }
        println!("normalized {} {n} times", pages[0].0);
        return;
    }
    let totals = Arc::new(Mutex::new(HashMap::new()));
    let subscriber = SpanTimes { totals: totals.clone(), ..Default::default() };
    tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
    println!("{runs} runs, in ms\n");
    println!(
        "| page | normalize (median) | cascade (median) | normalize (fastest) | cascade (fastest) | nodes |"
    );
    println!("|---|---:|---:|---:|---:|---:|");
    for (name, html) in &pages {
        let mut whole = Vec::new();
        let mut cascade = Vec::new();
        let mut nodes = 0;
        // One run to warm up, not counted.
        for run in 0..=runs {
            totals.lock().unwrap().clear();
            let start = Instant::now();
            let doc = std::hint::black_box(simplehtml::normalize(html));
            let took = start.elapsed();
            nodes = doc.nodes.len();
            if run > 0 {
                whole.push(took);
                cascade.push(totals.lock().unwrap().get("normalize.cascade").copied().unwrap_or_default());
            }
        }
        let (whole, whole_min) = median_min(whole);
        let (cascade, cascade_min) = median_min(cascade);
        println!(
            "| {name} | {} | {} | {} | {} | {nodes} |",
            ms(whole),
            ms(cascade),
            ms(whole_min),
            ms(cascade_min)
        );
    }
}
