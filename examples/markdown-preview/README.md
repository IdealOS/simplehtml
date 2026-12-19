# markdown-preview

A live Markdown preview built on simplehtml: a `.md` file in a window, drawn
again whenever it's saved.

```sh
cargo run --release -p markdown-preview -- examples/markdown-preview/sample/notes.md
cargo run --release -p markdown-preview -- notes.md --png notes.png
```

- Markdown becomes HTML with pulldown-cmark (tables, task lists,
  strikethrough, footnotes) and a small stylesheet that looks like the
  IdealOS Editor's preview, from `simplehtml_viewer::markdown`.
- A thread looks at the file four times a second and wakes the window when
  it changes; the page is read again where it was scrolled to.
- Pictures load from beside the file. Links to other `.md` files open them
  (Cmd-[ goes back), `#links` jump, and web links are only printed.
- Cmd-F finds, Cmd-D is dark mode, Cmd-R reads the file again.
- `--png OUT` writes the whole page to a PNG and quits.
