# simplehtml

A small, bounded HTML renderer for content you don't trust, such as email.
It turns HTML into a tree with computed styles, lays the tree out at any
width, and draws it. It runs no JavaScript and fetches nothing unless you
let it.

It was written for [IdealOS](https://github.com/IdealOS/m7), which shows
mail, feed items, help pages and app store listings with it.

## The crates

| Crate | What it is |
|---|---|
| [`simplehtml`](simplehtml/) | The renderer. It normalizes HTML into a bounded tree, lays it out, and returns draw commands (see [PAINT.md](simplehtml/PAINT.md)). |
| [`simplehtml-paint`](simplehtml-paint/) | A CPU painter. It measures text for layout and draws the commands into pixels, with tiny-skia and cosmic-text. |
| [`simplehtml-fonts`](simplehtml-fonts/) | Fonts metric-compatible with Arial, Times, Courier, Calibri, Cambria and Georgia, under the OFL. |
| [`simplehtml-pictures`](simplehtml-pictures/) | A picture loader: `data:` URLs, email attachments, local files and, if you allow it, the web. |
| [`examples/html2png`](examples/html2png/) | A command-line tool that draws an HTML file, a web page or an `.eml` email to a PNG. |
| [`examples/help-viewer`](examples/help-viewer/) | A help viewer: a folder of HTML and Markdown pages with contents, find, search and dark mode. |
| [`examples/markdown-preview`](examples/markdown-preview/) | A live Markdown preview, drawn again whenever the file is saved, or written to a PNG. |
| [`examples/browser`](examples/browser/) | A small web browser: pages fetched off the window's thread, links, history, find and pictures. |
| [`examples/viewer`](examples/viewer/) | What the windowed examples share: a scrolling page pane and a window. |

```sh
cargo run --release -p html2png -- newsletter.eml
```

## Tests

`cargo test --workspace` runs:

- layout dumps of a corpus of real email, feeds and help pages;
- comparisons with Chromium's layout of the same pages, and of a subset of
  the web-platform-tests;
- Ahem font references;
- fuzz-found regressions;
- the painter's golden pictures and corpus snapshots.

CI also fuzzes each target for a minute, and gates pull requests on
instruction counts measured under Valgrind. A pull request fails when any
count is more than 3% above its base's.

[docs/compatibility.md](docs/compatibility.md) says how close its layout is to
Chrome's, and which HTML and CSS it supports.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the rules every pull request
follows, and [docs/roadmap.md](docs/roadmap.md) for where the renderer is
going.

## Licence

The code is MIT or Apache-2.0, at your option. The fonts in
`simplehtml-fonts/fonts` are under the SIL Open Font License 1.1. Each
corpus page's source and licence are in its directory's `SOURCES.tsv`.
