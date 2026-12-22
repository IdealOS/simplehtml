# browser

A small web browser built on simplehtml, to show it embedded in an
interactive program. It's a demo: it runs no JavaScript and sends no
forms, so much of today's web looks plainer than in a full browser.

```sh
cargo run --release -p browser                    # the start page
cargo run --release -p browser -- https://example.com/
```

## Screenshots

Real pages, as the browser drew them on December 22, 2026. Pages like these,
mostly text, tables and pictures, suit it best.

| | |
|---|---|
| [![The OpenBSD home page, with its sidebar and banner](screenshots/openbsd.png)](screenshots/openbsd.png) [openbsd.org](https://www.openbsd.org/) | [![Hacker News on the day Rust 1.0 came out](screenshots/hacker-news.png)](screenshots/hacker-news.png) [Hacker News, May 15, 2015](https://news.ycombinator.com/front?day=2015-05-15) |
| [![The contents and peacock cover of Pride and Prejudice](screenshots/gutenberg.png)](screenshots/gutenberg.png) [*Pride and Prejudice* at Project Gutenberg](https://www.gutenberg.org/files/1342/1342-h/1342-h.htm) | [![The CSS 2 box model chapter in dark mode, with matches for "margin" highlighted](screenshots/css-spec-dark.png)](screenshots/css-spec-dark.png) [The CSS 2 specification](https://www.w3.org/TR/CSS2/box.html), in dark mode, finding "margin" |

Each was made with `--png`, such as:

```sh
cargo run --release -p browser -- --dark --find margin --scale 1.5 \
  --png css-spec-dark.png https://www.w3.org/TR/CSS2/box.html
```

## How it works

- **Fetching off the window's thread:** each page is fetched with ureq, read
  and normalized on a thread of its own, which then loads its pictures and
  wakes the window (`fetch.rs`). A slow, huge or hostile page can't freeze
  the window, and a newer request makes an older one's reply stale.
- **Style sheets:** a web page's `<link rel="stylesheet">`s for the screen
  are fetched at once, on threads of their own, before it's normalized, and
  each goes in a `<style>` where its link was, so the cascade keeps their
  order. At most 16, each at most 1 MB and 10 seconds; one that fails, is
  too big or isn't CSS is left out. `@import`s aren't followed.
- **Addresses:** redirects are followed, and the bar shows where they
  ended. Relative links and pictures resolve against the page's address.
  Cmd-L types an address (`example.com` becomes `https://example.com`).
- **History:** back and forward (Cmd-[ and Cmd-], or the buttons) come
  back to where the page was scrolled. `#anchor` links jump without
  fetching.
- **Reading:** scrolling with the wheel and keys, live resize, links (click,
  hover with the address in the status line, Tab and Enter with a focus
  ring), find in page (Cmd-F), and pictures through `simplehtml-pictures`'
  loader.
- **Dark mode:** Cmd-D turns pages dark too, with `simplehtml::theme`.
- **`--png FILE`:** loads the page, draws the window to a PNG and quits.

Pages from the web are `Profile::Web`: laid out with flexbox, grid and
positioning, and otherwise as limited as mail is. The start page and error
pages are the browser's own. The window code is shared with the other
examples, in [`../viewer`](../viewer).
