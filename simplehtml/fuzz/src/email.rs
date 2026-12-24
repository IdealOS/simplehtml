//! HTML generated from fuzz bytes by a grammar of what email is made of:
//! nested layout tables with HTML attributes, inline styles, a `<style>`
//! sheet with media queries, and any `display` on anything. Random bytes
//! rarely make a table html5ever keeps; this reaches the table and cascade
//! code with every input. [`web`] is the same with what web pages are laid out
//! with besides: flexbox, grid and positioning.

use libfuzzer_sys::arbitrary::{Result, Unstructured};

const BLOCKS: [&str; 16] = [
    "div",
    "p",
    "table",
    "center",
    "ul",
    "ol",
    "h1",
    "h3",
    "blockquote",
    "pre",
    "details",
    "section",
    "dl",
    "figure",
    "hr",
    "img",
];
const INLINES: [&str; 12] = ["span", "a", "b", "i", "font", "sup", "sub", "code", "br", "img", "u", "small"];
const CLASSES: [&str; 4] = ["a", "b", "c", "d"];

const PROPERTIES: [&str; 59] = [
    "mask-image",
    "mask-size",
    "-webkit-mask",
    "mask-repeat",
    "--a",
    "--b",
    "display",
    "overflow-wrap",
    "word-wrap",
    "word-break",
    "clear",
    "background-image",
    "background-repeat",
    "background-position",
    "background-size",
    "text-decoration-color",
    "text-decoration-style",
    "width",
    "max-width",
    "min-width",
    "height",
    "max-height",
    "min-height",
    "margin",
    "margin-left",
    "padding",
    "padding-top",
    "border",
    "border-left",
    "padding-inline",
    "margin-block",
    "border-inline-start",
    "border-block-width",
    "inline-size",
    "inset-inline",
    "border-collapse",
    "border-spacing",
    "font-size",
    "line-height",
    "letter-spacing",
    "word-spacing",
    "text-align",
    "vertical-align",
    "white-space",
    "text-indent",
    "list-style-type",
    "visibility",
    "overflow",
    "float",
    "direction",
    "text-transform",
    "font-family",
    "font-weight",
    "background",
    "color",
    "opacity",
    "border-radius",
    "border-top-left-radius",
    "border-bottom-right-radius",
];
const VALUES: [&str; 58] = [
    "0 0 8px 50%",
    "10px 20px / 5px",
    "none",
    "break-word",
    "break-all",
    "anywhere",
    "both",
    "url(https://x.example/a.png)",
    "no-repeat",
    "cover",
    "center / contain",
    "underline dotted red",
    "double",
    "wavy",
    "block",
    "inline",
    "inline-block",
    "table",
    "table-row",
    "table-cell",
    "table-row-group",
    "table-caption",
    "table-column",
    "list-item",
    "flex",
    "0",
    "1px",
    "600px",
    "100%",
    "50%",
    "-20px",
    "auto",
    "2em",
    "1.5",
    "99999px",
    "-99999px",
    "1e9px",
    "calc(100% - 20px)",
    "calc(2 * (1rem + 3vw) / -4)",
    "min(100%, 600px)",
    "clamp(1rem, 50% + 2vh, 40em)",
    "var(--a)",
    "var(--b, 10px) var(--a, )",
    "0 auto",
    "1px solid red",
    "10px 20px",
    "nowrap",
    "pre-wrap",
    "pre",
    "center",
    "right",
    "justify",
    "middle",
    "hidden",
    "rtl",
    "left",
    "!important",
    "inherit",
];
/// What a web page is laid out with besides, each with values it takes.
const WEB: [(&str, &[&str]); 30] = [
    ("display", &["flex", "grid", "inline-flex", "inline-grid", "block", "none", "contents"]),
    ("position", &["relative", "absolute", "static", "fixed", "sticky", "inherit"]),
    ("z-index", &["1", "-1", "auto", "99999999999", "2", "0", "inherit"]),
    ("top", &["0", "100%", "-20px", "auto", "1e9px"]),
    ("right", &["0", "50%", "-99999px", "auto"]),
    ("bottom", &["0", "100%", "10px", "auto"]),
    ("left", &["0", "50%", "-9999px", "auto"]),
    ("inset", &["0", "10px 20px", "auto", "-50%"]),
    ("flex", &["1", "0 0 50%", "none", "auto", "1 1 0", "99999 1 1px"]),
    ("flex-direction", &["row", "row-reverse", "column", "column-reverse"]),
    ("flex-wrap", &["wrap", "nowrap", "wrap-reverse"]),
    ("flex-basis", &["0", "100%", "auto", "99999px"]),
    ("flex-grow", &["0", "1", "0.3", "1e30"]),
    ("flex-shrink", &["0", "1", "1e30"]),
    ("order", &["-1", "1", "99999"]),
    ("gap", &["0", "10px", "2em 5px", "99999px"]),
    ("justify-content", &["center", "space-between", "space-around", "space-evenly", "flex-end"]),
    ("align-items", &["center", "stretch", "flex-start", "flex-end", "baseline"]),
    ("align-self", &["center", "stretch", "flex-end", "auto"]),
    (
        "grid-template-columns",
        &[
            "1fr 1fr",
            "repeat(auto-fill, minmax(100px, 1fr))",
            "200px auto",
            "repeat(9999, 1px)",
            "min-content 1fr",
        ],
    ),
    ("grid-template-rows", &["50px auto", "1fr 2fr", "repeat(3, minmax(0, 1fr))"]),
    ("grid-column", &["1 / -1", "span 2", "3", "99999", "-5 / 2"]),
    ("grid-row", &["1 / 3", "span 3", "2", "1 / span 99999"]),
    ("grid-template-areas", &["'a a' 'b c'", "'a .' 'a b' 'c c'", "'a b' 'b a'", "none"]),
    ("grid-template", &["'a b' 40px 'c c' / [x-start] 1fr [x-end y] 2fr", "auto 1fr / repeat(2, 1fr)"]),
    ("grid-area", &["a", "b", "c", "x", "1 / 1 / 3 / 2", "a / b"]),
    ("aspect-ratio", &["1", "16 / 9", "0 / 1", "99999 / 1"]),
    ("height", &["100%", "50%", "0", "300px"]),
    ("box-shadow", &["0 1px 2px red", "inset 0 0 99999px blue"]),
    ("background-image", &["linear-gradient(red, blue)", "radial-gradient(circle, red, transparent)"]),
];
const ATTRIBUTES: [&str; 10] = [
    "width",
    "height",
    "align",
    "valign",
    "bgcolor",
    "cellpadding",
    "cellspacing",
    "border",
    "colspan",
    "rowspan",
];
const ATTRIBUTE_VALUES: [&str; 10] =
    ["0", "1", "100%", "600", "-1", "99999", "center", "#ff0000", "2", "abc"];
