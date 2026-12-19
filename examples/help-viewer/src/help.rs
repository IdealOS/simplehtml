//! The help viewer's window: a bar (back, forward, the page's title, find
//! and search), the contents down the left and the page. The bar and the
//! contents are simplehtml pages too, made afresh when they change, with
//! `nav:` links for their buttons.

use std::collections::HashMap;

use simplehtml::{Limits, Profile};
use simplehtml_paint::Painter;
use simplehtml_paint::tiny_skia::{Color, PixmapMut};
use simplehtml_viewer::{Event, Hit, Key, Pane, Response, Ui, escape};

use crate::library::{Library, SCHEMES};

/// The bar's height and the contents' width, in CSS pixels.
const BAR: f32 = 48.0;
const SIDE: f32 = 232.0;
/// How far an arrow key scrolls.
const LINE: f32 = 40.0;

/// What the viewer does with a link in one of [`SCHEMES`] (`app:mail`,
/// `settings:display`): the program embedding it opens the app or the
/// setting. It returns a line for the bar, to say what it did.
pub type Schemes = Box<dyn FnMut(&str) -> String>;

/// What the page pane shows.
#[derive(Clone, Debug, PartialEq)]
enum Place {
    /// A page of the library, by its index.
    Page(usize),
    /// The results of searching for these words.
    Search(String),
}

/// The bar's text field, when one is open.
#[derive(Clone, Debug, PartialEq)]
enum Field {
    None,
    /// Find in this page.
    Find(String),
    /// Search every page.
    Search(String),
}

/// Which pane a point is in.
#[derive(Clone, Copy, PartialEq)]
enum Region {
    Bar,
    Side,
    Page,
}

/// The help viewer, as a [`Ui`].
pub struct Help {
    library: Library,
    painter: Painter,
    bar: Pane,
    side: Pane,
    page: Pane,
    place: Place,
    back: Vec<(Place, f32)>,
    forward: Vec<(Place, f32)>,
    field: Field,
    /// What the last scheme link or mistake said, in the bar until the next page.
    status: String,
    schemes: Schemes,
    dark: bool,
    size: (f32, f32),
    hand: bool,
}

/// The bar's and the contents' own links.
fn chrome(html: &str) -> simplehtml::Doc {
    let limits = Limits { link_schemes: &["nav:"], ..Limits::of(Profile::FirstParty) };
    simplehtml::normalize_profile_with(html, Profile::FirstParty, &limits)
}

