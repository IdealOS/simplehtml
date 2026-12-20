//! Choosing one picture from `srcset` and `<picture>` sources.
//!
//! simplehtml picks a picture's source while normalizing, before layout, so
//! it chooses against the widest a picture is shown ([`Limits::picture_width`])
//! at the embedder's scale ([`Limits::picture_scale`]) rather than the width
//! layout later gives it. `sizes` is not read. Candidates in formats no
//! painter here decodes (WebP, AVIF, SVG and the like, judged by the URL's
//! extension) are passed over, so the `src` fallback is used rather than a
//! picture that can't be drawn.

use crate::Limits;

/// Candidates read from one `srcset`, at most.
const MOST: usize = 32;

/// One `srcset` candidate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Candidate<'a> {
    pub url: &'a str,
    /// Its `w` descriptor, if it has one.
    pub width: Option<u32>,
    /// Its `x` descriptor, 1 when it has neither.
    pub density: f32,
}

/// A `srcset` attribute's candidates, malformed ones left out, as the HTML
/// spec's parser reads them: a URL is a run of non-space characters (so a
/// `data:` URL's comma stays in it), and its descriptors run to the next
/// comma outside parentheses.
pub(crate) fn parse(srcset: &str) -> Vec<Candidate<'_>> {
    let bytes = srcset.as_bytes();
    let is_space = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r');
    let mut out = Vec::new();
    let mut pos = 0;
    while out.len() < MOST {
        // Skip spaces and commas before the URL.
        while pos < bytes.len() && (is_space(bytes[pos]) || bytes[pos] == b',') {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let start = pos;
        while pos < bytes.len() && !is_space(bytes[pos]) {
            pos += 1;
        }
        // Every boundary here is at an ASCII byte, so slicing is safe.
        let mut url = &srcset[start..pos];
        let mut descriptors = "";
        if url.ends_with(',') {
            // A URL ending in commas has no descriptors.
            url = url.trim_end_matches(',');
        } else {
            // Descriptors run to the next comma outside parentheses.
            let from = pos;
            let mut depth = 0u32;
            while pos < bytes.len() {
                match bytes[pos] {
                    b'(' => depth += 1,
                    b')' => depth = depth.saturating_sub(1),
                    b',' if depth == 0 => break,
                    _ => {}
                }
                pos += 1;
            }
            descriptors = &srcset[from..pos];
        }
        if url.is_empty() {
            continue;
        }
        if let Some(c) = candidate(url, descriptors) {
            out.push(c);
        }
    }
    out
}

/// A candidate from its URL and descriptors, or `None` if they're invalid.
fn candidate<'a>(url: &'a str, descriptors: &str) -> Option<Candidate<'a>> {
    let mut width = None;
    let mut density = None;
    for d in descriptors.split_ascii_whitespace() {
        let last = d.char_indices().last().map_or(0, |(i, _)| i);
        let (number, unit) = d.split_at(last);
        match unit {
            "w" | "W" if width.is_none() && density.is_none() => {
                let w: u32 = number.parse().ok().filter(|&w| w > 0)?;
                width = Some(w);
            }
            "x" | "X" if width.is_none() && density.is_none() => {
                let x: f32 = number.parse().ok().filter(|x: &f32| x.is_finite() && *x > 0.0)?;
                density = Some(x);
            }
            // `h` is allowed beside `w`, and says nothing we use.
            "h" | "H" if width.is_some() => {}
            _ => return None,
        }
    }
    Some(Candidate { url, width, density: density.unwrap_or(1.0) })
}