const PSEUDOS: [&str; 8] = [
    ":first-child",
    ":last-of-type",
    ":nth-child(2n+1)",
    ":nth-last-of-type(3)",
    ":not(:first-child)",
    ":where(:empty, [class~=a])",
    ":only-child",
    "[style*='a' i]",
];
const TEXTS: [&str; 10] = [
    "Hello",
    "a long line of words that will wrap at some width",
    "Unbreakablewordthatisverylongindeed",
    "&nbsp;&nbsp;",
    "שלום עולם",
    "日本語",
    "  spaced  \n  out  ",
    "&amp;&lt;x&gt;",
    "well-known hy&shy;phen&shy;ation 日本語です。",
    "<span dir=rtl>مرحبا <b>بكم</b> abc 123</span>",
];

/// `srcset` values, well formed and not.
const SRCSETS: [&str; 8] = [
    "a.png 1x, b.png 2x",
    "https://x.example/s.jpg 400w, https://x.example/l.jpg 1600w",
    "a.webp 800w, b.jpg 400w 300h",
    "data:image/png;base64,iVBORw0KGgo= 2x",
    "a,b.png, c.png 3x,,",
    "x.png 0w, y.png -1x, z.png 1e40x, w.png 99999999999w",
    "a.png (1x, 2x), b.png 2é",
    "  ,  ",
];

/// `<source media>` values.
const MEDIAS: [&str; 4] =
    ["(max-width: 600px)", "(min-width: 600px) and (max-width: 9000px)", "print", "(min-width:"];

