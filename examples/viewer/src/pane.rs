//! One page in a rectangle of a window: laid out to fit its width, scrolled,
//! with its links (hovered, focused with Tab, chosen), `<details>` that open
//! and close, `#anchor` jumps, find in page and dark mode.

use std::collections::HashMap;
use std::sync::Arc;

use simplehtml::layout::{COMMAND, Layout, Measure, Paint, Rect, TOGGLE};
use simplehtml::pictures::Picture;
use simplehtml::{Doc, Kind, NodeId, Profile, Rgba, theme};
use simplehtml_paint::tiny_skia::{
    self, Color, FillRule, Paint as Brush, PathBuilder, Pixmap, PixmapMut, PixmapPaint, Stroke, Transform,
};
use simplehtml_paint::{Painter, Pictures, View};

/// What choosing a link (a click, or Enter on the focused one) did.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// Nothing: no link there.
    Nothing,
    /// A link to `href`, for the program to follow.
    Link(String),
    /// A `<details>` opened or closed; the page is laid out again.
    Toggled,
}

/// A page shown in a pane. Positions passed to it are in CSS pixels from
/// the pane's top left.
pub struct Pane {
    doc: Doc,
    pictures: Pictures,
    /// Light pages shown dark ([`simplehtml::theme`]), first-party ones only.
    dark: bool,
    dark_untrusted: bool,
    laid: Layout,
    /// What's drawn: `laid`, turned dark when it should be.
    shown: Layout,
    zoom: f32,
    width: f32,
    height: f32,
    scroll: f32,
    stale: bool,
    focus: Option<usize>,
    hover: Option<usize>,
    find: String,
    /// Where `find` was found, in page coordinates (before the zoom).
    found: Vec<Rect>,
    current: usize,
    /// The pane drawn last, kept to draw again into.
    canvas: Option<Pixmap>,
}

impl Pane {
    /// A pane showing `doc`, with no pictures.
    pub fn new(doc: Doc) -> Pane {
        Pane {
            doc,
            pictures: Pictures::default(),
            dark: false,
            dark_untrusted: false,
            laid: Layout::default(),
            shown: Layout::default(),
            zoom: 1.0,
            width: 0.0,
            height: 0.0,
            scroll: 0.0,
            stale: true,
            focus: None,
            hover: None,
            find: String::new(),
            found: Vec::new(),
            current: 0,
            canvas: None,
        }
    }

    /// Shows `doc` with `pictures` instead, from its top, keeping the size,
    /// theme and what's being found.
    pub fn set_doc(&mut self, doc: Doc, pictures: &HashMap<NodeId, Arc<Picture>>) {
        self.doc = doc;
        self.pictures = Pictures::new(pictures);
        self.scroll = 0.0;
        self.focus = None;
        self.hover = None;
        self.current = 0;
        self.stale = true;
    }

    /// Gives the page its pictures, which came later than the page: it's
    /// laid out again with their sizes, where it was scrolled to.
    pub fn set_pictures(&mut self, pictures: &HashMap<NodeId, Arc<Picture>>) {
        self.pictures = Pictures::new(pictures);
        self.stale = true;
    }

    /// The page shown.
    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    /// Its layout, as last laid out.
    pub fn layout(&self) -> &Layout {
        &self.laid
    }

    /// Shows first-party pages dark, or not.
    pub fn set_dark(&mut self, dark: bool) {
        if dark != self.dark {
            self.dark = dark;
            self.stale = true;
        }
    }

    /// Turns untrusted pages (the web's, email) dark too when dark, as a
    /// browser's reader might. By default they're shown as their authors
    /// made them.
    pub fn set_dark_untrusted(&mut self, yes: bool) {
        if yes != self.dark_untrusted {
            self.dark_untrusted = yes;
            self.stale = true;
        }
    }

    /// Whether the page is shown dark.
    fn is_dark(&self) -> bool {
        self.dark && (self.dark_untrusted || self.doc.profile == Profile::FirstParty)
    }

