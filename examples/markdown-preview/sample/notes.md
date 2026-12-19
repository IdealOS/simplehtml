# Release notes

The preview draws this file again **every time it's saved**. Try it: open
it in an editor beside the window, change a line and save.

> Markdown becomes HTML with pulldown-cmark, then simplehtml lays it out
> and draws it, all on the CPU.

## What's new

| Area | Change | Status |
|---|---|---|
| Layout | Flex rows wrap | Done |
| Paint | Disclosure triangles | Done |
| Examples | Markdown preview | In review |

- [x] Tables, lists and quotes
- [x] Code, inline and in blocks
- [ ] Math (not planned)

```rust
let html = simplehtml_viewer::markdown(&text);
let doc = simplehtml::normalize_first_party(&html);
```

![Hills at sunrise](hills.png)

See [the README](../README.md) for its keys.