fn pick<'a>(u: &mut Unstructured, from: &[&'a str]) -> Result<&'a str> {
    Ok(u.choose(from)?)
}

fn declarations(u: &mut Unstructured, web: bool, out: &mut String) -> Result<()> {
    for _ in 0..u.int_in_range(0..=4)? {
        if web && u.arbitrary()? {
            let (name, values) = u.choose(&WEB)?;
            out.push_str(&format!("{name}: {};", pick(u, values)?));
            continue;
        }
        out.push_str(pick(u, &PROPERTIES)?);
        out.push(':');
        for _ in 0..u.int_in_range(1..=2)? {
            out.push(' ');
            out.push_str(pick(u, &VALUES)?);
        }
        out.push(';');
    }
    Ok(())
}

fn attributes(u: &mut Unstructured, web: bool, out: &mut String) -> Result<()> {
    if u.ratio(1, 3)? {
        out.push_str(" class=\"");
        out.push_str(pick(u, &CLASSES)?);
        out.push('"');
    }
    if u.ratio(1, 2)? {
        out.push_str(" style=\"");
        declarations(u, web, out)?;
        out.push('"');
    }
    for _ in 0..u.int_in_range(0..=2)? {
        out.push(' ');
        out.push_str(pick(u, &ATTRIBUTES)?);
        out.push_str("=\"");
        out.push_str(pick(u, &ATTRIBUTE_VALUES)?);
        out.push('"');
    }
    Ok(())
}

fn open(u: &mut Unstructured, web: bool, tag: &str, out: &mut String) -> Result<()> {
    out.push('<');
    out.push_str(tag);
    attributes(u, web, out)?;
    if tag == "img" {
        out.push_str(" src=\"cid:x\" alt=\"pic\"");
        if u.ratio(1, 3)? {
            out.push_str(&format!(" srcset=\"{}\"", pick(u, &SRCSETS)?));
        }
    }
    if tag == "a" {
        out.push_str(" href=\"https://example.com/\"");
    }
    out.push('>');
    Ok(())
}

fn table(u: &mut Unstructured, web: bool, depth: u32, out: &mut String) -> Result<()> {
    if u.ratio(1, 4)? {
        out.push_str("<colgroup><col span=\"2\" width=\"40%\"><col></colgroup>");
    }
    for _ in 0..u.int_in_range(1..=3)? {
        open(u, web, "tr", out)?;
        for _ in 0..u.int_in_range(1..=3)? {
            let cell = if u.ratio(1, 5)? { "th" } else { "td" };
            open(u, web, cell, out)?;
            content(u, web, depth + 1, out)?;
            out.push_str("</");
            out.push_str(cell);
            out.push('>');
        }
        out.push_str("</tr>");
    }
    Ok(())
}

fn content(u: &mut Unstructured, web: bool, depth: u32, out: &mut String) -> Result<()> {
    for _ in 0..u.int_in_range(0..=3)? {
        if u.is_empty() {
            break;
        }
        match u.int_in_range(0..=3)? {
            0 => out.push_str(pick(u, &TEXTS)?),
            1 if depth < 12 => element(u, web, &INLINES, depth, out)?,
            2 if depth < 12 => element(u, web, &BLOCKS, depth, out)?,
            _ => out.push(' '),
        }
    }
    Ok(())
}

fn element(u: &mut Unstructured, web: bool, tags: &[&str], depth: u32, out: &mut String) -> Result<()> {
    let tag = pick(u, tags)?;
    open(u, web, tag, out)?;
    match tag {
        "img" => {
            // Sometimes inside a <picture>, after its sources.
            if u.ratio(1, 4)? {
                let img_at = out.rfind("<img").unwrap_or(out.len());
                let mut sources = String::from("<picture>");
                for _ in 0..u.int_in_range(1..=3)? {
                    sources.push_str("<source");
                    if u.ratio(1, 2)? {
                        sources.push_str(&format!(" media=\"{}\"", pick(u, &MEDIAS)?));
                    }
                    if u.ratio(1, 2)? {
                        sources
                            .push_str(&format!(" type=\"{}\"", pick(u, &["image/webp", "image/jpeg", ""])?));
                    }
                    sources.push_str(&format!(" srcset=\"{}\">", pick(u, &SRCSETS)?));
                }
                out.insert_str(img_at, &sources);
                out.push_str("</picture>");
            }
            return Ok(());
        }
        "br" | "hr" => return Ok(()),
        "table" => table(u, web, depth, out)?,
        "ul" | "ol" => {
            for _ in 0..u.int_in_range(1..=3)? {
                open(u, web, "li", out)?;
                content(u, web, depth + 1, out)?;
                out.push_str("</li>");
            }
        }
        "dl" => {
            out.push_str("<dt>Term</dt>");
            open(u, web, "dd", out)?;
            content(u, web, depth + 1, out)?;
            out.push_str("</dd>");
        }
        "details" => {
            out.push_str("<summary>More</summary>");
            content(u, web, depth + 1, out)?;
        }
        _ => content(u, web, depth + 1, out)?,
    }
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
    Ok(())
}