const CHROME_STYLE: &str = "
body { margin: 0; font-family: sans-serif; font-size: 14px; color: #1f2328; background: #f6f8fa; }
.bar { display: flex; align-items: center; gap: 8px; height: 47px; padding: 0 12px; border-bottom: 1px solid #d0d7de; }
.btn { padding: 4px 10px; border: 1px solid #d0d7de; border-radius: 6px; background: #ffffff; color: #1f2328; text-decoration: none; }
.off { padding: 4px 10px; border: 1px solid #e5e8eb; border-radius: 6px; color: #a0a8b0; }
.title { flex: 1; font-weight: bold; white-space: nowrap; overflow: hidden; }
.status { flex: 1; color: #0969da; white-space: nowrap; overflow: hidden; }
.field { padding: 4px 8px; border: 2px solid #0969da; border-radius: 6px; background: #ffffff; width: 220px; white-space: nowrap; overflow: hidden; }
.count { color: #59636e; font-size: 13px; }
nav { padding: 12px 8px; }
nav h2 { font-size: 11px; color: #59636e; letter-spacing: 1px; margin: 4px 10px 8px; }
nav a { display: block; padding: 5px 10px; border-radius: 6px; color: #1f2328; text-decoration: none; }
nav a.on { background: #ddf4ff; color: #0969da; font-weight: bold; }
";

impl Help {
    /// A viewer of `library`, at its first page, handing links in
    /// [`SCHEMES`] to `schemes`.
    pub fn new(library: Library, schemes: Schemes) -> Help {
        let empty = || Pane::new(simplehtml::normalize(""));
        let mut help = Help {
            library,
            painter: Painter::new(),
            bar: empty(),
            side: empty(),
            page: empty(),
            place: Place::Page(0),
            back: Vec::new(),
            forward: Vec::new(),
            field: Field::None,
            status: String::new(),
            schemes,
            dark: false,
            size: (900.0, 640.0),
            hand: false,
        };
        help.show(Place::Page(0));
        help
    }

    /// Shows the page at `path` (relative to the library, with an optional
    /// `#fragment`), as a link to it would. Whether there is one.
    pub fn open(&mut self, path: &str) -> bool {
        match self.library.resolve(0, &format!("/{path}")) {
            Some((i, fragment)) => {
                self.go(Place::Page(i), fragment.as_deref());
                true
            }
            None => false,
        }
    }

    /// Shows the library dark, or light.
    pub fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
        for pane in [&mut self.bar, &mut self.side, &mut self.page] {
            pane.set_dark(dark);
        }
        self.relayout();
    }

    /// Opens the find field with `query` and finds it in the page.
    pub fn find(&mut self, query: &str) {
        self.field = Field::Find(query.to_string());
        self.page.find(&mut self.painter, query);
        self.update_bar();
    }

    /// Searches every page for `query` and shows the results.
    pub fn search(&mut self, query: &str) {
        self.field = Field::None;
        self.go(Place::Search(query.to_string()), None);
    }

    /// Goes to `place` (and its `fragment`), keeping where it was for Back.
    fn go(&mut self, place: Place, fragment: Option<&str>) {
        self.back.push((self.place.clone(), self.page.scroll()));
        self.forward.clear();
        if place != self.place {
            self.show(place);
        }
        if let Some(f) = fragment {
            self.page.jump(f);
        }
        self.update_bar();
    }

    /// Back (or forward, if `forward`) in the history.
    fn history(&mut self, forward: bool) -> bool {
        let (from, to) =
            if forward { (&mut self.forward, &mut self.back) } else { (&mut self.back, &mut self.forward) };
        let Some((place, scroll)) = from.pop() else { return false };
        to.push((self.place.clone(), self.page.scroll()));
        if place != self.place {
            self.show(place);
        }
        self.page.scroll_to(0.0);
        self.page.scroll_by(scroll);
        self.update_bar();
        true
    }

    /// Puts `place` in the page pane, and makes the contents and the bar
    /// say so.
    fn show(&mut self, place: Place) {
        self.status.clear();
        let (doc, pictures) = match &place {
            Place::Page(i) => match self.library.read(*i) {
                Ok(page) => (page.doc, page.pictures),
                Err(e) => {
                    self.status = e;
                    return;
                }
            },
            Place::Search(query) => (crate::library::normalize(&self.results(query)), HashMap::new()),
        };
        self.place = place;
        self.page.set_doc(doc, &pictures);
        if let Field::Find(q) = &self.field {
            let q = q.clone();
            self.page.resize(&mut self.painter, self.size.0 - SIDE - 1.0, self.size.1 - BAR);
            self.page.find(&mut self.painter, &q);
        }
        self.update_side();
        self.update_bar();
        self.relayout();
    }

    /// The search results page for `query`.
    fn results(&self, query: &str) -> String {
        let found = self.library.search(query);
        let mut html = format!(
            "<html><head><title>Search</title><style>\
             body {{ margin: 0; padding: 24px 32px; font-family: sans-serif; font-size: 15px; color: #1f2328; }}\
             h1 {{ font-size: 24px; margin: 0 0 4px; }} .n {{ color: #59636e; margin: 0 0 20px; }}\
             .hit {{ margin: 0 0 18px; }} .hit a {{ font-size: 17px; color: #0969da; }}\
             .hit p {{ margin: 4px 0 0; color: #59636e; font-size: 14px; }}\
             </style></head><body><h1>Search: {}</h1><p class=n>{}</p>",
            escape(query),
            match found.len() {
                0 => "No pages have all of those words.".to_string(),
                1 => "1 page".to_string(),
                n => format!("{n} pages"),
            }
        );
        for f in found {
            let entry = &self.library.pages[f.page];
            html.push_str(&format!(
                "<div class=hit><a href=\"/{}\">{}</a> <span class=n>{} {}</span><p>{}</p></div>",
                escape(&entry.path),
                escape(&entry.title),
                f.count,
                if f.count == 1 { "match" } else { "matches" },
                escape(&f.snippet)
            ));
        }
        html.push_str("</body></html>");
        html
    }

    fn update_side(&mut self) {
        let mut html =
            format!("<html><head><style>{CHROME_STYLE}</style></head><body><nav><h2>CONTENTS</h2>");
        for (i, entry) in self.library.pages.iter().enumerate() {
            let on = if self.place == Place::Page(i) { " class=on" } else { "" };
            let indent = 10 + 14 * entry.depth;
            html.push_str(&format!(
                "<a href=\"nav:page-{i}\"{on} style=\"padding-left: {indent}px\">{}</a>",
                escape(&entry.title)
            ));
        }
        html.push_str("</nav></body></html>");
        let scroll = self.side.scroll();
        self.side.set_doc(chrome(&html), &HashMap::new());
        self.side.resize(&mut self.painter, SIDE, self.size.1 - BAR);
        self.side.scroll_by(scroll);
    }

    fn update_bar(&mut self) {
        let button = |on: bool, href: &str, text: &str| {
            if on {
                format!("<a class=btn href=\"{href}\">{text}</a>")
            } else {
                format!("<span class=off>{text}</span>")
            }
        };
        let mut html = format!("<html><head><style>{CHROME_STYLE}</style></head><body><div class=bar>");
        html.push_str(&button(!self.back.is_empty(), "nav:back", "&lsaquo; Back"));
        html.push_str(&button(!self.forward.is_empty(), "nav:forward", "Forward &rsaquo;"));
        if self.status.is_empty() {
            html.push_str(&format!("<span class=title>{}</span>", escape(&self.title_of_place())));
        } else {
            html.push_str(&format!("<span class=status>{}</span>", escape(&self.status)));
        }
        match &self.field {
            Field::None => {
                html.push_str(&button(true, "nav:find", "Find"));
                html.push_str(&button(true, "nav:search", "Search"));
            }
            Field::Find(q) => {
                let (at, n) = self.page.found();
                html.push_str(&format!("<span class=field>Find: {}|</span>", escape(q)));
                if !q.is_empty() {
                    html.push_str(&format!("<span class=count>{at} of {n}</span>"));
                }
            }
            Field::Search(q) => {
                html.push_str(&format!("<span class=field>Search all: {}|</span>", escape(q)));
            }
        }
        html.push_str(&button(true, "nav:dark", if self.dark { "Light" } else { "Dark" }));
        html.push_str("</div></body></html>");
        self.bar.set_doc(chrome(&html), &HashMap::new());
        self.bar.resize(&mut self.painter, self.size.0, BAR);
    }

    fn title_of_place(&self) -> String {
        match &self.place {
            Place::Page(i) => self.library.pages[*i].title.clone(),
            Place::Search(q) => format!("Search: {q}"),
        }
    }

    fn relayout(&mut self) {
        let (w, h) = self.size;
        self.bar.resize(&mut self.painter, w, BAR);
        self.side.resize(&mut self.painter, SIDE, h - BAR);
        self.page.resize(&mut self.painter, (w - SIDE - 1.0).max(100.0), h - BAR);
    }

    fn region(&self, x: f32, y: f32) -> (Region, f32, f32) {
        if y < BAR {
            (Region::Bar, x, y)
        } else if x < SIDE {
            (Region::Side, x, y - BAR)
        } else {
            (Region::Page, x - SIDE - 1.0, y - BAR)
        }
    }

    fn pane(&mut self, region: Region) -> &mut Pane {
        match region {
            Region::Bar => &mut self.bar,
            Region::Side => &mut self.side,
            Region::Page => &mut self.page,
        }
    }

    /// Follows a link chosen on the page, the contents or the bar.
    fn follow(&mut self, href: &str) {
        if let Some(what) = href.strip_prefix("nav:") {
            match what {
                "back" => _ = self.history(false),
                "forward" => _ = self.history(true),
                "find" => self.open_field(Field::Find(String::new())),
                "search" => self.open_field(Field::Search(String::new())),
                "dark" => self.set_dark(!self.dark),
                page => {
                    if let Some(i) = page.strip_prefix("page-").and_then(|n| n.parse().ok()) {
                        self.go(Place::Page(i), None);
                    }
                }
            }
            return;
        }
        if SCHEMES.iter().any(|s| href.starts_with(s)) {
            self.status = (self.schemes)(href);
            self.update_bar();
            return;
        }
        let from = match self.place {
            Place::Page(i) => i,
            Place::Search(_) => 0,
        };
        match self.library.resolve(from, href) {
            Some((i, fragment)) if Place::Page(i) == self.place => {
                self.go(Place::Page(i), fragment.as_deref());
            }
            Some((i, fragment)) => self.go(Place::Page(i), fragment.as_deref()),
            None if href.contains(':') => {
                self.status = format!("Opens outside the help: {href}");
                self.update_bar();
            }
            None => {
                self.status = format!("No page {href} in this help");
                self.update_bar();
            }
        }
    }

    fn open_field(&mut self, field: Field) {
        self.field = field;
        self.update_bar();
    }

    fn close_field(&mut self) {
        if matches!(self.field, Field::Find(_)) {
            self.page.find(&mut self.painter, "");
        }
        self.field = Field::None;
        self.update_bar();
    }

    fn key(&mut self, key: Key, shift: bool, command: bool, alt: bool) -> Response {
        let page_height = self.size.1 - BAR - LINE;
        match (key, command, alt) {
            (Key::Char('q' | 'w'), true, _) => return Response::QUIT,
            (Key::Char('f'), true, _) if shift => self.open_field(Field::Search(String::new())),
            (Key::Char('f'), true, _) => self.open_field(Field::Find(String::new())),
            (Key::Char('k'), true, _) => self.open_field(Field::Search(String::new())),
            (Key::Char('g'), true, _) => {
                self.page.find_next(shift);
                self.update_bar();
            }
            (Key::Char('d'), true, _) => self.set_dark(!self.dark),
            (Key::Char('['), true, _) | (Key::Left, _, true) => _ = self.history(false),
            (Key::Char(']'), true, _) | (Key::Right, _, true) => _ = self.history(true),
            (Key::Escape, _, _) if self.field != Field::None => self.close_field(),
            (Key::Escape, _, _) => self.page.blur(),
            (Key::Backspace, _, _) => match &mut self.field {
                Field::Find(q) => {
                    q.pop();
                    let q = q.clone();
                    self.find(&q);
                }
                Field::Search(q) => {
                    q.pop();
                    self.update_bar();
                }
                Field::None => _ = self.history(false),
            },
            (Key::Enter, _, _) => match &self.field {
                Field::Find(_) => {
                    self.page.find_next(shift);
                    self.update_bar();
                }
                Field::Search(q) => {
                    let q = q.clone();
                    self.search(&q);
                }
                Field::None => {
                    if let Hit::Link(href) = self.page.activate() {
                        self.follow(&href);
                    }
                }
            },
            // With a field open, Space is text.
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
        Response::REDRAW
    }
}

impl Ui for Help {
    fn title(&self) -> String {
        format!("{} — Help", self.title_of_place())
    }

    fn hand(&self) -> bool {
        self.hand
    }

    fn event(&mut self, event: Event) -> Response {
        match event {
            Event::Resize { width, height } => {
                self.size = (width.max(SIDE + 200.0), height.max(BAR + 100.0));
                self.relayout();
                Response::REDRAW
            }
            Event::Scroll { x, y, dy } => {
                let (region, _, _) = self.region(x, y);
                Response::redraw_if(self.pane(region).scroll_by(dy))
            }
            Event::Move { x, y } => {
                let before = [self.bar.hovered(), self.side.hovered(), self.page.hovered()]
                    .map(|h| h.map(String::from));
                let (region, px, py) = self.region(x, y);
                for r in [Region::Bar, Region::Side, Region::Page] {
                    if r != region {
                        self.pane(r).leave();
                    }
                }
                self.hand = self.pane(region).hover(px, py);
                let after = [self.bar.hovered(), self.side.hovered(), self.page.hovered()]
                    .map(|h| h.map(String::from));
                Response::redraw_if(before != after)
            }
            Event::Leave => {
                for r in [Region::Bar, Region::Side, Region::Page] {
                    self.pane(r).leave();
                }
                self.hand = false;
                Response::REDRAW
            }
            Event::Click { x, y } => {
                let (region, px, py) = self.region(x, y);
                match self.pane(region).click(px, py) {
                    Hit::Link(href) => self.follow(&href),
                    Hit::Toggled => self.relayout(),
                    Hit::Nothing => {}
                }
                Response::REDRAW
            }
            Event::Key { key, shift, command, alt } => self.key(key, shift, command, alt),
            Event::Text(text) => match &mut self.field {
                Field::Find(q) => {
                    q.push_str(&text);
                    let q = q.clone();
                    self.find(&q);
                    Response::REDRAW
                }
                Field::Search(q) => {
                    q.push_str(&text);
                    self.update_bar();
                    Response::REDRAW
                }
                Field::None => Response::NOTHING,
            },
            Event::Wake => Response::NOTHING,
        }
    }

    fn draw(&mut self, pixmap: &mut PixmapMut, scale: f32) {
        // The lines between the panes are what shows of this.
        pixmap.fill(if self.dark {
            Color::from_rgba8(60, 62, 66, 255)
        } else {
            Color::from_rgba8(208, 215, 222, 255)
        });
        self.bar.draw(&mut self.painter, pixmap, 0.0, 0.0, scale);
        self.side.draw(&mut self.painter, pixmap, 0.0, BAR, scale);
        self.page.draw(&mut self.painter, pixmap, SIDE + 1.0, BAR, scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    fn help() -> (Help, Arc<Mutex<Vec<String>>>) {
        let library = Library::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("docs")).unwrap();
        let opened = Arc::new(Mutex::new(Vec::new()));
        let log = opened.clone();
        let mut help = Help::new(
            library,
            Box::new(move |href| {
                log.lock().unwrap().push(href.to_string());
                format!("Opened {href}")
            }),
        );
        help.event(Event::Resize { width: 900.0, height: 640.0 });
        (help, opened)
    }

    #[test]
    fn links_go_to_pages_and_back_and_forward_return() {
        let (mut help, _) = help();
        assert_eq!(help.place, Place::Page(0));
        assert!(help.open("details.html"));
        let details = help.place.clone();
        assert_ne!(details, Place::Page(0));
        help.key(Key::Char('['), false, true, false);
        assert_eq!(help.place, Place::Page(0));
        help.key(Key::Char(']'), false, true, false);
        assert_eq!(help.place, details);
    }

    #[test]
    fn scheme_links_go_to_the_program() {
        let (mut help, opened) = help();
        help.follow("app:mail");
        help.follow("settings:display");
        assert_eq!(*opened.lock().unwrap(), ["app:mail", "settings:display"]);
        assert_eq!(help.status, "Opened settings:display");
        assert_eq!(help.place, Place::Page(0), "a scheme link doesn't leave the page");
    }

    #[test]
    fn typing_in_the_search_field_and_enter_shows_results() {
        let (mut help, _) = help();
        help.key(Key::Char('k'), false, true, false);
        help.event(Event::Text("flex".into()));
        help.key(Key::Enter, false, false, false);
        assert_eq!(help.place, Place::Search("flex".into()));
        assert!(!help.page.doc().links.is_empty(), "a result links to its page");
        let first = help.page.doc().links[0].clone();
        help.follow(&first);
        assert!(matches!(help.place, Place::Page(_)), "{:?}", help.place);
    }

    #[test]
    fn find_in_page_counts_in_the_bar() {
        let (mut help, _) = help();
        help.key(Key::Char('f'), false, true, false);
        help.event(Event::Text("page".into()));
        let (_, n) = help.page.found();
        assert!(n > 0);
        assert!(simplehtml::text::plain_text(help.bar.doc()).contains(&format!("1 of {n}")));
        help.key(Key::Escape, false, false, false);
        assert_eq!(help.page.found(), (0, 0));
    }
}