/// Whether a URL names a picture in a format that's likely not drawn here,
/// by its path's extension.
fn undrawable(url: &str) -> bool {
    let bytes = url.as_bytes();
    // Only the web's schemes and `data:`, so a candidate can't push out a
    // `src` that would have been kept.
    if let Some(colon) = bytes.iter().position(|&b| matches!(b, b':' | b'/' | b'?' | b'#'))
        && bytes[colon] == b':'
    {
        let scheme = &url[..colon];
        if !["http", "https", "data"].iter().any(|s| scheme.eq_ignore_ascii_case(s)) {
            return true;
        }
        if scheme.eq_ignore_ascii_case("data") {
            return false;
        }
    }
    // The path's extension: after the last dot of the last segment, before
    // any query or fragment.
    let end = bytes.iter().position(|&b| b == b'?' || b == b'#').unwrap_or(bytes.len());
    let path = &bytes[..end];
    let Some(dot) = path.iter().rposition(|&b| b == b'.' || b == b'/') else { return false };
    if path[dot] != b'.' {
        return false;
    }
    let ext = &path[dot + 1..];
    ext.len() <= 4
        && [&b"webp"[..], b"avif", b"svg", b"svgz", b"jxl", b"heic", b"heif", b"tif", b"tiff", b"bmp", b"ico"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
}

/// The candidate to show from a `srcset`'s, for a picture whose `width`
/// attribute says this many CSS pixels: `None` when none is usable.
///
/// With `w` descriptors, the smallest at least as wide as the picture will
/// be shown in device pixels, or else the widest. Otherwise, by density: the
/// smallest at least the embedder's scale, or else the densest.
pub(crate) fn choose<'a>(
    cands: &[Candidate<'a>],
    width_attr: Option<u32>,
    limits: &Limits,
) -> Option<&'a str> {
    let scale = if limits.picture_scale.is_finite() && limits.picture_scale > 0.0 {
        limits.picture_scale
    } else {
        1.0
    };
    let by_width = cands.iter().any(|c| c.width.is_some());
    // What each candidate is measured by, and what's wanted of it.
    let (want, measure): (f32, fn(&Candidate) -> Option<f32>) = if by_width {
        let css = width_attr.map_or(limits.picture_width, |w| w.min(limits.picture_width)).max(1);
        ((css as f32 * scale).ceil(), |c| c.width.map(|w| w as f32))
    } else {
        (scale, |c| Some(c.density))
    };
    // The smallest at least `want`, and the largest of all.
    let mut fit: Option<(f32, &'a str)> = None;
    let mut most: Option<(f32, &'a str)> = None;
    for c in cands {
        let Some(m) = measure(c) else { continue };
        if undrawable(c.url) {
            continue;
        }
        if m >= want && fit.is_none_or(|(f, _)| m < f) {
            fit = Some((m, c.url));
        }
        if most.is_none_or(|(f, _)| m > f) {
            most = Some((m, c.url));
        }
    }
    fit.or(most).map(|(_, url)| url)
}

/// Whether a `<source>`'s `type` is one a painter here decodes. No type is
/// taken as yes.
pub(crate) fn type_ok(ty: Option<&str>) -> bool {
    match ty.map(str::trim) {
        None | Some("") => true,
        Some(t) => {
            let t = t.split(';').next().unwrap_or(t).trim();
            ["image/png", "image/jpeg", "image/jpg", "image/gif"].iter().any(|m| t.eq_ignore_ascii_case(m))
        }
    }
}

/// Whether a `<source>`'s `media` matches a viewport of `width` CSS pixels.
/// Only `all`, `screen` and `(min-width: Npx)` / `(max-width: Npx)`, joined
/// by `and`, are understood; anything else doesn't match, so the source is
/// passed over for the ones after it.
pub(crate) fn media_ok(media: Option<&str>, width: u32) -> bool {
    let Some(media) = media.map(str::trim).filter(|m| !m.is_empty()) else { return true };
    if media.len() > 200 || media.contains(',') {
        return false;
    }
    let width = width as f32;
    media.split(" and ").all(|part| {
        let part = part.trim().to_ascii_lowercase();
        if part == "all" || part == "screen" {
            return true;
        }
        let Some(inner) = part.strip_prefix('(').and_then(|p| p.strip_suffix(')')) else { return false };
        let Some((name, value)) = inner.split_once(':') else { return false };
        let Some(px) = value.trim().strip_suffix("px").and_then(|v| v.trim().parse::<f32>().ok()) else {
            return false;
        };
        match name.trim() {
            "min-width" => width >= px,
            "max-width" => width <= px,
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(s: &str) -> Vec<(&str, Option<u32>, f32)> {
        parse(s).into_iter().map(|c| (c.url, c.width, c.density)).collect()
    }

    #[test]
    fn parses_the_specs_forms() {
        assert_eq!(urls("a.png 1x, b.png 2x"), [("a.png", None, 1.0), ("b.png", None, 2.0)]);
        assert_eq!(urls("a.png 480w,b.png 960w"), [("a.png", Some(480), 1.0), ("b.png", Some(960), 1.0)]);
        assert_eq!(urls(" a.png,  b.png 2x "), [("a.png", None, 1.0), ("b.png", None, 2.0)]);
        assert_eq!(urls("a,b.png 1x"), [("a,b.png", None, 1.0)]);
        assert_eq!(urls("data:image/png;base64,AAAA 2x"), [("data:image/png;base64,AAAA", None, 2.0)]);
        assert_eq!(urls("a.png 100w 50h"), [("a.png", Some(100), 1.0)]);
        assert!(urls("a.png 2é").is_empty());
    }

    #[test]
    fn invalid_candidates_are_left_out() {
        assert_eq!(urls("a.png 0w, b.png -1x, c.png 2q, d.png 1x 2x, e.png 1x"), [("e.png", None, 1.0)]);
        assert!(urls("").is_empty());
        assert!(urls(" , ,, ").is_empty());
        assert_eq!(parse(&"a.png 1x,".repeat(1000)).len(), MOST);
    }

    #[test]
    fn chooses_by_width_and_density() {
        let limits = Limits { picture_width: 800, picture_scale: 2.0, ..Limits::default() };
        let c = parse("s.jpg 400w, m.jpg 1200w, l.jpg 1600w, xl.jpg 3200w");
        assert_eq!(choose(&c, None, &limits), Some("l.jpg"));
        assert_eq!(choose(&c, Some(300), &limits), Some("m.jpg"));
        assert_eq!(choose(&c, Some(100), &limits), Some("s.jpg"));
        let small = parse("s.jpg 400w, m.jpg 800w");
        assert_eq!(choose(&small, None, &limits), Some("m.jpg"));
        let x = parse("a.jpg, b.jpg 2x, c.jpg 3x");
        assert_eq!(choose(&x, None, &limits), Some("b.jpg"));
        let one = Limits { picture_scale: 1.0, ..limits };
        assert_eq!(choose(&x, None, &one), Some("a.jpg"));
    }

    #[test]
    fn undrawable_formats_are_passed_over() {
        let limits = Limits::default();
        let c = parse("a.webp 800w, b.avif?x=1 1600w, c.jpg 400w");
        assert_eq!(choose(&c, None, &limits), Some("c.jpg"));
        assert_eq!(choose(&parse("a.webp 2x"), None, &limits), None);
        assert!(!undrawable("https://x.org/pic"));
        assert!(!undrawable("https://x.org/a.webp/pic"));
        assert!(undrawable("javascript:alert(1)"));
        assert!(!undrawable("img/a.png?t=1:2"));
    }

    #[test]
    fn source_type_and_media() {
        assert!(type_ok(None));
        assert!(type_ok(Some("image/JPEG")));
        assert!(!type_ok(Some("image/webp")));
        assert!(media_ok(None, 800));
        assert!(media_ok(Some("(min-width: 600px)"), 800));
        assert!(!media_ok(Some("(max-width: 600px)"), 800));
        assert!(media_ok(Some("screen and (min-width: 700px) and (max-width: 900px)"), 800));
        assert!(!media_ok(Some("(prefers-color-scheme: dark)"), 800));
        assert!(!media_ok(Some("(min-width: 40em)"), 800));
    }
}
