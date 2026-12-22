//! HTML generated from fuzz bytes by a grammar of what email is made of:
//! nested layout tables with HTML attributes, inline styles, a `<style>`
//! sheet with media queries, and any `display` on anything. Random bytes
//! rarely make a table html5ever keeps; this reaches the table and cascade
//! code with every input.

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

const PROPERTIES: [&str; 47] = [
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
const VALUES: [&str; 53] = [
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

fn declarations(u: &mut Unstructured, out: &mut String) -> Result<()> {
    for _ in 0..u.int_in_range(0..=4)? {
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

fn attributes(u: &mut Unstructured, out: &mut String) -> Result<()> {
    if u.ratio(1, 3)? {
        out.push_str(" class=\"");
        out.push_str(pick(u, &CLASSES)?);
        out.push('"');
    }
    if u.ratio(1, 2)? {
        out.push_str(" style=\"");
        declarations(u, out)?;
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

fn open(u: &mut Unstructured, tag: &str, out: &mut String) -> Result<()> {
    out.push('<');
    out.push_str(tag);
    attributes(u, out)?;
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

fn table(u: &mut Unstructured, depth: u32, out: &mut String) -> Result<()> {
    if u.ratio(1, 4)? {
        out.push_str("<colgroup><col span=\"2\" width=\"40%\"><col></colgroup>");
    }
    for _ in 0..u.int_in_range(1..=3)? {
        open(u, "tr", out)?;
        for _ in 0..u.int_in_range(1..=3)? {
            let cell = if u.ratio(1, 5)? { "th" } else { "td" };
            open(u, cell, out)?;
            content(u, depth + 1, out)?;
            out.push_str("</");
            out.push_str(cell);
            out.push('>');
        }
        out.push_str("</tr>");
    }
    Ok(())
}

fn content(u: &mut Unstructured, depth: u32, out: &mut String) -> Result<()> {
    for _ in 0..u.int_in_range(0..=3)? {
        if u.is_empty() {
            break;
        }
        match u.int_in_range(0..=3)? {
            0 => out.push_str(pick(u, &TEXTS)?),
            1 if depth < 12 => element(u, &INLINES, depth, out)?,
            2 if depth < 12 => element(u, &BLOCKS, depth, out)?,
            _ => out.push(' '),
        }
    }
    Ok(())
}

fn element(u: &mut Unstructured, tags: &[&str], depth: u32, out: &mut String) -> Result<()> {
    let tag = pick(u, tags)?;
    open(u, tag, out)?;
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
        "table" => table(u, depth, out)?,
        "ul" | "ol" => {
            for _ in 0..u.int_in_range(1..=3)? {
                open(u, "li", out)?;
                content(u, depth + 1, out)?;
                out.push_str("</li>");
            }
        }
        "dl" => {
            out.push_str("<dt>Term</dt>");
            open(u, "dd", out)?;
            content(u, depth + 1, out)?;
            out.push_str("</dd>");
        }
        "details" => {
            out.push_str("<summary>More</summary>");
            content(u, depth + 1, out)?;
        }
        _ => content(u, depth + 1, out)?,
    }
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
    Ok(())
}

/// A whole message: a sheet, maybe with media queries, then the body.
pub fn html(u: &mut Unstructured) -> Result<String> {
    let mut out = String::from("<!DOCTYPE html><html><head><style>");
    for _ in 0..u.int_in_range(0..=4)? {
        let media = u.ratio(1, 3)?;
        if media {
            out.push_str(&format!("@media (max-width: {}px) {{", u.int_in_range(0..=1200)?));
        }
        let selector = match u.int_in_range(0..=3)? {
            0 => format!(".{}", pick(u, &CLASSES)?),
            1 => pick(u, &["td", "table", "p", "img", "a"])?.to_string(),
            2 => format!(".{} {}", pick(u, &CLASSES)?, pick(u, &["td", "span", "p"])?),
            _ => "*".to_string(),
        };
        out.push_str(&selector);
        out.push('{');
        declarations(u, &mut out)?;
        out.push('}');
        if media {
            out.push('}');
        }
    }
    out.push_str("</style></head><body");
    attributes(u, &mut out)?;
    out.push('>');
    while !u.is_empty() && out.len() < 64 * 1024 {
        element(u, &BLOCKS, 0, &mut out)?;
    }
    out.push_str("</body></html>");
    Ok(out)
}
