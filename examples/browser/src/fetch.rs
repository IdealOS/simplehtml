//! Getting pages, off the window's thread: each request on a thread of its
//! own, which fetches the page and its linked style sheets, normalizes it,
//! then loads its pictures, and wakes the window after each. A page that's
//! slow, huge or hostile holds only its own thread; the window goes on
//! drawing and taking input, and a newer request makes its result stale.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use simplehtml::pictures::{Picture, load_all};
use simplehtml::{Doc, Limits, NodeId};
use simplehtml_pictures::{Loader, MOST_PICTURES, Remote};
use simplehtml_viewer::{Waker, escape};

/// The biggest page read, in bytes.
const MOST_PAGE: u64 = 8 << 20;
/// How long a page may take to come, start to end.
const TIMEOUT: Duration = Duration::from_secs(30);
/// The most stylesheets a page's `<link>`s bring in: past these, the rest
/// are left out.
const MOST_SHEETS: usize = 16;
/// The biggest stylesheet read, in bytes: a bigger one is left out.
const MOST_SHEET: u64 = 1 << 20;
/// How long a stylesheet may take to come. They come at once, each on a
/// thread of its own, so a page waits at most this long for all of them.
const SHEET_TIMEOUT: Duration = Duration::from_secs(10);

/// The built-in start page's address.
pub const START: &str = "about:start";

/// What a request came to. `id` is the request's.
pub enum Reply {
    /// The page, normalized, from `url` (where any redirects ended).
    Page { id: u64, url: String, doc: Box<Doc> },
    /// Its pictures, loaded after it.
    Pictures { id: u64, pictures: HashMap<NodeId, Arc<Picture>> },
    /// It couldn't be had.
    Failed { id: u64, url: String, error: String },
}

/// Sends requests off to their threads, and has their replies.
pub struct Fetcher {
    replies: Receiver<Reply>,
    send: Sender<Reply>,
    waker: Waker,
    start: String,
}

impl Fetcher {
    /// A fetcher that wakes the window with `waker` when a reply comes, and
    /// shows `start` (HTML) for [`START`].
    pub fn new(waker: Waker, start: String) -> Fetcher {
        let (send, replies) = channel();
        Fetcher { replies, send, waker, start }
    }

    /// Gets `url` (an `http:` or `https:` URL, a `file:` URL or path, or
    /// [`START`]), on a thread of its own, for request `id`.
    pub fn request(&self, id: u64, url: &str) {
        let (send, waker, url, start) =
            (self.send.clone(), self.waker.clone(), url.to_string(), self.start.clone());
        std::thread::spawn(move || {
            let reply = match page(&url, &start) {
                Ok((url, doc)) => {
                    // The page shows first; its pictures, which may take a
                    // while more, follow.
                    let kept = doc.clone();
                    if send.send(Reply::Page { id, url, doc: Box::new(doc) }).is_err() {
                        return;
                    }
                    waker.wake();
                    let loader = Loader { remote: Remote::Always, ..Loader::default() };
                    Reply::Pictures { id, pictures: load_all(&kept, &loader, MOST_PICTURES) }
                }
                Err(error) => Reply::Failed { id, url, error },
            };
            if send.send(reply).is_ok() {
                waker.wake();
            }
        });
    }

    /// A reply that's come, if one has.
    pub fn try_reply(&self) -> Option<Reply> {
        self.replies.try_recv().ok()
    }

    /// The next reply, waiting up to `wait` for it.
    pub fn reply(&self, wait: Duration) -> Option<Reply> {
        self.replies.recv_timeout(wait).ok()
    }
}