    /// Lays the page out for a pane `width` by `height` CSS pixels, if that
    /// or the page changed since it was last.
    pub fn resize(&mut self, painter: &mut Painter, width: f32, height: f32) {
        let width = width.max(1.0);
        self.height = height.max(1.0);
        if !self.stale && width == self.width {
            self.scroll_by(0.0);
            return;
        }
        self.width = width;
        self.stale = false;
        let (laid, zoom) = painter.fit(&self.doc, width, &self.pictures);
        self.laid = laid;
        self.zoom = zoom;
        self.shown = if self.is_dark() {
            Layout {
                paints: self.laid.paints.iter().map(theme::dark_paint).collect(),
                background: theme::dark_fill(self.laid.background),
                ..Layout::default()
            }
        } else {
            Layout { paints: self.laid.paints.clone(), background: self.laid.background, ..Layout::default() }
        };
        let query = std::mem::take(&mut self.find);
        self.find(painter, &query);
        self.scroll_by(0.0);
    }

    /// How far down the page the pane's top is, in CSS pixels.
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// The page's height as shown, in CSS pixels.
    pub fn content_height(&self) -> f32 {
        self.laid.height * self.zoom
    }

    /// Scrolls by `dy` CSS pixels, down for positive, within the page.
    /// Whether it moved.
    pub fn scroll_by(&mut self, dy: f32) -> bool {
        let most = (self.content_height() - self.height).max(0.0);
        let to = (self.scroll + dy).clamp(0.0, most);
        let moved = to != self.scroll;
        self.scroll = to;
        moved
    }

