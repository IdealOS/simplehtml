//! The browser's window: a bar (back, forward, reload, the address, dark
//! mode), the page, and a status line (where a hovered link goes, or what's
//! loading). The bar and the status line are simplehtml pages too.

use std::collections::HashMap;
use std::time::Duration;

use simplehtml::{Limits, Profile};
use simplehtml_paint::Painter;
use simplehtml_paint::tiny_skia::{Color, PixmapMut};
use simplehtml_viewer::{Event, Hit, Key, Pane, Response, Ui, Waker, escape};

use crate::fetch::{Fetcher, Reply, START};

const BAR: f32 = 48.0;
const STATUS: f32 = 24.0;
const LINE: f32 = 40.0;

/// The bar's field, when one is open.
#[derive(Clone, Debug, PartialEq)]
enum Field {
    None,
    /// An address being typed.
    Address(String),
    /// Find in this page.
    Find(String),
}

/// A request on its way.
struct Pending {
    id: u64,
    url: String,
    /// Where to go in the page when it comes: an anchor, or back to where
    /// it was scrolled to.
    then: Then,
}

#[derive(Clone, Debug, PartialEq)]
enum Then {
    Top,
    Anchor(String),
    Scroll(f32),
}

/// The browser, as a [`Ui`].
pub struct Browser {
    fetcher: Fetcher,
    painter: Painter,
    bar: Pane,
    page: Pane,
    status: Pane,
    /// The page shown's address, with any `#fragment`.
    url: String,
    title: String,
    /// The request the page shown came from: its pictures are still wanted.
    shown: u64,
    pending: Option<Pending>,
    next: u64,
    back: Vec<(String, f32)>,
    forward: Vec<(String, f32)>,
    field: Field,
    /// A message for the status line, until the pointer moves.
    note: String,
    dark: bool,
    size: (f32, f32),
    hand: bool,
}

fn chrome(html: &str) -> simplehtml::Doc {
    let limits = Limits { link_schemes: &["nav:"], ..Limits::of(Profile::FirstParty) };
    simplehtml::normalize_profile_with(html, Profile::FirstParty, &limits)
}