/// `url`'s page, normalized, and where it was got from in the end.
fn page(url: &str, start: &str) -> Result<(String, Doc), String> {
    if url == START {
        return Ok((url.to_string(), simplehtml::normalize_first_party(start)));
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        use ureq::ResponseExt;
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).build().into();
        let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
        let at = response.get_uri().to_string();
        let kind = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
            .unwrap_or_default();
        let html = match kind.as_str() {
            "" | "text/html" | "application/xhtml+xml" => {
                let bytes = response
                    .body_mut()
                    .with_config()
                    .limit(MOST_PAGE)
                    .read_to_vec()
                    .map_err(|e| e.to_string())?;
                String::from_utf8_lossy(&bytes).into_owned()
            }
            "text/plain" => {
                let bytes = response
                    .body_mut()
                    .with_config()
                    .limit(MOST_PAGE)
                    .read_to_vec()
                    .map_err(|e| e.to_string())?;
                format!("<pre>{}</pre>", escape(&String::from_utf8_lossy(&bytes)))
            }
            k if k.starts_with("image/") => format!("<img src=\"{}\">", escape(&at)),
            k => return Err(format!("it's {k}, which a browser without plug-ins can't show")),
        };
        let html = match simplehtml::url::Base::parse(&at) {
            Some(base) => with_stylesheets(&html, &base),
            None => html,
        };
        return Ok((
            at.clone(),
            simplehtml::normalize_web(&html, Some(&at), &Limits::of(simplehtml::Profile::Web)),
        ));
    }
    let path = url.strip_prefix("file://").unwrap_or(url);
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MOST_PAGE {
        return Err(format!("{size} bytes is more than {MOST_PAGE}"));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok((
        format!("file://{path}"),
        simplehtml::normalize_web(
            &String::from_utf8_lossy(&bytes),
            None,
            &Limits::of(simplehtml::Profile::Web),
        ),
    ))
}

/// `html` with each of its `<link rel="stylesheet">`s for the screen
/// replaced by a `<style>` holding that stylesheet, fetched from where the
/// link says (resolved against `base`), so the page's own rules apply in
/// the order it gave them. The sheets are fetched at once, each on a thread
/// of its own, within [`MOST_SHEETS`], [`MOST_SHEET`] and [`SHEET_TIMEOUT`];
/// one that can't be had, isn't CSS or is too big is left out, as is any
/// past the first [`MOST_SHEETS`]. Links in comments and scripts are left
/// alone. `@import`s in a sheet aren't followed.
pub fn with_stylesheets(html: &str, base: &simplehtml::url::Base) -> String {
    let links = stylesheet_links(html);
    if links.is_empty() {
        return html.to_string();
    }
    let sheets: Vec<Option<String>> = std::thread::scope(|scope| {
        let fetches: Vec<_> = links
            .iter()
            .take(MOST_SHEETS)
            .map(|link| {
                let url = base.join(&link.href);
                scope.spawn(move || url.and_then(|url| stylesheet(&url)))
            })
            .collect();
        fetches.into_iter().map(|f| f.join().ok().flatten()).collect()
    });
    let mut out = String::with_capacity(html.len());
    let mut from = 0;
    for (i, link) in links.iter().enumerate() {
        out.push_str(&html[from..link.at.start]);
        if let Some(Some(css)) = sheets.get(i) {
            // `<\/` is `</` to CSS, but can't end the element early.
            out.push_str("<style>");
            out.push_str(&css.replace("</", "<\\/"));
            out.push_str("</style>");
        }
        from = link.at.end;
    }
    out.push_str(&html[from..]);
    out
}

/// A stylesheet `<link>` in a page: where the tag is, and its `href`.
struct SheetLink {
    at: std::ops::Range<usize>,
    href: String,
}

/// The page's `<link rel="stylesheet">`s for the screen (no `media`, or one
/// that names `all` or `screen`), not alternate ones, in order, skipping
/// comments and the insides of `<script>`s and `<style>`s.
fn stylesheet_links(html: &str) -> Vec<SheetLink> {
    let lower = html.to_ascii_lowercase();
    let mut links = Vec::new();
    let mut i = 0;
    while let Some(lt) = lower[i..].find('<').map(|o| i + o) {
        let rest = &lower[lt..];
        let skip_to = |end: &str| lower[lt..].find(end).map_or(lower.len(), |o| lt + o + end.len());
        if rest.starts_with("<!--") {
            i = skip_to("-->");
            continue;
        }
        if rest.starts_with("<script") {
            i = skip_to("</script");
            continue;
        }
        if rest.starts_with("<style") {
            i = skip_to("</style");
            continue;
        }
        let Some(end) = tag_end(&lower, lt) else { break };
        if rest.starts_with("<link") && rest[5..].starts_with(|c: char| c.is_ascii_whitespace() || c == '/') {
            let attrs = attributes(&html[lt + 5..end - 1]);
            let get = |name: &str| attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
            let rel = get("rel").unwrap_or("").to_ascii_lowercase();
            let rels: Vec<&str> = rel.split_ascii_whitespace().collect();
            let media = get("media").unwrap_or("").to_ascii_lowercase();
            let for_screen = media.trim().is_empty()
                || media.split(',').any(|m| matches!(m.split_whitespace().next(), Some("all" | "screen")));
            if rels.contains(&"stylesheet")
                && !rels.contains(&"alternate")
                && for_screen
                && let Some(href) = get("href").filter(|h| !h.trim().is_empty())
            {
                links.push(SheetLink { at: lt..end, href: href.trim().to_string() });
            }
        }
        i = end;
    }
    links
}