    /// Scrolls so the page's `y` (in CSS pixels as laid out) is at the top.
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll = 0.0;
        self.scroll_by(y * self.zoom);
    }

    /// Scrolls to the anchor `name` (an `id`, or an `<a name>`). Whether
    /// the page has it.
    pub fn jump(&mut self, name: &str) -> bool {
        match self.laid.anchors.iter().find(|(n, _)| n == name) {
            Some(&(_, y)) => {
                self.scroll_to(y);
                true
            }
            None => false,
        }
    }

    /// The link under (`x`, `y`), by its index in the layout's links.
    fn link_at(&self, x: f32, y: f32) -> Option<usize> {
        let area = self.laid.link_at(x / self.zoom, (y + self.scroll) / self.zoom)?;
        self.laid.links.iter().position(|l| std::ptr::eq(l, area))
    }

    /// The pointer is at (`x`, `y`): whether it's over a link, for a hand
    /// cursor.
    pub fn hover(&mut self, x: f32, y: f32) -> bool {
        self.hover = self.link_at(x, y);
        self.hover.is_some()
    }

    /// The link a hover is over, if any: its address, for a status line.
    pub fn hovered(&self) -> Option<&str> {
        let link = self.laid.links.get(self.hover?)?.link;
        self.doc.links.get(link as usize).map(String::as_str)
    }

    /// The pointer left the pane.
    pub fn leave(&mut self) {
        self.hover = None;
    }

    /// A click at (`x`, `y`).
    pub fn click(&mut self, x: f32, y: f32) -> Hit {
        match self.link_at(x, y) {
            Some(i) => {
                self.focus = Some(i);
                self.choose(i)
            }
            None => {
                self.focus = None;
                Hit::Nothing
            }
        }
    }

    /// Moves the focus to the next link (or the one before, `back`), and
    /// scrolls it into view. Whether there was one to move to: past the
    /// last, the focus leaves the page.
    pub fn tab(&mut self, back: bool) -> bool {
        let n = self.laid.links.len();
        self.focus = match (self.focus, back) {
            (_, _) if n == 0 => None,
            (None, false) => Some(0),
            (None, true) => Some(n - 1),
            (Some(i), false) => (i + 1 < n).then_some(i + 1),
            (Some(i), true) => i.checked_sub(1),
        };
        if let Some(r) = self.focus.and_then(|i| self.laid.links[i].rects.first().copied()) {
            self.show(r);
        }
        self.focus.is_some()
    }

    /// Whether a link has the focus.
    pub fn focused(&self) -> bool {
        self.focus.is_some()
    }

    /// Takes the focus away.
    pub fn blur(&mut self) {
        self.focus = None;
    }

    /// Chooses the focused link, as Enter does.
    pub fn activate(&mut self) -> Hit {
        match self.focus {
            Some(i) => self.choose(i),
            None => Hit::Nothing,
        }
    }

    fn choose(&mut self, i: usize) -> Hit {
        let area = &self.laid.links[i];
        match area.link {
            TOGGLE => {
                // The summary's parent is its <details>.
                let summary = area.node;
                let details = self.doc.nodes.iter().position(|n| n.children.contains(&summary));
                if let Some(Kind::Details { open }) = details.map(|d| &mut self.doc.nodes[d].kind) {
                    *open = !*open;
                    self.stale = true;
                    return Hit::Toggled;
                }
                Hit::Nothing
            }
            COMMAND => Hit::Nothing,
            link => self.doc.links.get(link as usize).map_or(Hit::Nothing, |h| Hit::Link(h.clone())),
        }
    }

    /// Finds `query` in the page's text, ignoring case, and scrolls to the
    /// first match. How many there are.
    pub fn find(&mut self, measure: &mut dyn Measure, query: &str) -> usize {
        self.find = query.to_string();
        self.found.clear();
        self.current = 0;
        let query = query.to_lowercase();
        if query.is_empty() {
            return 0;
        }
        for paint in &self.laid.paints {
            let Paint::Text { x, y, text, font, .. } = paint else { continue };
            let lower = text.to_lowercase();
            // Lower-casing can change lengths (rarely): only find in runs it doesn't.
            if lower.len() != text.len() {
                continue;
            }
            for (at, _) in lower.match_indices(&query) {
                let left = x + measure.width(&text[..at], font);
                let right = x + measure.width(&text[..at + query.len()], font);
                let top = y - font.size * 0.95;
                self.found.push(Rect { x: left, y: top, w: right - left, h: font.size * 1.25 });
            }
        }
        if let Some(&r) = self.found.first() {
            self.show(r);
        }
        self.found.len()
    }

    /// Moves to the next match (or the one before, `back`) and scrolls to
    /// it. Which it is, from 1, and how many there are.
    pub fn find_next(&mut self, back: bool) -> (usize, usize) {
        let n = self.found.len();
        if n == 0 {
            return (0, 0);
        }
        self.current = if back { (self.current + n - 1) % n } else { (self.current + 1) % n };
        self.show(self.found[self.current]);
        (self.current + 1, n)
    }

    /// Which match is current, from 1, and how many there are.
    pub fn found(&self) -> (usize, usize) {
        let n = self.found.len();
        (if n == 0 { 0 } else { self.current + 1 }, n)
    }

    /// Scrolls `r` (in page coordinates) into view, with a little room.
    fn show(&mut self, r: Rect) {
        let (top, bottom) = (r.y * self.zoom, (r.y + r.h) * self.zoom);
        if top < self.scroll {
            self.scroll_by(top - self.scroll - 24.0);
        } else if bottom > self.scroll + self.height {
            self.scroll_by(bottom - self.scroll - self.height + 24.0);
        }
    }

    /// Draws the pane at (`x`, `y`) CSS pixels into `target`, at `scale`
    /// device pixels per CSS pixel: the page, what's found, the hovered
    /// link's underline and the focus ring.
    pub fn draw(&mut self, painter: &mut Painter, target: &mut PixmapMut, x: f32, y: f32, scale: f32) {
        let w = (self.width * scale).round().max(1.0) as u32;
        let h = (self.height * scale).round().max(1.0) as u32;
        let canvas = match self.canvas.take() {
            Some(c) if c.width() == w && c.height() == h => c,
            _ => match Pixmap::new(w, h) {
                Some(c) => c,
                None => return,
            },
        };
        let mut canvas = canvas;
        let base = if self.is_dark() { Rgba([30, 30, 32, 255]) } else { Rgba([255, 255, 255, 255]) };
        let view = View { scale: scale * self.zoom, scroll: self.scroll / self.zoom, background: base };
        painter.paint(&self.shown, &self.pictures, view, &mut canvas.as_mut());

        let at = |r: Rect| {
            let s = scale * self.zoom;
            tiny_skia::Rect::from_xywh(r.x * s, (r.y - self.scroll / self.zoom) * s, r.w * s, r.h * s)
        };
        let fill = |canvas: &mut Pixmap, r: Rect, c: Color| {
            if let Some(rect) = at(r) {
                let path = PathBuilder::from_rect(rect);
                let mut brush = Brush::default();
                brush.set_color(c);
                canvas.fill_path(&path, &brush, FillRule::Winding, Transform::identity(), None);
            }
        };
        for (i, &r) in self.found.iter().enumerate() {
            let c = if i == self.current { (255, 150, 0, 120) } else { (255, 225, 0, 110) };
            fill(&mut canvas, r, Color::from_rgba8(c.0, c.1, c.2, c.3));
        }
        if let Some(link) = self.hover.and_then(|i| self.laid.links.get(i)) {
            for &r in &link.rects {
                let line = Rect { x: r.x, y: r.y + r.h - 1.5, w: r.w, h: 1.0 };
                fill(&mut canvas, line, Color::from_rgba8(9, 105, 218, 200));
            }
        }
        if let Some(link) = self.focus.and_then(|i| self.laid.links.get(i)) {
            let mut brush = Brush::default();
            brush.set_color(Color::from_rgba8(9, 105, 218, 255));
            brush.anti_alias = true;
            let stroke = Stroke { width: 2.0 * scale, ..Stroke::default() };
            for &r in &link.rects {
                let r = Rect { x: r.x - 2.0, y: r.y - 1.0, w: r.w + 4.0, h: r.h + 2.0 };
                if let Some(path) = at(r).map(PathBuilder::from_rect) {
                    canvas.stroke_path(&path, &brush, &stroke, Transform::identity(), None);
                }
            }
        }
        target.draw_pixmap(
            (x * scale).round() as i32,
            (y * scale).round() as i32,
            canvas.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        self.canvas = Some(canvas);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(html: &str) -> (Pane, Painter) {
        let mut painter = Painter::new();
        let mut pane = Pane::new(simplehtml::normalize_first_party(html));
        pane.resize(&mut painter, 400.0, 300.0);
        (pane, painter)
    }

    #[test]
    fn tab_walks_the_links_in_order_and_enter_follows_one() {
        let (mut pane, _) = pane("<p><a href='a.html'>one</a> and <a href='b.html'>two</a></p>");
        assert!(pane.tab(false));
        assert!(pane.tab(false));
        assert_eq!(pane.activate(), Hit::Link("b.html".into()));
        assert!(!pane.tab(false), "past the last link the focus leaves");
        assert!(pane.tab(true));
        assert_eq!(pane.activate(), Hit::Link("b.html".into()));
    }

    #[test]
    fn a_click_on_a_summary_opens_its_details() {
        let (mut pane, mut painter) =
            pane("<details><summary>More</summary><p>Hidden text</p></details><p>after</p>");
        let closed = pane.content_height();
        let r = pane.layout().links[0].rects[0];
        assert_eq!(pane.click(r.x + 2.0, r.y + 2.0), Hit::Toggled);
        pane.resize(&mut painter, 400.0, 300.0);
        assert!(pane.content_height() > closed, "open, it's taller");
        assert_eq!(pane.find(&mut painter, "hidden"), 1);
    }

    #[test]
    fn find_counts_matches_and_steps_through_them() {
        let (mut pane, mut painter) = pane("<p>Cat cat CAT</p><p>dog</p>");
        assert_eq!(pane.find(&mut painter, "cat"), 3);
        assert_eq!(pane.find_next(false), (2, 3));
        assert_eq!(pane.find_next(true), (1, 3));
        assert_eq!(pane.find_next(true), (3, 3));
        assert_eq!(pane.find(&mut painter, "bird"), 0);
    }

    #[test]
    fn a_jump_scrolls_to_its_anchor() {
        let tall = "<p style='height: 900px'>top</p><h2 id=end>End</h2>";
        let (mut pane, _) = pane(tall);
        assert!(pane.jump("end"));
        assert!(pane.scroll() > 500.0, "{}", pane.scroll());
        assert!(!pane.jump("nowhere"));
    }
}