const CHROME_STYLE: &str = "
body { margin: 0; font-family: sans-serif; font-size: 14px; color: #1f2328; background: #f6f8fa; }
.bar { display: flex; align-items: center; gap: 6px; height: 47px; padding: 0 10px; border-bottom: 1px solid #d0d7de; }
.btn { padding: 4px 10px; border: 1px solid #d0d7de; border-radius: 6px; background: #ffffff; color: #1f2328; text-decoration: none; }
.off { padding: 4px 10px; border: 1px solid #e5e8eb; border-radius: 6px; color: #a0a8b0; }
.address { flex: 1; padding: 5px 10px; border: 1px solid #d0d7de; border-radius: 16px; background: #ffffff; color: #59636e; white-space: nowrap; overflow: hidden; text-decoration: none; }
.editing { flex: 1; padding: 4px 9px; border: 2px solid #0969da; border-radius: 16px; background: #ffffff; white-space: nowrap; overflow: hidden; }
.count { color: #59636e; font-size: 13px; }
.status { height: 24px; padding: 0 10px; border-top: 1px solid #d0d7de; color: #59636e; font-size: 12px; white-space: nowrap; overflow: hidden; line-height: 23px; }
";

/// The start page, a first-party page.
pub const START_PAGE: &str = "<!doctype html><html><head><title>Start</title><style>
body { margin: 0; padding: 32px 40px; font-family: sans-serif; font-size: 15px; line-height: 1.5; color: #1f2328; }
h1 { font-size: 26px; margin: 0 0 8px; } h2 { font-size: 18px; margin: 24px 0 8px; }
td { padding: 3px 16px 3px 0; } code { font-family: monospace; background: #eff1f3; padding: 1px 4px; border-radius: 4px; }
</style></head><body>
<h1>A small browser</h1>
<p>This is an example of <b>simplehtml</b>: it fetches a page, makes it a bounded tree, lays it out and draws it, with no JavaScript. Pages are fetched and read on a thread of their own, so a slow or hostile one can't freeze the window.</p>
<h2>Try</h2>
<ul>
<li><a href=\"https://example.com/\">example.com</a></li>
<li><a href=\"https://en.wikipedia.org/wiki/HTML\">Wikipedia: HTML</a></li>
<li><a href=\"https://www.rust-lang.org/\">rust-lang.org</a></li>
<li><a href=\"https://github.com/IdealOS/simplehtml\">simplehtml on GitHub</a></li>
</ul>
<h2>Keys</h2>
<table>
<tr><td>Cmd-L</td><td>Type an address</td></tr>
<tr><td>Cmd-[ and Cmd-]</td><td>Back and forward</td></tr>
<tr><td>Cmd-R</td><td>Reload</td></tr>
<tr><td>Cmd-F, then Enter</td><td>Find in the page, and the next match</td></tr>
<tr><td>Tab and Enter</td><td>Move between links, and follow one</td></tr>
<tr><td>Cmd-D</td><td>Dark mode</td></tr>
</table>
<p>Off macOS, use Ctrl instead of Cmd.</p>
</body></html>";

/// The address typed, made a URL: `example.com` is `https://example.com`.
fn address(typed: &str) -> String {
    let t = typed.trim();
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || t == START
    {
        t.to_string()
    } else if t.starts_with('/') || t.starts_with('.') {
        format!("file://{t}")
    } else {
        format!("https://{t}")
    }
}

/// `url` without its `#fragment`, and the fragment.
fn split(url: &str) -> (&str, Option<&str>) {
    match url.split_once('#') {
        Some((u, f)) => (u, Some(f).filter(|f| !f.is_empty())),
        None => (url, None),
    }
}

impl Browser {
    /// A browser that wakes its window with `waker` and opens `url`.
    pub fn new(waker: Waker, url: &str) -> Browser {
        let empty = || Pane::new(simplehtml::normalize(""));
        let mut browser = Browser {
            fetcher: Fetcher::new(waker, START_PAGE.to_string()),
            painter: Painter::new(),
            bar: empty(),
            page: empty(),
            status: empty(),
            url: String::new(),
            title: String::new(),
            shown: 0,
            pending: None,
            next: 1,
            back: Vec::new(),
            forward: Vec::new(),
            field: Field::None,
            note: String::new(),
            dark: false,
            size: (1000.0, 720.0),
            hand: false,
        };
        browser.page.set_dark_untrusted(true);
        browser.go(&address(url), Then::Top);
        browser.update();
        browser
    }

    /// Whether a page is on its way.
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    /// Waits up to `wait` for what's on its way (the page, then its
    /// pictures), for a screenshot.
    pub fn settle(&mut self, wait: Duration) {
        let until = std::time::Instant::now() + wait;
        while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
            match self.fetcher.reply(left) {
                Some(reply) => {
                    let last = match &reply {
                        Reply::Pictures { id, .. } | Reply::Failed { id, .. } => Some(*id),
                        Reply::Page { .. } => None,
                    };
                    self.take(reply);
                    if last.is_some_and(|id| id == self.shown) && self.pending.is_none() {
                        return;
                    }
                }
                None => return,
            }
        }
    }

    /// Shows dark, or light.
    pub fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
        for pane in [&mut self.bar, &mut self.page, &mut self.status] {
            pane.set_dark(dark);
        }
        self.update();
    }

    /// Opens the find field with `query` and finds it.
    pub fn find(&mut self, query: &str) {
        self.field = Field::Find(query.to_string());
        self.page.find(&mut self.painter, query);
        self.update();
    }

    /// Asks for `url`, to show when it comes.
    fn go(&mut self, url: &str, then: Then) {
        let id = self.next;
        self.next += 1;
        let (fetch, _) = split(url);
        self.fetcher.request(id, fetch);
        self.pending = Some(Pending { id, url: url.to_string(), then });
        self.note.clear();
    }

    /// Follows a link, or an address typed, keeping this page for Back.
    fn visit(&mut self, url: &str) {
        let (to, fragment) = split(url);
        if to == split(&self.url).0 && self.pending.is_none() {
            // The same page: only a jump.
            self.back.push((self.url.clone(), self.page.scroll()));
            self.forward.clear();
            self.url = url.to_string();
            match fragment {
                Some(f) => _ = self.page.jump(f),
                None => self.page.scroll_to(0.0),
            }
            self.update();
            return;
        }
        if !self.url.is_empty() {
            self.back.push((self.url.clone(), self.page.scroll()));
        }
        self.forward.clear();
        self.go(url, fragment.map_or(Then::Top, |f| Then::Anchor(f.to_string())));
        self.update();
    }

    /// Back, or forward.
    fn history(&mut self, forward: bool) -> bool {
        let (from, to) =
            if forward { (&mut self.forward, &mut self.back) } else { (&mut self.back, &mut self.forward) };
        let Some((url, scroll)) = from.pop() else { return false };
        to.push((self.url.clone(), self.page.scroll()));
        self.go(&url, Then::Scroll(scroll));
        self.update();
        true
    }

    /// Handles a reply from the fetcher.
    fn take(&mut self, reply: Reply) {
        match reply {
            Reply::Page { id, url, doc } => {
                let Some(p) = self.pending.take_if(|p| p.id == id) else { return };
                let fragment = split(&p.url).1.map(str::to_string);
                self.url = match fragment {
                    Some(f) => format!("{url}#{f}"),
                    None => url,
                };
                self.title = doc.title.clone().unwrap_or_default();
                self.shown = id;
                self.page.set_doc(*doc, &HashMap::new());
                if let Field::Find(_) = self.field {
                    self.field = Field::None;
                }
                self.relayout();
                self.then(&p.then);
                // Pictures are still to come: keep where to scroll back to.
                self.pending = None;
                self.note = "Loading pictures…".into();
            }
            Reply::Pictures { id, pictures } => {
                if id != self.shown {
                    return;
                }
                let scroll = self.page.scroll();
                self.page.set_pictures(&pictures);
                self.relayout();
                self.page.scroll_by(scroll - self.page.scroll());
                self.note.clear();
            }
            Reply::Failed { id, url, error } => {
                if self.pending.as_ref().is_none_or(|p| p.id != id) {
                    return;
                }
                self.pending = None;
                self.url = url.clone();
                self.title = "Can't open the page".into();
                self.shown = id;
                let html = format!(
                    "<html><head><title>Can't open the page</title></head><body style=\"margin: 0; padding: 40px; font-family: sans-serif; color: #1f2328\">\
                     <h1 style=\"font-size: 22px\">Can't open the page</h1><p>{}</p><p style=\"color: #59636e\">{}</p></body></html>",
                    escape(&url),
                    escape(&error)
                );
                self.page.set_doc(simplehtml::normalize_first_party(&html), &HashMap::new());
                self.relayout();
            }
        }
        self.update();
    }

    fn then(&mut self, then: &Then) {
        match then {
            Then::Top => self.page.scroll_to(0.0),
            Then::Anchor(name) => _ = self.page.jump(name),
            Then::Scroll(y) => {
                self.page.scroll_to(0.0);
                self.page.scroll_by(*y);
            }
        }
    }

    /// Makes the bar and the status line again.
    fn update(&mut self) {
        let button = |on: bool, href: &str, text: &str| {
            if on {
                format!("<a class=btn href=\"{href}\">{text}</a>")
            } else {
                format!("<span class=off>{text}</span>")
            }
        };
        let mut html = format!("<html><head><style>{CHROME_STYLE}</style></head><body><div class=bar>");
        html.push_str(&button(!self.back.is_empty(), "nav:back", "&lsaquo;"));
        html.push_str(&button(!self.forward.is_empty(), "nav:forward", "&rsaquo;"));
        html.push_str(&button(true, "nav:reload", if self.loading() { "Stop" } else { "Reload" }));
        match &self.field {
            Field::Address(typed) => html.push_str(&format!("<span class=editing>{}|</span>", escape(typed))),
            Field::Find(q) => {
                let (at, n) = self.page.found();
                html.push_str(&format!("<span class=editing>Find: {}|</span>", escape(q)));
                if !q.is_empty() {
                    html.push_str(&format!("<span class=count>{at} of {n}</span>"));
                }
            }
            Field::None => {
                let shown = self.pending.as_ref().map_or(&self.url, |p| &p.url);
                html.push_str(&format!("<a class=address href=\"nav:address\">{}</a>", escape(shown)));
            }
        }
        html.push_str(&button(true, "nav:dark", if self.dark { "Light" } else { "Dark" }));
        html.push_str("</div></body></html>");
        self.bar.set_doc(chrome(&html), &HashMap::new());
        self.bar.resize(&mut self.painter, self.size.0, BAR);

        let line = match (self.page.hovered(), &self.pending) {
            (Some(link), _) => link.to_string(),
            (None, Some(p)) => format!("Loading {}…", p.url),
            (None, None) => self.note.clone(),
        };
        let html = format!(
            "<html><head><style>{CHROME_STYLE}</style></head><body><div class=status>{}</div></body></html>",
            escape(&line)
        );
        self.status.set_doc(chrome(&html), &HashMap::new());
        self.status.resize(&mut self.painter, self.size.0, STATUS);
    }

    fn relayout(&mut self) {
        let (w, h) = self.size;
        self.bar.resize(&mut self.painter, w, BAR);
        self.page.resize(&mut self.painter, w, h - BAR - STATUS);
        self.status.resize(&mut self.painter, w, STATUS);
    }

    /// Follows a link chosen on the page or the bar.
    fn follow(&mut self, href: &str) {
        if let Some(what) = href.strip_prefix("nav:") {
            match what {
                "back" => _ = self.history(false),
                "forward" => _ = self.history(true),
                "reload" => self.reload(),
                "dark" => self.set_dark(!self.dark),
                "address" => self.field = Field::Address(self.url.clone()),
                _ => {}
            }
            self.update();
            return;
        }
        if let Some(name) = href.strip_prefix('#') {
            self.visit(&format!("{}#{name}", split(&self.url).0));
            return;
        }
        let lower = href.to_ascii_lowercase();
        if ["http://", "https://", "file://"].iter().any(|s| lower.starts_with(s)) {
            self.visit(href);
        } else if !href.contains(':')
            && let Some(base) = simplehtml::url::Base::parse(&self.url)
        {
            // A link the page's base didn't resolve (a local file's).
            if let Some(to) = base.join(href) {
                self.visit(&to);
            }
        } else {
            self.note = format!("Not followed: {href}");
            self.update();
        }
    }

    fn reload(&mut self) {
        if self.pending.take().is_some() {
            // Stop: the reply, when it comes, is stale.
            return;
        }
        let url = self.url.clone();
        self.go(&url, Then::Scroll(self.page.scroll()));
    }

    fn key(&mut self, key: Key, shift: bool, command: bool, alt: bool) -> Response {
        let page_height = self.size.1 - BAR - STATUS - LINE;
        match (key, command, alt) {
            (Key::Char('q' | 'w'), true, _) => return Response::QUIT,
            (Key::Char('l'), true, _) => self.field = Field::Address(self.url.clone()),
            (Key::Char('f'), true, _) => self.field = Field::Find(String::new()),
            (Key::Char('g'), true, _) => _ = self.page.find_next(shift),
            (Key::Char('r'), true, _) => self.reload(),
            (Key::Char('d'), true, _) => self.set_dark(!self.dark),
            (Key::Char('['), true, _) | (Key::Left, _, true) => _ = self.history(false),
            (Key::Char(']'), true, _) | (Key::Right, _, true) => _ = self.history(true),
            (Key::Escape, _, _) => {
                if matches!(self.field, Field::Find(_)) {
                    self.page.find(&mut self.painter, "");
                }
                if self.field == Field::None {
                    self.page.blur();
                }
                self.field = Field::None;
            }
            (Key::Backspace, _, _) => match &mut self.field {
                Field::Address(t) => _ = t.pop(),
                Field::Find(q) => {
                    q.pop();
                    let q = q.clone();
                    self.page.find(&mut self.painter, &q);
                }
                Field::None => _ = self.history(false),
            },
            (Key::Enter, _, _) => match &self.field {
                Field::Address(t) => {
                    let url = address(t);
                    self.field = Field::None;
                    self.visit(&url);
                }
                Field::Find(_) => _ = self.page.find_next(shift),
                Field::None => {
                    if let Hit::Link(href) = self.page.activate() {
                        self.follow(&href);
                    } else {
                        self.relayout();
                    }
                }
            },
            (Key::Space, _, _) if self.field != Field::None => return Response::NOTHING,
            (Key::Tab, _, _) => _ = self.page.tab(shift),
            (Key::Up, _, _) => _ = self.page.scroll_by(-LINE),
            (Key::Down, _, _) => _ = self.page.scroll_by(LINE),
            (Key::PageUp, _, _) => _ = self.page.scroll_by(-page_height),
            (Key::PageDown, _, _) => _ = self.page.scroll_by(page_height),
            (Key::Space, _, _) => _ = self.page.scroll_by(if shift { -page_height } else { page_height }),
            (Key::Home, _, _) => self.page.scroll_to(0.0),
            (Key::End, _, _) => _ = self.page.scroll_by(f32::MAX),
            _ => return Response::NOTHING,
        }
        self.update();
        Response::REDRAW
    }
}

impl Ui for Browser {
    fn title(&self) -> String {
        match (self.title.is_empty(), self.loading()) {
            (_, true) => "Loading…".into(),
            (true, false) => self.url.clone(),
            (false, false) => self.title.clone(),
        }
    }

    fn hand(&self) -> bool {
        self.hand
    }

    fn event(&mut self, event: Event) -> Response {
        let page_top = BAR;
        let page_bottom = self.size.1 - STATUS;
        match event {
            Event::Resize { width, height } => {
                self.size = (width.max(320.0), height.max(BAR + STATUS + 100.0));
                self.relayout();
                self.update();
                Response::REDRAW
            }
            Event::Scroll { y, dy, .. } if y >= page_top && y < page_bottom => {
                Response::redraw_if(self.page.scroll_by(dy))
            }
            Event::Scroll { .. } => Response::NOTHING,
            Event::Move { x, y } => {
                let before = (self.bar.hovered().map(String::from), self.page.hovered().map(String::from));
                self.hand = if y < page_top {
                    self.page.leave();
                    self.bar.hover(x, y)
                } else if y < page_bottom {
                    self.bar.leave();
                    self.page.hover(x, y - page_top)
                } else {
                    self.bar.leave();
                    self.page.leave();
                    false
                };
                let after = (self.bar.hovered().map(String::from), self.page.hovered().map(String::from));
                if before != after {
                    self.update();
                }
                Response::redraw_if(before != after)
            }
            Event::Leave => {
                self.bar.leave();
                self.page.leave();
                self.hand = false;
                self.update();
                Response::REDRAW
            }
            Event::Click { x, y } => {
                let hit = if y < page_top {
                    self.bar.click(x, y)
                } else if y < page_bottom {
                    if self.field != Field::None {
                        self.field = Field::None;
                    }
                    self.page.click(x, y - page_top)
                } else {
                    Hit::Nothing
                };
                match hit {
                    Hit::Link(href) => self.follow(&href),
                    Hit::Toggled => self.relayout(),
                    Hit::Nothing => {}
                }
                self.update();
                Response::REDRAW
            }
            Event::Key { key, shift, command, alt } => self.key(key, shift, command, alt),
            Event::Text(text) => {
                match &mut self.field {
                    Field::Address(t) => t.push_str(&text),
                    Field::Find(q) => {
                        q.push_str(&text);
                        let q = q.clone();
                        self.page.find(&mut self.painter, &q);
                    }
                    Field::None => return Response::NOTHING,
                }
                self.update();
                Response::REDRAW
            }
            Event::Wake => {
                while let Some(reply) = self.fetcher.try_reply() {
                    self.take(reply);
                }
                Response::REDRAW
            }
        }
    }

    fn draw(&mut self, pixmap: &mut PixmapMut, scale: f32) {
        pixmap.fill(if self.dark { Color::from_rgba8(30, 30, 32, 255) } else { Color::WHITE });
        self.page.draw(&mut self.painter, pixmap, 0.0, BAR, scale);
        self.bar.draw(&mut self.painter, pixmap, 0.0, 0.0, scale);
        self.status.draw(&mut self.painter, pixmap, 0.0, self.size.1 - STATUS, scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// A web server on localhost for the tests, which answers each path
    /// with what `route` says.
    /// An answer: its status, extra headers, content type and body.
    type Answer = (u16, &'static str, &'static str, Vec<u8>);

    fn serve(route: fn(&str) -> Answer) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(&stream);
                    let mut first = String::new();
                    reader.read_line(&mut first).ok();
                    let mut line = String::new();
                    while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                        line.clear();
                    }
                    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let (status, headers, kind, body) = route(&path);
                    let mut out = &stream;
                    let head = format!(
                        "HTTP/1.1 {status} X\r\n{headers}Content-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    out.write_all(head.as_bytes()).ok();
                    out.write_all(&body).ok();
                });
            }
        });
        at
    }

    /// A 2x2 red PNG.
    fn red() -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().unwrap().write_image_data(&[255, 0, 0, 255].repeat(4)).unwrap();
        out
    }

    fn site(path: &str) -> Answer {
        match path {
            "/" => (200, "", "text/html", b"<title>Home</title><p><a href='/two'>two</a> <a href='old'>old</a> <a href='#end'>end</a> <a href='mailto:x@example.com'>mail</a></p><p style='height: 2000px'>tall</p><h2 id=end>End</h2><img src='red.png'>".to_vec()),
            "/two" => (200, "", "text/html; charset=utf-8", b"<title>Two</title><p>The second page</p>".to_vec()),
            "/old" => (301, "Location: /two\r\n", "text/html", Vec::new()),
            "/red.png" => (200, "", "image/png", red()),
            "/notes.txt" => (200, "", "text/plain", b"a <b> plain note".to_vec()),
            "/styled" => (200, "", "text/html", br#"<title>Styled</title>
<link rel="stylesheet" href="css/hide.css">
<link rel=stylesheet media=print href="/print.css">
<link rel="stylesheet" href="/big.css">
<link rel="stylesheet" href="/notcss.css">
<link rel="stylesheet" href="/escape.css">
<!-- <link rel="stylesheet" href="/print.css"> -->
<p class="gone">hidden by the sheet</p><p class="kept">shown</p>"#
                .to_vec()),
            "/css/hide.css" => (200, "", "text/css; charset=utf-8", b".gone { display: none }".to_vec()),
            "/print.css" => (200, "", "text/css", b"p { display: none }".to_vec()),
            "/big.css" => (200, "", "text/css", [b"p{display:none}".as_slice(), &vec![b' '; 2 << 20]].concat()),
            "/notcss.css" => (200, "", "text/html", b"p { display: none }".to_vec()),
            "/escape.css" => (200, "", "text/css", b".x{}</style><p>broke out</p><style>".to_vec()),
            "/slow" => {
                std::thread::sleep(Duration::from_millis(1500));
                (200, "", "text/html", b"<title>Slow</title>".to_vec())
            }
            _ => (404, "", "text/html", b"<title>Not found</title>".to_vec()),
        }
    }

    fn browser(url: &str) -> Browser {
        let mut b = Browser::new(Waker::none(), url);
        b.event(Event::Resize { width: 800.0, height: 600.0 });
        b.settle(Duration::from_secs(10));
        b
    }

    #[test]
    fn links_load_pages_and_back_and_forward_return() {
        let at = serve(site);
        let mut b = browser(&format!("{at}/"));
        assert_eq!(b.title(), "Home");
        b.follow(&format!("{at}/two"));
        assert!(b.loading());
        b.settle(Duration::from_secs(10));
        assert_eq!(b.title(), "Two");
        assert!(b.history(false));
        b.settle(Duration::from_secs(10));
        assert_eq!(b.title(), "Home");
        assert!(b.history(true));
        b.settle(Duration::from_secs(10));
        assert_eq!(b.title(), "Two");
    }

    #[test]
    fn relative_links_resolve_and_redirects_are_followed() {
        let at = serve(site);
        let b = browser(&format!("{at}/"));
        assert!(b.page.doc().links.contains(&format!("{at}/old")), "{:?}", b.page.doc().links);
        let mut b = browser(&format!("{at}/old"));
        assert_eq!(b.title(), "Two");
        assert_eq!(b.url, format!("{at}/two"), "the address is where the redirect went");
        b.follow("mailto:x@example.com");
        assert_eq!(b.note, "Not followed: mailto:x@example.com");
    }

    #[test]
    fn an_anchor_link_jumps_without_fetching() {
        let at = serve(site);
        let mut b = browser(&format!("{at}/"));
        b.follow("#end");
        assert!(!b.loading());
        assert!(b.page.scroll() > 1000.0, "{}", b.page.scroll());
        assert!(b.history(false));
        b.settle(Duration::from_secs(10));
        assert_eq!(b.page.scroll(), 0.0);
    }

    #[test]
    fn pictures_come_after_the_page() {
        let at = serve(site);
        let b = browser(&format!("{at}/"));
        let image = b.page.layout().paints.iter().find_map(|p| match p {
            simplehtml::layout::Paint::Image { rect, .. } => Some(*rect),
            _ => None,
        });
        assert_eq!(image.map(|r| (r.w, r.h)), Some((2.0, 2.0)), "laid out at the picture's size");
    }

    #[test]
    fn a_slow_page_doesnt_hold_the_window() {
        let at = serve(site);
        let mut b = browser(&format!("{at}/"));
        let started = std::time::Instant::now();
        b.follow(&format!("{at}/slow"));
        // Input goes on while it loads, and a newer request wins.
        b.event(Event::Key { key: Key::Down, shift: false, command: false, alt: false });
        b.follow(&format!("{at}/two"));
        assert!(started.elapsed() < Duration::from_millis(500), "{:?}", started.elapsed());
        b.settle(Duration::from_secs(10));
        assert_eq!(b.title(), "Two");
        std::thread::sleep(Duration::from_millis(1700));
        b.event(Event::Wake);
        assert_eq!(b.title(), "Two", "the slow page's reply is stale");
    }

    /// A page's linked stylesheets apply, in their place; print, too big,
    /// not CSS and commented-out ones don't, and none ends its element early.
    #[test]
    fn linked_stylesheets_apply() {
        let at = serve(site);
        let b = browser(&format!("{at}/styled"));
        assert_eq!(b.title(), "Styled");
        let text = simplehtml::text::plain_text(b.page.doc());
        assert!(text.contains("shown"), "{text}");
        assert!(!text.contains("hidden by the sheet"), "{text}");
        assert!(!text.contains("broke out"), "{text}");
    }

    #[test]
    fn plain_text_failures_and_typed_addresses() {
        let at = serve(site);
        let b = browser(&format!("{at}/notes.txt"));
        assert!(simplehtml::text::plain_text(b.page.doc()).contains("a <b> plain note"));
        let b = browser("http://127.0.0.1:1/");
        assert_eq!(b.title(), "Can't open the page");
        assert_eq!(address("example.com"), "https://example.com");
        assert_eq!(address("/tmp/a.html"), "file:///tmp/a.html");
        assert_eq!(address("http://x/"), "http://x/");
    }
}