/// A whole message: a sheet, maybe with media queries, then the body.
pub fn html(u: &mut Unstructured) -> Result<String> {
    page(u, false)
}

/// A web page: as [`html`], with flexbox, grid and positioning on anything.
pub fn web(u: &mut Unstructured) -> Result<String> {
    page(u, true)
}

fn page(u: &mut Unstructured, web: bool) -> Result<String> {
    let mut out = String::from("<!DOCTYPE html><html><head><style>");
    for _ in 0..u.int_in_range(0..=4)? {
        let media = u.ratio(1, 3)?;
        if media {
            out.push_str(&format!("@media (max-width: {}px) {{", u.int_in_range(0..=1200)?));
        }
        let selector = match u.int_in_range(0..=4)? {
            0 => format!(".{}", pick(u, &CLASSES)?),
            1 => pick(u, &["td", "table", "p", "img", "a"])?.to_string(),
            2 => format!(".{} {}", pick(u, &CLASSES)?, pick(u, &["td", "span", "p"])?),
            3 => format!(
                "{}{}{}{}",
                pick(u, &["td", "*", "p", ":root", ":is(p, .a > td)", ""])?,
                pick(u, &PSEUDOS)?,
                pick(u, &[" ", " > ", " + ", " ~ "])?,
                pick(
                    u,
                    &[
                        ".b",
                        "*",
                        ":not(.c, td)",
                        ":nth-child(-n+3)",
                        ":has(> .a, td ~ td)",
                        ":has(+ * p):not(:has(b))"
                    ]
                )?
            ),
            _ => "*".to_string(),
        };
        let supports = u.ratio(1, 8)?;
        if supports {
            out.push_str("@supports (display: grid) or (not (color: red)) {");
        }
        out.push_str(&selector);
        // A box the rule makes, first or last in what it matches.
        let generated = u.ratio(1, 5)?;
        if generated {
            out.push_str(pick(u, &["::before", "::after", ":after", "::marker"])?);
        }
        out.push('{');
        if generated {
            let content = [
                "\"x\"",
                "''",
                "\"\\a0 \\b7 \" attr(class) 'y'",
                "none",
                "counter(n) \"z\"",
                "\"\\110000\\0 \\",
                "attr(",
                "url(x.png) / \"alt\"",
            ];
            out.push_str(&format!("content:{};", pick(u, &content)?));
        }
        declarations(u, web, &mut out)?;
        // A rule nested in it, some with a condition round it.
        if u.ratio(1, 6)? {
            let nested = pick(u, &["&.a", "> .b", ".c &", "p, & + div", "&:not(.d) td", ":is(&, .a) > *"])?;
            let media = u.ratio(1, 3)?;
            if media {
                out.push_str(";@media (max-width: 500px) {margin:1px;");
            }
            out.push_str(&format!(";{nested}{{"));
            declarations(u, web, &mut out)?;
            out.push_str(if media { "}}" } else { "}" });
            declarations(u, web, &mut out)?;
        }
        out.push('}');
        if supports {
            out.push('}');
        }
        if media {
            out.push('}');
        }
    }
    out.push_str("</style></head><body");
    attributes(u, web, &mut out)?;
    out.push('>');
    while !u.is_empty() && out.len() < 64 * 1024 {
        element(u, web, &BLOCKS, 0, &mut out)?;
    }
    out.push_str("</body></html>");
    Ok(out)
}
