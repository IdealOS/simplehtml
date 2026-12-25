# HTML renderer roadmap: features, performance, and testing

Snapshot as of 2026-12-22. The original plan is finished: every milestone and feature phase in its epic ([m7#447](https://github.com/IdealOS/m7/issues/447)) is closed. This page records what was built, the rules that still hold, and what is open. Update it when the plan changes.

Issue numbers written `m7#N` are in [IdealOS/m7](https://github.com/IdealOS/m7), where the renderer grew up; `#N` are in this repository.

## Status

| Step | What it brought | State |
| --- | --- | --- |
| M1. Safety net ([m7#448](https://github.com/IdealOS/m7/issues/448)) | Depth guard, fuel, contained panics, work counters, the dropped-feature census | Done 2026-12-10 |
| M2. Baseline ([m7#454](https://github.com/IdealOS/m7/issues/454)) | Chromium layout references, the real-world corpus, pixel snapshots, fuzzing, CI performance gates | Done 2026-12-11 |
| M3. Fast resize ([m7#465](https://github.com/IdealOS/m7/issues/465)) | Layout under 2 ms a frame on the Pi 4 while a window is dragged | Done 2026-12-11 |
| Threads research ([m7#480](https://github.com/IdealOS/m7/issues/480)) | Measuring a new page's words on threads; the other ideas dropped, with numbers | Done 2026-12-20 |
| Phase 1. Email fidelity ([m7#474](https://github.com/IdealOS/m7/issues/474)) | Floats, `overflow-wrap` and `word-break`, height limits, background pictures, text decoration colours and styles | Done 2026-12-12 |
| Phase 2. Text quality ([m7#475](https://github.com/IdealOS/m7/issues/475)) | Unicode line breaking, soft hyphens, bidi, ellipsis, better `justify`, metric-compatible fonts | Done 2026-12-12 |
| Phase 3. Help, docs and app layouts ([m7#476](https://github.com/IdealOS/m7/issues/476)) | Content profiles, flexbox, grid, positioning, shadows, gradients, `details`, `:hover` and `:focus` | Done 2026-12-20 |
| Phase 4. Embedding and interaction ([m7#477](https://github.com/IdealOS/m7/issues/477)) | Versioned embedding API, host elements, invoker commands, dialogs and popovers, forms, lazy pictures | Done 2026-12-20 |
| Its own repository and crates ([m7#992](https://github.com/IdealOS/m7/issues/992)) | This repository, its examples, and 0.1.0 of the four library crates on crates.io | Done 2026-12-19 |
| Layout differences from Chrome ([m7#534](https://github.com/IdealOS/m7/issues/534)) | Every Ahem page matches Chrome | Done 2026-12-22 |

`main` is ahead of the published 0.1.0: most of the first-party CSS in Phase 3, all of the interaction in Phase 4, the faster cascade and the Chrome layout fixes came after it.

## Open

Known work that has an issue. The order here isn't a priority.

**In this repository**, all found by fuzzing:

- Odd trees at a 1 px wide view: a box far outside the page ([#7](https://github.com/IdealOS/simplehtml/issues/7)), running out of fuel ([#8](https://github.com/IdealOS/simplehtml/issues/8), [#24](https://github.com/IdealOS/simplehtml/issues/24)), and a width just below zero ([#25](https://github.com/IdealOS/simplehtml/issues/25)).
- Three earlier findings of the same kinds are still filed in m7 ([m7#832](https://github.com/IdealOS/m7/issues/832), [m7#921](https://github.com/IdealOS/m7/issues/921), [m7#970](https://github.com/IdealOS/m7/issues/970)).

**In IdealOS:**

- Inline SVG and SVG pictures ([m7#1033](https://github.com/IdealOS/m7/issues/1033)). Today `<svg>` is dropped and only its label is shown.
- Optional: what gradients and shadows cost on the Pi's GPU ([m7#1073](https://github.com/IdealOS/m7/issues/1073)), and box shadows that its compositor draws lighter than browsers do ([m7#1074](https://github.com/IdealOS/m7/issues/1074)).

**Without an issue:**

- 1,067 of the 1,681 web-platform-tests pages match Chrome. The rest are listed with their first difference in `simplehtml/tests/wpt/*/expectations.txt`; lists and inline layout match least often.
- The largest test newsletter (400 stories) still takes longer to normalize than the budget (see [Performance](#performance)).

## Where the renderer is today

[Web compatibility](compatibility.md) has tables of what's supported, feature by feature, and of how layout compares with Chrome's.

The work comes in two stages. `normalize` parses with html5ever, keeps a whitelist of elements and CSS properties, resolves the cascade per media-query width band, and emits a bounded `Doc`. It can run in a sandboxed process; IdealOS does this for mail and feeds. `layout` takes a `Doc`, a width and a `Measure` trait, and returns paints, link areas, anchors and an accessibility tree. The embedder draws the paints. `simplehtml-paint` draws them on the CPU, and IdealOS's compositor draws them on the GPU.

| Limit | Untrusted | Web | First-party |
| --- | --- | --- | --- |
| Nodes | 20,000 | 20,000 | 50,000 |
| Table cells | 10,000 | 10,000 | 20,000 |
| Text | 512 KB | 512 KB | 2 MB |
| Links | 2,000 | 2,000 | 5,000 |
| Styles | 4,000 | 4,000 | 8,000 |
| Depth | 64 | 64 | 64 |
| Width bands (the ranges between `@media` breakpoints) | 4 | 16 | 4 |

**In every page**: block flow with margin collapsing, inline text with Unicode line breaking and bidi, inline-block, floats and `clear`, images (with `srcset` and `<picture>`), lists, tables (auto and fixed column widths, spans, collapsed borders, right to left), borders and rounded corners, background colours and pictures, `box-sizing`, height limits, opacity, white-space modes, the text properties email uses, `details`, media queries, and an accessibility tree.

**In first-party and web pages**: flexbox, grid, `position: relative` and `absolute`, `box-shadow`, gradients, `aspect-ratio` and `object-fit`.

**In first-party pages only**: `:hover` and `:focus`, host elements, forms, and buttons that open dialogs and popovers or send commands to the app. In untrusted pages, `display: flex` and `grid` are laid out as blocks.

**Left out of flexbox and grid**: `order` and baseline alignment in both; `align-content` and wrapped columns in flexbox; named lines in `repeat()`, `grid-auto-flow: column` and `dense`, `justify-content`, `align-content`, auto margins and subgrids in grid.

**Left out everywhere, by design**: JavaScript, `position: fixed`, animations, and fetching web fonts.

## Embedders and content profiles

| Embedder | Content | Trust |
| --- | --- | --- |
| Mail | Email HTML | Untrusted |
| Feeds | Article HTML from feeds | Untrusted |
| App store | Store pages and listings | First-party layout, untrusted descriptions |
| Help | Help pages shipped with the OS | First-party |
| Editor | Markdown preview of the user's notes | First-party (generated from the user's Markdown) |
| This repository's examples | A help viewer, a Markdown preview, a small browser and an HTML-to-PNG tool | Either |

**Three profiles, one engine.** The profile is an option to `normalize`, not a second renderer:

- **Untrusted** (email, feeds, store descriptions): the smaller whitelist and limits. A layout feature is allowed here only once the fuzzers cover it.
- **First-party** (store, help, system screens): the same pipeline and tree, with more CSS, interaction and higher limits. Still no JavaScript.
- **Web** (a page from the web shown as a page of its own, as in the browser example): the first-party CSS with the untrusted limits, and none of what reaches outside the page (commands, host elements of its own, link schemes) or `:hover` and `:focus`. Its forms are kept with the web address each would be sent to, their fields and submit buttons as host elements for the embedder to draw; the embedder decides whether to send one.
- **Mixed pages**: a store page is a first-party template with an untrusted description inside it. The profile applies per subtree, so the description keeps the untrusted rules.

The profiles share one layout engine, so the correctness tests, fuzzers and benchmarks cover all of them.

**The embedding API.** Apps on IdealOS reach the renderer through the SDK's versioned `html` node, described in m7's [`docs/html-embedding.md`](https://github.com/IdealOS/m7/blob/main/docs/html-embedding.md). Text selection, find in page and lazy pictures live there, on top of what layout returns. In Rust, [PAINT.md](../simplehtml/PAINT.md) is the contract for painters.

**Interaction is declarative**, using the standard [Invoker Commands API](https://developer.mozilla.org/en-US/docs/Web/API/Invoker_Commands_API): a `button` with `commandfor` and `command`. The renderer handles the built-in commands for `dialog` and `popover` itself. Custom `--name` commands, which on the web fire an event for script, go to the embedding app instead. The same markup still works in a browser.

## Choosing features

Pick features by what real messages lose, not by the CSS spec. `normalize` can count what it drops (the **census**: property name, value class, element). `cargo run --bin html-census` ranks that over the corpus. IdealOS's Mail also keeps a counts-only tally over arriving mail ([m7#799](https://github.com/IdealOS/m7/issues/799)). Re-run the census each quarter; it is the backlog.

**Built-in fonts instead of web fonts.** `simplehtml-fonts` ships open-licensed fonts whose glyph widths match the ones email asks for, so lines break where the sender saw them. The first name in a `font-family` list that has a face wins, as in a browser.

| Email asks for | Drawn with |
| --- | --- |
| Arial, Helvetica | Liberation Sans |
| Times, Times New Roman | Liberation Serif |
| Courier, Courier New | Liberation Mono |
| Georgia | Gelasio |
| Calibri | Carlito |
| Cambria | Caladea |

The census decides whether other names (Verdana first) earn a slot.

**Tree format compatibility.** Embedders may store normalized trees, as IdealOS's Mail does, and `Doc::validate` refuses one whose `version` differs from `VERSION` (still 1). Two rules keep stored trees readable:

- Additive fields get a serde default so old trees still load, and do not bump `VERSION`.
- A breaking change bumps `VERSION`, and embedders must normalize again from the stored HTML. `tests/compat.rs` loads checked-in version-1 trees on every change.

## Performance

Budgets are for the Pi 4. The measurements come from the issues and pull requests linked here.

| Scenario | Budget | Measured |
| --- | --- | --- |
| Layout in a live resize frame | under 2 ms | at most 1.4 ms on any test page ([m7#480](https://github.com/IdealOS/m7/issues/480)) |
| First layout, typical email | under 50 ms | 29 ms for a word-heavy advertising email, before words were measured on threads ([m7#480](https://github.com/IdealOS/m7/issues/480)) |
| First layout, 400-story newsletter | under 300 ms | about 17 ms, laying out the first screens only ([m7#1045](https://github.com/IdealOS/m7/issues/1045)) |
| Normalize, per feed item | under 20 ms | 11 ms on a 150-row statement; **28 to 32 ms** on the 400-story newsletter, down from about 172 ms ([#41](https://github.com/IdealOS/simplehtml/pull/41)) |
| Scroll frame | no layout, no shaping | no layout |

A whole resize frame in Mail took about 25 ms when M3 closed. The rest of that time is the window's widgets and the GPU, not this renderer, so the original goal of 16 ms for the whole frame moved to m7.

What makes it fast: intrinsic widths, word widths, and the layouts of table cells and inline-blocks are kept between widths; a live resize lays out only down to a line below the view; `layout::words` lists a page's words so a host can measure them on threads first; and `normalize` shares the cascade between like elements.

**Rules for every performance change**: keep tables to two passes (measure, then place), show the counters before and after in the pull request, keep the corpus dumps byte-identical (a performance change must not change layout), and extend the cache oracle if the change adds a cache.

## Correctness testing

Chromium is the reference for what "correct" means. All references are checked in, so `cargo test` needs no browser.

| Level | What it checks | Where |
| --- | --- | --- |
| 1. Unit tests | One property or element at a time | `tests/layout.rs`, `normalize.rs`, `a11y.rs` and others |
| 2. Text dumps | Tree, layout and accessibility tree of 223 corpus pages at 360, 600 and 900 px | `tests/corpus.rs` |
| 3. Chromium layout boxes | Every element's box and line box, to within 1 px, with the Ahem font | `tests/ahem.rs`: 36 pages, all matching |
| 3b. Web-platform-tests | The same comparison over 1,681 CSS 2.1 pages, with pass counts and scores that can only go up | `tests/wpt.rs` |
| 4. Pixels | Corpus snapshots, golden pictures, and pages compared with Chrome's drawing | `simplehtml-paint/tests`; m7 has its own for its GPU painter |
| 5. Invariants and oracles | Finite boxes, deterministic layout, exact JSON round trips, and the cache oracle | `tests/invariants.rs`, over every corpus page |

The **cache oracle** lays a page out through a random run of widths with its caches kept, and expects exactly what a fresh layout gives at each width. It guards every cache.

The **corpus** is split by embedder (`mail`, `feeds`, `help`, `store`, `editor`). It holds only openly licensed or public pages, each with its source and licence. Mail from anyone's mailbox never goes in; see the [corpus README](../simplehtml/tests/corpus/README.md).

## Robustness: crashes and hangs

No page may crash or hang its embedder. Work is bounded in code, so a bug becomes a bad layout, and fuzzing looks for the bugs first.

- **Depth guard.** Layout stops descending at `MAX_DEPTH`. A stack overflow can't be caught, so this is the only defence against runaway recursion.
- **Fuel.** Each layout gets work in proportion to its tree. When that runs out, layout stops, returns what it has, and sets `Layout::truncated`.
- **Contained panics.** This is the embedder's part. IdealOS's compositor falls back to the page's text.

There are six cargo-fuzz targets: `normalize` (any bytes), `css`, `layout_doc` (any tree within the limits), `email` (HTML from a grammar), `web` (the same with flexbox, grid and positioning) and `resize` (a page through random widths). Each runs for a minute on every pull request and for an hour every night, with its corpus kept between nights. A nightly crash files an issue labelled `fuzzing`. Every fixed finding becomes a test in `tests/regressions/`.

To try real mail without committing it, m7 has `make html-replay ARGS=DIR`, which lists any message that panics, runs out of fuel or is slow.

## Benchmarks and CI regression detection

Pull requests are gated only on measurements that repeat from run to run. Wall-clock time is used only where the hardware is stable.

| Tier | Runs | Measures | Gate |
| --- | --- | --- | --- |
| 1. Work counters | Every pull request, in `cargo test` | Layout's work and allocations per corpus page (`NAME.stats`) | Fails on any change until the snapshot is updated |
| 1. Memory | Every pull request, in `cargo test` | The most bytes held while reading, laying out and resizing each corpus page, and those its tree and layout keep (`tests/memory.txt`); the sizes of `Style` and `Node` | Fails on 2% more for a page, or 0.5% for all of them, until the table is updated |
| 2. Instruction counts | Every pull request, the `bench` job | Normalize, first layout and resize per page, and a feed batch, under Valgrind | Fails above +3% on any benchmark |
| 3. Pi nightly | Every night, in m7 | `html-bench` medians and peak memory on a Pi 4, [charted](https://idealos.github.io/m7/metrics/) | Opens an m7 issue when a number moves more than 10% from its 7-night median |

The Pi nightly measures the simplehtml commit m7 is pinned to, so a change here shows there only after m7 moves its pin.

## How a change lands

[CONTRIBUTING.md](../CONTRIBUTING.md) has the rules every pull request follows. For a feature, in order:

1. Say how many corpus pages use it, from the census.
2. Add small pages under `tests/ahem/` with Chromium box references, marked `fail` first.
3. Implement it in `normalize` (whitelist, cascade) and `layout`, with unit tests. Decide which profiles get it.
4. Flip the pages to `pass`. Review the dump and pixel diffs on existing pages, and update them.
5. Show the counter and instruction-count changes. Any rise needs a reason.
6. Add a grammar rule for the feature to the `email` fuzzer and run it locally for 10 minutes.
7. Check that stored trees still load (serde defaults, or a version bump).
