# Writing help pages

A help folder holds `.html`, `.htm` and `.md` pages, with their pictures
beside them. Markdown is turned into HTML with pulldown-cmark, with
tables, task lists, footnotes and ~~strikethrough~~.

## The toc file

A file named `toc` at the top of the folder gives the contents: one page a
line, its path, then `|` and its title. Indent a line two spaces a level to
put a page under the one before.

```
index.md | Welcome
writing/pages.md | Writing help pages
  writing/links.md | Links to the program
```

Without a `toc`, every page in the folder is listed, sorted by path and
titled by its `<title>` or first heading.

## Links

- A link to another page is its path from this one: [back to the start](../index.md).
- Add `#name` to jump to a heading or an `id`: [the toc file](#the-toc-file).
- Links to the web are shown but not followed.

## What a page may use

- [x] Headings, lists, tables, code
- [x] `<details>`, flex rows, figures
- [ ] Scripts and forms: never
