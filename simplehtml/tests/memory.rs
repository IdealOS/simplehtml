//! Memory: for each corpus page (`common::pages`), the most that reading it,
//! laying it out and resizing it hold at once, and what they leave held,
//! compared with `tests/memory.txt`.
//!
//! Growth fails: a page may take [`SLACK`] more than its line says, and all of
//! them together [`SLACK_IN_ALL`]. So does a large drop, so that the table is
//! brought down and later growth can't hide under it. Sizes differ slightly
//! between machines (a hash table's room depends on the CPU), so they aren't
//! compared exactly. `UPDATE_DUMPS=1 cargo test -p simplehtml --test memory`
//! rewrites the table; a PR that raises it says why.

mod common;

use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use simplehtml::layout::{FixedMeasure, Intrinsics, fitting_width, layout, layout_in_view};

/// How far a page's size may be from its line: this part of it, and a KiB.
const SLACK: f64 = 0.02;
/// How far all the pages' may be.
const SLACK_IN_ALL: f64 = 0.005;

/// Adds up the bytes this thread holds, so tests running at once on other
/// threads don't add to each other's.
struct Weighing;

thread_local! {
    static HELD: Cell<isize> = const { Cell::new(0) };
    static MOST: Cell<isize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Weighing {
    unsafe fn alloc(&self, layout: AllocLayout) -> *mut u8 {
        add(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: AllocLayout) -> *mut u8 {
        add(layout.size() as isize);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: AllocLayout, new_size: usize) -> *mut u8 {
        add(new_size as isize - layout.size() as isize);
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: AllocLayout) {
        add(-(layout.size() as isize));
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn add(bytes: isize) {
    // `try_with`: the thread's counters may be gone as it exits.
    let _ = HELD.try_with(|held| {
        held.set(held.get() + bytes);
        let _ = MOST.try_with(|most| most.set(most.get().max(held.get())));
    });
}

#[global_allocator]
static WEIGHING: Weighing = Weighing;

/// What `f` returns, the most bytes it held at once, and those it left held.
fn weighed<T>(f: impl FnOnce() -> T) -> (T, f64, f64) {
    let before = HELD.with(Cell::get);
    MOST.with(|m| m.set(before));
    let out = f();
    let kib = |bytes: isize| (bytes - before) as f64 / 1024.0;
    (out, kib(MOST.with(Cell::get)), kib(HELD.with(Cell::get)))
}

/// The table's columns, in KiB.
const COLUMNS: [&str; 5] = ["read", "tree", "lay out", "layout", "resize"];

/// The most held while reading a page, its tree, the most held while laying
/// it out, that layout, and the most a frame of a resize adds.
fn sizes(page: &common::Page) -> [f64; 5] {
    let (read, tree) = match &page.html {
        Some(html) => {
            let (_doc, most, left) = weighed(|| common::normalize_page(html, page.doc.profile));
            (most, left)
        }
        None => {
            let (_doc, _, left) = weighed(|| page.doc.clone());
            (0.0, left)
        }
    };
    let (_laid_out, laying_out, laid_out) =
        weighed(|| layout(&page.doc, 600.0, &mut FixedMeasure, &|_| None));
    let mut kept = Intrinsics::default();
    let mut show = |view: f32| {
        let at = fitting_width(&page.doc, view, &mut FixedMeasure, &|_| None, &mut kept);
        layout_in_view(&page.doc, at, view, &mut FixedMeasure, &|_| None, &mut kept)
    };
    drop(show(600.0));
    drop(show(595.0));
    let (_resized, resizing, _) = weighed(|| show(590.0));
    [read, tree, laying_out, laid_out, resizing]
}

fn table(rows: &BTreeMap<String, [f64; 5]>) -> String {
    let mut out = String::from("# KiB held, by page: see tests/memory.rs\n");
    let _ = write!(out, "{:<46}", "page");
    COLUMNS.iter().for_each(|c| write!(out, "{c:>10}").unwrap());
    out.push('\n');
    for (name, sizes) in rows {
        let _ = write!(out, "{name:<46}");
        sizes.iter().for_each(|s| write!(out, "{s:>10.1}").unwrap());
        out.push('\n');
    }
    out
}

fn read_table(text: &str) -> BTreeMap<String, [f64; 5]> {
    let row = |line: &str| {
        let mut words = line.split_whitespace();
        let name = words.next()?.to_string();
        let sizes: Vec<f64> = words.map_while(|w| w.parse().ok()).collect();
        Some((name, sizes.try_into().ok()?))
    };
    text.lines().filter_map(row).collect()
}

fn total(rows: &BTreeMap<String, [f64; 5]>) -> [f64; 5] {
    std::array::from_fn(|i| rows.values().map(|r| r[i]).sum())
}

/// Every element of a tree has one of each, so a field more in them is paid for
/// on every page. Lower these when they shrink.
#[test]
#[cfg(target_pointer_width = "64")]
fn styles_and_nodes_stay_small() {
    use simplehtml::Node;
    use simplehtml::style::Style;
    assert_eq!((size_of::<Style>(), size_of::<Node>()), (528, 208));
}

#[test]
fn pages_take_no_more_memory() {
    let pages = common::pages();
    assert!(!pages.is_empty());
    // What's set up once a run (statics, interned names) isn't counted
    // against whichever page comes first.
    sizes(&pages[0]);
    let now: BTreeMap<_, _> = pages.iter().map(|p| (p.name.clone(), sizes(p))).collect();
    let path = common::tests_dir().join("memory.txt");
    if std::env::var_os("UPDATE_DUMPS").is_some() {
        std::fs::write(&path, table(&now)).unwrap();
        return;
    }
    let old = read_table(&std::fs::read_to_string(&path).unwrap_or_default());
    let mut wrong = Vec::new();
    let mut compare = |name: &str, was: &[f64; 5], is: &[f64; 5], slack: f64| {
        for ((column, was), is) in COLUMNS.iter().zip(was).zip(is) {
            if (is - was).abs() > was * slack + 1.0 {
                let change = (is / was - 1.0) * 100.0;
                wrong.push(format!("{name}: {column}: {was:.1} KiB is now {is:.1} ({change:+.1}%)"));
            }
        }
    };
    compare("all pages", &total(&old), &total(&now), SLACK_IN_ALL);
    for (name, is) in &now {
        compare(name, old.get(name).unwrap_or(&[0.0; 5]), is, SLACK);
    }
    wrong.extend(old.keys().filter(|n| !now.contains_key(*n)).map(|n| format!("{n}: gone")));
    assert!(
        wrong.is_empty(),
        "memory differs (UPDATE_DUMPS=1 to rewrite tests/memory.txt, and say why in the PR):\n{}",
        wrong.join("\n")
    );
}
