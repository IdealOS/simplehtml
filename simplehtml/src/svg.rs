//! An inline `<svg>` as markup an embedder can draw: a document of its own,
//! well-formed whatever the page's HTML was, with the colour and size the
//! page's styles give it. simplehtml draws no SVG itself.

use html5ever::{local_name, ns};

use crate::color::Rgba;
use crate::dom::{Data, Dom};

/// The deepest an SVG's elements go: one deeper is left out with what's in it.
const MAX_DEPTH: usize = 32;

/// The drawing at `root` (an `svg` element) as a document: `None` if it
/// would be more than `room` bytes. `color` is the text colour where it is,
/// for `currentColor`; `fill` is what the page's styles say fills its shapes,
/// if they do; `size` is its width and height in CSS pixels, if known.
pub fn markup(
    dom: &Dom,
    root: usize,
    color: Rgba,
    fill: Option<&str>,
    size: Option<(u32, u32)>,
    room: usize,
) -> Option<String> {
    let mut out = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"",
    );
    let Rgba([r, g, b, a]) = color;
    out.push_str(&format!(" color=\"rgba({r},{g},{b},{})\"", f32::from(a) / 255.0));
    if let Some(fill) = fill {
        out.push_str(" fill=\"");
        escape(fill, &mut out);
        out.push('"');
    }
    if let Some((w, h)) = size {
        out.push_str(&format!(" width=\"{w}\" height=\"{h}\""));
    }
    // Those are the page's to say; the rest are the drawing's own.
    let skip = |name: &str| {
        name == "color"
            || (fill.is_some() && name == "fill")
            || (size.is_some() && matches!(name, "width" | "height"))
    };
    attributes(dom, root, &skip, &mut out);
    out.push('>');
    children(dom, root, 1, room, &mut out)?;
    out.push_str("</svg>");
    (out.len() <= room).then_some(out)
}

/// The size an `svg` element gives itself, in CSS pixels: its `width` and
/// `height` (`em` of `font_size`), or what its `viewBox` gives for one that's
/// missing or a percentage.
pub fn size(dom: &Dom, root: usize, font_size: f32) -> Option<(u32, u32)> {
    let length = |name: &str| -> Option<f32> {
        let v = dom.attr(root, name)?.trim();
        let (n, scale) = match v.strip_suffix("em") {
            Some(n) => (n, font_size),
            None => (v.strip_suffix("px").unwrap_or(v), 1.0),
        };
        n.trim().parse::<f32>().ok().map(|n| n * scale).filter(|n| n.is_finite() && *n > 0.0)
    };
    let view = dom.attr(root, "viewBox").and_then(|v| {
        let n: Vec<f32> =
            v.split([' ', ',']).filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect();
        match n[..] {
            [_, _, w, h] if w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite() => Some((w, h)),
            _ => None,
        }
    });
    let (w, h) = match (length("width"), length("height"), view) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((vw, vh))) => (w, w * vh / vw),
        (None, Some(h), Some((vw, vh))) => (h * vw / vh, h),
        (None, None, Some(view)) => view,
        _ => return None,
    };
    let px = |n: f32| n.round().clamp(1.0, 16384.0) as u32;
    Some((px(w), px(h)))
}

/// The drawing's `<title>`, for its label.
pub fn title(dom: &Dom, root: usize) -> Option<String> {
    let title = dom.nodes[root].children.iter().copied().find(|&c| dom.foreign_name(c) == Some("title"))?;
    let mut text = String::new();
    dom.text(title, &mut text);
    Some(text)
}

fn attributes(dom: &Dom, i: usize, skip: &dyn Fn(&str) -> bool, out: &mut String) {
    let Data::Element { attrs, .. } = &dom.nodes[i].data else { return };
    let mut seen: Vec<String> = Vec::new();
    for a in attrs {
        let local = &*a.name.local;
        // Namespaces are declared on the root; scripts don't run.
        let name = if a.name.ns == ns!(xlink) {
            format!("xlink:{local}")
        } else if a.name.ns == ns!(xml) {
            format!("xml:{local}")
        } else if a.name.ns == ns!() {
            local.to_string()
        } else {
            continue;
        };
        let valid = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
            && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
        if !valid
            || name.starts_with("xmlns")
            || name.starts_with("on")
            || skip(&name)
            || seen.contains(&name)
        {
            continue;
        }
        out.push(' ');
        out.push_str(&name);
        out.push_str("=\"");
        escape(&a.value, out);
        out.push('"');
        seen.push(name);
    }
}

fn children(dom: &Dom, i: usize, depth: usize, room: usize, out: &mut String) -> Option<()> {
    for &c in &dom.nodes[i].children {
        if out.len() > room {
            return None;
        }
        match &dom.nodes[c].data {
            Data::Text(t) => escape(t, out),
            Data::Element { name, .. } => {
                // HTML in the drawing, and scripts, aren't drawn.
                let local = &*name.local;
                let valid = local.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                    && local.starts_with(|c: char| c.is_ascii_alphabetic());
                if name.ns != ns!(svg)
                    || !valid
                    || name.local == local_name!("script")
                    || name.local == local_name!("foreignObject")
                    || depth >= MAX_DEPTH
                {
                    continue;
                }
                out.push('<');
                out.push_str(local);
                attributes(dom, c, &|_| false, out);
                out.push('>');
                children(dom, c, depth + 1, room, out)?;
                out.push_str("</");
                out.push_str(local);
                out.push('>');
            }
            _ => {}
        }
    }
    Some(())
}

/// `text` as XML text or an attribute's value, without what XML can't hold.
fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || matches!(c as u32, 0xFFFE | 0xFFFF) => {}
            c => out.push(c),
        }
    }
}
