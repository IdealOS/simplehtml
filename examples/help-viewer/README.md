# help-viewer

A help or docs viewer built on simplehtml, doing the job simplehtml does for
IdealOS's Help: a folder of HTML and Markdown pages in a window.

```sh
cargo run -p help-viewer                 # the example docs in docs/
cargo run -p help-viewer -- path/to/docs # your own folder
```

- **Pages:** `.html`, `.htm` and `.md` files (Markdown through
  pulldown-cmark), all first-party: their pictures load from the folder, as
  relative paths.
- **Contents:** down the left, from a `toc` file (one `path | Title` a
  line, indented two spaces a level) or, without one, every page in the
  folder.
- **Getting around:** links between pages, with `#fragment` jumps; back and
  forward (Cmd-[ and Cmd-]); Tab and Enter; the wheel and the keys.
- **Find and search:** Cmd-F finds in the page, Cmd-K searches every page.
- **Dark mode:** Cmd-D turns the light pages dark, with
  `simplehtml::theme`.
- **Links to the program:** `app:` and `settings:` links are handed to a
  callback (`help::Schemes`), as IdealOS's Help opens an app or a Settings
  pane. This example only says what it would open.

The bar and the contents are simplehtml pages too, made again when they
change, with `nav:` links for their buttons.

`--png FILE` draws the window to a PNG instead of opening it, with
`--page`, `--find`, `--search` and `--dark` to set it up. Run with `--help`
for every option.

The window code it shares with the other windowed examples is in
[`../viewer`](../viewer): a `Pane` that shows one page (scrolling, links,
focus, `<details>`, find, dark mode) and a winit and softbuffer window.
