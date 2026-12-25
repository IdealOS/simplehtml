# Web compatibility

How simplehtml's layout compares with Chrome's, and which HTML and CSS it
supports. simplehtml is a small renderer for email, articles and an app's own
pages, not a browser: a page that relies on JavaScript or recent CSS won't
look as it does in one. What's planned is in [the roadmap](roadmap.md).

## Layout compared with Chrome

Tests from [web-platform-tests](https://github.com/web-platform-tests/wpt),
laid out by simplehtml and compared with Chrome's layout of the same page. A
page matches when every box is within 1 px of Chrome's, so one small offset
fails the whole page. The other two columns count the boxes and lines
themselves.

<!-- wpt: written by UPDATE_WPT=1 cargo test -p simplehtml --test wpt -->

| area | pages matching | boxes and lines the right size | in the right place |
|---|---:|---:|---:|
| block | 278 of 434 (64.1%) | 3389 of 3640 (93.1%) | 3210 (88.2%) |
| inline | 27 of 55 (49.1%) | 492 of 546 (90.1%) | 434 (79.5%) |
| lists | 17 of 64 (26.6%) | 335 of 666 (50.3%) | 304 (45.6%) |
| margin-collapse | 21 of 32 (65.6%) | 456 of 503 (90.7%) | 439 (87.3%) |
| margin-padding | 369 of 492 (75.0%) | 3694 of 3912 (94.4%) | 3695 (94.5%) |
| tables | 361 of 604 (59.8%) | 10848 of 12212 (88.8%) | 10194 (83.5%) |
| **all** | **1073 of 1681 (63.8%)** | **19214 of 21479 (89.5%)** | **18276 (85.1%)** |

<!-- /wpt -->

This isn't a score for the whole web. The tests are the CSS 2.1 ones that use
only what simplehtml supports ([how they're chosen](../simplehtml/tests/wpt/README.md)).
Newer CSS, such as grid and positioning, is compared with Chrome on small pages
of our own ([`tests/ahem`](../simplehtml/tests/ahem/README.md)).

## Features

**Untrusted** pages are mail, feeds and anything else from outside.
**First-party** pages ship with an app (`Profile::FirstParty`). "Partly" is
explained in the notes.

**Web pages** (`Profile::Web`, as in the browser example) are as the
first-party column says under Layout and Painting, and as the untrusted one
says everywhere else.

### HTML

| Feature | Untrusted | First-party | Notes |
|---|---|---|---|
| Text, headings, lists, links, quotes | Yes | Yes | |
| Tables | Yes | Yes | Spans, collapsed borders, fixed and automatic columns |
| Pictures, `srcset`, `<picture>` | Yes | Yes | The host fetches and decodes them |
| `<details>` | Yes | Yes | |
| Forms | No | Partly | The host draws the fields. Password, file and some other fields are left out. A web page's forms name the address they'd be sent to, and the host sends them or not |
| `<dialog>`, `popover`, command buttons | No | Yes | Opened by `commandfor` and `command`, with no script |
| `<video>`, `<audio>`, `<iframe>` | Partly | Partly | A card that links to it |
| SVG in the page | Partly | Partly | simplehtml draws none. A web or first-party page's drawing is kept as a picture for the embedder to draw, where it asks (`Limits::inline_svg`): an SVG document with the text colour for `currentColor`, the `fill` the page's styles give its `svg` element, and its size. Otherwise only its `aria-label` is shown |
| MathML, image maps | No | No | |
| JavaScript, `<canvas>` | No | No | By design. A canvas shows its fallback content, and `<noscript>` its content |

### Layout

| Feature | Untrusted | First-party | Notes |
|---|---|---|---|
| Blocks, inline text, `inline-block` | Yes | Yes | |
| `float`, `clear` | Yes | Yes | |
| Widths, heights, `min-` and `max-`, `box-sizing` | Yes | Yes | Lengths, percentages and `calc()`. Not `min-content` or `fit-content` |
| `overflow` | Partly | Partly | Anything but `visible` clips. Nothing scrolls inside a page. A `max-height` cuts a box short when it clips or a box around it does; elsewhere its content is never cut |
| Flexbox | No | Partly | Not `order`, `align-content`, baseline alignment, wrapped columns or `wrap-reverse`. `inline-flex` is an inline block |
| Grid | No | Partly | With `grid-template-areas`, `grid-template`, `grid-area` and named lines (`[name]`, outside `repeat()`). Not `order`, `dense`, column flow or subgrids |
| `display: contents` | No | Partly | In a flex or grid container, its children are the container's items. Elsewhere it's an inline |
| `position: relative`, `absolute` | No | Yes | |
| `z-index` | No | Yes | On positioned boxes. One with a `z-index` keeps those inside it together. One under zero inside such a box is drawn over the box's content, not under it |
| `position: fixed`, `sticky` | No | No | `fixed` is left out by design |
| `aspect-ratio`, `object-fit` | No | Yes | |
| Multiple columns | No | No | |

### Text

| Feature | Untrusted | First-party | Notes |
|---|---|---|---|
| Font family, size, weight, style | Yes | Yes | A family is matched to a font the host has |
| Web fonts (`@font-face`) | No | No | By design |
| `line-height`, `letter-spacing`, `word-spacing`, `text-indent` | Yes | Yes | |
| `text-align`, `text-transform`, `white-space` | Yes | Yes | |
| `text-decoration` | Yes | Yes | Line, colour and style. Not thickness or offset |
| `text-overflow`, `overflow-wrap`, `word-break` | Yes | Yes | |
| `vertical-align` | Partly | Partly | Keywords, not lengths |
| Right-to-left and mixed text | Yes | Yes | |
| Soft hyphens | Yes | Yes | Not `hyphens: auto` |
| Vertical writing, `font-variant` | No | No | |

### Painting

| Feature | Untrusted | First-party | Notes |
|---|---|---|---|
| Colours | Partly | Partly | Names, hex, `rgb()` and `hsl()`. Not `oklch()` or `color-mix()` |
| Background colours and pictures | Yes | Yes | Of a background's layers, the first picture is drawn, with the colour |
| Linear and radial gradients | No | Yes | Repeating ones too. Not conic |
| Logical properties | Yes | Yes | `margin-`, `padding-`, `border-` and `inset-` with `inline`, `block` and their `-start` and `-end`; `inline-size`, `block-size` and their `min-` and `max-`; `border-start-start-radius` and the like. For horizontal writing only, by `direction`. `inset-` only where `position` is read |
| Borders and rounded corners | Partly | Partly | `double`, `groove` and the like are drawn solid. Not `border-image` |
| `box-shadow` | No | Yes | |
| `opacity` | Yes | Yes | |
| `outline`, `text-shadow` | No | No | |
| `mask-image`, `mask-size`, `mask-position`, `mask-repeat`, `mask` | No | Yes | For icons: a box with a background colour and a picture as its mask is drawn as that picture's shape in that colour (the first layer, by its alpha; a dark one turns light in a dark theme). What's in the box, and its border, aren't cut. One with a background picture or gradient of its own, or no colour, shows no background, rather than a solid one. `-webkit-` names too. `@supports` says yes |
| Transforms, filters, `clip-path` | No | No | |
| Animations and transitions | No | No | By design |

### Selectors, rules and values

| Feature | Untrusted | First-party | Notes |
|---|---|---|---|
| Type, class, id and attribute selectors, and every combinator | Yes | Yes | Not names with escapes, such as `.md\:flex` |
| `:first-child`, `:nth-child()`, `:last-of-type` and their kin, `:empty`, `:root` | Yes | Yes | Not `:nth-child(… of …)` |
| `:not()`, `:is()`, `:where()` | Yes | Yes | |
| `:hover`, `:focus`, `:focus-visible` | No | Partly | They change how a box is painted, not its layout. In `:not()` and its like no element is ever in one |
| `:link`, `:any-link` | Yes | Yes | `:visited` never matches, by design: a page can't learn where its reader has been |
| `:has()` | Yes | Yes | With `>`, `+` and `~` at its start. Not with `:hover` or `:focus` in it |
| Other pseudo-classes | No | No | `:checked` and `:disabled` go by the attribute |
| `::before`, `::after` | No | Partly | With `content` that's text: strings and `attr()`. A picture or a counter in it adds nothing, and neither do an icon font's private-use letters. Not on pictures or line breaks, and not `::marker` or the others. `:hover` doesn't restyle them |
| `@media` | Partly | Partly | `min-width`, `max-width` and ranges (`width >= 40em`), with `calc()`. Rules for dark mode aren't used |
| `@supports` | Yes | Yes | It answers for simplehtml, so a page's plainer rules are used where there are some |
| `@layer` | Yes | Yes | Not `@import`'s |
| Nested rules | Yes | Yes | With `&`, and `@media`, `@supports` and `@layer` in a rule. Not `@scope` |
| `@container`, `@import` | No | No | An embedder can fetch what a sheet imports and put it in its place |
| `px`, `pt`, `em`, `rem`, `%` and other fixed units | Yes | Yes | |
| `vw`, `vh` and their kin | Partly | Partly | `vw` is worked out for each of the page's width bands, from the narrowest view in it, so it changes in steps. In a width it's a share of the containing block. `vh` takes the view as 800 px high, and a `height` or `max-height` with one isn't read, as nothing scrolls inside a page |
| `var()` and custom properties | Yes | Yes | In style sheets and `style` attributes. Not `@property`. A declaration that uses one the page declares nowhere isn't read, as its sheet may be missing |
| `calc()`, `min()`, `max()`, `clamp()` | Partly | Partly | Anywhere a length or a number goes, but not in colours. Not comparing two different percentages with lengths added, nor `round()`, `sin()` and the like. `env()` is 0 |

To see which of these a set of pages loses, run
`cargo run -p simplehtml --bin html-census -- --dir DIR`.