/// Where the tag starting at `lt` ends (just past its `>`), with quoted
/// attribute values skipped over.
fn tag_end(lower: &str, lt: usize) -> Option<usize> {
    let mut quote = None;
    for (o, c) in lower[lt..].char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(lt + o + 1),
            _ => {}
        }
    }
    None
}

/// A tag's attributes, from what follows its name: each name in lower case,
/// its value with any quotes taken off (and `&amp;` made `&`).
fn attributes(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some(&(start, c)) = chars.peek() {
        if c.is_ascii_whitespace() || c == '/' {
            chars.next();
            continue;
        }
        let mut end = start;
        while let Some(&(o, c)) = chars.peek() {
            if c.is_ascii_whitespace() || c == '=' || c == '/' {
                break;
            }
            end = o + c.len_utf8();
            chars.next();
        }
        let name = text[start..end].to_ascii_lowercase();
        while chars.peek().is_some_and(|&(_, c)| c.is_ascii_whitespace()) {
            chars.next();
        }
        let mut value = String::new();
        if chars.peek().is_some_and(|&(_, c)| c == '=') {
            chars.next();
            while chars.peek().is_some_and(|&(_, c)| c.is_ascii_whitespace()) {
                chars.next();
            }
            match chars.peek().map(|&(_, c)| c) {
                Some(q @ ('"' | '\'')) => {
                    chars.next();
                    for (_, c) in chars.by_ref() {
                        if c == q {
                            break;
                        }
                        value.push(c);
                    }
                }
                _ => {
                    while let Some(&(_, c)) = chars.peek() {
                        if c.is_ascii_whitespace() {
                            break;
                        }
                        value.push(c);
                        chars.next();
                    }
                }
            }
        }
        if name.is_empty() {
            chars.next();
            continue;
        }
        out.push((name, value.replace("&amp;", "&")));
    }
    out
}

/// The stylesheet at `url` (`http:` or `https:`), if it comes in time, is
/// CSS (or says nothing of its type) and is no bigger than [`MOST_SHEET`].
fn stylesheet(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return None;
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(SHEET_TIMEOUT)).build().into();
    let mut response = agent.get(url).call().ok()?;
    let kind = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
        .unwrap_or_default();
    if !(kind.is_empty() || kind == "text/css") {
        return None;
    }
    let bytes = response.body_mut().with_config().limit(MOST_SHEET).read_to_vec().ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::stylesheet_links;

    #[test]
    fn stylesheet_links_are_found_as_a_browser_would() {
        let html = r#"<LINK REL="Stylesheet" HREF='a.css?x=1&amp;y=2'>
<link rel="alternate stylesheet" href="alt.css"><link rel=icon href=i.png>
<link href=b.css rel=stylesheet media="screen and (min-width: 1px)">
<link rel=stylesheet media="print" href=p.css><link rel=stylesheet href="">
<script>"<link rel=stylesheet href=s.css>"</script><style>/* <link rel=stylesheet href=t.css> */</style>
<link title="a > b" rel=stylesheet href=c.css />"#;
        let hrefs: Vec<String> = stylesheet_links(html).into_iter().map(|l| l.href).collect();
        assert_eq!(hrefs, ["a.css?x=1&y=2", "b.css", "c.css"]);
        // Each link's place is the whole tag.
        let first = &stylesheet_links(html)[0];
        assert_eq!(&html[first.at.clone()], r#"<LINK REL="Stylesheet" HREF='a.css?x=1&amp;y=2'>"#);
    }
}
