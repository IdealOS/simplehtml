//! Layout: a simple HTML tree at a width, as boxes, text and images to draw.
//!
//! Block flow (with vertical margins collapsing between siblings and through
//! a parent's top and bottom), inline text broken into lines, inline-blocks
//! and images, list markers, and HTML tables with automatic column widths,
//! `colspan` and `rowspan`. Text is measured by the caller ([`Measure`]), so
//! the compositor measures with the fonts it draws with and tests measure
//! with a fixed-width stand-in.
//!
//! Floats, right-to-left text, and flexbox in first-party pages. Not
//! supported, by design: positioning and grid (laid out as blocks).

mod collapse;
mod flex;
mod grid;

use std::borrow::Cow;
use std::cell::Cell;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

#[cfg(feature = "serde")]
use serde::Serialize;

use crate::color::Rgba;
use crate::style::{
    BackgroundSize, BorderStyle, DecorationStyle, Display, Family, Gradient, GradientKind, Length,
    LineHeight, ListStyle, MAX_LENGTH, ObjectFit, OverflowWrap, Position, RadialSize, Radii, Side, Style,
    TextAlign, TextOverflow, TextTransform, VerticalAlign, WhiteSpace,
};
use crate::tree::{Doc, Image, Kind, NodeId, Role};

/// A box's corners' radii, in CSS pixels: top-left, top-right,
/// bottom-right, bottom-left (CSS's order), each across and down. A
/// corner with a radius of 0 either way is square. Kept in the paint
/// itself, to a sixteenth of a pixel (at most [`Corners::MOST`] px), so a
/// paint has nothing to free for them: layout makes and drops thousands of
/// paints a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners([u16; 8]);

impl Corners {
    /// Four square corners.
    pub const SQUARE: Corners = Corners([0; 8]);

    /// The largest radius kept, in CSS pixels.
    pub const MOST: f32 = u16::MAX as f32 / 16.0;

    /// These radii (none where a corner is square), to a sixteenth of a pixel.
    pub fn new(radii: [[f32; 2]; 4]) -> Corners {
        let q = |v: f32| if v > 0.0 { (v * 16.0).round().min(u16::MAX as f32) as u16 } else { 0 };
        let mut out = [0; 8];
        for (i, [x, y]) in radii.into_iter().enumerate() {
            let (x, y) = (q(x), q(y));
            if x > 0 && y > 0 {
                (out[2 * i], out[2 * i + 1]) = (x, y);
            }
        }
        Corners(out)
    }

    /// The same radii at every corner, across and down.
    pub fn each(radius: [f32; 2]) -> Corners {
        Corners::new([radius; 4])
    }

    /// The radii, `[0, 0]` for a square corner.
    pub fn get(&self) -> [[f32; 2]; 4] {
        let r = |i: usize| f32::from(self.0[i]) / 16.0;
        std::array::from_fn(|i| [r(2 * i), r(2 * i + 1)])
    }

    /// Whether every corner is square.
    pub fn is_square(&self) -> bool {
        self.0 == [0; 8]
    }

    /// The radii scaled by `k` (to device pixels, say).
    pub fn scaled(&self, k: f32) -> Corners {
        Corners::new(self.get().map(|c| c.map(|r| r * k)))
    }

    /// The smallest box (wide, tall) the corners fit as they are: where
    /// [`Corners::fitted`] leaves them be.
    pub fn fits(&self) -> [f32; 2] {
        let c = self.get();
        [(c[0][0] + c[1][0]).max(c[3][0] + c[2][0]), (c[0][1] + c[3][1]).max(c[1][1] + c[2][1])]
    }

    /// These corners fitted to a `w` by `h` rectangle: shrunk together, as
    /// CSS does, where two on one side would overlap.
    pub fn fitted(&self, w: f32, h: f32) -> Corners {
        let c = self.get();
        let mut f: f32 = 1.0;
        for (room, a, b) in
            [(w, c[0][0], c[1][0]), (w, c[3][0], c[2][0]), (h, c[0][1], c[3][1]), (h, c[1][1], c[2][1])]
        {
            if a + b > 0.0 {
                f = f.min(room.max(0.0) / (a + b));
            }
        }
        if f >= 1.0 { *self } else { Corners::new(c.map(|r| r.map(|r| r * f))) }
    }

    /// The corners of the edge `widths` inside (top, right, bottom, left):
    /// each radius less the width of the side it meets, as CSS rounds a
    /// box's padding and content edges inside its border.
    pub fn inside(&self, widths: [f32; 4]) -> Corners {
        if self.is_square() || widths == [0.0; 4] {
            return *self;
        }
        let [t, r, b, l] = widths;
        let c = self.get();
        let less = |[x, y]: [f32; 2], dx: f32, dy: f32| [(x - dx).max(0.0), (y - dy).max(0.0)];
        Corners::new([less(c[0], l, t), less(c[1], r, t), less(c[2], r, b), less(c[3], l, b)])
    }

    /// The corners grown by `by` either way (shrunk, if it's negative), as
    /// a shadow's spread grows them: square ones stay square.
    pub fn grown(&self, by: f32) -> Corners {
        if by == 0.0 || self.is_square() {
            return *self;
        }
        Corners::new(self.get().map(|c| if c[0] > 0.0 { c.map(|r| (r + by).max(0.0)) } else { c }))
    }
}

#[cfg(feature = "serde")]
impl Serialize for Corners {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.get().serialize(s)
    }
}

/// A rectangle in CSS pixels, from the document's top-left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct Rect {
    /// The left edge.
    pub x: f32,
    /// The top edge.
    pub y: f32,
    /// The width.
    pub w: f32,
    /// The height.
    pub h: f32,
}

impl Rect {
    /// Whether the point (`x`, `y`) is inside: the left and top edges are, the right and bottom ones aren't.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn offset(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
    }

    /// The smallest box around both.
    fn around(self, r: Rect) -> Rect {
        let (x, y) = (self.x.min(r.x), self.y.min(r.y));
        Rect { x, y, w: (self.x + self.w).max(r.x + r.w) - x, h: (self.y + self.h).max(r.y + r.h) - y }
    }
}

/// `text` as `text-transform` shows it, if that changes it.
fn transformed(text: &str, transform: TextTransform) -> Option<String> {
    match transform {
        TextTransform::None => None,
        TextTransform::Uppercase => Some(text.to_uppercase()),
        TextTransform::Lowercase => Some(text.to_lowercase()),
        TextTransform::Capitalize => {
            let mut t = String::with_capacity(text.len());
            let mut start = true;
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    t.extend(c.to_uppercase());
                } else {
                    t.push(c);
                }
                start = c.is_whitespace();
            }
            Some(t)
        }
    }
}

/// The words a layout of `doc` for a view `view` wide asks its [`Measure`]
/// for, each once, with its font, in page order: for a host to measure
/// ahead of laying the page out, on more than one thread if it likes, so
/// layout finds them all measured. One pass over the text, with no layout.
///
/// Its text nodes' words, as layout breaks them (at spaces, tabs and line
/// breaks, after `text-transform`). Left out are what layout measures only
/// as it needs them: pieces of a word broken across lines, spaces, list
/// markers, ellipses and the like, a few per page.
pub fn words(doc: &Doc, view: f32) -> Vec<(String, Font)> {
    let band = doc.band(view);
    // By font, the words already listed: looked up by `&str`, so a word
    // seen before costs no allocation.
    let mut seen: FxHashMap<FontKey, FxHashSet<Box<str>>> = FxHashMap::default();
    let mut out = Vec::new();
    for (i, n) in doc.nodes.iter().enumerate() {
        let Kind::Text(text) = &n.kind else { continue };
        let s = doc.style(i as NodeId, band);
        if s.font_size == 0.0 {
            continue;
        }
        let font = Font::of(s);
        let seen = seen.entry(font_key(&font)).or_default();
        let t = transformed(text, s.text_transform);
        for word in t.as_deref().unwrap_or(text).split([' ', '\t', '\n']) {
            if !word.is_empty() && !seen.contains(word) {
                seen.insert(word.into());
                out.push((word.to_owned(), font));
            }
        }
    }
    out
}

/// A font as layout asks for it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct Font {
    /// The typeface.
    pub family: Family,
    /// The size, in CSS pixels.
    pub size: f32,
    /// The weight: 400 normal, 700 bold.
    pub weight: u16,
    /// Italic or not.
    pub italic: bool,
}

impl Font {
    fn of(s: &Style) -> Font {
        Font { family: s.family, size: s.font_size, weight: s.font_weight, italic: s.italic }
    }
}

/// Text measurement, from whoever draws the text.
pub trait Measure {
    /// The advance of `text` set in one line in `font`.
    fn width(&mut self, text: &str, font: &Font) -> f32;
    /// How far the font reaches above its baseline.
    fn ascent(&mut self, font: &Font) -> f32 {
        font.size * 0.8
    }
    /// How far below.
    fn descent(&mut self, font: &Font) -> f32 {
        font.size * 0.2
    }
    /// The height of its lower-case letters, which `vertical-align: middle`
    /// centres on.
    fn x_height(&mut self, font: &Font) -> f32 {
        font.size * 0.5
    }
    /// The height of a line whose `line-height` is `normal`: what the font
    /// itself asks for, its ascent, descent and line gap together. Browsers
    /// round each to a whole pixel first. Layout asks once per font.
    fn normal_line_height(&mut self, font: &Font) -> f32 {
        font.size * 1.2
    }
}

/// A stand-in for fonts, for tests and tools: every character is half the
/// font size wide. Layouts measured with it are the same on every machine.
pub struct FixedMeasure;

impl Measure for FixedMeasure {
    fn width(&mut self, text: &str, font: &Font) -> f32 {
        // A soft hyphen is drawn only where a line breaks at it.
        text.chars().filter(|&c| c != SOFT_HYPHEN).count() as f32 * font.size * 0.5
    }
}

/// The Ahem test font's metrics (every glyph, the space included, a square
/// 1em wide, 0.8em above the baseline and 0.2em below), for comparing layouts
/// with a browser's drawing of the same page in Ahem (`tests/ahem.rs`).
pub struct AhemMeasure;

impl Measure for AhemMeasure {
    fn width(&mut self, text: &str, font: &Font) -> f32 {
        text.chars().filter(|&c| c != SOFT_HYPHEN).count() as f32 * font.size
    }
    fn x_height(&mut self, font: &Font) -> f32 {
        font.size * 0.8
    }
    fn normal_line_height(&mut self, font: &Font) -> f32 {
        font.size
    }
}

/// What to draw, in order.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub enum Paint {
    /// A rectangle filled with one colour: a box's background, or a solid line.
    Fill {
        /// Where.
        rect: Rect,
        /// The colour, the box's opacity applied.
        color: Rgba,
        /// The corners, fitted to the rectangle.
        radius: Corners,
    },
    /// A dotted or dashed text decoration: `rect` filled in dashes `dash`
    /// long, with gaps as long, from its left edge.
    Line {
        /// The whole line, dashes and gaps.
        rect: Rect,
        /// The colour, the box's opacity applied.
        color: Rgba,
        /// How long each dash, and each gap, is, in CSS pixels.
        dash: f32,
    },
    /// A box's border, drawn inside `rect`.
    Border {
        /// The border box.
        rect: Rect,
        /// Each side's width, in CSS pixels: top, right, bottom, left.
        widths: [f32; 4],
        /// Each side's colour, the box's opacity applied, in the same order.
        colors: [Rgba; 4],
        /// Each side's style, in the same order.
        styles: [BorderStyle; 4],
        /// The corners, fitted to the rectangle.
        radius: Corners,
    },
    /// One run of text in one font, on a baseline at `y`, `w` wide as layout
    /// measured it (its words and the spaces between them), so whoever draws
    /// it needn't measure the run again.
    Text {
        /// The run's left edge.
        x: f32,
        /// The baseline.
        y: f32,
        /// The run's width.
        w: f32,
        /// The text, transformed as `text-transform` says.
        text: String,
        /// The font to draw it in.
        font: Font,
        /// The colour, the opacity applied.
        color: Rgba,
        /// `letter-spacing`, in CSS pixels, added between its letters.
        letter_spacing: f32,
        /// The node it's from: a text node, a placeholder, or a list item for its marker.
        node: NodeId,
    },
    /// An image node's picture (or its alt text when it has none) in `rect`,
    /// cut to `clip` with its corners rounded by `radius`.
    Image {
        /// Where the picture goes.
        rect: Rect,
        /// The image's content box, the picture cut to it.
        clip: Rect,
        /// That box's corners: the box's, less its border and padding.
        radius: Corners,
        /// The image node.
        node: NodeId,
        /// How opaque to draw it, from 0 to 1.
        opacity: f32,
    },
    /// A box's background picture (`node`, a picture node): its first copy
    /// in `rect`, repeated from there across and down as `repeat` says,
    /// and all of it cut to `clip`.
    Background {
        /// The box the picture is cut to.
        clip: Rect,
        /// That box's corners, the picture cut to them too.
        radius: Corners,
        /// Where its first copy goes.
        rect: Rect,
        /// Whether it repeats across, and down.
        repeat: [bool; 2],
        /// For a mask's picture: the colour to draw, as opaque at each point
        /// as the picture is there, in place of the picture's own colours.
        tint: Option<Rgba>,
        /// The picture node.
        node: NodeId,
        /// How opaque to draw it, from 0 to 1.
        opacity: f32,
    },
    /// A box's shadow (`box-shadow`, in first-party pages): the shape of
    /// `rect` with its corners rounded by `radius`, grown by `spread` on
    /// every side (shrunk, if it's negative), moved by `offset`, and
    /// blurred by `blur`. An outer shadow is drawn only outside `rect`, the
    /// box's border box; an `inset` one only inside `rect`, its padding box,
    /// and only where the moved shape doesn't cover.
    Shadow {
        /// The border box (an outer shadow) or the padding box (`inset`).
        rect: Rect,
        /// That box's corners.
        radius: Corners,
        /// How far right and down the shadow is moved.
        offset: [f32; 2],
        /// The blur radius: the edge fades over twice this, centred on
        /// where it would be unblurred (a Gaussian of half this deviation).
        blur: f32,
        /// How much the shape grows on every side (shrinks, if negative).
        spread: f32,
        /// The colour, the box's opacity applied.
        color: Rgba,
        /// Drawn inside the box, not outside.
        inset: bool,
    },
    /// A box's gradient (a `linear-gradient()` or `radial-gradient()`
    /// background, in first-party pages), filling `clip` with its corners
    /// rounded by `radius`. Its stops are at offsets from 0 to 1 along
    /// `shape`, in order; past the first and last the colour stays theirs,
    /// or, `repeating`, the stops repeat. Colours are interpolated with
    /// their alpha premultiplied, as CSS does.
    Gradient {
        /// The box's border box, which it fills.
        clip: Rect,
        /// That box's corners.
        radius: Corners,
        /// Where offsets 0 and 1 are.
        shape: GradientShape,
        /// The colours (the box's opacity applied) and their offsets. (Not
        /// a `Vec`: a paint is no bigger for it, and resizes copy paints.)
        stops: Box<[(f32, Rgba)]>,
        /// The stops repeat past offset 1 (and before 0).
        repeating: bool,
    },
    /// What follows, up to the matching `EndClip`, is cut to `rect`.
    Clip {
        /// The area to cut to.
        rect: Rect,
    },
    /// Ends the latest `Clip`.
    EndClip,
}

/// Moves a gradient's clip and points by (`dx`, `dy`).
#[cold]
#[inline(never)]
fn offset_gradient(clip: &mut Rect, shape: &mut GradientShape, dx: f32, dy: f32) {
    clip.offset(dx, dy);
    match shape {
        GradientShape::Linear { from, to } => {
            (from[0], from[1], to[0], to[1]) = (from[0] + dx, from[1] + dy, to[0] + dx, to[1] + dy);
        }
        GradientShape::Radial { center, .. } => {
            (center[0], center[1]) = (center[0] + dx, center[1] + dy);
        }
    }
}

/// Where a [`Paint::Gradient`]'s offsets 0 and 1 are.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub enum GradientShape {
    /// Along the line `from` → `to`: offset 0 at `from`, 1 at `to`, and the
    /// colour the same along lines across it.
    Linear {
        /// Where offset 0 is.
        from: [f32; 2],
        /// Where offset 1 is.
        to: [f32; 2],
    },
    /// Out from `center`: offset 0 there, 1 on the ellipse of `radii`
    /// (across and down) around it.
    Radial {
        /// The centre.
        center: [f32; 2],
        /// The ellipse's radii, across and down; both more than 0.
        radii: [f32; 2],
    },
}

/// A [`LinkArea`]'s `link` for a `<details>`'s summary, which isn't a link
/// but is chosen like one (clicked, or Tab and Enter): choosing it opens or
/// closes its `<details>`, the summary's parent.
pub const TOGGLE: u32 = u32::MAX;

/// A [`LinkArea`]'s `link` for a button with a command (its node's
/// `command`), chosen like a link: choosing it sends the command to the app.
pub const COMMAND: u32 = u32::MAX - 1;

/// A box drawn over the page (see [`Layout::top_layer`]).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct TopLayer {
    /// The `<dialog>` or popover.
    pub node: NodeId,
    /// Its border box.
    pub rect: Rect,
    /// A modal dialog: the rest of the page, under its backdrop, is inert.
    pub modal: bool,
}

/// Which of `links` is under (`x`, `y`), by its index: the innermost, which
/// comes last, as a link inside a `<summary>` lies over the summary's row.
/// For an embedder that keeps a layout's links apart from the rest of it.
pub fn link_index_at(links: &[LinkArea], x: f32, y: f32) -> Option<usize> {
    links.iter().rposition(|l| l.rects.iter().any(|r| r.contains(x, y)))
}

/// Where the `#fragment` target `name` starts in `anchors` (a layout's
/// [`Layout::anchors`]), from the top, in CSS pixels.
pub fn anchor_in(anchors: &[(String, f32)], name: &str) -> Option<f32> {
    anchors.iter().find(|(n, _)| n == name).map(|(_, y)| *y)
}

/// A link's boxes, for clicks, focus and the accessibility tree. Also a
/// `<details>`'s summary's, with `link` [`TOGGLE`].
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct LinkArea {
    /// The link's element (or the summary, or the button).
    pub node: NodeId,
    /// An index into [`Doc::links`], or [`TOGGLE`] or [`COMMAND`].
    pub link: u32,
    /// Its boxes: one for each piece of it laid out, a line's part, say.
    pub rects: Vec<Rect>,
}

impl LinkArea {
    /// The box round all of its rectangles (a link wrapped over lines has
    /// one a line), for scrolling it into view; `None` if it has none.
    pub fn bounds(&self) -> Option<Rect> {
        let mut rects = self.rects.iter();
        let first = *rects.next()?;
        Some(rects.fold(first, |a, r| {
            let (x, y) = (a.x.min(r.x), a.y.min(r.y));
            let (right, bottom) = ((a.x + a.w).max(r.x + r.w), (a.y + a.h).max(r.y + r.h));
            Rect { x, y, w: right - x, h: bottom - y }
        }))
    }
}

/// A laid-out page: what to draw, and where its links, anchors and boxes are.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct Layout {
    /// The width it was laid out at, in CSS pixels.
    pub width: f32,
    /// The page's height, in CSS pixels.
    pub height: f32,
    /// The page's background, to fill the whole view with.
    pub background: Rgba,
    /// What to draw, in order, back to front.
    pub paints: Vec<Paint>,
    /// Links in document order, which is also their Tab order.
    pub links: Vec<LinkArea>,
    /// Where each `#fragment` target starts, by its name.
    pub anchors: Vec<(String, f32)>,
    /// Each laid-out node's border box. An inline split over lines has one on
    /// each, and this is the box around them all, as in a browser's
    /// `getBoundingClientRect`.
    pub boxes: FxHashMap<NodeId, Rect>,
    /// How many times layout stopped going deeper at [`MAX_DEPTH`], leaving
    /// out what was below. Zero for any tree [`Doc::validate`] passes that
    /// lays out as it should; more means a bug made layout recurse.
    pub cut_offs: u32,
    /// Layout ran out of fuel ([`fuel_budget`]) and stopped: what's here is
    /// the page down to where it got, and the rest is left out.
    pub truncated: bool,
    /// The fuel it used, out of its [`fuel_budget`].
    pub fuel_used: u64,
    /// The work it did, counted.
    pub stats: LayoutStats,
    /// Laid out only down to a line ([`layout_until`]): content below it is
    /// left out, and `height` is the page's height when last laid out whole
    /// (or as far as it got, if that's more).
    pub partial: bool,
    /// The open modal dialogs and shown popovers, drawn over the rest of the
    /// page in this order (their paints come last): for the host to make
    /// what's under a modal inert, and close popovers on a click outside.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub top_layer: Vec<TopLayer>,
    /// The page's host elements laid out as boxes ([`crate::Doc::hosts`]),
    /// in node order: where the host draws its widgets. A host shown inline
    /// has no box of its own, so isn't here, and its fallback is drawn.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub hosts: Vec<HostBox>,
}

/// Where a host element is (see [`Layout::hosts`]).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct HostBox {
    /// The element.
    pub node: NodeId,
    /// Its border box.
    pub rect: Rect,
}

/// What a layout did, counted: the same for the same page, width and
/// measure on any machine, so tests and CI can compare them where timings
/// would be noise. `html-bench` prints them for each page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct LayoutStats {
    /// Block boxes, table cells and inline boxes (images, inline-blocks) laid out.
    pub boxes: u64,
    /// Runs of text (text nodes) broken into words.
    pub text_runs: u64,
    /// Widths asked of the [`Measure`]: words, spaces, markers, parts of words.
    pub words: u64,
    /// Nodes' intrinsic widths found already worked out ([`Intrinsics`]), or not.
    pub intrinsic_hits: u64,
    /// Intrinsic widths that had to be worked out.
    pub intrinsic_misses: u64,
    /// Inline-blocks found already laid out at their width, or not.
    pub aside_hits: u64,
    /// Inline-blocks that had to be laid out again.
    pub aside_misses: u64,
    /// Table cells found laid out at their width last time, and copied.
    pub cells_reused: u64,
    /// Tables laid out and tables' columns measured.
    pub table_passes: u64,
    /// The most of those passes over any one table.
    pub most_table_passes: u64,
    /// Lines placed.
    pub lines: u64,
    /// Paints in the layout.
    pub paints: u64,
}

/// How deep layout's recursion may go (content in content, inline in inline,
/// intrinsic widths in intrinsic widths) before it stops and leaves out what's
/// below: three times [`crate::Limits`]'s default depth. An inline-block
/// takes two levels (its box's content, then its line's pieces), so a tree
/// within the limits needs a little over twice its depth and is never cut;
/// but a bug that makes layout recurse without going down the tree (as
/// anonymous tables did, PR 437) ends in a bad layout, not a stack overflow,
/// which can't be caught.
pub const MAX_DEPTH: u32 = 192;

/// Fuel a layout gets for each node of its tree.
pub const FUEL_PER_NODE: u64 = 200;

/// The work a layout of `doc` may do before it stops and returns the page as
/// far as it got, with [`Layout::truncated`] set: [`FUEL_PER_NODE`] for each
/// node, and one more for each byte of text, as each line holds at least one.
/// Laying out a box, an inline, a node's intrinsic widths, a line or a table
/// pass costs one. A page normally uses a small part of it; running out means
/// a bug made layout loop, and stopping turns a hung compositor into a page
/// cut short.
pub fn fuel_budget(doc: &Doc) -> u64 {
    FUEL_PER_NODE * doc.nodes.len() as u64 + text_bytes(doc) as u64
}

/// The bytes of text in `doc`'s text nodes and placeholders.
fn text_bytes(doc: &Doc) -> usize {
    doc.nodes
        .iter()
        .map(|n| match &n.kind {
            Kind::Text(t) | Kind::Placeholder(t) => t.len(),
            _ => 0,
        })
        .sum()
}

impl Layout {
    /// Checks what must hold for any page laid out within the limits, as tests
    /// and fuzzing do (it isn't run in normal use): every coordinate finite,
    /// every size non-negative, the width at most [`MAX_LENGTH`], the height
    /// at most [`MAX_LENGTH`] eight times for each of `doc`'s nodes (a box's
    /// height, and margins, borders and paddings above and below it, can each
    /// be that long) and once for each byte of text (a line each), and what's
    /// painted no further outside the page than that either (margins, borders,
    /// paddings and table spacing push content out past a narrow page).
    ///
    /// [`MAX_LENGTH`]: crate::style::MAX_LENGTH
    pub fn check(&self, doc: &Doc) -> Result<(), String> {
        let max = crate::style::MAX_LENGTH;
        let reach = max * (8 * doc.nodes.len() + text_bytes(doc)) as f32;
        if !(self.width.is_finite() && (0.0..=max).contains(&self.width)) {
            return Err(format!("width {}", self.width));
        }
        if !(self.height.is_finite() && (0.0..=reach).contains(&self.height)) {
            return Err(format!("height {}", self.height));
        }
        let point = |what: &str, x: f32, y: f32| {
            let fits = x.is_finite()
                && y.is_finite()
                && (-reach..=self.width + reach).contains(&x)
                && (-reach..=self.height + reach).contains(&y);
            if fits { Ok(()) } else { Err(format!("{what} at {x},{y}")) }
        };
        let rect = |what: &str, r: &Rect| {
            point(what, r.x, r.y)?;
            if r.w.is_finite() && r.h.is_finite() && r.w >= 0.0 && r.h >= 0.0 && r.w <= reach && r.h <= reach
            {
                Ok(())
            } else {
                Err(format!("{what} {}x{} at {},{}", r.w, r.h, r.x, r.y))
            }
        };
        let length = |what: &str, v: f32| {
            if v.is_finite() && v >= 0.0 { Ok(()) } else { Err(format!("{what} {v}")) }
        };
        let corners = |what: &str, c: &Corners| {
            let r = c.get();
            let fine = r.iter().flatten().all(|v| v.is_finite() && *v >= 0.0);
            if fine { Ok(()) } else { Err(format!("{what} radius {r:?}")) }
        };
        for p in &self.paints {
            match p {
                Paint::Fill { rect: r, radius, .. } => {
                    rect("fill", r)?;
                    corners("fill", radius)?;
                }
                Paint::Line { rect: r, dash, .. } => {
                    rect("line", r)?;
                    if !(dash.is_finite() && *dash > 0.0) {
                        return Err(format!("line dash {dash}"));
                    }
                }
                Paint::Border { rect: r, widths, radius, .. } => {
                    rect("border", r)?;
                    corners("border", radius)?;
                    for w in widths {
                        length("border width", *w)?;
                    }
                }
                Paint::Text { x, y, font, letter_spacing, node, .. } => {
                    point("text", *x, *y)?;
                    length("font size", font.size)?;
                    if !letter_spacing.is_finite() {
                        return Err(format!("letter spacing {letter_spacing}"));
                    }
                    if *node as usize >= doc.nodes.len() {
                        return Err(format!("text of node {node}"));
                    }
                }
                Paint::Image { rect: r, clip, radius, node, opacity } => {
                    rect("image", r)?;
                    rect("image clip", clip)?;
                    corners("image", radius)?;
                    if !(0.0..=1.0).contains(opacity) || *node as usize >= doc.nodes.len() {
                        return Err(format!("image of node {node}, opacity {opacity}"));
                    }
                }
                Paint::Background { clip, rect: r, radius, node, opacity, .. } => {
                    rect("background", clip)?;
                    corners("background", radius)?;
                    rect("background picture", r)?;
                    if !(0.0..=1.0).contains(opacity) || *node as usize >= doc.nodes.len() {
                        return Err(format!("background of node {node}, opacity {opacity}"));
                    }
                }
                Paint::Shadow { rect: r, radius, offset, blur, spread, .. } => {
                    rect("shadow", r)?;
                    corners("shadow", radius)?;
                    length("shadow blur", *blur)?;
                    if !(offset.iter().all(|o| o.is_finite()) && spread.is_finite()) {
                        return Err(format!("shadow offset {offset:?} spread {spread}"));
                    }
                }
                Paint::Gradient { clip, radius, shape, stops, .. } => {
                    rect("gradient", clip)?;
                    corners("gradient", radius)?;
                    let points = match shape {
                        GradientShape::Linear { from, to } => [*from, *to],
                        GradientShape::Radial { center, radii } => {
                            if !radii.iter().all(|r| r.is_finite() && *r > 0.0) {
                                return Err(format!("gradient radii {radii:?}"));
                            }
                            [*center, *center]
                        }
                    };
                    let mut last = 0.0;
                    for (at, _) in stops {
                        if !(last..=1.0).contains(at) {
                            return Err(format!("gradient stop at {at}"));
                        }
                        last = *at;
                    }
                    if stops.len() < 2 || !points.iter().flatten().all(|p| p.is_finite()) {
                        return Err(format!("gradient {shape:?} with {} stops", stops.len()));
                    }
                }
                Paint::Clip { rect: r } => rect("clip", r)?,
                Paint::EndClip => {}
            }
        }
        let mut open = 0u32;
        for p in &self.paints {
            match p {
                Paint::Clip { .. } => open += 1,
                Paint::EndClip => open = open.checked_sub(1).ok_or("a clip ended that didn't start")?,
                _ => {}
            }
        }
        if open != 0 {
            return Err(format!("{open} clips left open"));
        }
        for l in &self.links {
            if l.link != TOGGLE && l.link != COMMAND && l.link as usize >= doc.links.len() {
                return Err(format!("link {}", l.link));
            }
            for r in &l.rects {
                rect("link", r)?;
            }
        }
        for (name, y) in &self.anchors {
            point(name, 0.0, *y)?;
        }
        for (node, r) in &self.boxes {
            if *node as usize >= doc.nodes.len() {
                return Err(format!("box of node {node}"));
            }
            rect("box", r)?;
        }
        Ok(())
    }

    /// The link under a point, if any: the innermost (see [`link_index_at`]).
    pub fn link_at(&self, x: f32, y: f32) -> Option<&LinkArea> {
        link_index_at(&self.links, x, y).map(|i| &self.links[i])
    }

    /// Where the `#fragment` target `name` starts, from the top, in CSS pixels.
    pub fn anchor(&self, name: &str) -> Option<f32> {
        anchor_in(&self.anchors, name)
    }

    /// The paints as text, rounded to whole pixels, for tests.
    pub fn dump(&self) -> String {
        let r = |r: &Rect| format!("{:.0},{:.0} {:.0}x{:.0}", r.x, r.y, r.w, r.h);
        let mut out = format!("size {:.0}x{:.0}\n", self.width, self.height);
        for p in &self.paints {
            let line = match p {
                Paint::Fill { rect, color, .. } => format!("fill {} {:?}", r(rect), color.0),
                Paint::Line { rect, color, dash } => format!("line {} {:?} dash {dash}", r(rect), color.0),
                Paint::Border { rect, widths, .. } => format!("border {} {:?}", r(rect), widths),
                Paint::Text { x, y, text, font, .. } => {
                    format!("text {x:.0},{y:.0} {:.0}px {text:?}", font.size)
                }
                Paint::Image { rect, node, .. } => format!("image {} node {node}", r(rect)),
                Paint::Background { clip, rect, repeat, tint, node, .. } => {
                    let tint = tint.map(|t| format!(" as a mask for {:?}", t.0)).unwrap_or_default();
                    format!("background {} in {} {repeat:?} node {node}{tint}", r(rect), r(clip))
                }
                Paint::Shadow { rect, offset, blur, spread, color, inset, .. } => format!(
                    "shadow{} {} offset {:.0},{:.0} blur {blur:.0} spread {spread:.0} {:?}",
                    if *inset { " inset" } else { "" },
                    r(rect),
                    offset[0],
                    offset[1],
                    color.0
                ),
                Paint::Gradient { clip, shape, stops, repeating, .. } => {
                    let shape = match shape {
                        GradientShape::Linear { from, to } => {
                            format!("{:.0},{:.0} to {:.0},{:.0}", from[0], from[1], to[0], to[1])
                        }
                        GradientShape::Radial { center, radii } => {
                            format!(
                                "at {:.0},{:.0} radii {:.0},{:.0}",
                                center[0], center[1], radii[0], radii[1]
                            )
                        }
                    };
                    let stops: Vec<String> =
                        stops.iter().map(|(at, c)| format!("{:?} {:.0}%", c.0, at * 100.0)).collect();
                    format!(
                        "gradient{} {} {shape} [{}]",
                        if *repeating { " repeating" } else { "" },
                        r(clip),
                        stops.join(", ")
                    )
                }
                Paint::Clip { rect } => format!("clip {}", r(rect)),
                Paint::EndClip => "end clip".into(),
            };
            out.push_str(&line);
            out.push('\n');
        }
        for l in &self.links {
            let what = match l.link {
                TOGGLE => "toggle".to_string(),
                COMMAND => "command".to_string(),
                l => l.to_string(),
            };
            out.push_str(&format!("link {what} {}\n", l.rects.iter().map(r).collect::<Vec<_>>().join(" ")));
        }
        for (name, y) in &self.anchors {
            out.push_str(&format!("anchor {name} {y:.0}\n"));
        }
        for h in &self.hosts {
            out.push_str(&format!("host node {} {}\n", h.node, r(&h.rect)));
        }
        out
    }
}

/// Lays `doc` out at each of `widths` as a window being resized does, and
/// checks what must hold for any tree, as fuzzing (`fuzz/`) and the
/// regression tests (`tests/regressions/`) do: the tree passes
/// [`Doc::validate`]; at each width, laid out at that width and at its
/// [`fitting_width`], it passes [`Layout::check`] without running out of fuel
/// or cutting recursion off; and with intrinsic widths kept from one width to
/// the next it lays out just as it does fresh. Says what broke first. Text is
/// measured with [`FixedMeasure`].
pub fn check_widths(
    doc: &Doc,
    widths: &[f32],
    image_size: &dyn Fn(NodeId) -> Option<(f32, f32)>,
) -> Result<(), String> {
    // What's expected to differ between a fresh layout and one with kept
    // caches: the work counted, and the fuel that work used.
    let result = |mut l: Layout| {
        l.stats = LayoutStats::default();
        l.fuel_used = 0;
        l
    };
    doc.validate(&check_limits(doc)).map_err(|e| format!("tree fails validation: {e}"))?;
    let mut kept = Intrinsics::default();
    let measure = &mut FixedMeasure;
    for &width in widths {
        let at = fitting_width(doc, width, measure, image_size, &mut kept);
        let fresh_at = fitting_width(doc, width, measure, image_size, &mut Intrinsics::default());
        if at != fresh_at {
            return Err(format!("at {width}px: kept caches changed the fitting width, {fresh_at} to {at}"));
        }
        for (w, view) in [(width, width), (at, width)] {
            let at = |what: String| format!("at {w}px in {view}px: {what}");
            let l = layout_in_view(doc, w, view, measure, image_size, &mut Intrinsics::default());
            l.check(doc).map_err(at)?;
            if l.truncated {
                return Err(at(format!("ran out of fuel ({} used)", l.fuel_used)));
            }
            if l.cut_offs > 0 {
                return Err(at(format!("recursion cut off {} times", l.cut_offs)));
            }
            let kept_layout = layout_in_view(doc, w, view, measure, image_size, &mut kept);
            if result(kept_layout) != result(l) {
                return Err(at("kept caches changed the layout".into()));
            }
        }
    }
    // A first-party page's states (the first few): each a valid tree,
    // laid out the same with caches kept from the state before, and with
    // every box where it was.
    if let (false, Some(&width)) = (doc.states.is_empty(), widths.first()) {
        let base = layout(doc, width, measure, image_size);
        let mut d = doc.clone();
        for s in doc.states.iter().take(8) {
            let at = |what: &str| format!("at {width}px, {:?} on node {}: {what}", s.state, s.node);
            match s.state {
                crate::tree::State::Hover => d.set_state(Some(s.node), None),
                crate::tree::State::Focus => d.set_state(None, Some(s.node)),
            }
            d.validate(&check_limits(&d)).map_err(|e| at(&format!("tree fails validation: {e}")))?;
            let fresh = layout(&d, width, measure, image_size);
            fresh.check(&d).map_err(|e| at(&e))?;
            if fresh.boxes != base.boxes {
                return Err(at("a state moved a box"));
            }
            let kept_layout = layout_keeping(&d, width, measure, image_size, &mut kept);
            if result(kept_layout) != result(fresh) {
                return Err(at("kept caches changed the layout"));
            }
        }
    }
    Ok(())
}

/// Lays `doc` out `width` CSS pixels wide. `image_size` gives a decoded
/// image's natural size, when it has one.
pub fn layout(
    doc: &Doc,
    width: f32,
    measure: &mut dyn Measure,
    image_size: &dyn Fn(NodeId) -> Option<(f32, f32)>,
) -> Layout {
    layout_keeping(doc, width, measure, image_size, &mut Intrinsics::default())
}

/// Nodes' intrinsic (min-content, max-content) widths, kept from one layout of
/// a page to the next. They don't depend on the width a page is laid out at,
/// only on its styles (which can change with the width, by media query band:
/// then they're worked out again) and its pictures' sizes, so a page laid out
/// at width after width (a window being resized) measures each table's
/// columns once. Keep one per page, and a new one when its pictures' sizes
/// change.
///
/// It keeps text's widths too, which hold in every band: each text node's
/// words measured once (in a list by node, so a layout finds them
/// with no hashing or string work), and anything else measured (spaces,
/// list markers, alt text) by font and text. A resize then asks the
/// [`Measure`] for nothing it measured before. Keep one per page and
/// measure: a page's text nodes are looked up by their place in its tree.
#[derive(Debug, Default, Clone)]
pub struct Intrinsics {
    band: Option<usize>,
    widths: FxHashMap<NodeId, (f32, f32)>,
    /// Tables' grids and columns, and the column widths each was last laid
    /// out with (both, like `widths`, for this band).
    tables: Tables,
    /// Table cells and inline-blocks as last laid out, each at (0, 0) at
    /// one width (for this band): laid out again at that width, they're
    /// copied instead. A cell is kept once it's laid out at the same width
    /// twice running, so a page's first layout copies nothing out.
    cells: Vec<Option<KeptCell>>,
    asides: FxHashMap<NodeId, Arc<Fragment>>,
    runs: Runs,
    measured: Measured,
    /// Each font's own sizes, found by looking through: pages use a few fonts.
    fonts: Vec<(FontKey, FontSizes)>,
    /// A list for where a line may break inside a word, kept so breaking
    /// lines inside words allocates nothing.
    breaks: Vec<usize>,
    /// Each node's parent, and the bytes of text in the page: they depend on
    /// the page alone, so they're worked out in its first layout.
    parents: Vec<NodeId>,
    /// Which nodes have nothing in them that makes a line: text that's only
    /// spaces, and elements with only such in them. Few do, and only they
    /// are asked whether margins collapse through or past them.
    hollow: Vec<bool>,
    text_bytes: usize,
    /// Which of the page's text nodes have right-to-left text (see
    /// [`has_rtl`]), and whether any do.
    rtl_nodes: Vec<bool>,
    rtl_text: bool,
    /// Whether any of the page's styles is right-to-left.
    rtl_styles: bool,
    /// Whether the page has a dialog or popover (they stay so as commands
    /// open and close them).
    layers: bool,
    /// Whether any style on the page makes a flex or grid container. Most
    /// mail has none, and then no box is asked whether it's an item.
    items: bool,
    /// Blocks' pieces' bidi levels (see [`Engine::block_levels`]), for this
    /// band.
    bidi_levels: FxHashMap<NodeId, ((usize, usize), Vec<u8>)>,
    /// Each node's style in this band, as its index in [`Doc::styles`].
    styles: Vec<u16>,
    /// The page's height when last laid out whole, for a layout of only
    /// what's on screen to give as its own ([`layout_until`]).
    height: f32,
    /// How many paints the last whole layout made: the next one reserves
    /// room for as many, so its list needn't grow by doubling.
    paints: usize,
    /// Which inlines hold blocks (laid out as blocks among the text), as
    /// found so far in this band: 0 not known yet, 1 no, 2 yes. Tables with
    /// collapsed borders have whether there are any (`Engine::any_borders`).
    holds: Vec<Cell<u8>>,
    /// The style sets of the nodes a first-party page's states change
    /// ([`Doc::states`]), as last laid out: when they differ, what's kept
    /// with paint in it is dropped (widths, which states don't change,
    /// are kept).
    state_sets: Vec<u16>,
}

/// A table cell (or a flex row's item) as last laid out: only the width and
/// opacity, or all of it.
#[derive(Debug, Clone)]
enum KeptCell {
    Seen { w: u32, opacity: u32 },
    Laid(Arc<Fragment>),
}

/// A box laid out at (0, 0): what it put in the sink, at what width and
/// opacity, and what laying it out took (fuel, and how much deeper it went),
/// so copying it is done only where laying it out again would have had both.
#[derive(Debug)]
struct Fragment {
    w: u32,
    opacity: u32,
    laid: Laid,
    sink: Sink,
    fuel: u64,
    depth: u32,
}

/// A table by its node and its first part (an anonymous table's node is its
/// container, which can hold more than one).
type TableKey = (NodeId, NodeId);

#[derive(Debug, Default, Clone)]
struct Tables {
    shapes: FxHashMap<TableKey, Arc<TableShape>>,
    /// The width last shared among a table's columns (as bits), and how.
    widths: FxHashMap<TableKey, (u32, Vec<f32>)>,
}

/// A table's cells on their grid, and its columns' widths as content and
/// markup ask: worked out once a band, whatever width it's laid out at.
#[derive(Debug)]
struct TableShape {
    grid: Grid,
    columns: Columns,
}

/// Widths measured, by font and then text: looked up by `&str`, so finding
/// one allocates nothing.
type Measured = FxHashMap<FontKey, FxHashMap<String, f32>>;

/// A font as a key: its fields, the size as bits.
type FontKey = (u8, u32, u16, bool);

fn font_key(f: &Font) -> FontKey {
    (f.family as u8, f.size.to_bits(), f.weight, f.italic)
}

/// A font's own sizes, each asked of the [`Measure`] when first needed.
#[derive(Debug, Clone, Copy, Default)]
struct FontSizes {
    /// A space's width.
    space: Option<f32>,
    /// `line-height: normal`.
    line_height: Option<f32>,
}

/// Text nodes' words, spaces and breaks, each measured in one of the page's
/// styles: what line breaking needs of them at any width. One list holds
/// every node's pieces, so keeping them costs a few allocations, not one a node.
#[derive(Debug, Clone, Default)]
struct Runs {
    /// By node.
    at: Vec<Option<Run>>,
    pieces: Vec<RunPiece>,
    /// Pieces of runs measured again in another style, no longer used.
    stale: usize,
}

/// Where a text node's pieces are in [`Runs::pieces`].
#[derive(Debug, Clone)]
struct Run {
    /// The style (its index in [`Doc::styles`]) it was measured in, and the
    /// length of the text it was measured from: measured again if either changes.
    style: u32,
    len: u32,
    from: u32,
    to: u32,
    /// The text as its `text-transform` made it, when that changed it.
    transformed: Option<Box<str>>,
}

#[derive(Debug, Clone, Copy)]
enum RunPiece {
    /// A word: its bytes in the (transformed) text, and its width.
    Word {
        start: u32,
        end: u32,
        width: f32,
    },
    /// A space or tab: its width, and a plain space's in its font.
    Space {
        width: f32,
        natural: f32,
    },
    Break,
}

/// [`layout`], with intrinsic widths kept in `kept` from earlier layouts of
/// the same page with the same pictures' sizes.
pub fn layout_keeping(
    doc: &Doc,
    width: f32,
    measure: &mut dyn Measure,
    image_size: &dyn Fn(NodeId) -> Option<(f32, f32)>,
    kept: &mut Intrinsics,
) -> Layout {
    layout_in_view(doc, width, width, measure, image_size, kept)
}

/// The width a page is best laid out at in a view `view` wide: the view's
/// width, or the page's min-content width where that's wider (a 600px table
/// in a narrower view). Laid out narrower than that, it would overflow its
/// width anyway, and only what flows beside the overflowing part would wrap
/// to the view; laid out at it, the page keeps one shape at every narrower
/// width of the view (in one media query band), to be shown smaller to fit.
/// Intrinsic widths are kept in `kept` as for [`layout_keeping`].
pub fn fitting_width(
    doc: &Doc,
    view: f32,
    measure: &mut dyn Measure,
    image_size: &dyn Fn(NodeId) -> Option<(f32, f32)>,
    kept: &mut Intrinsics,
) -> f32 {
    let _span = tracing::info_span!("layout.fitting_width").entered();
    let view = view.clamp(1.0, crate::style::MAX_LENGTH);
    let mut e = Engine::new(doc, view, measure, image_size, kept);
    // Absolute boxes aren't in the flow, so the page isn't as wide as they
    // are, nor are the widths kept for the layout that comes next.
    e.find_positioned();
    let (min, _) = e.contribution(0);
    e.keep(kept);
    view.max(min.ceil()).min(crate::style::MAX_LENGTH)
}

/// [`layout_keeping`] at `width`, with its media queries matched as for a
/// view `view` wide: for a page laid out at its [`fitting_width`].
pub fn layout_in_view(
    doc: &Doc,
    width: f32,
    view: f32,
    measure: &mut dyn Measure,
    image_size: &dyn Fn(NodeId) -> Option<(f32, f32)>,
    kept: &mut Intrinsics,
) -> Layout {
    layout_until(doc, width, view, f32::INFINITY, measure, image_size, kept)
}

/// [`layout_in_view`], but only down to `until` px from the top: what
/// starts below that (a block, a line, a table row) is left out, so the
/// cost doesn't grow with the page's length. For a window being resized:
/// lay out what's on screen and a screenful more, and lay it all out once
/// the size settles. If anything was left out the layout is
/// [`Layout::partial`], and its height is the page's when last laid out
/// whole. What it lays out is as a whole layout has it, and nothing left
/// unfinished is kept in `kept`, so the next whole layout is as a fresh one.
pub fn layout_until(
    doc: &Doc,
    width: f32,
    view: f32,
    until: f32,
    measure: &mut dyn Measure,
    image_size: &dyn Fn(NodeId) -> Option<(f32, f32)>,
    kept: &mut Intrinsics,
) -> Layout {
    let _span = tracing::info_span!("layout").entered();
    let width = width.clamp(1.0, crate::style::MAX_LENGTH);
    let mut e = Engine::new(doc, view.clamp(1.0, crate::style::MAX_LENGTH), measure, image_size, kept);
    e.until = until;
    (e.page_width, e.containing_width) = (width, width);
    e.find_positioned();
    // A box for each node laid out, at most: room for them all up front, so
    // the list never grows. Growing it means copying it whenever the
    // allocator can't extend it in place, which depends on what else is on
    // the heap (one page's resize counted 4% more for that alone).
    e.sink.boxes.reserve(doc.nodes.len());
    // Paints, as many as last time: a page's resizes paint much the same,
    // and growing the list costs a copy at every doubling.
    e.sink.paints.reserve(kept.paints);
    let root = e.style(0).clone();
    // The root's side margins (the body's `margin`, 8px by default, as in a
    // browser) inset everything, and `margin: 0 auto` with a width centres it.
    let (w, left) = e.block_width(0, width, TextAlign::Start, false);
    // The root's top margin, collapsed with its first child's: laid out
    // below it, rather than moved down after, which would cost a pass over
    // every paint.
    let top = e.collapsed_top(0, width);
    let laid = e.block_box(0, left, top, w, 1.0);
    // With nothing in the page, its margins are one.
    let margins =
        if e.through_margin(0, width, 0).is_some() { 0.0 } else { top + e.collapsed_bottom(0, width) };
    // The open dialogs and popovers, over the rest.
    let flow_end = e.sink.paints.len();
    // The hosts with boxes of their own (one shown inline has none).
    let host_blocks: Vec<NodeId> = doc
        .hosts
        .iter()
        .map(|h| h.node)
        .filter(|&n| !matches!(e.display(n), Display::Inline | Display::None))
        .collect();
    let top_layer = e.top_layer(width, (laid.height + margins).max(0.0));
    let mut sink = std::mem::take(&mut e.sink);
    if e.layered {
        // Positioned boxes over the flow, and the top layer over them: each
        // part lifted on its own.
        let top = sink.paints.split_off(flow_end);
        let z = |n: NodeId| e.style(n).z_index();
        sink.paints = lift_positioned(std::mem::take(&mut sink.paints), &z);
        sink.paints.extend(lift_positioned(top, &z));
    }
    e.keep(kept);
    // Negative margins can pull the content up past the top, but a page is
    // never less than empty.
    let mut height =
        top_layer.iter().fold((laid.height + margins).max(0.0), |h, t| h.max(t.rect.y + t.rect.h));
    let partial = e.cuts > 0;
    if partial {
        height = height.max(kept.height);
    } else {
        kept.height = height;
        kept.paints = sink.paints.len();
    }
    let mut out = Layout {
        width,
        height,
        background: root.background,
        paints: sink.paints,
        links: Vec::new(),
        anchors: sink.anchors,
        boxes: FxHashMap::default(),
        cut_offs: e.cut_offs,
        truncated: e.out_of_fuel,
        fuel_used: e.budget - e.fuel,
        stats: e.stats,
        partial,
        top_layer,
        hosts: Vec::new(),
    };
    out.links = group_links(sink.links);
    out.boxes = box_map(sink.boxes);
    // From the boxes, not as laid out: a layout from kept caches reuses
    // what's above where it starts.
    out.hosts = host_blocks
        .into_iter()
        .filter_map(|node| Some(HostBox { node, rect: *out.boxes.get(&node)? }))
        .collect();
    out.stats.paints = out.paints.len() as u64;
    out
}

fn group_links(areas: Vec<(NodeId, u32, Rect)>) -> Vec<LinkArea> {
    // Made the size they can come to at once, not grown (and rehashed) as
    // areas are added.
    let mut out: Vec<LinkArea> = Vec::with_capacity(areas.len());
    let mut at: FxHashMap<NodeId, usize> =
        FxHashMap::with_capacity_and_hasher(areas.len(), Default::default());
    // A link's areas (one a word) come one after another, but for a link
    // laid out in parts: a list made for all of them isn't grown either.
    for run in areas.chunk_by(|a, b| a.0 == b.0) {
        let (node, link, _) = run[0];
        let shown = run.iter().map(|&(.., rect)| rect).filter(|r| !(r.w <= 0.0 || r.h <= 0.0));
        let n = shown.clone().count();
        if n == 0 {
            continue;
        }
        match at.get(&node) {
            Some(&i) => out[i].rects.extend(shown),
            None => {
                at.insert(node, out.len());
                let mut rects = Vec::with_capacity(n);
                rects.extend(shown);
                out.push(LinkArea { node, link, rects });
            }
        }
    }
    out.sort_by_key(|l| l.node);
    out
}

/// What laying out puts somewhere, so a part laid out before its place is
/// known can be moved there.
#[derive(Clone, Debug, Default)]
struct Sink {
    paints: Vec<Paint>,
    links: Vec<(NodeId, u32, Rect)>,
    anchors: Vec<(String, f32)>,
    /// Each node's border box, in the order found: a later one replaces an
    /// earlier one for the same node if its flag says so.
    boxes: Vec<(NodeId, Rect, bool)>,
}

/// A table cell laid out aside in the sink: the places held for its box's
/// paints, and what it put between two marks.
struct Held {
    under_at: usize,
    under_n: usize,
    from: Mark,
    to: Mark,
}

/// Where a [`Sink`]'s lists had got to.
#[derive(Clone, Copy, Default)]
struct Mark {
    paints: usize,
    links: usize,
    anchors: usize,
    boxes: usize,
}

impl Paint {
    fn offset(&mut self, dx: f32, dy: f32) {
        match self {
            Paint::Fill { rect, .. }
            | Paint::Line { rect, .. }
            | Paint::Border { rect, .. }
            | Paint::Shadow { rect, .. }
            | Paint::Clip { rect } => rect.offset(dx, dy),
            Paint::Image { clip, rect, .. } | Paint::Background { clip, rect, .. } => {
                clip.offset(dx, dy);
                rect.offset(dx, dy);
            }
            // Out of line: every paint moved goes through this match, and a
            // bigger one slows them all.
            Paint::Gradient { clip, shape, .. } => offset_gradient(clip, shape, dx, dy),
            Paint::Text { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Paint::EndClip => {}
        }
    }
}

/// Where a positioned box's paints start (`Some` of it) or end (`None`):
/// put down as it's laid out, so they go where its paints go (aside, kept
/// and copied, moved), and taken out by [`lift_positioned`]. A clip with no
/// place (its corner isn't a number), so moving and fading pass it over.
fn layer_marker(open: Option<NodeId>) -> Paint {
    let (w, h) = match open {
        Some(id) => (f32::from_bits(id), 0.0),
        None => (0.0, 1.0),
    };
    Paint::Clip { rect: Rect { x: f32::NAN, y: f32::NAN, w, h } }
}

/// The paints in the order a browser draws a page with positioned boxes:
/// what's in no positioned box, then each positioned box's own, without
/// those of the positioned boxes inside it, each cut to the clips it was
/// inside. Boxes go by `z-index` (`z` gives a node's), then in page order;
/// one with a `z-index` keeps those inside it together, at its place (a
/// stacking context). Those under zero that are in none are drawn before
/// the rest; inside one, they're drawn over its own content, not under it.
/// Takes out the [`layer_marker`]s.
fn lift_positioned(paints: Vec<Paint>, z: &dyn Fn(NodeId) -> Option<i32>) -> Vec<Paint> {
    struct Layer {
        node: NodeId,
        clips: Vec<Rect>,
        paints: Vec<Paint>,
        /// Where it's drawn: its stacking contexts from the outermost in,
        /// each by (`z-index`, node), and then itself.
        order: Vec<(i32, NodeId)>,
        /// The stacking context what's inside it belongs to: itself, if it
        /// has a `z-index`.
        context: Vec<(i32, NodeId)>,
    }
    let mut flow = Vec::with_capacity(paints.len());
    let mut layers: Vec<Layer> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut clips: Vec<Rect> = Vec::new();
    for p in paints {
        if let Paint::Clip { rect } = &p
            && rect.x.is_nan()
        {
            if rect.h == 0.0 {
                let node = rect.w.to_bits();
                let own = z(node);
                let mut order = open.last().map(|&l| layers[l].context.clone()).unwrap_or_default();
                let context = if own.is_some() {
                    order.push((own.unwrap_or(0), node));
                    order.clone()
                } else {
                    let context = order.clone();
                    order.push((0, node));
                    context
                };
                layers.push(Layer { node, clips: clips.clone(), paints: Vec::new(), order, context });
                open.push(layers.len() - 1);
            } else {
                open.pop();
            }
            continue;
        }
        match &p {
            Paint::Clip { rect } => clips.push(*rect),
            Paint::EndClip => {
                clips.pop();
            }
            _ => {}
        }
        match open.last() {
            Some(&l) => layers[l].paints.push(p),
            None => flow.push(p),
        }
    }
    // Page order is node order; the sort keeps a node's layers in order.
    layers.sort_by(|a, b| a.order.cmp(&b.order).then(a.node.cmp(&b.node)));
    let under = layers.iter().take_while(|l| l.order[0].0 < 0).count();
    let mut out = Vec::with_capacity(flow.len());
    let put = |out: &mut Vec<Paint>, l: Layer| {
        if !l.paints.is_empty() {
            out.extend(l.clips.iter().map(|&rect| Paint::Clip { rect }));
            out.extend(l.paints);
            out.extend(std::iter::repeat_n(Paint::EndClip, l.clips.len()));
        }
    };
    let mut layers = layers.into_iter();
    for l in layers.by_ref().take(under) {
        put(&mut out, l);
    }
    out.append(&mut flow);
    for l in layers {
        put(&mut out, l);
    }
    out
}

/// The boxes as a map: around all of a node's, unless a later one replaces
/// those before it.
fn box_map(boxes: Vec<(NodeId, Rect, bool)>) -> FxHashMap<NodeId, Rect> {
    let mut out = FxHashMap::with_capacity_and_hasher(boxes.len(), Default::default());
    for (n, r, replace) in boxes {
        if replace {
            out.insert(n, r);
        } else {
            out.entry(n).and_modify(|b: &mut Rect| *b = b.around(r)).or_insert(r);
        }
    }
    out
}

impl Sink {
    fn offset(&mut self, dx: f32, dy: f32) {
        for p in &mut self.paints {
            p.offset(dx, dy);
        }
        for (_, _, r) in &mut self.links {
            r.offset(dx, dy);
        }
        for (_, y) in &mut self.anchors {
            *y += dy;
        }
        for (_, r, _) in &mut self.boxes {
            r.offset(dx, dy);
        }
    }

    /// How much of each list is filled so far.
    fn mark(&self) -> Mark {
        Mark {
            paints: self.paints.len(),
            links: self.links.len(),
            anchors: self.anchors.len(),
            boxes: self.boxes.len(),
        }
    }

    /// Moves what was put between two marks.
    fn offset_between(&mut self, from: Mark, to: Mark, dx: f32, dy: f32) {
        for p in &mut self.paints[from.paints..to.paints] {
            p.offset(dx, dy);
        }
        for (_, _, r) in &mut self.links[from.links..to.links] {
            r.offset(dx, dy);
        }
        for (_, y) in &mut self.anchors[from.anchors..to.anchors] {
            *y += dy;
        }
        for (_, r, _) in &mut self.boxes[from.boxes..to.boxes] {
            r.offset(dx, dy);
        }
    }
}

/// What a block's layout tells its parent.
#[derive(Clone, Copy, Debug, Default)]
struct Laid {
    /// The border box's height.
    height: f32,
    first_baseline: Option<f32>,
    last_baseline: Option<f32>,
}

/// The most floats beside one another: more are laid out as blocks, so
/// placing each stays cheap.
const MAX_FLOATS: usize = 64;

/// A float's margin box, placed in the block formatting context being laid
/// out: lines beside it are shortened, and boxes that can't go under it
/// (tables, pictures) are narrowed.
#[derive(Clone, Copy, Debug)]
struct Float {
    left: bool,
    x0: f32,
    x1: f32,
    top: f32,
    bottom: f32,
}

/// A child of a block in flow order, with the link it's inside (if the link
/// is an inline that holds blocks, as `<a><div>…</div></a>` does).
#[derive(Clone, Copy)]
enum Flow {
    Inline(NodeId, Option<(NodeId, u32)>),
    Block(NodeId, Option<(NodeId, u32)>),
}

struct Engine<'a> {
    doc: &'a Doc,
    m: &'a mut dyn Measure,
    image_size: &'a dyn Fn(NodeId) -> Option<(f32, f32)>,
    sink: Sink,
    /// Each node's (min-content, max-content) widths, once worked out.
    intrinsic: FxHashMap<NodeId, (f32, f32)>,
    tables: Tables,
    /// Passes made over each table in this layout, for [`LayoutStats::most_table_passes`].
    passes: FxHashMap<TableKey, u64>,
    /// Text nodes' words measured, by node, and other widths measured (kept
    /// in [`Intrinsics`]).
    runs: Runs,
    measured: Measured,
    fonts: Vec<(FontKey, FontSizes)>,
    /// See [`Intrinsics`]'s list of the same name.
    breaks: Vec<usize>,
    parents: Vec<NodeId>,
    hollow: Vec<bool>,
    /// Each node's style in this band, as its index in [`Doc::styles`].
    styles: Vec<u16>,
    /// Table cells and inline-blocks as laid out before (see [`Intrinsics`]).
    /// An inline-block is laid out aside to learn its size and then placed,
    /// so placing one reuses that work (nested ones would otherwise cost
    /// twice as much at each level).
    cells: Vec<Option<KeptCell>>,
    asides: FxHashMap<NodeId, Arc<Fragment>>,
    /// Inline-blocks this layout has laid out or copied already: copying one
    /// again is free, as using its layout again within a layout always was.
    asides_used: Vec<NodeId>,
    /// The deepest the recursion went, counted as in [`MAX_DEPTH`].
    deepest: u32,
    /// How deep the recursion is, counted as in [`MAX_DEPTH`].
    depth: u32,
    /// Times it stopped there.
    cut_offs: u32,
    /// The fuel it started with, and what's left.
    budget: u64,
    /// The bytes of text in the page, for sizing [`Runs::pieces`].
    text_bytes: usize,
    /// Whether the page has right-to-left text or blocks, whose lines may
    /// need putting in the order they're seen, and which text nodes have
    /// right-to-left text.
    bidi: bool,
    /// A first-party page with a dialog or popover: most have none, and skip
    /// looking for them.
    layers: bool,
    /// Whether any style on the page makes a flex or grid container. Most
    /// mail has none, and then no box is asked whether it's an item.
    items: bool,
    rtl_nodes: Vec<bool>,
    bidi_levels: FxHashMap<NodeId, ((usize, usize), Vec<u8>)>,
    fuel: u64,
    /// It ran out.
    out_of_fuel: bool,
    /// Where to stop: content that would start below this (in the
    /// coordinates of what's being laid out now) is left out, for a layout
    /// of only what's on screen ([`layout_until`]). Infinite otherwise.
    until: f32,
    /// Times it stopped there.
    cuts: u32,
    /// The top of the run of inline content being broken into lines, in the
    /// same coordinates as `until`: no line of it starts higher.
    run_top: f32,
    stats: LayoutStats,
    /// Inside intrinsic widths or a table already, for tracing spans only
    /// around the outermost (they recurse).
    in_intrinsic: bool,
    in_table: bool,
    /// Which inlines hold blocks, for this band: 0 not known yet, 1 no, 2 yes.
    holds: Vec<Cell<u8>>,
    /// Lists lent to each inline run in turn (see [`Scratch`]).
    scratch: Scratch<'a>,
    /// Making pieces only for their widths (intrinsic widths): inline-blocks
    /// aren't laid out to learn their heights.
    widths_only: bool,
    /// The height the next [`Engine::block_box`] is at least: a stretched
    /// flex item's.
    forced_height: Option<f32>,
    /// What a percentage `height` of the next [`Engine::block_box`] is of:
    /// an absolute box's containing block's height. (In the flow, it's of
    /// [`Self::containing_height`].)
    height_base: Option<f32>,
    /// The floats placed so far in the block formatting context being laid
    /// out, in the coordinates of what's being laid out now.
    floats: Vec<Float>,
    /// Each containing block's absolutely positioned boxes, in page order:
    /// found before laying out a first-party page with any (none, else).
    absolutes: FxHashMap<NodeId, Vec<NodeId>>,
    /// The content width of the block being laid out: what the percentage
    /// offsets of a relatively positioned box in it are of.
    containing_width: f32,
    /// The content height of the block being laid out, if it's known before
    /// its content is (its `height` is given): what percentage heights in it
    /// are of. In any other block, they're `auto` (CSS 2.1 10.5).
    containing_height: Option<f32>,
    /// Whether the box being laid out is in one that clips, with every box
    /// between them as high as its content: there a `max-height` cuts a box short, as what
    /// overflows it is cut off by the one around it.
    in_clip: bool,
    /// The page's width: absolute boxes with no positioned ancestor are
    /// placed in the page (as wide as this, as high as what's laid out).
    page_width: f32,
    /// Whether a box may be positioned, so may put down [`layer_marker`]s
    /// (or a kept cell or aside hold some) for [`lift_positioned`].
    layered: bool,
}

/// `l` in pixels, a percentage of `of`: within [`MAX_LENGTH`] either way, as
/// normalizing keeps lengths, since a percentage of a percentage (a 900%
/// table in a 900% table, and so on down) would otherwise grow without end.
///
/// [`MAX_LENGTH`]: crate::style::MAX_LENGTH
/// The border-box size a `width`-like length `l` (a percentage of `of`)
/// gives box `s`, whose padding and borders on that axis come to `edges`:
/// `l` sizes the content box, or with `box-sizing: border-box` the whole
/// box, which is never smaller than its padding and borders.
fn sized(s: &Style, l: Length, of: f32, edges: f32) -> f32 {
    if s.border_box { px(l, of).max(edges) } else { px(l, of) + edges }
}

/// The content-box size it gives.
fn content_size(s: &Style, l: Length, of: f32, edges: f32) -> f32 {
    if s.border_box { (px(l, of) - edges).max(0.0) } else { px(l, of) }
}

fn px(l: Length, of: f32) -> f32 {
    let max = crate::style::MAX_LENGTH;
    match l {
        Length::Px(p) => p,
        Length::Percent(p) => (p / 100.0 * of).clamp(-max, max),
        Length::Calc(c) => c.of(of),
        Length::Auto => 0.0,
    }
}

/// Two margins that touch, as one: the largest positive and the most negative.
fn collapse(a: f32, b: f32) -> f32 {
    a.max(0.0).max(b.max(0.0)) + a.min(0.0).min(b.min(0.0))
}

/// Whether text in `s` may wrap at its spaces.
fn wraps_in(s: &Style) -> bool {
    matches!(s.white_space, WhiteSpace::Normal | WhiteSpace::PreWrap | WhiteSpace::PreLine)
}

/// Inline box `s` as its part on one line is drawn: without the border and
/// the round corners of its start edge unless it `starts` on that line, nor
/// of its end edge unless it `ends` there. None if it has none to leave out.
fn sliced(s: &Style, starts: bool, ends: bool) -> Option<Style> {
    let (left, right) = if s.rtl { (ends, starts) } else { (starts, ends) };
    if s.border[1].used_width() == 0.0 && s.border[3].used_width() == 0.0 && s.border_radius == Radii::SQUARE
    {
        return None;
    }
    let mut part = s.clone();
    let mut corners = s.border_radius.get();
    // Corners go clockwise from the top left.
    if !left {
        part.border[3].style = BorderStyle::None;
        (corners[0], corners[3]) = ([Length::Px(0.0); 2], [Length::Px(0.0); 2]);
    }
    if !right {
        part.border[1].style = BorderStyle::None;
        (corners[1], corners[2]) = ([Length::Px(0.0); 2], [Length::Px(0.0); 2]);
    }
    part.border_radius = Radii::new(corners);
    Some(part)
}

/// The soft hyphen (`&shy;`): a place a word may break, showing a hyphen
/// only if it does.
const SOFT_HYPHEN: char = '\u{ad}';

/// The no-break space (`&nbsp;`), part of a word.
const NO_BREAK_SPACE: char = '\u{a0}';

/// Whether a word might have places inside it a line may break, by a quick
/// look at the characters that come before one. Most words have none.
fn may_break_inside(word: &str) -> bool {
    let bytes = word.as_bytes();
    let Some((_, before)) = bytes.split_last() else { return false };
    before.iter().any(|&b| BEFORE_BREAK[b as usize]) && looks_breakable(word)
}

/// The rest of [`may_break_inside`], out of the way of the words it's not
/// asked about.
#[inline(never)]
fn looks_breakable(word: &str) -> bool {
    if word.is_ascii() {
        return word.as_bytes().windows(2).any(|w| ascii_breaks(w[0], w[1]));
    }
    word.chars().any(|c| if c.is_ascii() { BEFORE_BREAK[c as usize] } else { !never_breaks(c) })
}

/// Whether a line never breaks beside `c`, which isn't ASCII, for its own
/// sake: the common ones, letters of the alphabets with spaces between words
/// and curly quotes. (`unicode_linebreak` has the last word on the rest.)
fn never_breaks(c: char) -> bool {
    matches!(c,
        // The last two fill out many an email's hidden preview text.
        NO_BREAK_SPACE | '\u{34f}' | '\u{200c}'
        | '\u{c0}'..='\u{24f}'
        | '\u{388}'..='\u{481}'
        | '\u{5d0}'..='\u{5ea}'
        | '\u{620}'..='\u{64a}'
        | '\u{2018}' | '\u{2019}' | '\u{201c}' | '\u{201d}')
}

/// The bytes a line may break after: those `ascii_breaks` looks for, those
/// it may break after before a character that isn't ASCII, and any that
/// aren't ASCII themselves.
const BEFORE_BREAK: [bool; 256] = {
    let mut t = [false; 256];
    let mut b = 0;
    while b < 256 {
        t[b] = b >= 0x80
            || matches!(
                b as u8,
                b'!' | b'|'
                    | b'}'
                    | b'-'
                    | b'/'
                    | b'?'
                    | b','
                    | b'.'
                    | b':'
                    | b';'
                    | b')'
                    | b']'
                    | b'$'
                    | b'%'
                    | b'+'
                    | b'\\'
            );
        b += 1;
    }
    t
};

/// Whether a line may break between `a` and `b`, ASCII characters inside a
/// word: UAX 14's answer, which for these depends on nothing else around
/// them, for a small part of what asking `unicode_linebreak` costs. But
/// never after `!`, `|` or `}`, as in Chrome.
fn ascii_breaks(a: u8, b: u8) -> bool {
    match a {
        b'-' | b'/' | b'?' => match b {
            b'0'..=b'9' => a == b'?',
            b'a'..=b'z' | b'A'..=b'Z' => true,
            _ => b"#$%&(*+<=>@[\\^_`{~".contains(&b),
        },
        b',' | b'.' | b':' | b';' => b"$%(+[\\{".contains(&b),
        b')' | b']' => b"([{".contains(&b),
        b'$' | b'%' | b'+' | b'\\' => b"$%+\\".contains(&b),
        _ => false,
    }
}

/// Where a line may break inside `word` (UAX 14), as byte offsets into
/// `out`: each the end of a part that may end a line. Not its ends.
fn breaks_inside(word: &str, out: &mut Vec<usize>) {
    out.clear();
    let bytes = word.as_bytes();
    if word.is_ascii() {
        out.extend((1..bytes.len()).filter(|&at| ascii_breaks(bytes[at - 1], bytes[at])));
        return;
    }
    out.extend(unicode_linebreak::linebreaks(word).map(|(at, _)| at).filter(|&at| {
        let ascii = at < bytes.len() && bytes[at].is_ascii() && at > 0 && bytes[at - 1].is_ascii();
        at > 0 && at < bytes.len() && (!ascii || ascii_breaks(bytes[at - 1], bytes[at]))
    }));
}

/// What to do with a word that doesn't fit the room left on its line,
/// breaking it inside where UAX 14 allows ([`Engine::break_inside`]).
enum Found<'a> {
    /// Its first part, up to a byte offset, ends the line: drawn so, so wide.
    Fits((usize, Cow<'a, str>, f32)),
    /// End the line before the word, and try it again on the next.
    EndLine,
    /// It has nowhere to break inside: placed as any word is.
    NoBreak,
    /// No part fits even a line of its own: broken between letters instead.
    Letters,
}

/// `word` up to byte `end` as a line ends with it: drawn as it is, or at a
/// soft hyphen, with a hyphen in its place. And its width, by `measure`.
fn part_of<'a>(word: &Cow<'a, str>, end: usize, measure: impl FnOnce(&str) -> f32) -> (Cow<'a, str>, f32) {
    let part = slice(word, 0..end);
    let part = match part.strip_suffix(SOFT_HYPHEN) {
        Some(before) => Cow::Owned(format!("{before}-")),
        None => part,
    };
    let w = measure(&part);
    (part, w)
}

/// Bytes `range` of `text`, still borrowed from the page if `text` is.
fn slice<'a>(text: &Cow<'a, str>, range: std::ops::Range<usize>) -> Cow<'a, str> {
    match text {
        Cow::Borrowed(t) => Cow::Borrowed(&t[range]),
        Cow::Owned(t) => Cow::Owned(t[range].to_owned()),
    }
}

/// `border-radius` for border box `rect`, across and down in CSS pixels: a
/// percentage is of the width across and the height down. Corners that
/// would overlap are shrunk together, keeping their shape, until they meet
/// (CSS Backgrounds 3, 5.5), so a large radius makes a pill.
fn corner_radii(radii: &Radii, rect: Rect) -> Corners {
    if *radii == Radii::SQUARE {
        return Corners::SQUARE;
    }
    if let Some((px, [w, h])) = radii.px() {
        return if rect.w >= *w && rect.h >= *h { *px } else { px.fitted(rect.w, rect.h) };
    }
    let radii = radii.get();
    let of = |l: Length, side: f32| match l {
        Length::Px(r) => r,
        Length::Percent(p) => side * p / 100.0,
        Length::Calc(c) => c.of(side),
        Length::Auto => 0.0,
    };
    Corners::new(radii.map(|[x, y]| [of(x, rect.w), of(y, rect.h)])).fitted(rect.w, rect.h)
}

fn faded(c: Rgba, opacity: f32) -> Rgba {
    Rgba([c.0[0], c.0[1], c.0[2], (c.0[3] as f32 * opacity).round() as u8])
}

/// One thing on a line: a word, a space, an inline box's edge, or a box.
#[derive(Clone)]
enum Piece<'a> {
    /// A word: borrowed from the page's text unless a transform changed it.
    Word {
        node: NodeId,
        text: Cow<'a, str>,
        width: f32,
        link: Option<(NodeId, u32)>,
    },
    Space {
        node: NodeId,
        width: f32,
        /// A plain space's width in its font (with its letter-spacing): a
        /// space this wide joins the words either side into one run of text.
        natural: f32,
        link: Option<(NodeId, u32)>,
        keep: bool,
    },
    Open {
        node: NodeId,
        width: f32,
    },
    Close {
        node: NodeId,
        width: f32,
    },
    Atomic {
        node: NodeId,
        width: f32,
        /// Its border box's own width: `width` less its margins can round
        /// to another, and what was laid out aside is kept by exact width.
        box_width: f32,
        height: f32,
        baseline: f32,
        link: Option<(NodeId, u32)>,
    },
    Break,
}

/// What a style adds to text's width: `letter-spacing` after each letter,
/// `word-spacing` to each space, the no-break ones inside words included.
#[derive(Clone, Copy)]
struct Spacing {
    letter: f32,
    word: f32,
}

impl Spacing {
    fn of(s: &Style) -> Spacing {
        Spacing { letter: s.letter_spacing, word: s.word_spacing }
    }

    /// What they add to `word`, which has no plain spaces.
    fn add(self, word: &str) -> f32 {
        let mut w = 0.0;
        if self.letter != 0.0 {
            w += self.letter * word.chars().count() as f32;
        }
        if self.word != 0.0 {
            w += self.word * word.matches(NO_BREAK_SPACE).count() as f32;
        }
        w
    }
}

/// How wide an inline box's edge is; nothing, for any other piece.
fn edge_width(p: &Piece) -> f32 {
    match p {
        Piece::Open { width, .. } | Piece::Close { width, .. } => *width,
        _ => 0.0,
    }
}

/// The most `Engine::tail` can be of `rest`: how wide all of it is that has
/// no space before it.
fn most_tail(rest: &[Piece]) -> f32 {
    let mut w = 0.0;
    for p in rest {
        match p {
            Piece::Open { width, .. } | Piece::Close { width, .. } | Piece::Word { width, .. } => {
                w += width.max(0.0);
            }
            Piece::Space { .. } | Piece::Atomic { .. } | Piece::Break => break,
        }
    }
    w
}

/// Lists an inline run needs while it's laid out, kept between runs so a
/// page's paragraphs and lines reuse them rather than each growing its own.
#[derive(Default)]
struct Scratch<'a> {
    /// The run's pieces, in order.
    pieces: Vec<Piece<'a>>,
    /// The same pieces once broken into lines, spaces at line ends dropped.
    placed: Vec<Piece<'a>>,
    /// Each line's range of `placed`.
    lines: Vec<Line>,
    /// Paints for one line's text, after its boxes'.
    text_paints: Vec<Paint>,
    /// The inline boxes with a part on the line being placed, in the order
    /// they open (an outer one is painted under those inside it), and which
    /// of them are still open, as indexes: those carry on to the next line.
    inline_boxes: Vec<InlineBox>,
    open_boxes: Vec<usize>,
    /// A right-to-left line's pieces in the order they're seen, as indexes
    /// (see [`Engine::visual_order`]), each piece's embedding level, and
    /// where each was placed (x, width), by index.
    order: Vec<usize>,
    levels: Vec<u8>,
    /// The embedding level of each of a block's placed pieces, if it has
    /// right-to-left text, and the index of the piece each was placed from.
    block_levels: Vec<u8>,
    sources: Vec<u32>,
    placed_at: Vec<(f32, f32)>,
    /// A line's text, and where each piece's starts in it.
    line_text: String,
    starts: Vec<usize>,
}

/// Whether `text` has a character from a right-to-left script (Hebrew,
/// Arabic and their neighbours, their presentation forms, the RTL blocks of
/// the supplementary planes) or a right-to-left mark. A line with none, in a
/// left-to-right block, is already in the order it's seen.
fn has_rtl(text: &str) -> bool {
    // Every page's text is looked at once, so by bytes: those that start
    // right-to-left characters in UTF-8 (U+0590 is D6 90), checked only
    // where a byte that high is found.
    let b = text.as_bytes();
    // Most text nodes are a few ASCII bytes: this answers those in a few
    // instructions, where the loop below takes dozens to get going.
    if b.is_ascii() {
        return false;
    }
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    // Each 32 bytes' largest, which compiles to vector instructions, and
    // only where that's high, each byte: text with a curly quote or two
    // (E2) is checked there, not all through.
    b.chunks(32).enumerate().any(|(n, c)| {
        c.iter().fold(0, |m, &x| m.max(x)) >= 0xD6
            && (n * 32..n * 32 + c.len())
                .filter(|&i| b[i] >= 0xD6)
                .any(|i| rtl_start(b[i], at(i + 1), at(i + 2)))
    })
}

/// Whether the character whose UTF-8 starts with `lead`, `b1`, `b2` is
/// right-to-left (see [`has_rtl`]).
fn rtl_start(lead: u8, b1: u8, b2: u8) -> bool {
    match lead {
        // U+0590–U+07FF.
        0xD6 => b1 >= 0x90,
        0xD7..=0xDF => true,
        // U+0800–U+08FF.
        0xE0 => matches!(b1, 0xA0..=0xA3),
        // RLM, RLE, RLO, RLI.
        0xE2 => matches!((b1, b2), (0x80, 0x8F | 0xAB | 0xAE) | (0x81, 0xA7)),
        // U+FB1D–U+FDFF, U+FE70–U+FEFF.
        0xEF => matches!((b1, b2), (0xAC, 0x9D..) | (0xAD..=0xB7, _) | (0xB9, 0xB0..) | (0xBA..=0xBB, _)),
        // U+10800–U+10FFF, U+1E800–U+1EFFF.
        0xF0 => matches!((b1, b2), (0x90 | 0x9E, 0xA0..)),
        _ => false,
    }
}

/// A piece's level before it's known (see [`Quick`]), and an inline box
/// edge's, which has no text (see [`Engine::levels_of`]).
const PENDING: u8 = u8::MAX - 1;
const EDGE: u8 = u8::MAX;

/// A character's bidi class, looked up in the table only outside ASCII
/// letters, digits and space and the Hebrew and Arabic letters.
fn class_of(c: char) -> unicode_bidi::BidiClass {
    use unicode_bidi::BidiClass::*;
    match c {
        'a'..='z' | 'A'..='Z' => L,
        '0'..='9' => EN,
        ' ' => WS,
        '\u{5D0}'..='\u{5EA}' => R,
        '\u{620}'..='\u{64A}' => AL,
        _ => unicode_bidi::bidi_class(c),
    }
}

/// UAX 9's embedding levels where it comes down to a few of its rules, fed
/// one character at a time with the unit (a piece, a byte) it's part of, as
/// one paragraph: for text of letters (L, R, AL), digits (EN, AN) with no
/// separator or terminator touching them, spaces, punctuation other than
/// brackets, and marks, with no explicit embeddings. Then digits after
/// Arabic letters are Arabic numbers (W2) and after Latin ones are Latin
/// (W7); a run of neutrals between text of one direction takes it, numbers
/// counting as right-to-left, and otherwise the paragraph's (N1, N2);
/// numbers sit two levels in (I1, I2). A unit gets its first character's
/// level. In one pass, allocating nothing, where the whole algorithm copies
/// the text and makes a dozen lists.
struct Quick {
    rtl: bool,
    /// The direction neutrals see before them (true: right to left): the
    /// paragraph's at its start (sos).
    dir_before: bool,
    /// The last letter's class, for digits.
    letter: unicode_bidi::BidiClass,
    /// The first unit of the run of neutrals being read.
    neutrals: Option<usize>,
    /// The class of the character before, for a mark (W1) and to keep
    /// separators away from digits.
    before: Option<unicode_bidi::BidiClass>,
    /// The unit the character before was part of.
    unit: Option<usize>,
}

impl Quick {
    fn new(rtl: bool) -> Quick {
        let letter = if rtl { unicode_bidi::BidiClass::R } else { unicode_bidi::BidiClass::L };
        Quick { rtl, dir_before: rtl, letter, neutrals: None, before: None, unit: None }
    }

    /// Levels: left-to-right letters', right-to-left ones', numbers', and
    /// the paragraph's own.
    fn levels(&self) -> (u8, u8, u8, u8) {
        if self.rtl { (2, 1, 2, 1) } else { (0, 1, 2, 0) }
    }

    /// Reads `c`, part of `unit`, setting units' levels in `out` (each
    /// [`EDGE`] to begin with) as they're known. False for text this
    /// doesn't cover, with `out` unfinished.
    fn push(&mut self, unit: usize, c: char, out: &mut [u8]) -> bool {
        use unicode_bidi::BidiClass::*;
        let (l, r, number, base) = self.levels();
        let mut class = class_of(c);
        if class == NSM {
            class = match self.before {
                Some(b) => b,
                None => return false,
            };
        }
        let strong = match class {
            L => {
                self.letter = L;
                Some((l, false))
            }
            R | AL => {
                self.letter = class;
                Some((r, true))
            }
            EN | AN if matches!(self.before, Some(ES | ET | CS)) => return false,
            EN if self.letter == L => Some((l, false)),
            EN | AN => Some((number, true)),
            ES | ET | CS if matches!(self.before, Some(EN | AN)) => return false,
            ON if matches!(c, '(' | ')' | '[' | ']' | '{' | '}') => return false,
            ON if !c.is_ascii() && c != '\u{FFFC}' => return false,
            WS | ON | CS | ES | ET | S => None,
            _ => return false,
        };
        let first = self.unit != Some(unit);
        match strong {
            Some((level, dir)) => {
                if let Some(from) = self.neutrals.take() {
                    let to = if dir == self.dir_before { if dir { r } else { l } } else { base };
                    out[from..unit + 1].iter_mut().filter(|v| **v == PENDING).for_each(|v| *v = to);
                }
                self.dir_before = dir;
                if first {
                    out[unit] = level;
                }
            }
            None => {
                self.neutrals.get_or_insert(unit);
                if first {
                    out[unit] = PENDING;
                }
            }
        }
        self.before = Some(class);
        self.unit = Some(unit);
        true
    }

    /// Neutrals at the end meet the paragraph's direction (eos), and take it.
    fn finish(&mut self, out: &mut [u8]) {
        let base = self.levels().3;
        if let Some(from) = self.neutrals.take() {
            out[from..].iter_mut().filter(|v| **v == PENDING).for_each(|v| *v = base);
        }
    }
}

/// An inline box's part on one line, from `x0` to `x1`: whether the box
/// starts on this line, and whether it ends on it. A box over more than one
/// line has its start edge only on the first and its end edge only on the
/// last (CSS's `box-decoration-break: slice`).
#[derive(Clone, Copy)]
struct InlineBox {
    node: NodeId,
    x0: f32,
    x1: f32,
    starts: bool,
    ends: bool,
}

/// Leaves of `boxes` those still `open`, for the next line: none of them
/// starts there, and each is `x0` to `x1` so far.
#[inline(never)]
fn carry_boxes(boxes: &mut Vec<InlineBox>, open: &mut [usize], x0: f32, x1: f32) {
    for (to, from) in open.iter_mut().enumerate() {
        boxes[to] = InlineBox { x0, x1, starts: false, ends: false, ..boxes[*from] };
        *from = to;
    }
    boxes.truncate(open.len());
}

/// `node`'s box starts, `x0` to `x1` so far.
#[inline(never)]
fn open_box(boxes: &mut Vec<InlineBox>, open: &mut Vec<usize>, node: NodeId, x0: f32, x1: f32) {
    open.push(boxes.len());
    boxes.push(InlineBox { node, x0, x1, starts: true, ends: false });
}

/// `node`'s box ends: the innermost that's open.
#[inline(never)]
fn close_box<'b>(
    boxes: &'b mut [InlineBox],
    open: &mut Vec<usize>,
    node: NodeId,
) -> Option<&'b mut InlineBox> {
    let i = open.iter().rposition(|&i| boxes[i].node == node)?;
    let b = &mut boxes[open.remove(i)];
    b.ends = true;
    Some(b)
}

/// One line of a run: its pieces, `start..end` in the run's list of placed
/// pieces, and their width.
#[derive(Clone, Copy)]
struct Line {
    start: usize,
    end: usize,
    width: f32,
}

impl<'a> Engine<'a> {
    /// An engine for `doc` in a view `view` wide (which picks its media query
    /// band), with the intrinsic widths kept in `kept` for that band.
    fn new(
        doc: &'a Doc,
        view: f32,
        m: &'a mut dyn Measure,
        image_size: &'a dyn Fn(NodeId) -> Option<(f32, f32)>,
        kept: &mut Intrinsics,
    ) -> Engine<'a> {
        let band = doc.band(view);
        // Shown in another state (Doc::set_state): the same sizes, but
        // other paint, which kept cells and asides hold.
        let restyled = !doc.states.is_empty() && {
            let now = doc.states.iter().flat_map(|s| &s.changes).map(|c| doc.nodes[c.0 as usize].style);
            let same = now.clone().eq(kept.state_sets.iter().copied());
            if !same {
                kept.state_sets = now.collect();
            }
            !same
        };
        if restyled {
            kept.cells.iter_mut().for_each(|c| *c = None);
            kept.asides.clear();
        }
        let new_band = kept.band != Some(band);
        if new_band {
            // Intrinsic widths depend on the band's styles; text's widths
            // don't (a run measured in another style is measured again).
            kept.band = Some(band);
            kept.widths.clear();
            kept.tables = Tables::default();
            kept.cells.iter_mut().for_each(|c| *c = None);
            kept.asides.clear();
            kept.bidi_levels.clear();
        }
        let mut runs = std::mem::take(&mut kept.runs);
        runs.at.resize(doc.nodes.len(), None);
        let mut parents = std::mem::take(&mut kept.parents);
        let mut hollow = std::mem::take(&mut kept.hollow);
        if parents.len() != doc.nodes.len() {
            parents.clear();
            parents.resize(doc.nodes.len(), 0);
            hollow.clear();
            hollow.resize(doc.nodes.len(), false);
            // Children come after their parents, so from the end each is
            // known before what it's in (one that isn't stays false).
            for (i, n) in doc.nodes.iter().enumerate().rev() {
                hollow[i] = match &n.kind {
                    Kind::Text(t) => t.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)),
                    Kind::Element => n.children.iter().all(|&c| hollow.get(c as usize) == Some(&true)),
                    _ => false,
                };
            }
            kept.text_bytes = 0;
            kept.rtl_nodes.clear();
            kept.layers = false;
            kept.items = doc.styles.iter().any(|s| s.display == Display::Flex || s.is_grid());
            for (i, n) in doc.nodes.iter().enumerate() {
                kept.layers |= matches!(n.kind, Kind::Dialog { .. } | Kind::Popover { .. });
                for &c in &n.children {
                    parents[c as usize] = i as NodeId;
                }
                if let Kind::Text(t) | Kind::Placeholder(t) = &n.kind {
                    kept.text_bytes += t.len();
                    // Listed only on pages with some: most have none.
                    if has_rtl(t) {
                        kept.rtl_nodes.resize(doc.nodes.len(), false);
                        kept.rtl_nodes[i] = true;
                    }
                }
            }
            kept.rtl_text = !kept.rtl_nodes.is_empty();
            kept.rtl_styles = doc.styles.iter().any(|s| s.rtl);
        }
        let bytes = kept.text_bytes;
        // Pages with nothing right-to-left, nearly all, skip bidi (#805).
        let bidi = kept.rtl_text || kept.rtl_styles;
        let rtl_nodes = std::mem::take(&mut kept.rtl_nodes);
        let bidi_levels = std::mem::take(&mut kept.bidi_levels);
        let mut styles = std::mem::take(&mut kept.styles);
        if new_band || restyled || styles.len() != doc.nodes.len() {
            styles.clear();
            styles.extend(doc.nodes.iter().map(|n| {
                let set = &doc.sets[n.style as usize];
                set[band.min(set.len() - 1)]
            }));
        }
        let mut holds = std::mem::take(&mut kept.holds);
        if new_band || holds.len() != doc.nodes.len() {
            holds.clear();
            holds.resize(doc.nodes.len(), Cell::new(0));
        }
        let budget = FUEL_PER_NODE * doc.nodes.len() as u64 + bytes as u64;
        Engine {
            doc,
            m,
            image_size,
            sink: Sink::default(),
            intrinsic: std::mem::take(&mut kept.widths),
            tables: std::mem::take(&mut kept.tables),
            passes: FxHashMap::default(),
            runs,
            measured: std::mem::take(&mut kept.measured),
            fonts: std::mem::take(&mut kept.fonts),
            breaks: std::mem::take(&mut kept.breaks),
            parents,
            hollow,
            styles,
            cells: std::mem::take(&mut kept.cells),
            asides: std::mem::take(&mut kept.asides),
            asides_used: Vec::new(),
            deepest: 0,
            depth: 0,
            cut_offs: 0,
            budget,
            fuel: budget,
            text_bytes: bytes,
            bidi,
            layers: kept.layers && doc.profile == crate::Profile::FirstParty,
            items: kept.items,
            rtl_nodes,
            bidi_levels,
            out_of_fuel: false,
            until: f32::INFINITY,
            cuts: 0,
            run_top: 0.0,
            stats: LayoutStats::default(),
            in_intrinsic: false,
            in_table: false,
            holds,
            scratch: Scratch::default(),
            widths_only: false,
            forced_height: None,
            height_base: None,
            floats: Vec::new(),
            absolutes: FxHashMap::default(),
            containing_width: 0.0,
            containing_height: None,
            in_clip: false,
            page_width: 0.0,
            layered: false,
        }
    }

    /// `text`'s width in `font`: as measured before, or measured (and counted).
    fn width(&mut self, text: &str, font: &Font) -> f32 {
        let key = font_key(font);
        if let Some(&w) = self.measured.get(&key).and_then(|m| m.get(text)) {
            return w;
        }
        let w = self.measure(text, font);
        self.measured.entry(key).or_default().insert(text.to_owned(), w);
        w
    }

    /// A space's width in `font`.
    fn space(&mut self, font: &Font) -> f32 {
        if let Some(w) = self.sizes(font).space {
            return w;
        }
        let w = self.measure(" ", font);
        self.sizes(font).space = Some(w);
        w
    }

    /// What's known of `font`'s own sizes, by a short scan: a page has few fonts.
    fn sizes(&mut self, font: &Font) -> &mut FontSizes {
        let key = font_key(font);
        let i = self.fonts.iter().position(|(k, _)| *k == key).unwrap_or_else(|| {
            self.fonts.push((key, FontSizes::default()));
            self.fonts.len() - 1
        });
        &mut self.fonts[i].1
    }

    /// `text`'s width in `font`, asked of the [`Measure`] and counted.
    fn measure(&mut self, text: &str, font: &Font) -> f32 {
        if font.size == 0.0 {
            return 0.0;
        }
        self.stats.words += 1;
        self.m.width(text, font)
    }

    /// How far `font` reaches above its baseline (nothing at size 0, which a
    /// [`Measure`] is never asked about).
    fn ascent(&mut self, font: &Font) -> f32 {
        if font.size == 0.0 { 0.0 } else { self.m.ascent(font) }
    }

    /// How far below.
    fn descent(&mut self, font: &Font) -> f32 {
        if font.size == 0.0 { 0.0 } else { self.m.descent(font) }
    }

    /// How high a line of text in `s` is: its `line-height`, or for `normal`
    /// what its font asks for.
    fn line_height(&mut self, s: &Style) -> f32 {
        match s.line_height {
            LineHeight::Normal => self.normal_line_height(&Font::of(s)),
            LineHeight::Px(p) => p,
            LineHeight::Factor(f) => f * s.font_size,
        }
    }

    /// `font`'s own line height, asked of the [`Measure`] once.
    fn normal_line_height(&mut self, font: &Font) -> f32 {
        if font.size == 0.0 {
            return 0.0;
        }
        if let Some(h) = self.sizes(font).line_height {
            return h;
        }
        let h = self.m.normal_line_height(font);
        self.sizes(font).line_height = Some(h);
        h
    }

    /// Its lower-case letters' height.
    fn x_height(&mut self, font: &Font) -> f32 {
        if font.size == 0.0 { 0.0 } else { self.m.x_height(font) }
    }

    /// Gives what this engine kept back to `kept`, for the next layout.
    fn keep(&mut self, kept: &mut Intrinsics) {
        kept.widths = std::mem::take(&mut self.intrinsic);
        kept.tables = std::mem::take(&mut self.tables);
        kept.cells = std::mem::take(&mut self.cells);
        kept.asides = std::mem::take(&mut self.asides);
        kept.runs = std::mem::take(&mut self.runs);
        kept.measured = std::mem::take(&mut self.measured);
        kept.fonts = std::mem::take(&mut self.fonts);
        kept.breaks = std::mem::take(&mut self.breaks);
        kept.parents = std::mem::take(&mut self.parents);
        kept.hollow = std::mem::take(&mut self.hollow);
        kept.rtl_nodes = std::mem::take(&mut self.rtl_nodes);
        kept.bidi_levels = std::mem::take(&mut self.bidi_levels);
        kept.styles = std::mem::take(&mut self.styles);
        kept.holds = std::mem::take(&mut self.holds);
    }

    /// Spends one unit of fuel, if there's any left: says whether there was.
    fn spend(&mut self) -> bool {
        if self.fuel == 0 {
            self.out_of_fuel = true;
            return false;
        }
        self.fuel -= 1;
        true
    }

    /// Goes one level deeper, unless that's past [`MAX_DEPTH`]: then counts
    /// a cut-off and says no. Each yes is paired with a [`Self::ascend`].
    fn descend(&mut self) -> bool {
        if self.depth >= MAX_DEPTH {
            self.cut_offs += 1;
            return false;
        }
        self.depth += 1;
        self.deepest = self.deepest.max(self.depth);
        true
    }

    /// Runs `f`, which lays a box out from the sink's end, and returns what
    /// it laid out as a [`Fragment`] (its part of the sink copied) if it can
    /// be copied in place of laying it out again: it didn't run out of fuel
    /// or cut recursion off, and, if `no_anchors`, put no anchors down (an
    /// inline's anchor is left out where the sink has one of its name already,
    /// so what's put down depends on what was laid out before).
    fn fragment(
        &mut self,
        w: f32,
        opacity: f32,
        no_anchors: bool,
        f: impl FnOnce(&mut Self) -> Laid,
    ) -> (Laid, Option<Fragment>) {
        let from = self.sink.mark();
        let (fuel, cut_offs, cuts, depth) = (self.fuel, self.cut_offs, self.cuts, self.depth);
        let outer = std::mem::replace(&mut self.deepest, depth);
        let laid = f(self);
        let fragment = (!self.out_of_fuel
            && self.cut_offs == cut_offs
            && self.cuts == cuts
            && !(no_anchors && self.sink.anchors.len() > from.anchors))
            .then(|| Fragment {
                w: w.to_bits(),
                opacity: opacity.to_bits(),
                laid,
                sink: Sink {
                    paints: self.sink.paints[from.paints..].to_vec(),
                    links: self.sink.links[from.links..].to_vec(),
                    anchors: self.sink.anchors[from.anchors..].to_vec(),
                    boxes: self.sink.boxes[from.boxes..].to_vec(),
                },
                fuel: fuel - self.fuel,
                depth: self.deepest - depth,
            });
        self.deepest = self.deepest.max(outer);
        (laid, fragment)
    }

    /// Whether `f`, laid out before at `w` and `opacity`, can be copied
    /// here: laying it out again would have had the fuel and depth it took.
    /// Spends the fuel (if `spend`), as laying it out would.
    fn reusable(&mut self, f: &Fragment, w: f32, opacity: f32, spend: bool) -> bool {
        let ok = f.w == w.to_bits()
            && f.opacity == opacity.to_bits()
            && (!spend || self.fuel >= f.fuel)
            && self.depth + f.depth <= MAX_DEPTH;
        if ok && spend {
            self.fuel -= f.fuel;
            self.deepest = self.deepest.max(self.depth + f.depth);
        }
        ok
    }

    fn ascend(&mut self) {
        self.depth -= 1;
    }

    fn style(&self, id: NodeId) -> &'a Style {
        &self.doc.styles[self.styles[id as usize] as usize]
    }

    fn node(&self, id: NodeId) -> &'a crate::tree::Node {
        &self.doc.nodes[id as usize]
    }

    /// What choosing node `id` does, if anything: the link it is, or for a
    /// `<details>`'s summary, [`TOGGLE`]; for a first-party page's button
    /// with a command, [`COMMAND`].
    fn link_of(&self, id: NodeId) -> Option<u32> {
        let n = self.node(id);
        n.link.or_else(|| {
            if n.role != Role::Button {
                None
            } else if self.doc.command(id).is_some() {
                self.doc.first_party(id).then_some(COMMAND)
            } else {
                self.is_summary(id).then_some(TOGGLE)
            }
        })
    }

    /// Whether `id` is the summary of the `<details>` it's in: its first
    /// child that's one, as it's the one a closed `<details>` shows.
    #[cold]
    fn is_summary(&self, id: NodeId) -> bool {
        let Some(&parent) = self.parents.get(id as usize).filter(|_| id != 0) else { return false };
        let p = self.node(parent);
        matches!(p.kind, Kind::Details { .. })
            && p.children.iter().copied().find(|&c| self.node(c).role == Role::Button) == Some(id)
    }

    fn display(&self, id: NodeId) -> Display {
        match self.node(id).kind {
            Kind::Text(_) | Kind::Break => Display::Inline,
            _ => self.style(id).display,
        }
    }

    fn is_block(&self, id: NodeId) -> bool {
        !matches!(self.display(id), Display::Inline | Display::InlineBlock | Display::None)
            || self.is_float(id)
    }

    /// A float: laid out as a block (CSS 2.1 9.7), beside what follows.
    fn is_float(&self, id: NodeId) -> bool {
        !matches!(self.node(id).kind, Kind::Text(_) | Kind::Break)
            && self.style(id).float != Side::None
            && !matches!(
                self.display(id),
                Display::None | Display::TableRowGroup | Display::TableRow | Display::TableCell
            )
    }

    /// A first-party dialog or popover that isn't in the flow: closed, or on
    /// the top layer (see [`Engine::top_layer`]). Elsewhere these are
    /// elements like any other.
    fn off_flow(&self, id: NodeId) -> bool {
        matches!(
            self.node(id).kind,
            Kind::Dialog { open: false, .. } | Kind::Popover { .. } | Kind::Dialog { modal: true, .. }
        ) && self.doc.first_party(id)
    }

    /// Whether node `id` is drawn on the top layer: an open modal dialog or a
    /// shown popover, nothing it's in hidden.
    fn on_top(&self, id: NodeId) -> bool {
        if !matches!(
            self.node(id).kind,
            Kind::Dialog { open: true, modal: true } | Kind::Popover { open: true, .. }
        ) || !self.doc.first_party(id)
        {
            return false;
        }
        let mut at = id;
        while at != 0 {
            at = self.parents[at as usize];
            let hidden = self.display(at) == Display::None
                || (self.off_flow(at)
                    && !matches!(
                        self.node(at).kind,
                        Kind::Dialog { open: true, .. } | Kind::Popover { open: true, .. }
                    ))
                || matches!(self.node(at).kind, Kind::Details { open: false });
            if hidden {
                return false;
            }
        }
        true
    }

    /// Lays out the open modal dialogs and shown popovers over a page
    /// `page_w` wide and `page_h` high, in page order: each as wide as its
    /// content (or its width), centred across the page and in the middle of
    /// the host's view ([`Doc::viewport`]), a modal over a backdrop.
    fn top_layer(&mut self, page_w: f32, page_h: f32) -> Vec<TopLayer> {
        if !self.layers {
            return Vec::new();
        }
        // Not one in a drawn host's fallback, which isn't drawn.
        let ids: Vec<NodeId> =
            (0..self.doc.nodes.len() as NodeId).filter(|&i| self.on_top(i) && !self.in_hosted(i)).collect();
        if ids.is_empty() {
            return Vec::new();
        }
        let until = std::mem::replace(&mut self.until, f32::INFINITY);
        let [top, view_h] = self.doc.viewport.unwrap_or([0.0, 600.0]);
        let (top, view_h) = (top.clamp(0.0, MAX_LENGTH), view_h.clamp(0.0, MAX_LENGTH));
        let room = (page_w - 32.0).max(1.0);
        let mut out = Vec::with_capacity(ids.len());
        // Where the last modal's links start: what's under it is inert.
        let mut inert = 0;
        for id in ids {
            let modal = matches!(self.node(id).kind, Kind::Dialog { .. });
            if modal {
                inert = self.sink.links.len();
                // As Chrome's ::backdrop: a light shade over the page.
                let h = page_h.max(top + view_h);
                self.sink.paints.push(Paint::Fill {
                    rect: Rect { x: 0.0, y: 0.0, w: page_w, h },
                    color: Rgba([0, 0, 0, 26]),
                    radius: Corners::SQUARE,
                });
            }
            let s = self.style(id);
            let w = if s.width == Length::Auto {
                let pb = self.h_edges(id, room);
                let (min, max) = self.intrinsic_of(id);
                (max + pb).min(room).max(min + pb)
            } else {
                self.block_width(id, room, TextAlign::Start, false).0
            };
            let x = ((page_w - w) / 2.0).max(0.0);
            let from = self.sink.mark();
            let laid = self.block_box(id, x, 0.0, w, 1.0);
            let y = top + ((view_h - laid.height) / 2.0).max(8.0);
            let to = self.sink.mark();
            self.sink.offset_between(from, to, 0.0, y);
            out.push(TopLayer { node: id, rect: Rect { x, y, w, h: laid.height }, modal });
        }
        self.sink.links.drain(..inert);
        self.until = until;
        out
    }

    /// The children a node shows: a closed `<details>` shows only its summary.
    fn shown_children(&self, id: NodeId) -> Vec<NodeId> {
        // Made the size of all the children at once: collected from a filter,
        // the list would start small and grow, allocating again each time.
        let mut kids = Vec::with_capacity(self.node(id).children.len());
        kids.extend(self.shown(id));
        // In a flex or grid container, a `display: contents` child's
        // children are items in its place.
        let s = self.style(id);
        if (s.display == Display::Flex || s.is_grid()) && kids.iter().any(|&k| self.style(k).contents) {
            let mut all = Vec::with_capacity(kids.len());
            for k in kids {
                self.through_contents(k, 0, &mut all);
            }
            return all;
        }
        kids
    }

    /// `id`, or what's in it if it's `display: contents`, added to `out`.
    fn through_contents(&self, id: NodeId, depth: usize, out: &mut Vec<NodeId>) {
        if self.style(id).contents && depth < 8 && !matches!(self.node(id).kind, Kind::Text(_)) {
            for c in self.shown(id) {
                self.through_contents(c, depth + 1, out);
            }
        } else {
            out.push(id);
        }
    }

    /// [`Self::shown_children`], without making a list.
    fn shown(&self, id: NodeId) -> impl DoubleEndedIterator<Item = NodeId> + '_ {
        let n = self.node(id);
        // Absolute boxes are out of the flow: their containing blocks lay
        // them out ([`Self::place_absolutes`]). So are closed dialogs and
        // popovers, and open modal ones ([`Self::top_layer`]).
        let (absolutes, layers) = (!self.absolutes.is_empty(), self.layers);
        let shows = move |c: &NodeId| {
            self.display(*c) != Display::None
                && !(absolutes && self.is_absolute(*c))
                && !(layers && self.off_flow(*c))
        };
        // A closed <details> shows its first summary only.
        let only = match n.kind {
            Kind::Details { open: false } => {
                Some(n.children.iter().copied().filter(shows).find(|&c| self.node(c).role == Role::Button))
            }
            _ => None,
        };
        n.children.iter().copied().filter(move |c| match only {
            Some(summary) => Some(*c) == summary,
            None => shows(c),
        })
    }

    /// Does this inline hold a block somewhere inside? Asked from the top
    /// (`depth` 0), the answer is kept for the band in [`Intrinsics`].
    fn holds_block(&self, id: NodeId, depth: usize) -> bool {
        if depth == 0
            && let Some(known) = self.holds.get(id as usize).map(Cell::get).filter(|&k| k != 0)
        {
            return known == 2;
        }
        let holds = depth <= 8
            && !matches!(self.display(id), Display::InlineBlock)
            && self.shown(id).any(|c| self.is_block(c) || self.holds_block(c, depth + 1));
        if depth == 0
            && let Some(known) = self.holds.get(id as usize)
        {
            known.set(1 + holds as u8);
        }
        holds
    }

    /// The node a block container's flow ([`Self::flow`] of what it shows)
    /// starts with (or, `last`, ends with), and whether it's a block: found
    /// without making the flow.
    fn flow_end(&self, id: NodeId, last: bool) -> Option<(NodeId, bool)> {
        let (mut id, mut depth) = (id, 0);
        loop {
            // An inline with nothing in it makes no line, so it isn't between
            // a margin and the next.
            let c = if last {
                self.shown(id).rev().find(|&c| !self.vanishes(c, 0))
            } else {
                self.shown(id).find(|&c| !self.vanishes(c, 0))
            }?;
            if self.is_block(c) {
                return Some((c, true));
            }
            // An inline holding blocks is opened up, as flow_at does.
            if depth < MAX_DEPTH && self.holds_block(c, 0) {
                (id, depth) = (c, depth + 1);
                continue;
            }
            return Some((c, false));
        }
    }

    /// Whether inline `id` makes no line box: text that's only spaces a line
    /// would drop, or an inline box with no edges and nothing in it but such
    /// (CSS 2.1 9.4.2). Margins collapse past it.
    fn vanishes(&self, id: NodeId, depth: u32) -> bool {
        if !self.hollow[id as usize] {
            return false;
        }
        let s = self.style(id);
        match &self.node(id).kind {
            // Spaces only: a no-break space would hold a line open.
            Kind::Text(_) => wraps_in(s),
            Kind::Element if s.display == Display::Inline && depth < MAX_DEPTH => {
                s.float == Side::None
                    && px(s.padding[1], 0.0) == 0.0
                    && px(s.padding[3], 0.0) == 0.0
                    && s.border[1].used_width() == 0.0
                    && s.border[3].used_width() == 0.0
                    && px(s.margin[1], 0.0) == 0.0
                    && px(s.margin[3], 0.0) == 0.0
                    && self.shown(id).all(|c| self.vanishes(c, depth + 1))
            }
            _ => false,
        }
    }

    /// A block container's children in flow order, inlines that hold blocks
    /// opened up so their blocks lay out as blocks.
    fn flow(&self, children: &[NodeId], link: Option<(NodeId, u32)>, out: &mut Vec<Flow>) {
        self.flow_at(children.iter().copied(), link, out, 0);
    }

    fn flow_at(
        &self,
        children: impl Iterator<Item = NodeId>,
        link: Option<(NodeId, u32)>,
        out: &mut Vec<Flow>,
        depth: u32,
    ) {
        for c in children {
            let link = self.link_of(c).map(|l| (c, l)).or(link);
            if self.is_block(c) {
                out.push(Flow::Block(c, link));
            } else if depth < MAX_DEPTH && self.holds_block(c, 0) {
                self.flow_at(self.shown(c), link, out, depth + 1);
            } else {
                out.push(Flow::Inline(c, link));
            }
        }
    }

    /// The top margin a block shows outside itself: its own, collapsed with
    /// its first child's when nothing (border, padding) is between them.
    fn collapsed_top(&self, id: NodeId, cw: f32) -> f32 {
        self.collapsed_top_at(id, cw, 0)
    }

    fn collapsed_top_at(&self, id: NodeId, cw: f32, depth: u32) -> f32 {
        let s = self.style(id);
        let own = px(s.margin[0], cw);
        if self.is_bfc(id)
            || s.border[0].used_width() > 0.0
            || px(s.padding[0], cw) > 0.0
            || depth >= MAX_DEPTH
        {
            return own;
        }
        let c = match self.flow_end(id, false) {
            Some((c, true)) if !self.is_table_part(c) => c,
            _ => return own,
        };
        let Some(through) = self.through_margin(c, cw, depth + 1) else {
            return collapse(own, self.collapsed_top_at(c, cw, depth + 1));
        };
        // A first child with nothing in it lets margins through: its own
        // join this one, with those of what follows, as far as the first
        // box that has something.
        let mut m = collapse(own, through);
        for k in self.shown(id).skip_while(|&k| k != c).skip(1) {
            if self.vanishes(k, 0) {
                continue;
            }
            if let Some(t) = self.through_margin(k, cw, depth + 1) {
                m = collapse(m, t);
                continue;
            }
            if self.is_block(k) && !self.is_table_part(k) && !self.is_float(k) {
                m = collapse(m, self.collapsed_top_at(k, cw, depth + 1));
            }
            break;
        }
        m
    }

    /// A block's margins as one, with those of what's in it, if its top
    /// and bottom margins touch (CSS 2.1 8.3.1): it has no height, border
    /// or padding of its own, and nothing in it but blocks like it. Then
    /// that one margin collapses with those on either side of the block.
    /// Each box in it is looked at once.
    fn through_margin(&self, id: NodeId, cw: f32, depth: u32) -> Option<f32> {
        if !self.hollow[id as usize]
            || !matches!(self.node(id).kind, Kind::Element)
            || self.display(id) != Display::Block
        {
            return None;
        }
        let s = self.style(id);
        if s.height != Length::Auto
            || s.clear != Side::None
            || s.float != Side::None
            || s.border[0].used_width() > 0.0
            || s.border[2].used_width() > 0.0
            || px(s.padding[0], cw) > 0.0
            || px(s.padding[2], cw) > 0.0
            || height_limits(s, 0.0).0 > 0.0
            || depth >= MAX_DEPTH
            || self.is_bfc(id)
        {
            return None;
        }
        let mut m = collapse(px(s.margin[0], cw), px(s.margin[2], cw));
        for c in self.shown(id) {
            if !self.vanishes(c, 0) {
                m = collapse(m, self.through_margin(c, cw, depth + 1)?);
            }
        }
        Some(m)
    }

    fn collapsed_bottom(&self, id: NodeId, cw: f32) -> f32 {
        self.collapsed_bottom_at(id, cw, 0)
    }

    fn collapsed_bottom_at(&self, id: NodeId, cw: f32, depth: u32) -> f32 {
        let s = self.style(id);
        let own = px(s.margin[2], cw);
        if self.is_bfc(id)
            || s.border[2].used_width() > 0.0
            || px(s.padding[2], cw) > 0.0
            || s.height != Length::Auto
            || height_limits(s, 0.0).0 > 0.0
            || depth >= MAX_DEPTH
        {
            return own;
        }
        let c = match self.flow_end(id, true) {
            Some((c, true)) if !self.is_table_part(c) => c,
            _ => return own,
        };
        let Some(through) = self.through_margin(c, cw, depth + 1) else {
            return collapse(own, self.collapsed_bottom_at(c, cw, depth + 1));
        };
        // As for the top, from the end.
        let mut m = collapse(own, through);
        for k in self.shown(id).rev().skip_while(|&k| k != c).skip(1) {
            if self.vanishes(k, 0) {
                continue;
            }
            if let Some(t) = self.through_margin(k, cw, depth + 1) {
                m = collapse(m, t);
                continue;
            }
            if self.is_block(k) && !self.is_table_part(k) && !self.is_float(k) {
                m = collapse(m, self.collapsed_bottom_at(k, cw, depth + 1));
            }
            break;
        }
        m
    }

    /// Boxes whose margins never collapse with their children's. The root
    /// (the body) isn't one: its margin collapses with its first and last
    /// children's, as in a browser, where the `html` element around it is
    /// the formatting context.
    fn is_bfc(&self, id: NodeId) -> bool {
        self.style(id).overflow_hidden
            || self.is_float(id)
            || matches!(
                self.display(id),
                Display::Table
                    | Display::TableCell
                    | Display::InlineBlock
                    | Display::TableCaption
                    | Display::Flex
            )
            || self.style(id).is_grid()
            || matches!(self.node(id).kind, Kind::Image(_) | Kind::Placeholder(_))
            || self.is_item(id)
    }

    /// Whether `id` is a flex or grid item: a formatting context of its own,
    /// so floats in one item don't reach the next.
    fn is_item(&self, id: NodeId) -> bool {
        if !self.items {
            return false;
        }
        // A parent is an element, so its style's `display` is its own.
        let parent = self.style(self.parents[id as usize]);
        id != 0 && (parent.display == Display::Flex || parent.is_grid())
    }

    fn is_table_part(&self, id: NodeId) -> bool {
        matches!(self.display(id), Display::TableRowGroup | Display::TableRow | Display::TableCell)
    }

    /// The width a block's border box takes in a containing block `cw` wide,
    /// and its left margin. In a right-to-left containing block (`rtl`), a
    /// block with room to spare goes to the right, as CSS ignores its left
    /// margin rather than its right one (CSS 2.1 10.3.3).
    fn block_width(&mut self, id: NodeId, cw: f32, parent_align: TextAlign, rtl: bool) -> (f32, f32) {
        let s = self.style(id);
        let pb = self.h_edges(id, cw);
        let (ml, mr) = (s.margin[3], s.margin[1]);
        let is_table = self.display(id) == Display::Table;
        let mut w = match (&self.node(id).kind, s.width) {
            // A block-level picture is as wide as it is, not as its container
            // (CSS 2.1 10.3.4): its own width, or its width attribute's.
            (Kind::Image(img), _) => self.image_box(id, img, cw).0 + pb,
            (_, Length::Auto) if is_table => self.table_auto_width(id, cw - px(ml, cw) - px(mr, cw)),
            (_, Length::Auto) => cw - px(ml, cw) - px(mr, cw),
            (_, l) => sized(s, l, cw, pb),
        };
        if let Length::Px(_) | Length::Percent(_) | Length::Calc(_) = s.max_width {
            w = w.min(sized(s, s.max_width, cw, pb));
        }
        if let Length::Px(_) | Length::Percent(_) | Length::Calc(_) = s.min_width {
            w = w.max(sized(s, s.min_width, cw, pb));
        }
        if is_table {
            // A table is never narrower than its content can go.
            w = w.max(self.intrinsic_of(id).0 + pb);
        }
        w = w.max(pb);
        // Auto margins share only room there is: a box wider than its parent
        // starts at its left edge and overflows to the right, as in CSS.
        let free = (cw - w).max(0.0);
        // Tables and, now they're as wide as they are, block pictures.
        let legacy = is_table || matches!(self.node(id).kind, Kind::Image(_));
        let left = match (ml, mr) {
            (Length::Auto, Length::Auto) => free / 2.0,
            (Length::Auto, _) => free - px(mr, cw),
            _ if legacy
                && parent_align == TextAlign::Center
                && ml == Length::Px(0.0)
                && mr == Length::Px(0.0) =>
            {
                // `<td align="center">` and `<center>` centre the tables and
                // pictures inside.
                free / 2.0
            }
            _ if legacy
                && parent_align == TextAlign::Right
                && ml == Length::Px(0.0)
                && mr == Length::Px(0.0) =>
            {
                free
            }
            _ if rtl => free - px(mr, cw),
            _ => px(ml, cw),
        };
        (w, left)
    }

    fn h_padding_border(&self, s: &Style, cw: f32) -> f32 {
        px(s.padding[1], cw) + px(s.padding[3], cw) + s.border[1].used_width() + s.border[3].used_width()
    }

    /// Its padding and borders above and below (percentages of `cw`, as
    /// vertical padding's are).
    fn v_padding_border(&self, s: &Style, cw: f32) -> f32 {
        px(s.padding[0], cw) + px(s.padding[2], cw) + s.border[0].used_width() + s.border[2].used_width()
    }

    /// Lays out block-level `id` with its border box at (`x`, `y`), `w` wide.
    fn block_box(&mut self, id: NodeId, x: f32, y: f32, w: f32, opacity: f32) -> Laid {
        let Some(position) = self.style(id).position() else {
            return self.block_box_in(id, x, y, w, opacity);
        };
        // Its paints are drawn over the flow: marked, to be lifted.
        self.sink.paints.push(layer_marker(Some(id)));
        let from = self.sink.mark();
        let cw = self.containing_width;
        let laid = self.block_box_in(id, x, y, w, opacity);
        self.sink.paints.push(layer_marker(None));
        if position == Position::Relative {
            // Moved, with all it holds, once laid out where it would be.
            let [top, right, bottom, left] = self.style(id).inset();
            let dx = match (left, right) {
                (Length::Auto, Length::Auto) => 0.0,
                (Length::Auto, r) => -px(r, cw),
                (l, _) => px(l, cw),
            };
            // A percentage is of the containing block's height, which is
            // its content's: as `auto`, as in a browser.
            let given = |l: Length| if let Length::Px(v) = l { Some(v) } else { None };
            let dy = given(top).or(given(bottom).map(|b| -b)).unwrap_or(0.0);
            if dx != 0.0 || dy != 0.0 {
                let to = self.sink.mark();
                self.sink.offset_between(from, to, dx, dy);
            }
        }
        laid
    }

    /// [`Self::block_box`], before a relatively positioned box is moved.
    fn block_box_in(&mut self, id: NodeId, x: f32, y: f32, w: f32, opacity: f32) -> Laid {
        self.stats.boxes += 1;
        let forced = self.forced_height.take();
        let height_base = self.height_base.take().or(self.containing_height);
        let s = self.style(id);
        // A percentage of a height that isn't known is `auto`.
        let given_height = match s.height {
            Length::Percent(_) | Length::Calc(_) if height_base.is_none() => Length::Auto,
            h => h,
        };
        let height_base = height_base.unwrap_or(0.0);
        let opacity = opacity * s.opacity;
        if self.display(id) == Display::Table {
            return self.table(id, x, y, w, opacity);
        }
        if let Kind::Image(img) = &self.node(id).kind {
            return self.block_image(id, img, x, y, w, opacity);
        }
        let paint_start = self.sink.paints.len();
        let (pt, pr, pb, pl) =
            (px(s.padding[0], w), px(s.padding[1], w), px(s.padding[2], w), px(s.padding[3], w));
        let b = s.border.map(|b| b.used_width());
        let cx = x + b[3] + pl;
        let cy = y + b[0] + pt;
        let cwid = (w - b[1] - b[3] - pl - pr).max(0.0);
        if let Some(a) = &self.node(id).anchor {
            self.sink.anchors.push((a.clone(), y));
        }
        let outer_width = std::mem::replace(&mut self.containing_width, cwid);
        let outer_height = self.containing_height;
        let clip = s.overflow_hidden;
        let in_clip = self.in_clip;
        self.in_clip = clip || (in_clip && given_height == Length::Auto);
        // The box's own paints (and its clip) go under its content; they're
        // held here and filled in once the height is known, so the content
        // needn't move to make room.
        let under_n = self.reserve_box_paints(Some(id), s, true);
        if clip {
            self.sink.paints.push(Paint::EndClip);
        }
        // A host element the embedder draws (#1042): its contents are
        // fallback, laid out to size the box, then dropped below.
        let hosted = !self.doc.hosted.is_empty() && self.doc.is_hosted(id);
        let fallback = (self.sink.paints.len(), self.sink.links.len());
        // `min-height` and `max-height` hold a given height, or, with
        // `overflow: hidden`, the content's: `max-height: 0` hides an
        // email's preheader. Content that isn't clipped is never cut short,
        // as with `height` (where Chrome lets it overflow the box).
        let cell = self.display(id) == Display::TableCell;
        let edges = pt + pb + b[0] + b[2];
        let (lo, hi) = if cell { (0.0, f32::INFINITY) } else { height_limits(s, edges) };
        // A height its `aspect-ratio` gives, when its own is `auto`: as if
        // it were given (and like one, content can make the box taller,
        // unless it's clipped). Not when a flex line stretches it.
        let ratio_height = match (given_height, s.aspect_ratio()) {
            (Length::Auto, Some(a)) if !cell && forced.is_none() => Some(if s.border_box {
                (w / a.ratio - edges).max(0.0)
            } else {
                (w - self.h_padding_border(s, w)).max(0.0) / a.ratio
            }),
            _ => None,
        }
        .map(|h| h.clamp(0.0, crate::style::MAX_LENGTH));
        let cap = match (given_height, ratio_height) {
            (Length::Px(_) | Length::Percent(_) | Length::Calc(_), _) => {
                content_size(s, s.height, height_base, edges).min(hi).max(lo)
            }
            (_, Some(h)) => h.min(hi).max(lo),
            _ => hi.max(lo),
        };
        self.containing_height = match given_height {
            // Stretched between an absolute box's `top` and `bottom`, or by
            // a flex line.
            Length::Auto => ratio_height.map(|_| cap).or(forced.map(|f| (f - edges).max(0.0))),
            _ => Some(cap),
        };
        // Clipped to nothing (a preheader), with no padding below for it to
        // show in: what's inside can't be seen, so isn't laid out.
        let shut = clip && cap <= 0.0 && pb <= 0.0 && forced.is_none() && !cell;
        let kids = if shut { Vec::new() } else { self.shown_children(id) };
        let link = self.link_of(id).map(|l| (id, l));
        let mut flow = if self.display(id) == Display::Flex {
            let given = match (given_height, ratio_height) {
                (Length::Px(_) | Length::Percent(_) | Length::Calc(_), _) => {
                    Some(content_size(s, s.height, height_base, edges))
                }
                (_, Some(h)) => Some(h.min(hi).max(lo)),
                _ => forced.map(|f| (f - pt - pb - b[0] - b[2]).max(0.0)),
            };
            let outer = std::mem::take(&mut self.floats);
            let laid = self.flex(id, &kids, link, cx, cy, cwid, given, opacity);
            self.floats = outer;
            laid
        } else if s.is_grid() {
            let given = match (given_height, ratio_height) {
                (Length::Px(_) | Length::Percent(_) | Length::Calc(_), _) => {
                    Some(content_size(s, s.height, height_base, edges))
                }
                (_, Some(h)) => Some(h.min(hi).max(lo)),
                _ => forced.map(|f| (f - pt - pb - b[0] - b[2]).max(0.0)),
            };
            let outer = std::mem::take(&mut self.floats);
            let laid = self.grid_box(id, &kids, link, cx, cy, cwid, given, opacity);
            self.floats = outer;
            laid
        } else {
            self.content(id, &kids, link, cx, cy, cwid, opacity)
        };
        // A list item with no line of its own is a line high, for its marker
        // to be on, as in browsers.
        if self.display(id) == Display::ListItem
            && flow.first_baseline.is_none()
            && s.list_style != ListStyle::None
            && !shut
        {
            let font = Font::of(s);
            let (a, d, lh) = (self.ascent(&font), self.descent(&font), self.line_height(s));
            flow.height = flow.height.max(lh);
            flow.first_baseline = Some(cy + (lh - a - d) / 2.0 + a);
        }
        // Children's negative margins can add up to less than nothing, but a
        // box's content is never less than empty.
        let mut height = flow.height.max(0.0) + edges;
        if let Some(f) = forced {
            height = height.max(f);
        }
        if let Length::Px(_) | Length::Percent(_) | Length::Calc(_) = given_height {
            let want = content_size(s, s.height, height_base, edges).min(hi).max(lo) + edges;
            height = if clip { want } else { height.max(want) };
        } else if let Some(h) = ratio_height {
            let want = h.min(hi).max(lo) + edges;
            height = if clip { want } else { height.max(want) };
        } else {
            if clip || in_clip {
                height = height.min(hi + edges);
            }
            height = height.max(lo + edges);
        }
        self.in_clip = in_clip;
        let rect = Rect { x, y, w, h: height };
        self.sink.boxes.push((id, rect, true));
        self.fill_box_paints(paint_start, under_n, Some(id), s, rect, opacity, true);
        (self.containing_width, self.containing_height) = (outer_width, outer_height);
        // Over its content, and cut to it if it clips.
        if !self.absolutes.is_empty() {
            self.place_absolutes(id, rect, opacity);
        }
        if hosted {
            self.sink.paints.truncate(fallback.0);
            self.sink.links.truncate(fallback.1);
        }
        if clip {
            self.sink.paints[paint_start + under_n] = Paint::Clip {
                rect: Rect { x: cx - pl, y: cy - pt, w: cwid + pl + pr, h: height - b[0] - b[2] },
            };
            self.sink.paints.push(Paint::EndClip);
        }
        if self.display(id) == Display::ListItem {
            self.marker(id, x, x + w, y, flow.first_baseline, opacity);
        }
        Laid { height, first_baseline: flow.first_baseline, last_baseline: flow.last_baseline }
    }

    // ---- Positioned boxes ----

    /// Finds whether a first-party or web page has positioned boxes, and its
    /// absolutely positioned ones and the containing block of each: quickly
    /// nothing, in a page without any.
    fn find_positioned(&mut self) {
        let doc = self.doc;
        if !doc.profile.page_styles() {
            return;
        }
        self.layered = doc.styles.iter().any(|s| s.position().is_some());
        if !doc.styles.iter().any(|s| s.position() == Some(Position::Absolute)) {
            return;
        }
        for id in 1..doc.nodes.len() as NodeId {
            if !self.is_absolute(id) || self.in_hosted(id) {
                continue;
            }
            let mut c = self.parents[id as usize];
            while c != 0 && !self.contains_absolutes(c) {
                c = self.parents[c as usize];
            }
            self.absolutes.entry(c).or_default().push(id);
        }
    }

    /// Whether `id` is inside a host the embedder draws ([`crate::Doc::hosted`]):
    /// part of its fallback, which isn't drawn, even where it's positioned
    /// against a box outside.
    fn in_hosted(&self, id: NodeId) -> bool {
        if self.doc.hosted.is_empty() {
            return false;
        }
        let mut n = self.parents[id as usize];
        while n != 0 {
            if self.doc.is_hosted(n) {
                return true;
            }
            n = self.parents[n as usize];
        }
        false
    }

    /// An element with `position: absolute` (its text, which shares its
    /// style, isn't one; nor is its background picture).
    fn is_absolute(&self, id: NodeId) -> bool {
        match &self.node(id).kind {
            Kind::Text(_) | Kind::Break => false,
            Kind::Image(img) if img.background => false,
            _ => self.style(id).position() == Some(Position::Absolute),
        }
    }

    /// Whether `id` is the containing block of absolute boxes inside it: a
    /// positioned box [`Self::block_box`] lays out (not a picture, an
    /// inline or a table's part).
    fn contains_absolutes(&self, id: NodeId) -> bool {
        self.style(id).position().is_some()
            && !matches!(self.node(id).kind, Kind::Image(_))
            && (self.is_absolute(id)
                || matches!(
                    self.display(id),
                    Display::Block | Display::ListItem | Display::Flex | Display::InlineBlock
                ))
    }

    /// Lays out the absolute boxes `container` (laid out at `rect`, with
    /// `opacity`) is the containing block of, after (so over) its content.
    fn place_absolutes(&mut self, container: NodeId, rect: Rect, opacity: f32) {
        let Some(list) = self.absolutes.get(&container) else { return };
        let list = list.clone();
        let b = self.style(container).border.map(|b| b.used_width());
        // Its padding box, or with no positioned ancestor, the page.
        let cb = if container == 0 && !self.contains_absolutes(0) {
            Rect { x: 0.0, y: 0.0, w: self.page_width, h: (rect.y + rect.h).max(0.0) }
        } else {
            Rect {
                x: rect.x + b[3],
                y: rect.y + b[0],
                w: (rect.w - b[1] - b[3]).max(0.0),
                h: (rect.h - b[0] - b[2]).max(0.0),
            }
        };
        for a in list {
            if let Some(between) = self.absolute_shows(a, container) {
                self.absolute_box(a, container, cb, opacity * between);
            }
        }
    }

    /// Whether absolute box `a` shows, nothing between it and `container`
    /// hiding it (`display: none`, a closed `<details>`), and if so the
    /// opacity of what's between, which it's drawn with.
    fn absolute_shows(&self, a: NodeId, container: NodeId) -> Option<f32> {
        let mut opacity = 1.0;
        let mut n = a;
        while n != container {
            let p = self.parents[n as usize];
            let shows = if n == a {
                self.display(a) != Display::None
                    && !matches!(self.node(p).kind, Kind::Details { open: false })
            } else {
                self.shown(p).any(|c| c == n)
            };
            if !shows || n == 0 {
                return None;
            }
            if p != container {
                opacity *= self.style(p).opacity;
            }
            n = p;
        }
        Some(opacity)
    }

    /// Lays out absolute box `a` in its containing block's padding box `cb`:
    /// placed by its offsets, as wide as they leave or its content asks
    /// (shrink-to-fit), as high as its content unless `top` and `bottom`
    /// (or `height`) say. An offset left `auto` on both sides of an axis
    /// puts it where it would have been in the flow, near enough.
    fn absolute_box(&mut self, a: NodeId, container: NodeId, cb: Rect, opacity: f32) {
        let s = self.style(a);
        let [t, r, b, l] = s.inset();
        let offset = |l: Length, of: f32| (l != Length::Auto).then(|| px(l, of));
        let (top, right, bottom, left) = (offset(t, cb.h), offset(r, cb.w), offset(b, cb.h), offset(l, cb.w));
        let margin = s.margin.map(|m| px(m, cb.w));
        let (mt, mr, mb, ml) = (margin[0], margin[1], margin[2], margin[3]);
        let pb = self.h_edges(a, cb.w);
        let w = if s.width == Length::Auto && !matches!(self.node(a).kind, Kind::Image(_)) {
            let room = cb.w - left.unwrap_or(0.0) - right.unwrap_or(0.0) - ml - mr;
            let mut w = if left.is_some() && right.is_some() {
                room
            } else {
                let (min, max) = self.intrinsic_of(a);
                (max + pb).min(room).max(min + pb)
            };
            if let Length::Px(_) | Length::Percent(_) | Length::Calc(_) = s.max_width {
                w = w.min(sized(s, s.max_width, cb.w, pb));
            }
            if let Length::Px(_) | Length::Percent(_) | Length::Calc(_) = s.min_width {
                w = w.max(sized(s, s.min_width, cb.w, pb));
            }
            w.max(pb)
        } else {
            self.block_width(a, cb.w, TextAlign::Start, false).0
        }
        .clamp(0.0, MAX_LENGTH);
        let flowed = (left.is_none() && right.is_none()) || (top.is_none() && bottom.is_none());
        let (sx, sy) = if flowed { self.static_position(a, container, cb) } else { (cb.x, cb.y) };
        let x = match (left, right) {
            (Some(l), _) => cb.x + l + ml,
            (None, Some(r)) => cb.x + cb.w - r - mr - w,
            (None, None) => sx + ml,
        };
        let y = match (top, bottom) {
            (Some(t), _) => cb.y + t + mt,
            (None, Some(_)) => cb.y,
            (None, None) => sy + mt,
        };
        // Both `top` and `bottom` stretch it between them.
        let stretched = match (s.height, top, bottom) {
            (Length::Auto, Some(t), Some(b)) => Some((cb.h - t - b - mt - mb).clamp(0.0, MAX_LENGTH)),
            _ => None,
        };
        let from = self.sink.mark();
        self.forced_height = stretched;
        self.height_base = Some(cb.h);
        let laid = self.block_box(a, x, y, w, opacity);
        (self.forced_height, self.height_base) = (None, None);
        if let (None, Some(b)) = (top, bottom) {
            let to = self.sink.mark();
            self.sink.offset_between(from, to, 0.0, cb.h - b - mb - laid.height);
        }
    }

    /// About where absolute box `a` would be in the flow: at the start of
    /// its parent's content box, below the box before it there (or the
    /// same of the nearest ancestor with a box, or `cb`'s corner).
    fn static_position(&self, a: NodeId, container: NodeId, cb: Rect) -> (f32, f32) {
        let box_of = |n: NodeId| self.sink.boxes.iter().rev().find(|(id, ..)| *id == n).map(|(_, r, _)| *r);
        let mut p = self.parents[a as usize];
        loop {
            if let Some(r) = box_of(p) {
                let s = self.style(p);
                let bw = s.border.map(|b| b.used_width());
                let x = r.x + bw[3] + px(s.padding[3], r.w);
                let mut y = r.y + bw[0] + px(s.padding[0], r.w);
                let kids = &self.node(p).children;
                let before = &kids[..kids.iter().position(|&c| c == a).unwrap_or(0)];
                if let Some(c) = before.iter().rev().find_map(|&c| box_of(c)) {
                    y = y.max(c.y + c.h);
                }
                return (x, y);
            }
            if p == container || p == 0 {
                return (cb.x, cb.y);
            }
            p = self.parents[p as usize];
        }
    }

    /// A `display: block` picture, its border box at (`x`, `y`), `w` wide: as
    /// high as its picture is for that width (CSS 2.1 10.6.2), unless its
    /// height is given, and painted as an inline one is. Laid out as an empty
    /// block, it was nothing high and never drawn.
    fn block_image(&mut self, id: NodeId, img: &Image, x: f32, y: f32, w: f32, opacity: f32) -> Laid {
        let s = self.style(id);
        let b = s.border.map(|b| b.used_width());
        let (pt, pb) = (px(s.padding[0], w), px(s.padding[2], w));
        let inner = (w - self.h_padding_border(s, w)).max(0.0);
        // The width it asked for: where max-width made it narrower, a height
        // it gives shrinks with it, as an inline picture's does.
        let asked = match s.width {
            Length::Px(_) => Some(content_size(s, s.width, w, self.h_padding_border(s, w))),
            Length::Auto => img.width.map(|w| w as f32),
            _ => None,
        };
        let shrunk = |h: f32| match asked {
            Some(a) if a > inner && a > 0.0 => h * inner / a,
            _ => h,
        };
        let edges = pt + pb + b[0] + b[2];
        let h = match (s.height, img.height, self.image_ratio(id, img)) {
            (Length::Px(_), ..) => shrunk(content_size(s, s.height, w, edges)),
            (Length::Auto, Some(h), _) if asked.is_some() || s.width != Length::Auto => shrunk(h as f32),
            (_, _, Some(ratio)) => inner * ratio,
            // No picture yet and no height: a line for its alt text, as a
            // browser shows a picture it couldn't load.
            _ if img.alt.is_empty() => 0.0,
            _ => self.line_height(s),
        };
        let (lo, hi) = height_limits(s, edges);
        let height = h.min(hi).max(lo).clamp(0.0, crate::style::MAX_LENGTH) + edges;
        let rect = Rect { x, y, w, h: height };
        // Painted straight into the sink: a list of its own for each picture
        // cost an allocation per picture per layout.
        let mut paints = std::mem::take(&mut self.sink.paints);
        self.atomic(id, rect, opacity, &mut paints);
        self.sink.paints = paints;
        Laid { height, first_baseline: None, last_baseline: None }
    }

    /// A box's background and border.
    /// Holds places for a box's paints, whose rect isn't known yet: as many
    /// as [`Self::box_paints`] makes for this style, whatever the rect.
    fn reserve_box_paints(&mut self, id: Option<NodeId>, s: &Style, border: bool) -> usize {
        let n = self.box_paint_count(id, s, border);
        // Made, not cloned: cloning a paint is a match on its kind.
        self.sink.paints.extend((0..n).map(|_| Paint::EndClip));
        n
    }

    /// Fills the places [`Self::reserve_box_paints`] held, from `at`.
    #[allow(clippy::too_many_arguments)]
    fn fill_box_paints(
        &mut self,
        at: usize,
        n: usize,
        id: Option<NodeId>,
        s: &Style,
        rect: Rect,
        opacity: f32,
        border: bool,
    ) {
        debug_assert_eq!(self.box_paint_count(id, s, border), n);
        // Out of the sink while they're made: making them reads the
        // engine, and they go straight into their places.
        let mut paints = std::mem::take(&mut self.sink.paints);
        let mut i = at;
        self.box_paints(id, s, rect, opacity, border, |p| {
            paints[i] = p;
            i += 1;
        });
        debug_assert_eq!(i, at + n);
        self.sink.paints = paints;
    }

    /// How many paints [`Self::box_paints`] makes for a box, without making
    /// them: what [`Self::reserve_box_paints`] holds room for.
    fn box_paint_count(&self, id: Option<NodeId>, s: &Style, border: bool) -> usize {
        if !s.visible {
            return 0;
        }
        usize::from(!s.background.is_transparent() && !s.gradient_alone())
            + usize::from(s.background_image && id.and_then(|id| self.background_of(id)).is_some())
            + usize::from(border && s.border.iter().any(|b| b.used_width() > 0.0))
            + s.extras.as_ref().map_or(0, |x| x.shadows.len() + usize::from(x.gradient.is_some()))
    }

    /// A box's outer shadows, fill, background picture or gradient, inset
    /// shadows and border, in that order (CSS's painting order, the first shadow on
    /// top; the border only if `border`, as collapsed ones are drawn
    /// together), each handed to `put` as it's made: this runs for every box,
    /// every layout, so there's nothing in between to allocate or copy.
    fn box_paints(
        &self,
        id: Option<NodeId>,
        s: &Style,
        rect: Rect,
        opacity: f32,
        border: bool,
        mut put: impl FnMut(Paint),
    ) {
        if !s.visible {
            return;
        }
        let radius = corner_radii(&s.border_radius, rect);
        let shadows = s.shadows();
        if !shadows.is_empty() {
            shadow_paints(s, rect, opacity, false, &mut put);
        }
        if !s.background.is_transparent() && !s.gradient_alone() {
            put(Paint::Fill { rect, color: faded(s.background, opacity), radius });
        }
        if s.background_image
            && let Some(b) = id.and_then(|id| self.background_of(id))
        {
            put(self.background_paint(b, s, rect, opacity));
        }
        if let Some(g) = s.gradient() {
            put(gradient_paint(g, s, rect, opacity));
        }
        if !shadows.is_empty() {
            shadow_paints(s, rect, opacity, true, &mut put);
        }
        if border && s.border.iter().any(|b| b.used_width() > 0.0) {
            put(Paint::Border {
                rect,
                widths: s.border.map(|b| b.used_width()),
                colors: s.border.map(|b| faded(b.color.unwrap_or(s.color), opacity)),
                styles: s.border.map(|b| b.style),
                radius,
            });
        }
    }

    /// The picture node holding `id`'s `background-image`: its first child,
    /// if that's one.
    fn background_of(&self, id: NodeId) -> Option<NodeId> {
        let first = *self.node(id).children.first()?;
        matches!(&self.node(first).kind, Kind::Image(img) if img.background).then_some(first)
    }

    /// Box `s`'s background picture `b` for its border box `rect`: placed
    /// in the padding box by `background-size` and `-position`, repeated
    /// as `background-repeat` says, cut to the border box. Nowhere until
    /// the picture's size is known (before it's fetched, or never).
    fn background_paint(&self, b: NodeId, s: &Style, rect: Rect, opacity: f32) -> Paint {
        let bw = s.border.map(|b| b.used_width());
        let pad = Rect {
            x: rect.x + bw[3],
            y: rect.y + bw[0],
            w: (rect.w - bw[1] - bw[3]).max(0.0),
            h: (rect.h - bw[0] - bw[2]).max(0.0),
        };
        let natural =
            (self.image_size)(b).filter(|&(w, h)| w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite());
        let (tw, th) = match (natural, s.background_size) {
            (None, _) => (0.0, 0.0),
            (Some(n), BackgroundSize::Auto) => n,
            (Some((w, h)), BackgroundSize::Cover) => {
                let k = (pad.w / w).max(pad.h / h);
                (w * k, h * k)
            }
            (Some((w, h)), BackgroundSize::Contain) => {
                let k = (pad.w / w).min(pad.h / h);
                (w * k, h * k)
            }
            (Some((w, h)), BackgroundSize::Size(sw, sh)) => match (sw, sh) {
                (Length::Auto, Length::Auto) => (w, h),
                (Length::Auto, sh) => {
                    let th = px(sh, pad.h);
                    (w * th / h, th)
                }
                (sw, Length::Auto) => {
                    let tw = px(sw, pad.w);
                    (tw, h * tw / w)
                }
                (sw, sh) => (px(sw, pad.w), px(sh, pad.h)),
            },
        };
        let (tw, th) = (tw.clamp(0.0, MAX_LENGTH), th.clamp(0.0, MAX_LENGTH));
        let at = |l: Length, room: f32| match l {
            Length::Px(p) => p,
            Length::Percent(p) => room * p / 100.0,
            Length::Calc(c) => c.of(room),
            Length::Auto => 0.0,
        };
        let placed = Rect {
            x: pad.x + at(s.background_position[0], pad.w - tw),
            y: pad.y + at(s.background_position[1], pad.h - th),
            w: tw,
            h: th,
        };
        let radius = corner_radii(&s.border_radius, rect);
        let tint = s.extras.as_ref().and_then(|e| e.mask);
        Paint::Background {
            clip: rect,
            rect: placed,
            radius,
            repeat: s.background_repeat,
            tint,
            node: b,
            opacity,
        }
    }

    /// A list item's marker, outside its box (`left` to `right`): to the
    /// left, or to the right in right-to-left text.
    #[allow(clippy::too_many_arguments)]
    fn marker(&mut self, id: NodeId, left: f32, right: f32, y: f32, baseline: Option<f32>, opacity: f32) {
        let s = self.style(id);
        if !s.visible {
            return;
        }
        let index = self
            .node(self.parents[id as usize])
            .children
            .iter()
            .take_while(|&&c| c != id)
            .filter(|&&c| self.display(c) == Display::ListItem)
            .count()
            + 1;
        let text = match s.list_style {
            ListStyle::None => return,
            ListStyle::Disc => "•".to_string(),
            ListStyle::Circle => "◦".to_string(),
            ListStyle::Square => "▪".to_string(),
            ListStyle::Decimal => format!("{index}."),
            ListStyle::LowerAlpha => format!("{}.", alpha(index)),
            ListStyle::UpperAlpha => format!("{}.", alpha(index).to_uppercase()),
            ListStyle::LowerRoman => format!("{}.", roman(index)),
            ListStyle::UpperRoman => format!("{}.", roman(index).to_uppercase()),
        };
        let font = Font::of(s);
        if font.size == 0.0 {
            return;
        }
        let w = self.width(&text, &font);
        let baseline = baseline.unwrap_or_else(|| y + self.ascent(&font));
        let gap = font.size * 0.5;
        self.sink.paints.push(Paint::Text {
            x: if s.rtl { right + gap } else { left - w - gap },
            y: baseline,
            w,
            text,
            font,
            color: faded(s.color, opacity),
            letter_spacing: 0.0,
            node: id,
        });
    }

    /// Lays out a block container's children from (`x`, `y`), `w` wide:
    /// blocks stacked with their margins collapsed, inline runs as lines,
    /// orphan table parts as an anonymous table. Nothing, past [`MAX_DEPTH`].
    #[allow(clippy::too_many_arguments)]
    fn content(
        &mut self,
        container: NodeId,
        kids: &[NodeId],
        link: Option<(NodeId, u32)>,
        x: f32,
        y: f32,
        w: f32,
        opacity: f32,
    ) -> Laid {
        if !self.spend() || !self.descend() {
            return Laid::default();
        }
        let laid = self.content_within(container, kids, link, x, y, w, opacity);
        self.ascend();
        laid
    }

    #[allow(clippy::too_many_arguments)]
    fn content_within(
        &mut self,
        container: NodeId,
        kids: &[NodeId],
        link: Option<(NodeId, u32)>,
        x: f32,
        y: f32,
        w: f32,
        opacity: f32,
    ) -> Laid {
        let mut flow = Vec::new();
        self.flow(kids, link, &mut flow);
        // A formatting context of its own (and the page's) keeps the floats
        // inside it to itself, and is as high as they are.
        let outer_floats =
            (container == 0 || self.is_bfc(container)).then(|| std::mem::take(&mut self.floats));
        let s = self.style(container);
        let through_top =
            !self.is_bfc(container) && s.border[0].used_width() == 0.0 && px(s.padding[0], w) == 0.0;
        let through_bottom = !self.is_bfc(container)
            && s.border[2].used_width() == 0.0
            && px(s.padding[2], w) == 0.0
            && s.height == Length::Auto;
        let align = s.text_align;
        let mut cursor = y;
        // The block whose bottom margin waits to collapse with what comes
        // next: worked out only once something does, or the container ends
        // without letting it through.
        let mut pending: Option<NodeId> = None;
        // The margins of blocks with nothing in them, which collapse through
        // them (and with `pending`'s) into what comes next.
        let mut carry = 0.0f32;
        let mut first = true;
        let mut out = Laid::default();
        let mut i = 0;
        // Out of fuel, the page ends where layout got to.
        while i < flow.len() && !self.out_of_fuel {
            if cursor > self.until {
                self.cuts += 1;
                break;
            }
            match flow[i] {
                Flow::Block(c, _) if self.is_table_part(c) => {
                    // Consecutive orphan rows and cells make one anonymous table.
                    let start = i;
                    while i < flow.len() && matches!(flow[i], Flow::Block(c, _) if self.is_table_part(c)) {
                        i += 1;
                    }
                    let parts: Vec<NodeId> = flow[start..i]
                        .iter()
                        .map(|f| match f {
                            Flow::Block(c, _) | Flow::Inline(c, _) => *c,
                        })
                        .collect();
                    cursor += collapse(
                        pending.take().map_or(0.0, |p| self.collapsed_bottom(p, w)),
                        std::mem::take(&mut carry),
                    );
                    let laid = self.table_from(container, Some(&parts), x, cursor, w, opacity);
                    out.first_baseline = out.first_baseline.or(laid.first_baseline);
                    cursor += laid.height;
                    first = false;
                    continue;
                }
                Flow::Block(c, blink) if self.is_float(c) && self.floats.len() < MAX_FLOATS => {
                    // Floats above this are done with: nothing below is beside them.
                    self.floats.retain(|f| f.bottom > cursor);
                    let at = cursor + collapse(pending.map_or(0.0, |p| self.collapsed_bottom(p, w)), carry);
                    self.place_float(c, blink, x, at, w, opacity);
                    i += 1;
                }
                Flow::Block(c, blink) => {
                    // A first child's top margin shows outside, where the
                    // container lets it through: then it isn't needed here.
                    let outside = first && through_top;
                    let m = if outside {
                        0.0
                    } else {
                        let before = collapse(
                            pending.take().map_or(0.0, |p| self.collapsed_bottom(p, w)),
                            std::mem::take(&mut carry),
                        );
                        collapse(before, self.collapsed_top(c, w))
                    };
                    let mut at = cursor + m;
                    let clear = self.style(c).clear;
                    if clear != Side::None {
                        at = at.max(self.cleared(clear));
                    }
                    // Boxes that can't go under a float (tables, pictures,
                    // `overflow: hidden`) go beside it, or below.
                    let (mut bx, mut room) = (x, w);
                    if !self.floats.is_empty() && self.is_bfc(c) {
                        (at, bx, room) = self.beside_floats(c, at, x, w);
                    }
                    let (bw, left) = self.block_width(c, room, align, s.rtl);
                    let x = bx;
                    let before = self.sink.links.len();
                    let laid = self.block_box(c, x + left, at, bw, opacity);
                    let own = self.link_of(c);
                    if let Some((ln, l)) = blink
                        && own.is_none()
                    {
                        // A block inside a link: all of it is the link.
                        self.sink.links.truncate(before);
                        self.sink.links.push((ln, l, Rect { x: x + left, y: at, w: bw, h: laid.height }));
                    } else if own == Some(TOGGLE) {
                        // A summary: its whole row opens and closes its
                        // details, as in a browser, not only its words. Links
                        // inside it stay links.
                        let mut k = 0;
                        self.sink.links.retain(|l| {
                            k += 1;
                            k <= before || l.0 != c
                        });
                        self.sink.links.push((c, TOGGLE, Rect { x: x + left, y: at, w: bw, h: laid.height }));
                    }
                    out.first_baseline = out.first_baseline.or(laid.first_baseline);
                    out.last_baseline = laid.last_baseline.or(out.last_baseline);
                    i += 1;
                    if laid.height == 0.0
                        && let Some(through) = self.through_margin(c, w, 0)
                    {
                        // Nothing in it: its margins are one with those
                        // round it, and what follows starts where it did.
                        // Where they show outside the container, the
                        // container's own margin has them already.
                        if !outside {
                            carry = collapse(m, through);
                        }
                        continue;
                    }
                    cursor = at + laid.height;
                    pending = Some(c);
                    first = false;
                }
                Flow::Inline(..) => {
                    let start = i;
                    while i < flow.len() && matches!(flow[i], Flow::Inline(..)) {
                        i += 1;
                    }
                    // Inlines that make no line aren't between the margins
                    // either side of them, which stay waiting.
                    if flow[start..i].iter().all(|f| matches!(f, Flow::Inline(c, _) if self.vanishes(*c, 0)))
                    {
                        // Laid out all the same, where it would be were it
                        // a line: a link may go to it.
                        let at =
                            cursor + collapse(pending.map_or(0.0, |p| self.collapsed_bottom(p, w)), carry);
                        self.inline_run(container, &flow[start..i], x, at, w, first, opacity);
                        continue;
                    }
                    cursor += collapse(
                        pending.take().map_or(0.0, |p| self.collapsed_bottom(p, w)),
                        std::mem::take(&mut carry),
                    );
                    let laid = self.inline_run(container, &flow[start..i], x, cursor, w, first, opacity);
                    if laid.height > 0.0 {
                        out.first_baseline = out.first_baseline.or(laid.first_baseline);
                        out.last_baseline = laid.last_baseline.or(out.last_baseline);
                        first = false;
                    }
                    cursor += laid.height;
                }
            }
        }
        if !through_bottom {
            cursor += collapse(pending.map_or(0.0, |p| self.collapsed_bottom(p, w)), carry);
        }
        if let Some(outer) = outer_floats {
            cursor = self.floats.iter().map(|f| f.bottom).fold(cursor, f32::max);
            self.floats = outer;
        }
        out.height = cursor - y;
        out
    }

    /// Lays float `c` out at `y` or below, as far left (or right) in the
    /// line `x`..`x + w` as the floats already there let it go.
    #[allow(clippy::too_many_arguments)]
    fn place_float(&mut self, c: NodeId, link: Option<(NodeId, u32)>, x: f32, y: f32, w: f32, opacity: f32) {
        let s = self.style(c);
        let left = s.float == Side::Left;
        let m = |l: Length| if l == Length::Auto { 0.0 } else { px(l, w) };
        let (mt, mr, mb, ml) = (m(s.margin[0]), m(s.margin[1]), m(s.margin[2]), m(s.margin[3]));
        // As wide as its content, within the line (shrink-to-fit, 10.3.5),
        // unless it has a width.
        let shrinks = s.width == Length::Auto
            && self.display(c) != Display::Table
            && !matches!(self.node(c).kind, Kind::Image(_));
        let bw = if shrinks {
            let (lo, hi) = self.contribution(c);
            (hi.min(w).max(lo) - ml.max(0.0) - mr.max(0.0)).max(0.0)
        } else {
            self.block_width(c, w, TextAlign::Start, false).0
        };
        let outer = (bw + ml + mr).max(0.0);
        let mut top = y;
        if s.clear != Side::None {
            top = top.max(self.cleared(s.clear));
        }
        // Never above an earlier float (CSS 2.1 9.5.1, rule 5).
        if let Some(f) = self.floats.last() {
            top = top.max(f.top);
        }
        let fx = loop {
            let (l, r) = self.room(x, w, top, top);
            let at = if left { l } else { (r - outer).max(x) };
            if r - l + 0.01 >= outer {
                break at;
            }
            match self.next_bottom(top) {
                Some(b) => top = b,
                None => break at,
            }
        };
        let before = self.sink.links.len();
        let laid = self.block_box(c, fx + ml, top + mt, bw, opacity);
        if let Some((ln, l)) = link
            && self.link_of(c).is_none()
        {
            // A picture inside a link: all of it is the link.
            self.sink.links.truncate(before);
            self.sink.links.push((ln, l, Rect { x: fx + ml, y: top + mt, w: bw, h: laid.height }));
        }
        let bottom = top + (mt + laid.height + mb).max(0.0);
        self.floats.push(Float { left, x0: fx, x1: fx + outer, top, bottom });
    }

    /// Where block `c`, at `at` in the line `x`..`x + w`, goes beside the
    /// floats there: its top (lower, if it doesn't fit beside them), and
    /// the left and width of the room it has.
    fn beside_floats(&mut self, c: NodeId, at: f32, x: f32, w: f32) -> (f32, f32, f32) {
        let s = self.style(c);
        let need = match (&self.node(c).kind, self.display(c)) {
            (Kind::Image(_), _) => self.block_width(c, w, TextAlign::Start, false).0,
            (_, Display::Table) => {
                let pb = self.h_edges(c, w);
                let min = self.intrinsic_of(c).0 + pb;
                if let Length::Px(_) = s.width { min.max(sized(s, s.width, w, pb)) } else { min }
            }
            _ => 0.0,
        };
        let mut at = at;
        loop {
            let (l, r) = self.room(x, w, at, at);
            if r - l + 0.01 >= need {
                return (at, l, r - l);
            }
            match self.next_bottom(at) {
                Some(b) => at = b,
                None => return (at, l, r - l),
            }
        }
    }

    /// The room floats leave in the line `x`..`x + w` from `top` to
    /// `bottom`: its left and right.
    fn room(&self, x: f32, w: f32, top: f32, bottom: f32) -> (f32, f32) {
        let (mut l, mut r) = (x, x + w);
        for f in &self.floats {
            if f.top < bottom.max(top + 0.01) && f.bottom > top + 0.01 {
                if f.left {
                    l = l.max(f.x1);
                } else {
                    r = r.min(f.x0);
                }
            }
        }
        (l, r.max(l))
    }

    /// The nearest bottom of a float below `y`.
    fn next_bottom(&self, y: f32) -> Option<f32> {
        self.floats.iter().map(|f| f.bottom).filter(|&b| b > y + 0.01).min_by(f32::total_cmp)
    }

    /// The bottom of the floats on `side`, which `clear: side` goes below.
    fn cleared(&self, side: Side) -> f32 {
        self.floats
            .iter()
            .filter(|f| side == Side::Both || f.left == (side == Side::Left))
            .map(|f| f.bottom)
            .fold(f32::NEG_INFINITY, f32::max)
    }

    /// Each line's room (left, from `x`, and width) beside the floats, for
    /// a run at `y` made of `pieces`: moved down (`y`) past floats its
    /// widest word doesn't fit beside. Lines past the floats are `w` wide.
    fn bands(&mut self, pieces: &[Piece], container: NodeId, x: f32, w: f32, y: &mut f32) -> Vec<(f32, f32)> {
        let lh = self.line_height(self.style(container)).max(1.0);
        let need = pieces
            .iter()
            .map(|p| match p {
                Piece::Word { width, .. } | Piece::Atomic { width, .. } => *width,
                _ => 0.0,
            })
            .fold(0.0, f32::max)
            .min(w);
        loop {
            let (l, r) = self.room(x, w, *y, *y + lh);
            if r - l + 0.01 >= need {
                break;
            }
            match self.next_bottom(*y) {
                Some(b) => *y = b,
                None => break,
            }
        }
        let end = self.floats.iter().map(|f| f.bottom).fold(*y, f32::max);
        // No more lines than pieces.
        let most = pieces.len() + 1;
        let mut out = Vec::new();
        let mut t = *y;
        while t < end && out.len() < most {
            let (l, r) = self.room(x, w, t, t + lh);
            out.push((l - x, r - l));
            t += lh;
        }
        out
    }

    /// Breaks a run of inline content into lines and places them.
    #[allow(clippy::too_many_arguments)]
    fn inline_run(
        &mut self,
        container: NodeId,
        items: &[Flow],
        x: f32,
        y: f32,
        w: f32,
        first_in_block: bool,
        opacity: f32,
    ) -> Laid {
        // The lists are lent back and forth so a page's paragraphs share them;
        // a run inside a run (an inline-block's) starts lists of its own.
        let mut pieces = std::mem::take(&mut self.scratch.pieces);
        pieces.clear();
        let outer_top = std::mem::replace(&mut self.run_top, y);
        if first_in_block {
            self.summary_marker(container, None, &mut pieces);
        }
        for f in items {
            if let Flow::Inline(id, link) = *f {
                self.pieces(id, link, w, &mut pieces);
            }
        }
        // Whitespace alone makes no lines.
        if pieces
            .iter()
            .all(|p| matches!(p, Piece::Space { keep: false, .. } | Piece::Open { .. } | Piece::Close { .. }))
        {
            self.scratch.pieces = pieces;
            self.run_top = outer_top;
            return Laid::default();
        }
        let cs = self.style(container);
        let indent = if first_in_block { px(cs.text_indent, w) } else { 0.0 };
        // Beside floats, lines are shorter, and the run may start lower.
        let mut top = y;
        let bands = if self.floats.iter().any(|f| f.bottom > y + 0.01) {
            self.bands(&pieces, container, x, w, &mut top)
        } else {
            Vec::new()
        };
        let mut placed = std::mem::take(&mut self.scratch.placed);
        let mut lines = std::mem::take(&mut self.scratch.lines);
        placed.clear();
        lines.clear();
        // Right-to-left text puts pieces in another order, seen (#805): their
        // levels are worked out on the block's pieces, which a new width
        // doesn't change, and kept.
        let rtl = self.bidi && self.style(container).rtl;
        let rtl_nodes = &self.rtl_nodes;
        let bidi = self.bidi
            && (rtl || !rtl_nodes.is_empty()
                && pieces.iter().any(
                    |p| matches!(p, Piece::Word { node, .. } if rtl_nodes.get(*node as usize) == Some(&true)),
                ));
        // Each placed piece's level, with bidi; nothing to keep without.
        let levels = if bidi {
            self.break_lines_bidi(container, rtl, &mut pieces, w, indent, &bands, &mut placed, &mut lines)
        } else {
            self.break_lines::<false>(
                &mut pieces,
                w,
                indent,
                &bands,
                &mut placed,
                &mut lines,
                &mut Vec::new(),
            );
            Vec::new()
        };
        let mut cursor = top;
        let mut out = Laid::default();
        // The boxes open from line to line; an inline-block's are its own.
        let mut boxes = std::mem::take(&mut self.scratch.inline_boxes);
        let mut open = std::mem::take(&mut self.scratch.open_boxes);
        boxes.clear();
        open.clear();
        for (n, line) in lines.iter().enumerate() {
            if cursor > self.until {
                self.cuts += 1;
                break;
            }
            if !self.spend() {
                break;
            }
            self.stats.lines += 1;
            let (bx, bw) = bands.get(n).copied().unwrap_or((0.0, w));
            let line_x = if n == 0 { x + bx + indent } else { x + bx };
            let line_w = if n == 0 { bw - indent } else { bw };
            let on_line = &placed[line.start..line.end];
            let last = n + 1 == lines.len();
            let cs = self.style(container);
            let baseline = if cs.text_overflow == TextOverflow::Ellipsis
                && cs.overflow_hidden
                && line.width > line_w + 0.01
            {
                let (cut, width) = self.ellipsized(container, on_line, line_w);
                let mut cut_levels = Vec::new();
                if bidi {
                    self.levels_of(&cut, rtl, &mut cut_levels);
                }
                let at = bidi.then_some(&cut_levels[..]);
                self.place_line::<true>(
                    container, &cut, width, line_x, cursor, line_w, w, opacity, last, at, &mut boxes,
                    &mut open,
                )
            } else {
                if bidi {
                    let at = Some(&levels[line.start..line.end]);
                    self.place_line::<true>(
                        container, on_line, line.width, line_x, cursor, line_w, w, opacity, last, at,
                        &mut boxes, &mut open,
                    )
                } else {
                    self.place_line::<false>(
                        container, on_line, line.width, line_x, cursor, line_w, w, opacity, last, None,
                        &mut boxes, &mut open,
                    )
                }
            };
            out.first_baseline = out.first_baseline.or(Some(baseline.0));
            out.last_baseline = Some(baseline.0);
            cursor += baseline.1;
        }
        self.scratch.inline_boxes = boxes;
        self.scratch.open_boxes = open;
        placed.clear();
        if bidi {
            self.scratch.block_levels = levels;
        }
        self.scratch.pieces = pieces;
        self.scratch.placed = placed;
        self.scratch.lines = lines;
        self.run_top = outer_top;
        out.height = cursor - y;
        out
    }

    /// An inline node as pieces for line breaking. None, past [`MAX_DEPTH`].
    fn pieces(&mut self, id: NodeId, link: Option<(NodeId, u32)>, avail: f32, out: &mut Vec<Piece<'a>>) {
        if self.spend() && self.descend() {
            self.pieces_within(id, link, avail, out);
            self.ascend();
        }
    }

    fn pieces_within(
        &mut self,
        id: NodeId,
        link: Option<(NodeId, u32)>,
        avail: f32,
        out: &mut Vec<Piece<'a>>,
    ) {
        let n = self.node(id);
        let s = self.style(id);
        let link = self.link_of(id).map(|l| (id, l)).or(link);
        match &n.kind {
            Kind::Text(t) => self.words(id, t, s, link, out),
            Kind::Break => out.push(Piece::Break),
            Kind::Image(img) => {
                let (w, h) = self.image_box(id, img, avail);
                // The piece holds its margins, as an inline-block's does:
                // placing it takes them off again.
                let box_width = w + self.h_padding_border(s, avail);
                let margins = px(s.margin[3], avail).max(0.0) + px(s.margin[1], avail).max(0.0);
                let v = s.border[0].used_width() + s.border[2].used_width();
                out.push(Piece::Atomic {
                    node: id,
                    width: box_width + margins,
                    box_width,
                    height: h + v,
                    baseline: h + v,
                    link,
                });
            }
            Kind::Placeholder(label) => {
                let font = Font::of(s);
                let w = self.width(label, &font) + 16.0;
                let h = self.line_height(s) + 8.0;
                // Its margins too, as an image's: placing it takes them off.
                let margins = px(s.margin[3], avail).max(0.0) + px(s.margin[1], avail).max(0.0);
                out.push(Piece::Atomic {
                    node: id,
                    width: w + margins,
                    box_width: w,
                    height: h,
                    baseline: h - 4.0 - font.size * 0.3,
                    link,
                });
            }
            _ if s.display == Display::InlineBlock => {
                let (min, max) = self.intrinsic_of(id);
                let edges = self.h_padding_border(s, avail);
                let mut w = match s.width {
                    Length::Auto => (max + edges).min(avail).max(min + edges),
                    l => sized(s, l, avail, edges),
                };
                // `max-width` and then `min-width`, as for a block (#527: the
                // fluid-hybrid email's columns, `width:100%; max-width:290px`).
                // A percentage of nothing, while measuring, is left out.
                let limit = |l: Length| match l {
                    Length::Px(_) => Some(sized(s, l, avail, edges)),
                    Length::Percent(_) | Length::Calc(_) if !self.widths_only => {
                        Some(sized(s, l, avail, edges))
                    }
                    _ => None,
                };
                if let Some(m) = limit(s.max_width) {
                    w = w.min(m);
                }
                if let Some(m) = limit(s.min_width) {
                    w = w.max(m);
                }
                let laid = if self.widths_only { Laid::default() } else { self.laid_aside(id, w).0 };
                let ml = px(s.margin[3], avail).max(0.0);
                let mr = px(s.margin[1], avail).max(0.0);
                let baseline = laid.last_baseline.unwrap_or(laid.height);
                out.push(Piece::Atomic {
                    node: id,
                    width: w + ml + mr,
                    box_width: w,
                    height: laid.height,
                    baseline,
                    link,
                });
            }
            _ => {
                let left =
                    px(s.padding[3], avail) + s.border[3].used_width() + px(s.margin[3], avail).max(0.0);
                let right =
                    px(s.padding[1], avail) + s.border[1].used_width() + px(s.margin[1], avail).max(0.0);
                out.push(Piece::Open { node: id, width: left });
                self.summary_marker(id, link, out);
                for c in self.shown_children(id) {
                    self.pieces(c, link, avail, out);
                }
                out.push(Piece::Close { node: id, width: right });
            }
        }
    }

    /// A `<summary>`'s disclosure triangle, open or closed.
    fn summary_marker(&mut self, id: NodeId, link: Option<(NodeId, u32)>, out: &mut Vec<Piece<'a>>) {
        if self.node(id).role == Role::Button
            && let Kind::Details { open } = self.node(self.parents[id as usize]).kind
        {
            let size = self.style(id).font_size;
            if size == 0.0 {
                return;
            }
            let marker = Cow::Borrowed(if open { "▾" } else { "▸" });
            // As wide as Chrome's, whatever the font has for it: painters
            // may draw it as a shape. The gap after it is no space of the
            // text's (its natural width isn't its own), so the marker stays
            // a run of its own.
            out.push(Piece::Word { node: id, text: marker, width: size * 0.66, link });
            out.push(Piece::Space { node: id, width: size * 0.4, natural: 0.0, link, keep: false });
        }
    }

    fn words(
        &mut self,
        id: NodeId,
        text: &'a str,
        s: &Style,
        link: Option<(NodeId, u32)>,
        out: &mut Vec<Piece<'a>>,
    ) {
        // Text at `font-size: 0` takes no room and isn't drawn, as in
        // browsers: its spaces don't separate the inline-blocks around it.
        if s.font_size == 0.0 {
            return;
        }
        self.stats.text_runs += 1;
        let style = self.style_index(id);
        let i = id as usize;
        if !matches!(&self.runs.at[i], Some(r) if r.style as usize == style && r.len as usize == text.len()) {
            self.measure_run(i, text, s, style);
        }
        let Some(run) = &self.runs.at[i] else { return };
        let keep = matches!(s.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap);
        // Each word is a slice of the text, borrowed when the text is the
        // page's own: no copy for every word at every width.
        out.extend(self.runs.pieces[run.from as usize..run.to as usize].iter().map(|p| match *p {
            RunPiece::Word { start, end, width } => {
                let (a, b) = (start as usize, end as usize);
                let text = match &run.transformed {
                    None => Cow::Borrowed(&text[a..b]),
                    Some(t) => Cow::Owned(t[a..b].to_string()),
                };
                Piece::Word { node: id, text, width, link }
            }
            RunPiece::Space { width, natural } => Piece::Space { node: id, width, natural, link, keep },
            RunPiece::Break => Piece::Break,
        }));
    }

    /// The index in [`Doc::styles`] of node `id`'s style in this band.
    fn style_index(&self, id: NodeId) -> usize {
        self.styles[id as usize] as usize
    }

    /// Text node `node`'s text broken into words and spaces in style `s`,
    /// each measured, kept in [`Self::runs`].
    fn measure_run(&mut self, node: usize, text: &str, s: &Style, style: usize) {
        let font = Font::of(s);
        let transformed = transformed(text, s.text_transform);
        let t = transformed.as_deref().unwrap_or(text);
        let ls = Spacing::of(s);
        let pre = matches!(s.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap);
        let space_w = self.space(&font) + ls.letter;
        let mut pieces = std::mem::take(&mut self.runs.pieces);
        if pieces.capacity() == 0 {
            // Room for about a word and a space for every six bytes of text,
            // so a page's pieces seldom need the list to grow.
            pieces.reserve(self.text_bytes / 3 + 16);
        }
        if let Some(old) = &self.runs.at[node] {
            self.runs.stale += (old.to - old.from) as usize;
        }
        // Mostly stale (band after band measured again): start the list afresh.
        if self.runs.stale > pieces.len() / 2 + 1024 {
            pieces.clear();
            self.runs.at.iter_mut().for_each(|r| *r = None);
            self.runs.stale = 0;
        }
        let from = pieces.len();
        let mut start = 0;
        let flush = |e: &mut Self, end: usize, start: usize, pieces: &mut Vec<RunPiece>| {
            if end > start {
                let word = &t[start..end];
                let width = e.measure(word, &font) + ls.add(word);
                pieces.push(RunPiece::Word { start: start as u32, end: end as u32, width });
            }
        };
        // (Words end where `words` ends them too.)
        for (i, c) in t.char_indices() {
            match c {
                '\n' if pre || s.white_space == WhiteSpace::PreLine => {
                    flush(self, i, start, &mut pieces);
                    start = i + 1;
                    pieces.push(RunPiece::Break);
                }
                ' ' | '\t' | '\n' => {
                    flush(self, i, start, &mut pieces);
                    start = i + 1;
                    let width = if c == '\t' && pre { space_w * 8.0 } else { space_w + ls.word };
                    pieces.push(RunPiece::Space { width, natural: space_w });
                }
                _ => {}
            }
        }
        flush(self, t.len(), start, &mut pieces);
        let to = pieces.len();
        self.runs.pieces = pieces;
        let transformed = transformed.map(String::into_boxed_str);
        self.runs.at[node] = Some(Run {
            style: style as u32,
            len: text.len() as u32,
            from: from as u32,
            to: to as u32,
            transformed,
        });
    }

    fn can_wrap(&self, node: NodeId) -> bool {
        wraps_in(self.style(node))
    }

    /// Breaks `pieces` (taking them, leaving the list empty) into lines `w`
    /// wide, the first `indent` narrower: their pieces go in `placed`, in
    /// order, and each line's range of them in `lines`.
    /// With `BIDI`, `sources` gets, for each placed piece, the index in
    /// `pieces` of the piece it's (part of), so levels worked out for those
    /// can be looked up for these (see [`Engine::block_levels`]).
    // The last line's `finish!` sets what's never read again.
    #[allow(clippy::too_many_arguments, unused_assignments)]
    fn break_lines<const BIDI: bool>(
        &mut self,
        pieces: &mut Vec<Piece<'a>>,
        w: f32,
        indent: f32,
        bands: &[(f32, f32)],
        placed: &mut Vec<Piece<'a>>,
        lines: &mut Vec<Line>,
        sources: &mut Vec<u32>,
    ) {
        let _span = tracing::debug_span!("layout.line_breaking").entered();
        placed.reserve(pieces.len());
        // The line being filled: its pieces are placed[start..], `filled` wide.
        let mut start = placed.len();
        let mut filled = 0.0f32;
        let mut has_content = false;
        let avail = |n: usize| {
            let full = bands.get(n).map_or(w, |b| b.1);
            if n == 0 { full - indent } else { full }
        };
        // The piece before this one, edges aside. No line breaks between two
        // words, and a space after another takes no room.
        #[derive(Clone, Copy, PartialEq)]
        enum After {
            Word,
            Space,
            Box,
        }
        let mut after = After::Box;
        // Ends the line being filled. A macro, not a closure, so it's always
        // inlined: it's on every line's path.
        macro_rules! finish {
            // At a `<br>`, a preserved newline or the run's end, or
            // (`true`) where the text wraps.
            () => {
                finish!(false)
            };
            ($wrapped:expr) => {{
                // Spaces at the end of a line hang outside it.
                let mut end = placed.len();
                while end > start
                    && let Piece::Space { keep: false, .. } = placed[end - 1]
                {
                    end -= 1;
                }
                let (mut carried, mut hanging) = (0.0, 0.0f32);
                if end > start
                    && matches!(
                        placed[end - 1],
                        Piece::Open { .. } | Piece::Close { .. } | Piece::Break | Piece::Space { .. }
                    )
                {
                    (end, carried, hanging) = self.end_at_edges(placed, sources, start, &mut filled);
                } else {
                    for p in placed.drain(end..) {
                        if let Piece::Space { width, .. } = p {
                            filled -= width;
                        }
                    }
                    if BIDI {
                        sources.truncate(end);
                    }
                }
                filled -= carried;
                if hanging > 0.0 {
                    let over = if $wrapped { hanging } else { filled - avail(lines.len()) };
                    filled -= over.clamp(0.0, hanging);
                }
                lines.push(Line { start, end, width: filled });
                start = end;
                filled = carried;
                has_content = false;
                after = After::Box;
            }};
        }
        // Notes `source` as the piece placed since the last note came from.
        macro_rules! note {
            ($source:expr) => {{
                sources.resize(placed.len(), $source as u32);
            }};
        }
        let count = pieces.len();
        let mut rest = pieces.drain(..);
        let mut source = 0usize;
        while let Some(p) = rest.next() {
            if BIDI && source > 0 {
                note!(source - 1);
            }
            source += 1;
            match p {
                Piece::Break => {
                    placed.push(Piece::Break);
                    finish!();
                }
                Piece::Space { keep, width, .. } => {
                    if !keep && (!has_content || after == After::Space) {
                        continue;
                    }
                    filled += width;
                    placed.push(p);
                    after = After::Space;
                }
                Piece::Open { width, .. } | Piece::Close { width, .. } => {
                    filled += width;
                    placed.push(p);
                }
                Piece::Word { node, mut text, mut width, link } => {
                    let room = avail(lines.len());
                    // One look at the style per word: this is every word's path.
                    let s = self.style(node);
                    let wraps = wraps_in(s);
                    // Text that doesn't wrap may still start a line, after a
                    // space that does: all of it that stays together goes.
                    if !wraps
                        && has_content
                        && after == After::Space
                        && self.ends_at_wrapping_space(&placed[start..])
                    {
                        let left = room - filled - width + 0.01;
                        if left < 0.0 || self.unbroken(rest.as_slice(), left) > left {
                            finish!(true);
                        }
                    }
                    let room = avail(lines.len());
                    // `word-break: break-all` fills the line between letters
                    // instead of starting another.
                    let break_all = wraps && s.break_all && text.chars().nth(1).is_some();
                    // What goes on the same line as the word, whatever its
                    // width: the edges of boxes that end with it, and words
                    // with no space before them. Counted once, at the first
                    // of the words, and seldom anything: a space comes next.
                    let tail = match rest.as_slice().first() {
                        None | Some(Piece::Space { .. }) => 0.0,
                        _ if after == After::Word || !wraps => 0.0,
                        // All of it fits: how much stays with the word is
                        // no matter.
                        _ if filled + width + most_tail(rest.as_slice()) <= room => 0.0,
                        _ => self.tail(rest.as_slice()),
                    };
                    // A word that doesn't fit and has places inside it a line
                    // may break (UAX 14: after a hyphen or a soft hyphen,
                    // between CJK characters): as much of it as fits ends
                    // this line, and the rest goes on to the next. Only the
                    // word at the end of a line is looked at, so other words
                    // cost nothing.
                    if wraps && !break_all && filled + width + tail > room + 0.01 && may_break_inside(&text) {
                        let font = Font::of(s);
                        let ls = Spacing::of(s);
                        loop {
                            let left = avail(lines.len()) - filled;
                            if width + tail <= left + 0.01 {
                                break;
                            }
                            let mut breaks = std::mem::take(&mut self.breaks);
                            breaks_inside(&text, &mut breaks);
                            let found = self.break_inside(
                                &mut breaks,
                                &text,
                                left,
                                has_content,
                                &placed[start..],
                                &font,
                                ls,
                                s,
                            );
                            self.breaks = breaks;
                            let fit = match found {
                                Found::Fits(f) => f,
                                Found::NoBreak | Found::Letters => break,
                                Found::EndLine => {
                                    finish!(true);
                                    continue;
                                }
                            };
                            let (end, drawn, w) = fit;
                            placed.push(Piece::Word { node, text: drawn, width: w, link });
                            filled += w;
                            has_content = true;
                            finish!(true);
                            text = slice(&text, end..text.len());
                            width = self.measure(&text, &font) + ls.add(&text);
                        }
                    }
                    if has_content
                        && wraps
                        && !break_all
                        && filled + width + tail > room + 0.01
                        && self.break_allowed(&placed[start..])
                    {
                        finish!(true);
                    }
                    let room = avail(lines.len());
                    // There's no better place to break on this line, now.
                    let too_long = s.overflow_wrap != OverflowWrap::Normal || break_all;
                    if wraps && too_long && filled + width > room + 0.01 {
                        // Broken between letters: longer than a whole line,
                        // or filling one.
                        let font = Font::of(s);
                        let ls = Spacing::of(s);
                        let mut part = String::new();
                        for c in text.chars() {
                            part.push(c);
                            let pw = self.measure(&part, &font) + ls.add(&part);
                            // A letter that doesn't fit after what's on the
                            // line starts the next one.
                            if part.chars().count() == 1
                                && has_content
                                && pw > avail(lines.len()) - filled + 0.01
                                && self.break_allowed_in(&placed[start..], too_long)
                            {
                                finish!(true);
                            }
                            if pw > avail(lines.len()) - filled && part.chars().count() > 1 {
                                part.pop();
                                let width = self.measure(&part, &font) + ls.add(&part);
                                placed.push(Piece::Word {
                                    node,
                                    text: Cow::Owned(std::mem::take(&mut part)),
                                    width,
                                    link,
                                });
                                filled += width;
                                has_content = true;
                                finish!(true);
                                part.push(c);
                            }
                        }
                        let width = self.measure(&part, &font) + ls.add(&part);
                        placed.push(Piece::Word { node, text: Cow::Owned(part), width, link });
                        filled += width;
                        has_content = true;
                        after = After::Word;
                        continue;
                    }
                    filled += width;
                    placed.push(Piece::Word { node, text, width, link });
                    has_content = true;
                    after = After::Word;
                }
                Piece::Atomic { node, width, .. } => {
                    let wraps = self.can_wrap(node) || self.parent_wraps(node);
                    // With the edges of the boxes that end after it.
                    let tail: f32 = rest
                        .as_slice()
                        .iter()
                        .take_while(|p| matches!(p, Piece::Close { .. }))
                        .map(edge_width)
                        .sum();
                    if has_content
                        && wraps
                        && filled + width + tail > avail(lines.len()) + 0.01
                        && self.break_allowed(&placed[start..])
                    {
                        finish!(true);
                    }
                    filled += width;
                    placed.push(p);
                    has_content = true;
                    after = After::Box;
                }
            }
        }
        if BIDI && count > 0 {
            note!(count - 1);
        }
        if placed.len() > start {
            finish!();
        }
        if BIDI {
            note!(count.saturating_sub(1));
        }
        // A trailing <br> ends its line; it doesn't start an empty one.
    }

    /// How wide what `rest` starts with is, up to the first place a line may
    /// break: what stays with the word before it.
    fn tail(&mut self, rest: &[Piece<'a>]) -> f32 {
        let (mut w, mut opening) = (0.0, 0.0);
        for p in rest {
            match p {
                Piece::Open { width, .. } => opening += width,
                Piece::Close { width, .. } => w += std::mem::take(&mut opening) + width,
                Piece::Word { node, text, width, .. } => {
                    let s = self.style(*node);
                    if wraps_in(s) && s.break_all {
                        return w;
                    }
                    if wraps_in(s) && may_break_inside(text) {
                        let mut breaks = std::mem::take(&mut self.breaks);
                        breaks_inside(text, &mut breaks);
                        let first = breaks.first().copied();
                        self.breaks = breaks;
                        if let Some(first) = first {
                            let (font, ls) = (Font::of(s), Spacing::of(s));
                            let measure = |t: &str| self.measure(t, &font) + ls.add(t);
                            return w + opening + part_of(text, first, measure).1;
                        }
                    }
                    w += std::mem::take(&mut opening) + width;
                }
                // The break is after the space, inside the boxes just opened.
                Piece::Space { .. } => return w + opening,
                Piece::Atomic { .. } | Piece::Break => return w,
            }
        }
        w + opening
    }

    /// Whether `line` ends with a space (and maybe the edges of boxes) that
    /// a line may break at, by the `white-space` of the text it's in.
    fn ends_at_wrapping_space(&self, line: &[Piece]) -> bool {
        line.iter()
            .rev()
            .find(|p| !matches!(p, Piece::Open { .. } | Piece::Close { .. }))
            .is_some_and(|p| matches!(p, Piece::Space { node, .. } if self.can_wrap(*node)))
    }

    /// How wide what `rest` starts with is, up to the first place a line may
    /// break, after a word that doesn't wrap: more such words and the spaces
    /// between them, too. Stops looking once it's more than `most`.
    #[inline(never)]
    fn unbroken(&mut self, rest: &[Piece<'a>], most: f32) -> f32 {
        let (mut w, mut spaces) = (0.0, 0.0);
        for (i, p) in rest.iter().enumerate() {
            match p {
                Piece::Word { node, width, .. } => {
                    w += std::mem::take(&mut spaces);
                    if self.can_wrap(*node) {
                        return w + self.tail(&rest[i..]);
                    }
                    w += width;
                }
                Piece::Space { node, width, .. } if !self.can_wrap(*node) => spaces += width,
                Piece::Open { width, .. } | Piece::Close { width, .. } => w += width,
                Piece::Space { .. } | Piece::Atomic { .. } | Piece::Break => break,
            }
            if w > most {
                break;
            }
        }
        w
    }

    /// Ends the line `placed[start..]`, `filled` wide, where boxes open or
    /// close or it has spaces `pre-wrap` keeps: takes out the other spaces at
    /// its end, and gives where that is, how wide what goes on to the next
    /// line is, and how wide the kept spaces at the end are, both still in
    /// `filled`.
    #[inline(never)]
    fn end_at_edges(
        &self,
        placed: &mut Vec<Piece>,
        sources: &mut Vec<u32>,
        start: usize,
        filled: &mut f32,
    ) -> (usize, f32, f32) {
        // Boxes opened since the last place to break start on the next line,
        // with what's in them.
        let mut end = Self::line_end(&placed[start..]) + start;
        let carried = placed[end..].iter().map(edge_width).sum();
        // Spaces hang outside the line, whichever boxes end there too. Those
        // `pre-wrap` keeps are still there, and count where there's room, but
        // not where the line wrapped at them.
        let mut hanging = 0.0f32;
        for at in (start..end).rev() {
            match placed[at] {
                Piece::Space { keep: false, width, .. } if hanging == 0.0 => {
                    *filled -= width;
                    placed.remove(at);
                    // (Of a right-to-left run: any other's has none.)
                    if at < sources.len() {
                        sources.remove(at);
                    }
                    end -= 1;
                }
                Piece::Space { keep: true, node, width, .. } if self.can_wrap(node) => hanging += width,
                Piece::Open { .. } | Piece::Close { .. } | Piece::Break => {}
                _ => break,
            }
        }
        (end, carried, hanging)
    }

    /// Where `line` ends, broken after its last piece: before the boxes at
    /// its end that have opened but not closed (each going to the next line
    /// with what's in it), and after everything else.
    fn line_end(line: &[Piece]) -> usize {
        let (mut end, mut closed) = (line.len(), 0usize);
        for (i, p) in line.iter().enumerate().rev() {
            match p {
                Piece::Close { .. } => closed += 1,
                Piece::Open { .. } if closed > 0 => closed -= 1,
                Piece::Open { .. } => end = i,
                _ => break,
            }
        }
        end
    }

    /// Where `word`, `left` too wide for the room left on its line, breaks
    /// at one of `breaks`: the longest part that fits (a part grows with its
    /// end, so it's found by halves), or else the line ends before the word,
    /// or on a line of its own where not even the shortest part fits, that
    /// part sticks out (or with overflow-wrap, the word breaks between
    /// letters).
    #[allow(clippy::too_many_arguments)]
    fn break_inside(
        &mut self,
        breaks: &mut [usize],
        word: &Cow<'a, str>,
        left: f32,
        has_content: bool,
        line: &[Piece],
        font: &Font,
        ls: Spacing,
        s: &Style,
    ) -> Found<'a> {
        if breaks.is_empty() {
            return Found::NoBreak;
        }
        let part = |e: &mut Self, end: usize| part_of(word, end, |t| e.measure(t, font) + ls.add(t));
        let (mut lo, mut hi, mut fit) = (0, breaks.len(), None);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let (drawn, w) = part(self, breaks[mid]);
            if w <= left + 0.01 {
                fit = Some((breaks[mid], drawn, w));
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        match fit {
            Some(f) => Found::Fits(f),
            None if has_content && self.break_allowed(line) => Found::EndLine,
            None if s.overflow_wrap != OverflowWrap::Normal => Found::Letters,
            None => {
                let (drawn, w) = part(self, breaks[0]);
                Found::Fits((breaks[0], drawn, w))
            }
        }
    }

    /// `line`, too wide for `room`, cut to end with "…" where it fits
    /// (`text-overflow: ellipsis`): words up to the last that fits whole,
    /// then as many of the next one's letters as fit, then the ellipsis in
    /// the block's font. What follows is left out, but for its inline boxes'
    /// ends, so each box opened is closed. Its pieces, and their width.
    fn ellipsized(&mut self, container: NodeId, line: &[Piece<'a>], room: f32) -> (Vec<Piece<'a>>, f32) {
        const ELLIPSIS: &str = "\u{2026}";
        let ellipsis_w = self.measure(ELLIPSIS, &Font::of(self.style(container)));
        let fits = room - ellipsis_w;
        let mut out = Vec::with_capacity(line.len() + 1);
        let mut width = 0.0;
        let mut cut = false;
        let mut ended = false;
        let mut skipped = 0usize;
        for p in line {
            match p {
                // Boxes opened after the cut are left out, with their ends.
                Piece::Open { .. } if cut => skipped += 1,
                Piece::Close { .. } if skipped > 0 => skipped -= 1,
                Piece::Open { width: w, .. } | Piece::Close { width: w, .. } => {
                    width += w;
                    out.push(p.clone());
                }
                _ if cut => {}
                Piece::Word { node, text, width: w, link } => {
                    if width + w <= fits + 0.01 {
                        width += w;
                        out.push(p.clone());
                        continue;
                    }
                    // As many letters as fit.
                    let s = self.style(*node);
                    let font = Font::of(s);
                    let ls = Spacing::of(s);
                    let mut end = 0;
                    let mut part_w = 0.0;
                    for (i, c) in text.char_indices() {
                        let e = i + c.len_utf8();
                        let pw = self.measure(&text[..e], &font) + ls.add(&text[..e]);
                        if width + pw > fits + 0.01 {
                            break;
                        }
                        (end, part_w) = (e, pw);
                    }
                    if end > 0 {
                        let part = match text {
                            Cow::Borrowed(t) => Cow::Borrowed(&t[..end]),
                            Cow::Owned(t) => Cow::Owned(t[..end].to_owned()),
                        };
                        out.push(Piece::Word { node: *node, text: part, width: part_w, link: *link });
                        width += part_w;
                    }
                    cut = true;
                }
                Piece::Space { width: w, .. } | Piece::Atomic { width: w, .. } => {
                    if width + w <= fits + 0.01 {
                        width += w;
                        out.push(p.clone());
                    } else {
                        cut = true;
                    }
                }
                Piece::Break => out.push(Piece::Break),
            }
            if cut && !ended {
                out.push(Piece::Word {
                    node: container,
                    text: Cow::Borrowed(ELLIPSIS),
                    width: ellipsis_w,
                    link: None,
                });
                width += ellipsis_w;
                ended = true;
            }
        }
        (out, width)
    }

    fn parent_wraps(&self, node: NodeId) -> bool {
        self.can_wrap(self.parents[node as usize])
    }

    /// [`Self::break_allowed`], or between the letters of words that
    /// `word-break: break-all` breaks anywhere (`letters`).
    fn break_allowed_in(&self, line: &[Piece], letters: bool) -> bool {
        letters || self.break_allowed(line)
    }

    /// Whether the line ends somewhere a break may go: after a space, or
    /// between two boxes (images side by side may wrap, as browsers allow).
    fn break_allowed(&self, line: &[Piece]) -> bool {
        for p in line.iter().rev() {
            match p {
                Piece::Open { .. } | Piece::Close { .. } => continue,
                Piece::Space { .. } | Piece::Atomic { .. } => return true,
                Piece::Word { .. } => return false,
                Piece::Break => return true,
            }
        }
        true
    }

    /// The embedding level of each of `pieces` by UAX 9 (#805), into `out`:
    /// from the levels of their text, as one paragraph of `rtl`'s
    /// direction, spaces as spaces and a box as U+FFFC. An inline box's
    /// edges take the level of the text next to them inside it, so they move
    /// with that text. Worked out once for a block's pieces, before they're
    /// broken into lines, as UAX 9 has it.
    /// [`Self::break_lines`] for a block with right-to-left text: also
    /// gives each placed piece's level. Kept out of the way of the usual
    /// case, which it would otherwise be compiled into.
    #[allow(clippy::too_many_arguments)]
    #[cold]
    #[inline(never)]
    fn break_lines_bidi(
        &mut self,
        container: NodeId,
        rtl: bool,
        pieces: &mut Vec<Piece<'a>>,
        w: f32,
        indent: f32,
        bands: &[(f32, f32)],
        placed: &mut Vec<Piece<'a>>,
        lines: &mut Vec<Line>,
    ) -> Vec<u8> {
        let mut sources = std::mem::take(&mut self.scratch.sources);
        sources.clear();
        let (key, kept) = self.block_levels(container, pieces, rtl);
        self.break_lines::<true>(pieces, w, indent, bands, placed, lines, &mut sources);
        let mut levels = std::mem::take(&mut self.scratch.block_levels);
        levels.clear();
        levels.extend(sources.iter().map(|&i| kept[i as usize]));
        self.bidi_levels.insert(key.0, (key.1, kept));
        self.scratch.sources = sources;
        levels
    }

    /// The levels of `pieces`, a block's (see [`Self::levels_of`]): as kept
    /// from the last layout if they're the same pieces, which they are but
    /// for their widths when only the view's width changed. With what to
    /// keep them under: the block, and how many pieces and bytes of text.
    #[allow(clippy::type_complexity)]
    fn block_levels(
        &mut self,
        container: NodeId,
        pieces: &[Piece],
        rtl: bool,
    ) -> ((NodeId, (usize, usize)), Vec<u8>) {
        let bytes: usize =
            pieces.iter().map(|p| if let Piece::Word { text, .. } = p { text.len() } else { 1 }).sum();
        let size = (pieces.len(), bytes);
        match self.bidi_levels.remove(&container) {
            Some((kept, levels)) if kept == size => ((container, size), levels),
            other => {
                let mut levels = other.map(|(_, l)| l).unwrap_or_default();
                self.levels_of(pieces, rtl, &mut levels);
                ((container, size), levels)
            }
        }
    }

    fn levels_of(&mut self, pieces: &[Piece], rtl: bool, out: &mut Vec<u8>) {
        use unicode_bidi::{Level, ParagraphBidiInfo};
        out.clear();
        out.resize(pieces.len(), EDGE);
        let mut quick = Quick::new(rtl);
        let fed = pieces.iter().enumerate().all(|(i, p)| match p {
            Piece::Word { text, .. } => text.chars().all(|c| quick.push(i, c, out)),
            Piece::Space { .. } => quick.push(i, ' ', out),
            Piece::Atomic { .. } => quick.push(i, '\u{FFFC}', out),
            _ => true,
        });
        let base = if rtl { Level::rtl() } else { Level::ltr() };
        if fed {
            quick.finish(out);
        } else {
            // The whole algorithm, on the paragraph's text.
            let s = &mut self.scratch;
            s.line_text.clear();
            s.starts.clear();
            for p in pieces {
                s.starts.push(s.line_text.len());
                match p {
                    Piece::Word { text, .. } => s.line_text.push_str(text),
                    Piece::Space { .. } => s.line_text.push(' '),
                    Piece::Atomic { .. } => s.line_text.push('\u{FFFC}'),
                    _ => {}
                }
            }
            let info = ParagraphBidiInfo::new(&s.line_text, Some(base));
            for ((p, &at), level) in pieces.iter().zip(&s.starts).zip(out.iter_mut()) {
                *level = match p {
                    Piece::Word { text, .. } if text.is_empty() => EDGE,
                    Piece::Word { .. } | Piece::Space { .. } | Piece::Atomic { .. } => {
                        info.levels.get(at).map_or(base.number(), |l| l.number())
                    }
                    _ => EDGE,
                };
            }
        }
        for (i, p) in pieces.iter().enumerate() {
            if out[i] == EDGE {
                let near = match p {
                    Piece::Open { .. } => out[i + 1..].iter().find(|&&l| l != EDGE),
                    _ => out[..i].iter().rev().find(|&&l| l != EDGE),
                };
                out[i] = near.copied().unwrap_or(base.number());
            }
        }
    }

    /// Puts `line`'s pieces, at `levels` (see [`Self::levels_of`]), in the
    /// order they're seen, into `scratch.order` as indexes, with the levels
    /// used in `scratch.levels`. Rule L1 first: spaces ending the line, or
    /// before a forced break, take the paragraph's level. Then rule L2: from
    /// the highest level down to the lowest odd one, every run of pieces at
    /// that level or higher reverses.
    fn visual_order(&mut self, line: &[Piece], levels: &[u8], rtl: bool) {
        let s = &mut self.scratch;
        let base = u8::from(rtl);
        s.levels.clear();
        s.levels.extend_from_slice(levels);
        s.order.clear();
        let mut trailing = true;
        for (i, p) in line.iter().enumerate().rev() {
            match p {
                Piece::Space { .. } if trailing => s.levels[i] = base,
                Piece::Break => trailing = true,
                Piece::Open { .. } | Piece::Close { .. } => {}
                _ => trailing = false,
            }
        }
        s.order.extend(0..line.len());
        let (Some(&max), Some(&min)) = (s.levels.iter().max(), s.levels.iter().min()) else {
            return;
        };
        let lowest_odd = min | 1;
        let mut level = max;
        while level >= lowest_odd {
            let mut i = 0;
            while i < s.order.len() {
                if s.levels[s.order[i]] >= level {
                    let j =
                        (i..s.order.len()).find(|&j| s.levels[s.order[j]] < level).unwrap_or(s.order.len());
                    s.order[i..j].reverse();
                    i = j;
                } else {
                    i += 1;
                }
            }
            level -= 1;
        }
    }

    /// Places one line: works out its height from what's on it, aligns it,
    /// and paints it. Returns its baseline and its height. `w` is the room
    /// on the line, less than the block's width `of` on a first line a
    /// `text-indent` pushes in (past the block's right edge, a large one):
    /// boxes' percentage margins and paddings are of the block's width, as
    /// [`Self::pieces`] took them. `boxes` and `open` carry the inline boxes
    /// open from one line to the next (see [`Scratch::inline_boxes`]).
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn place_line<const BIDI: bool>(
        &mut self,
        container: NodeId,
        line: &[Piece],
        line_width: f32,
        x: f32,
        y: f32,
        w: f32,
        of: f32,
        opacity: f32,
        last: bool,
        levels: Option<&[u8]>,
        boxes: &mut Vec<InlineBox>,
        open: &mut Vec<usize>,
    ) -> (f32, f32) {
        let cs = self.style(container);
        let strut = Font::of(cs);
        let (sa, sd) = (self.ascent(&strut), self.descent(&strut));
        let slh = self.line_height(cs);
        let mut above = sa + (slh - sa - sd) / 2.0;
        let mut below = slh - above;
        // `vertical-align: middle` puts a box's middle half an x-height above
        // the baseline.
        let mid = self.x_height(&strut) / 2.0;
        // The tallest boxes aligned to the line's top and to its bottom,
        // which fit to the line rather than its baseline.
        let (mut to_top, mut to_bottom) = (0.0f32, 0.0f32);
        // Vertical metrics of what's on the line. Text next to text in the
        // same style, as most is, is as high as that.
        let mut measured: Option<&Style> = None;
        for p in line {
            match p {
                Piece::Word { node, .. } | Piece::Space { node, .. } => {
                    let s = self.style(*node);
                    if measured.is_some_and(|m| std::ptr::eq(m, s)) {
                        continue;
                    }
                    measured = Some(s);
                    let f = Font::of(s);
                    let (a, d) = (self.ascent(&f), self.descent(&f));
                    let lh = self.line_height(s);
                    let shift = self.shift(s);
                    let top = a + (lh - a - d) / 2.0 - shift;
                    above = above.max(top);
                    below = below.max(lh - top);
                }
                Piece::Atomic { node, height, baseline, .. } => {
                    let s = self.style(*node);
                    let (a, d) = match s.vertical_align {
                        VerticalAlign::Middle => (height / 2.0 + mid, height / 2.0 - mid),
                        VerticalAlign::Top => {
                            to_top = to_top.max(*height);
                            continue;
                        }
                        VerticalAlign::Bottom => {
                            to_bottom = to_bottom.max(*height);
                            continue;
                        }
                        _ => (*baseline, height - baseline),
                    };
                    above = above.max(a);
                    below = below.max(d);
                }
                _ => {}
            }
        }
        // A box at the top taller than the rest makes the line deeper below
        // the baseline; one at the bottom, higher above it.
        below += (to_top - above - below).max(0.0);
        above += (to_bottom - above - below).max(0.0);
        let height = above + below;
        let line_h = height;
        let baseline = y + above;
        let free = w - line_width;
        // A block's last line, and a line a <br> ends, aren't justified.
        let ends_paragraph = last || matches!(line.last(), Some(Piece::Break));
        let start = match cs.text_align {
            TextAlign::Center => free / 2.0,
            TextAlign::Right => free,
            TextAlign::Start if cs.rtl => free,
            _ => 0.0,
        }
        .max(0.0);
        let spaces = line.iter().filter(|p| matches!(p, Piece::Space { .. })).count();
        let justify = if cs.text_align == TextAlign::Justify && !ends_paragraph && spaces > 0 && free > 0.0 {
            free / spaces as f32
        } else {
            0.0
        };
        // Right-to-left text puts the pieces in another order, seen (#805).
        // Compiled twice: without bidi, the branches for it go.
        let bidi = BIDI && levels.is_some_and(|l| l.len() == line.len()) && !line.is_empty();
        if let Some(levels) = levels.filter(|_| bidi) {
            self.visual_order(line, levels, cs.rtl);
        }
        // The order the pieces are seen in, their levels, and where each was
        // put: used only with bidi.
        let (order, levels, mut placed_at) = if bidi {
            let mut placed_at = std::mem::take(&mut self.scratch.placed_at);
            placed_at.clear();
            placed_at.resize(line.len(), (0.0, 0.0));
            (std::mem::take(&mut self.scratch.order), std::mem::take(&mut self.scratch.levels), placed_at)
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        let mut pen = x + start;
        // Inline boxes' extents on this line, painted under the text: first
        // those still open from the line before. (Seen out of order, a box's
        // extent grows from nothing to cover its pieces.) What's done with
        // boxes is out of line, as most lines have none.
        if !boxes.is_empty() {
            let (x0, x1) = if bidi { (f32::INFINITY, f32::NEG_INFINITY) } else { (pen, pen) };
            carry_boxes(boxes, open, x0, x1);
        }
        let mut text_paints = std::mem::take(&mut self.scratch.text_paints);
        // Words in one font and colour, a plain space apart, make one run of
        // text: (its paint's index, where the run's next word would start, the
        // space before it, whether it's right-to-left).
        let mut run: Option<(usize, f32, &str, bool)> = None;
        // The style of the run's last word: another in it is sure to look
        // the same, without comparing.
        let mut run_style: Option<&Style> = None;
        // The bytes of text left on the line, so a run's string is made big
        // enough for the rest of it at once rather than grown word by word.
        let mut left: usize = line
            .iter()
            .map(|p| match p {
                Piece::Word { text, .. } => text.len(),
                Piece::Space { .. } => 1,
                _ => 0,
            })
            .sum();
        for (k, p) in line.iter().enumerate() {
            let (i, p) = if bidi { (order[k], &line[order[k]]) } else { (k, p) };
            let at = pen;
            // A space kept as it is (`pre`, `pre-wrap`) is part of the text,
            // like a word: a line of code has its indent.
            let kept;
            let p = match p {
                Piece::Space { node, width, natural, link, keep: true }
                    if justify == 0.0 && width == natural =>
                {
                    // After text in the same style, it only adds to that: code
                    // has a lot of these.
                    if !bidi
                        && link.is_none()
                        && let Some((i, end, "", false)) = &mut run
                        && (*end - pen).abs() < 0.01
                        && let s = self.style(*node)
                        && run_style.is_some_and(|r| std::ptr::eq(r, s))
                        && let Some(Paint::Text { x, w, text, .. }) = text_paints.get_mut(*i)
                    {
                        left = left.saturating_sub(1);
                        text.push(' ');
                        *w = pen + width - *x;
                        *end = pen + width;
                        self.decorate(s, pen, baseline + self.shift(s), *width, opacity, &mut text_paints);
                        pen += width;
                        continue;
                    }
                    kept = Piece::Word { node: *node, text: Cow::Borrowed(" "), width: *width, link: *link };
                    &kept
                }
                p => p,
            };
            // Right-to-left words join only each other, in the order
            // they're read: the shaper orders the text it's given itself.
            let rtl_word = bidi && levels[i] % 2 == 1;
            match p {
                // Seen out of order, a box's extent is worked out after.
                Piece::Open { width, .. } | Piece::Close { width, .. } if bidi => pen += width,
                Piece::Open { node, width } => {
                    open_box(boxes, open, *node, pen, pen);
                    pen += width;
                }
                Piece::Close { node, width } => {
                    pen += width;
                    if let Some(b) = close_box(boxes, open, *node) {
                        b.x1 = pen;
                    }
                }
                Piece::Word { node, text, width, link } => {
                    let s = self.style(*node);
                    let by = baseline + self.shift(s);
                    left = left.saturating_sub(text.len());
                    if s.visible && s.word_spacing != 0.0 && text.contains(NO_BREAK_SPACE) {
                        run = None;
                        self.spaced_word(*node, text, (pen, by, *width), rtl_word, opacity, &mut text_paints);
                        self.decorate(s, pen, by, *width, opacity, &mut text_paints);
                    } else if s.visible {
                        let same = run_style.replace(s).is_some_and(|r| std::ptr::eq(r, s));
                        let looks = |y: f32, f: &Font, c: Rgba, spacing: f32| {
                            y == by
                                && *f == Font::of(s)
                                && c == faded(s.color, opacity)
                                && spacing == s.letter_spacing
                        };
                        let joined = run
                            .take()
                            .filter(|(_, at, _, rtl)| *rtl == rtl_word && (at - pen).abs() < 0.01)
                            .and_then(|(i, _, gap, _)| match text_paints.get_mut(i) {
                                Some(Paint::Text {
                                    x,
                                    y,
                                    w,
                                    text: t,
                                    font: f,
                                    color: c,
                                    letter_spacing,
                                    ..
                                }) if same || looks(*y, f, *c, *letter_spacing) => {
                                    if rtl_word {
                                        // Seen right to left, the word read
                                        // first comes last: the run's text
                                        // stays in the order it's read, for
                                        // the shaper to turn around.
                                        t.insert_str(0, gap);
                                        t.insert_str(0, text);
                                    } else {
                                        t.push_str(gap);
                                        t.push_str(text);
                                    }
                                    *w = pen + width - *x;
                                    Some(i)
                                }
                                _ => None,
                            });
                        let i = joined.unwrap_or_else(|| {
                            let mut t = String::with_capacity(text.len() + left);
                            t.push_str(text);
                            text_paints.push(Paint::Text {
                                x: pen,
                                y: by,
                                w: *width,
                                text: t,
                                font: Font::of(s),
                                color: faded(s.color, opacity),
                                letter_spacing: s.letter_spacing,
                                node: *node,
                            });
                            text_paints.len() - 1
                        });
                        run = Some((i, pen + width, "", rtl_word));
                        self.decorate(s, pen, by, *width, opacity, &mut text_paints);
                    }
                    if let Some((ln, l)) = link {
                        let lh = self.line_height(s);
                        self.sink.links.push((
                            *ln,
                            *l,
                            Rect { x: pen, y: by - above.min(lh), w: *width, h: lh },
                        ));
                    }
                    pen += width;
                }
                Piece::Space { node, width, natural, link, .. } => {
                    left = left.saturating_sub(1);
                    let s = self.style(*node);
                    let wid = width + justify;
                    let space = *natural;
                    // A space as wide as the font's own joins the words either side.
                    run = run.take().filter(|(_, at, gap, _)| {
                        gap.is_empty()
                            && (at - pen).abs() < 0.01
                            && s.visible
                            && justify == 0.0
                            && (space - width).abs() < 0.01
                    });
                    if let Some(r) = run.as_mut() {
                        r.1 = pen + wid;
                        r.2 = " ";
                    }
                    if s.visible {
                        self.decorate(s, pen, baseline + self.shift(s), wid, opacity, &mut text_paints);
                    }
                    if let Some((ln, l)) = link {
                        let lh = self.line_height(s);
                        self.sink.links.push((
                            *ln,
                            *l,
                            Rect { x: pen, y: baseline - above.min(lh), w: wid, h: lh },
                        ));
                    }
                    pen += wid;
                }
                Piece::Atomic { node, width, box_width, height, baseline: b, link } => {
                    let s = self.style(*node);
                    let ml = px(s.margin[3], of).max(0.0);
                    let top = match s.vertical_align {
                        VerticalAlign::Middle => baseline - height / 2.0 - mid,
                        VerticalAlign::Top => y,
                        VerticalAlign::Bottom => y + line_h - height,
                        _ => baseline - b,
                    };
                    let rect = Rect { x: pen + ml, y: top, w: *box_width, h: *height };
                    self.atomic(*node, rect, opacity, &mut text_paints);
                    if let Some((ln, l)) = link {
                        self.sink.links.push((*ln, *l, rect));
                    }
                    pen += width;
                }
                Piece::Break => {}
            }
            if bidi {
                placed_at[i] = (at, pen - at);
            }
        }
        if bidi {
            // A box covers its pieces wherever they were put, and boxes
            // still open run to the last of theirs on the line.
            for (p, &(at, w)) in line.iter().zip(&placed_at) {
                let (a, b) = (at.min(at + w), at.max(at + w));
                if let Piece::Open { node, .. } = p {
                    open_box(boxes, open, *node, a, b);
                }
                for &i in open.iter() {
                    let e = &mut boxes[i];
                    (e.x0, e.x1) = (e.x0.min(a), e.x1.max(b));
                }
                if let Piece::Close { node, .. } = p {
                    close_box(boxes, open, *node);
                }
            }
        } else {
            // Boxes still open run to the end of the line.
            for &i in open.iter() {
                boxes[i].x1 = pen;
            }
        }
        if bidi {
            self.scratch.order = order;
            self.scratch.levels = levels;
            self.scratch.placed_at = placed_at;
        }
        if !boxes.is_empty() {
            self.paint_inline_boxes(boxes, y, baseline, of, opacity);
        }
        self.sink.paints.append(&mut text_paints);
        self.scratch.text_paints = text_paints;
        (baseline, height)
    }

    /// Draws the parts of inline `boxes` on the line at `y`.
    #[inline(never)]
    fn paint_inline_boxes(&mut self, boxes: &[InlineBox], y: f32, baseline: f32, of: f32, opacity: f32) {
        for &InlineBox { node, x0, x1, starts, ends } in boxes {
            // Open, but with nothing on this line.
            if !starts && !ends && x1 <= x0 {
                continue;
            }
            let s = self.style(node);
            let f = Font::of(s);
            let (a, d) = (self.ascent(&f), self.descent(&f));
            let (pt, pb) = (px(s.padding[0], of), px(s.padding[2], of));
            let (bt, bb) = (s.border[0].used_width(), s.border[2].used_width());
            // Negative letter-spacing can draw text back over itself, past
            // where its box began: the box is then no width, not less.
            let rect = Rect {
                x: x0,
                y: baseline - a - pt - bt,
                w: (x1 - x0).max(0.0),
                h: a + d + pt + pb + bt + bb,
            };
            self.sink.boxes.push((node, rect, false));
            if let Some(name) = &self.node(node).anchor
                && !self.sink.anchors.iter().any(|(n, _)| n == name)
            {
                self.sink.anchors.push((name.clone(), y));
            }
            // Most, links above all, have nothing of their own to draw.
            if self.box_paint_count(Some(node), s, true) == 0 {
                continue;
            }
            let mut paints = std::mem::take(&mut self.sink.paints);
            let part = if starts && ends { None } else { sliced(s, starts, ends) };
            self.box_paints(Some(node), part.as_ref().unwrap_or(s), rect, opacity, true, |p| paints.push(p));
            self.sink.paints = paints;
        }
    }

    /// Draws a word with no-break spaces in it that `word-spacing` widens:
    /// a run of text for each part, placed after the space before it, as the
    /// painter isn't told of the spacing. `at` is where it goes, its
    /// baseline and how wide it all is.
    #[cold]
    #[inline(never)]
    fn spaced_word(
        &mut self,
        node: NodeId,
        word: &str,
        at: (f32, f32, f32),
        rtl: bool,
        opacity: f32,
        out: &mut Vec<Paint>,
    ) {
        let s = self.style(node);
        let (font, ls) = (Font::of(s), Spacing::of(s));
        let mut done = 0.0;
        for part in word.split_inclusive(NO_BREAK_SPACE) {
            let w = self.measure(part, &font) + ls.add(part);
            out.push(Paint::Text {
                x: if rtl { at.0 + at.2 - done - w } else { at.0 + done },
                y: at.1,
                w,
                text: part.to_string(),
                font,
                color: faded(s.color, opacity),
                letter_spacing: s.letter_spacing,
                node,
            });
            done += w;
        }
    }

    /// How far a `sub` or `super` baseline moves down (positive) or up.
    fn shift(&self, s: &Style) -> f32 {
        match s.vertical_align {
            VerticalAlign::Sub => s.font_size * 0.3,
            VerticalAlign::Super => -s.font_size * 0.5,
            _ => 0.0,
        }
    }

    /// Runs for every word and space: most have no lines, so it's kept
    /// small enough to inline, and the drawing is out of line.
    #[inline]
    fn decorate(&self, s: &Style, x: f32, baseline: f32, w: f32, opacity: f32, out: &mut Vec<Paint>) {
        // Negative letter-spacing can make a word narrower than nothing (its
        // letters overlap): it has no line under it, not one of minus width.
        if (s.underline || s.line_through || s.overline) && w > 0.0 {
            Self::decoration_lines(s, x, baseline, w, opacity, out);
        }
    }

    #[inline(never)]
    fn decoration_lines(s: &Style, x: f32, baseline: f32, w: f32, opacity: f32, out: &mut Vec<Paint>) {
        let thick = (s.font_size / 14.0).max(1.0);
        let color = faded(s.decoration_color.unwrap_or(s.color), opacity);
        // Dots are as long as the line is thick; dashes three times that.
        let dash = match s.decoration_style {
            DecorationStyle::Dotted => thick,
            DecorationStyle::Dashed => thick * 3.0,
            _ => 0.0,
        };
        let mut line = |y: f32| {
            // A line that carries on from the word or space before (just
            // drawn, with perhaps that word's text or another line after it)
            // grows to take this one in: one line under a link, as Chrome
            // draws it, not one for each word and space. (So a dashed line's
            // dashes run on from word to word, too.)
            let start = out.len().saturating_sub(3);
            for p in out[start..].iter_mut().rev() {
                let (r, same) = match p {
                    Paint::Fill { rect, color: c, radius } => {
                        (rect, dash == 0.0 && *c == color && radius.is_square())
                    }
                    Paint::Line { rect, color: c, dash: d } => (rect, *d == dash && *c == color),
                    _ => continue,
                };
                if same && r.y == y && r.h == thick && (r.x + r.w - x).abs() < 0.01 {
                    r.w = x + w - r.x;
                    return;
                }
            }
            let rect = Rect { x, y, w, h: thick };
            out.push(if dash > 0.0 {
                Paint::Line { rect, color, dash }
            } else {
                Paint::Fill { rect, color, radius: Corners::SQUARE }
            })
        };
        // A double line: a second as thick, a line's width off the first,
        // away from the text (or either side of it, struck through).
        let double = s.decoration_style == DecorationStyle::Double;
        let mut lines = |y: f32, away: f32| {
            if double {
                let (a, b) = if away == 0.0 { (y - thick, y + thick) } else { (y, y + away * thick * 2.0) };
                line(a);
                line(b);
            } else {
                line(y);
            }
        };
        if s.underline {
            lines(baseline + s.font_size * 0.12, 1.0);
        }
        if s.line_through {
            lines(baseline - s.font_size * 0.3, 0.0);
        }
        if s.overline {
            lines(baseline - s.font_size * 0.9, -1.0);
        }
    }

    /// Paints an image, placeholder or inline-block in its place.
    fn atomic(&mut self, node: NodeId, rect: Rect, opacity: f32, out: &mut Vec<Paint>) {
        self.stats.boxes += 1;
        let s = self.style(node);
        self.sink.boxes.push((node, rect, true));
        match &self.node(node).kind {
            Kind::Image(_) => {
                self.box_paints(Some(node), s, rect, opacity, true, |p| out.push(p));
                let b = s.border.map(|b| b.used_width());
                let (pt, pl) = (px(s.padding[0], rect.w), px(s.padding[3], rect.w));
                let inner = Rect {
                    x: rect.x + b[3] + pl,
                    y: rect.y + b[0] + pt,
                    w: (rect.w - b[1] - b[3] - pl - px(s.padding[1], rect.w)).max(0.0),
                    h: (rect.h - b[0] - b[2] - pt - px(s.padding[2], rect.h)).max(0.0),
                };
                if s.visible {
                    let opacity = opacity * s.opacity;
                    // The picture is cut to the content box's corners.
                    let edges = std::array::from_fn(|i| b[i] + px(s.padding[i], rect.w));
                    let radius = corner_radii(&s.border_radius, rect).inside(edges);
                    let natural = (self.image_size)(node)
                        .filter(|&(w, h)| w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite());
                    match (s.object_fit(), natural) {
                        (Some(fit), Some(n)) => {
                            let fitted = object_fit(fit, n, inner, s.object_position());
                            // What reaches past the box is cut to it.
                            let cut = fitted.x < inner.x - 0.01
                                || fitted.y < inner.y - 0.01
                                || fitted.x + fitted.w > inner.x + inner.w + 0.01
                                || fitted.y + fitted.h > inner.y + inner.h + 0.01;
                            if cut {
                                out.push(Paint::Clip { rect: inner });
                            }
                            out.push(Paint::Image { rect: fitted, clip: inner, radius, node, opacity });
                            if cut {
                                out.push(Paint::EndClip);
                            }
                        }
                        _ => out.push(Paint::Image { rect: inner, clip: inner, radius, node, opacity }),
                    }
                }
            }
            Kind::Placeholder(label) => {
                if s.visible {
                    let color = faded(s.color, opacity * 0.6);
                    out.push(Paint::Border {
                        rect,
                        widths: [1.0; 4],
                        colors: [color; 4],
                        styles: [BorderStyle::Dashed; 4],
                        radius: Corners::each([4.0; 2]),
                    });
                    let font = Font::of(s);
                    let a = self.ascent(&font);
                    if font.size > 0.0 {
                        out.push(Paint::Text {
                            x: rect.x + 8.0,
                            y: rect.y + 4.0 + (self.line_height(s) - a - self.descent(&font)) / 2.0 + a,
                            w: self.width(label, &font),
                            text: label.clone(),
                            font,
                            color,
                            letter_spacing: 0.0,
                            node,
                        });
                    }
                }
            }
            _ => {
                // An inline-block: what was laid out aside, moved into place.
                let (_, mut mine) = self.laid_aside(node, rect.w);
                mine.offset(rect.x, rect.y);
                if opacity < 1.0 {
                    fade_all(&mut mine.paints, opacity);
                }
                out.extend(mine.paints);
                self.sink.links.extend(mine.links);
                self.sink.anchors.extend(mine.anchors);
                // (Its own box is `rect`, above.)
                self.sink.boxes.extend(mine.boxes.into_iter().filter(|(k, ..)| *k != node));
            }
        }
    }

    /// An inline-block laid out at (0, 0), `w` wide: as before, if it was
    /// laid out at that width last time.
    fn laid_aside(&mut self, id: NodeId, w: f32) -> (Laid, Sink) {
        if let Some(f) = self.asides.get(&id).cloned() {
            let first = !self.asides_used.contains(&id);
            if self.reusable(&f, w, 1.0, first) {
                self.stats.aside_hits += 1;
                if first {
                    self.asides_used.push(id);
                }
                return (f.laid, f.sink.clone());
            }
        }
        self.stats.aside_misses += 1;
        let saved = std::mem::take(&mut self.sink);
        // Where it ends up isn't known yet. Aligned to the top of its line, it's
        // no higher than the top of its run, so what's below the page's line
        // can be left out. Otherwise where it sits depends on its last line's
        // baseline, so all of it is laid out.
        let inside = match self.style(id).vertical_align {
            VerticalAlign::Top => self.until - self.run_top,
            _ => f32::INFINITY,
        };
        let until = std::mem::replace(&mut self.until, inside);
        let (laid, fragment) = self.fragment(w, 1.0, false, |e| e.block_box(id, 0.0, 0.0, w, 1.0));
        self.until = until;
        let sink = std::mem::replace(&mut self.sink, saved);
        self.asides_used.push(id);
        match fragment {
            Some(f) => {
                self.asides.insert(id, Arc::new(f));
            }
            None => {
                self.asides.remove(&id);
            }
        }
        (laid, sink)
    }

    /// A picture's height for each unit of its width: its `aspect-ratio`'s;
    /// or its own, once it's here (first, for `aspect-ratio: auto R`); or
    /// its width and height attributes'.
    fn image_ratio(&self, id: NodeId, img: &Image) -> Option<f32> {
        let natural = (self.image_size)(id);
        match self.style(id).aspect_ratio() {
            Some(a) if a.auto && natural.is_some_and(|n| n.0 > 0.0 && n.1 > 0.0) => ratio_of(natural, img),
            Some(a) => Some(1.0 / a.ratio),
            None => ratio_of(natural, img),
        }
    }

    /// An image's content size: its attributes, its style, its picture's
    /// natural size, scaled to keep its shape when only one side is given.
    fn image_box(&mut self, id: NodeId, img: &Image, avail: f32) -> (f32, f32) {
        let s = self.style(id);
        let natural = (self.image_size)(id);
        let attr_w = img.width.map(|w| w as f32);
        let attr_h = img.height.map(|h| h as f32);
        let (hpb, vpb) = (self.h_padding_border(s, avail), self.v_padding_border(s, avail));
        let w = match s.width {
            Length::Auto => attr_w,
            l => Some(content_size(s, l, avail, hpb)),
        };
        let h = match s.height {
            Length::Auto => attr_h,
            Length::Percent(_) | Length::Calc(_) => None,
            l => Some(content_size(s, l, avail, vpb)),
        };
        let ratio = self.image_ratio(id, img);
        let (mut w, mut h) = match (w, h) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, ratio.map_or(w, |r| w * r)),
            (None, Some(h)) => (ratio.map_or(h, |r| if r > 0.0 { h / r } else { h }), h),
            (None, None) => match natural {
                Some(n) => n,
                None => {
                    // No size and no picture yet: room for the alt text.
                    let font = Font::of(s);
                    if img.alt.is_empty() {
                        (0.0, 0.0)
                    } else {
                        (self.width(&img.alt, &font) + 4.0, self.line_height(s))
                    }
                }
            },
        };
        if let Length::Px(_) | Length::Percent(_) | Length::Calc(_) = s.max_width {
            let max = content_size(s, s.max_width, avail, hpb);
            if w > max {
                h *= max / w;
                w = max;
            }
        }
        // Then its height's limits, its width following where only the
        // height was given (CSS 2.1 10.4).
        let (lo, hi) = height_limits(s, vpb);
        let limited = h.min(hi).max(lo);
        if limited != h {
            if s.width == Length::Auto && attr_w.is_none() && h > 0.0 {
                w *= limited / h;
            }
            h = limited;
        }
        (w.clamp(0.0, crate::style::MAX_LENGTH), h.clamp(0.0, crate::style::MAX_LENGTH))
    }

    // ---- Intrinsic widths ----

    /// The (min-content, max-content) widths of a node's content box.
    fn intrinsic_of(&mut self, id: NodeId) -> (f32, f32) {
        if let Some(&v) = self.intrinsic.get(&id) {
            self.stats.intrinsic_hits += 1;
            return v;
        }
        self.stats.intrinsic_misses += 1;
        let outermost = !std::mem::replace(&mut self.in_intrinsic, true);
        let span =
            if outermost { tracing::info_span!("layout.intrinsic_widths") } else { tracing::Span::none() };
        let _in = span.enter();
        let v = if self.display(id) == Display::Table {
            let shape = self.table_shape(id, None);
            let Columns { min, max, .. } = &shape.columns;
            let spacing = self.spacing(id) * (shape.grid.ncols as f32 + 1.0);
            let (min, max) = (min.iter().sum::<f32>() + spacing, max.iter().sum::<f32>() + spacing);
            // A fixed table as wide as a share of its container asks for all
            // the room there is, as in Chrome: what's in it doesn't say.
            let share = matches!(self.style(id).width, Length::Percent(_) | Length::Calc(_));
            if self.fixed_table(id) && share { (min, crate::style::MAX_LENGTH) } else { (min, max) }
        } else if self.display(id) == Display::Flex {
            self.flex_intrinsic(id)
        } else if self.style(id).is_grid() {
            self.grid_intrinsic(id)
        } else {
            let kids = self.shown_children(id);
            self.content_intrinsic(id, &kids)
        };
        self.in_intrinsic = !outermost;
        self.intrinsic.insert(id, v);
        v
    }

    /// The (min-content, max-content) widths of `kids`, which are in
    /// `container`. Nothing, past [`MAX_DEPTH`].
    fn content_intrinsic(&mut self, container: NodeId, kids: &[NodeId]) -> (f32, f32) {
        if !self.spend() || !self.descend() {
            return (0.0, 0.0);
        }
        let v = self.content_intrinsic_within(container, kids);
        self.ascend();
        v
    }

    fn content_intrinsic_within(&mut self, container: NodeId, kids: &[NodeId]) -> (f32, f32) {
        let mut flow = Vec::new();
        self.flow(kids, None, &mut flow);
        let (mut min, mut max) = (0.0f32, 0.0f32);
        // Floats side by side, and what's beside them, add up.
        let mut beside = 0.0f32;
        let mut i = 0;
        while i < flow.len() {
            match flow[i] {
                Flow::Block(c, _) => {
                    let (a, b) = self.contribution(c);
                    if self.style(c).clear != Side::None {
                        beside = 0.0;
                    }
                    min = min.max(a);
                    max = max.max(beside + b);
                    if self.is_float(c) {
                        beside += b;
                    }
                    i += 1;
                }
                Flow::Inline(..) => {
                    let start = i;
                    while i < flow.len() && matches!(flow[i], Flow::Inline(..)) {
                        i += 1;
                    }
                    let mut pieces = Vec::new();
                    let was = std::mem::replace(&mut self.widths_only, true);
                    if start == 0 {
                        self.summary_marker(container, None, &mut pieces);
                    }
                    for f in &flow[start..i] {
                        if let Flow::Inline(id, link) = *f {
                            self.pieces(id, link, 0.0, &mut pieces);
                        }
                    }
                    self.widths_only = was;
                    let (a, b) = self.pieces_intrinsic(&pieces);
                    min = min.max(a);
                    max = max.max(beside + b);
                }
            }
        }
        (min, max)
    }

    fn pieces_intrinsic(&mut self, pieces: &[Piece]) -> (f32, f32) {
        let (mut min, mut max) = (0.0f32, 0.0f32);
        let (mut word, mut line) = (0.0f32, 0.0f32);
        // What `word` has of boxes opened since the last place to break,
        // which go with the box they're around; and whether `word` ends with
        // that box, which only the ends of boxes stay with.
        let (mut opening, mut boxed) = (0.0f32, false);
        let mut rest = pieces.iter();
        while let Some(p) = rest.next() {
            if boxed && !matches!(p, Piece::Close { .. }) {
                min = min.max(word);
                (word, boxed) = (0.0, false);
            }
            match p {
                Piece::Open { width, .. } => opening += width,
                Piece::Atomic { .. } => {}
                _ => opening = 0.0,
            }
            match p {
                Piece::Word { node, text, width, .. } => {
                    line += width;
                    let s = self.style(*node);
                    if !wraps_in(s) {
                        word += width;
                        continue;
                    }
                    if s.break_all || s.overflow_wrap == OverflowWrap::Anywhere {
                        // It may break between any two letters: its widest
                        // letter is as narrow as it gets (each as wide as
                        // the word's average, as measuring each costs more).
                        // An ASCII word's letters are its bytes, which needn't
                        // be counted: that cost every word of a break-word
                        // email (all of Postmark's) 3-4% of its first layout.
                        let n = if text.is_ascii() { text.len() } else { text.chars().count() }.max(1) as f32;
                        min = min.max(word + width / n);
                        word = 0.0;
                        continue;
                    }
                    // A line may break inside it too, where `break_lines`
                    // would: a long web address is as narrow as its widest
                    // part. That can't matter to a word no wider than the
                    // widest so far with a space after it (but for a space
                    // that can't end a line, too rare to look for), which
                    // nearly every word is, so this is kept cheap.
                    if (word + width > min
                        || !matches!(rest.as_slice().first(), None | Some(Piece::Space { .. })))
                        && may_break_inside(text)
                        && let Some((first, widest, last)) = self.parts_of(*node, text)
                    {
                        min = min.max(word + first).max(widest);
                        word = last;
                        continue;
                    }
                    word += width;
                }
                Piece::Space { node, width, .. } => {
                    line += width;
                    if self.can_wrap(*node) {
                        min = min.max(word);
                        word = 0.0;
                    } else {
                        word += width;
                    }
                }
                Piece::Open { width, .. } | Piece::Close { width, .. } => {
                    word += width;
                    line += width;
                }
                Piece::Atomic { node, width, .. } => {
                    min = min.max(word - opening);
                    word = std::mem::take(&mut opening) + width;
                    line += width + self.atom_slack(*node);
                    boxed = true;
                }
                Piece::Break => {
                    min = min.max(word);
                    max = max.max(line);
                    word = 0.0;
                    line = 0.0;
                }
            }
        }
        (min.max(word), max.max(line))
    }

    /// How much wider inline block `id` is with all the room it could use
    /// than with none, which is how its piece was measured: on a line as
    /// long as can be, it's as wide as what's in it, unwrapped.
    fn atom_slack(&mut self, id: NodeId) -> f32 {
        let s = self.style(id);
        if s.display != Display::InlineBlock
            || s.width != Length::Auto
            || !matches!(self.node(id).kind, Kind::Element)
        {
            return 0.0;
        }
        let (min, max) = self.intrinsic_of(id);
        let edges = self.h_padding_border(s, 0.0);
        let limited = |w: f32| {
            let w =
                if let Length::Px(_) = s.max_width { w.min(sized(s, s.max_width, 0.0, edges)) } else { w };
            if let Length::Px(_) = s.min_width { w.max(sized(s, s.min_width, 0.0, edges)) } else { w }
        };
        (limited(max + edges) - limited(min + edges)).max(0.0)
    }

    /// How wide the parts of `word`, in text node `node`, are between the
    /// places a line may break inside it: the first, the widest of those in
    /// the middle, and the last. None if it has no such place.
    #[inline(never)]
    fn parts_of(&mut self, node: NodeId, word: &str) -> Option<(f32, f32, f32)> {
        let mut breaks = std::mem::take(&mut self.breaks);
        breaks_inside(word, &mut breaks);
        let s = self.style(node);
        let (font, ls) = (Font::of(s), Spacing::of(s));
        let word = Cow::Borrowed(word);
        let mut parts = None;
        let mut from = 0;
        for &at in &breaks {
            let part = slice(&word, from..at);
            let w = part_of(&part, part.len(), |t| self.measure(t, &font) + ls.add(t)).1;
            parts = Some(match parts {
                None => (w, 0.0),
                Some((first, widest)) => (first, w.max(widest)),
            });
            from = at;
        }
        self.breaks = breaks;
        let last = &word[from..];
        parts.map(|(first, widest)| (first, widest, self.measure(last, &font) + ls.add(last)))
    }

    /// What a block child adds to its parent's intrinsic widths: its own,
    /// with its padding, border and fixed margins, or its fixed width.
    fn contribution(&mut self, id: NodeId) -> (f32, f32) {
        let s = self.style(id);
        let pb = self.h_edges(id, 0.0);
        // Negative margins take room away, as far as none at all.
        let edges = pb + px(s.margin[1], 0.0) + px(s.margin[3], 0.0);
        if let Length::Px(_) = s.width {
            let w = content_size(s, s.width, 0.0, pb);
            let min = if self.display(id) == Display::Table { self.intrinsic_of(id).0.max(w) } else { w };
            return ((min + edges).max(0.0), (min.max(w) + edges).max(0.0));
        }
        let (min, max) = match &self.node(id).kind {
            Kind::Image(img) => {
                let img = img.clone();
                let (w, _) = self.image_box(id, &img, 0.0);
                (w, w)
            }
            _ => self.intrinsic_of(id),
        };
        let mut v = ((min + edges).max(0.0), (max + edges).max(0.0));
        if let Length::Px(_) = s.max_width {
            let m = content_size(s, s.max_width, 0.0, pb);
            v.1 = v.1.min((m + edges).max(0.0)).max(v.0);
        }
        v
    }

    // ---- Tables ----

    fn spacing(&self, table: NodeId) -> f32 {
        let s = self.style(table);
        if s.border_collapse { 0.0 } else { s.border_spacing }
    }

    /// The width an auto-width table takes: its content's preferred width,
    /// within what's available, never less than its content's minimum.
    fn table_auto_width(&mut self, id: NodeId, avail: f32) -> f32 {
        let pb = self.h_edges(id, avail);
        let (min, max) = self.intrinsic_of(id);
        (max + pb).min(avail).max(min + pb)
    }

    fn table(&mut self, id: NodeId, x: f32, y: f32, w: f32, opacity: f32) -> Laid {
        self.table_from(id, None, x, y, w, opacity)
    }

    /// Lays out a table whose rows come from `parts` (the orphan table parts
    /// of an anonymous table; None for its children) with its border box at
    /// (`x`, `y`), `w` wide.
    fn table_from(
        &mut self,
        id: NodeId,
        parts: Option<&[NodeId]>,
        x: f32,
        y: f32,
        w: f32,
        opacity: f32,
    ) -> Laid {
        if !self.spend() {
            return Laid::default();
        }
        let key = self.table_key(id, parts);
        self.pass(key);
        let outermost = !std::mem::replace(&mut self.in_table, true);
        let span = if outermost { tracing::info_span!("layout.tables") } else { tracing::Span::none() };
        let laid = span.in_scope(|| self.table_within(key, parts, x, y, w, opacity));
        self.in_table = !outermost;
        laid
    }

    fn table_within(
        &mut self,
        key: TableKey,
        parts: Option<&[NodeId]>,
        x: f32,
        y: f32,
        w: f32,
        opacity: f32,
    ) -> Laid {
        let id = key.0;
        let anonymous = self.display(id) != Display::Table;
        let s = self.style(id);
        let shape = self.table_shape_at(key, parts);
        let grid = &shape.grid;
        let collapsed = grid.collapsed.as_ref();
        let (b, pad) = match collapsed {
            _ if anonymous => ([0.0; 4], [0.0; 4]),
            // Half of the cells' outer borders, and no padding.
            Some(c) => (c.edges, [0.0; 4]),
            None => (s.border.map(|b| b.used_width()), s.padding.map(|p| px(p, w))),
        };
        let spacing = if anonymous { 0.0 } else { self.spacing(id) };
        let rtl = s.rtl;
        if !anonymous && let Some(a) = &self.node(id).anchor {
            self.sink.anchors.push((a.clone(), y));
        }
        // The table's own paints go first, filled in once its height is known.
        let paint_start = self.sink.paints.len();
        let table_n = if anonymous { 0 } else { self.reserve_box_paints(Some(id), s, collapsed.is_none()) };
        let inner_x = x + b[3] + pad[3];
        let inner_w = (w - b[1] - b[3] - pad[1] - pad[3]).max(0.0);
        // Captions go above, as wide as the table. Collapsed borders are
        // round the cells, so they're below those.
        let (caption_x, caption_w, above) =
            if collapsed.is_some() { (x, w, 0.0) } else { (inner_x, inner_w, b[0] + pad[0]) };
        let mut cursor = y + above;
        for &c in &grid.captions {
            let laid = self.block_box(c, caption_x, cursor, caption_w, opacity);
            cursor += laid.height;
        }
        cursor += b[0] + pad[0] - above;
        let widths = self.column_widths(key, &shape, inner_w - spacing * (grid.ncols as f32 + 1.0));
        let col_x: Vec<f32> = {
            let mut xs = Vec::with_capacity(grid.ncols + 1);
            let mut at = inner_x + spacing;
            for w in &widths {
                xs.push(at);
                at += w + spacing;
            }
            xs.push(at);
            xs
        };
        // Row backgrounds, then each cell's box and content. Each cell is
        // laid out where it ends up in the lists, at (0, 0), to learn its
        // height, then moved into place: places are held for the boxes'
        // paints, so nothing laid out needs copying.
        let row_bg: Vec<Option<usize>> = grid
            .rows
            .iter()
            .map(|r| {
                let rs = self.style(r.node?);
                (rs.visible && !rs.background.is_transparent()).then(|| {
                    self.sink.paints.push(Paint::EndClip);
                    self.sink.paints.len() - 1
                })
            })
            .collect();
        let mut laid_cells: Vec<(usize, &Slot, Held, f32, Laid)> = Vec::new();
        let mut nrows = grid.rows.len();
        let mut row_h: Vec<f32> =
            grid.rows.iter().map(|r| r.node.map_or(0.0, |n| px(self.style(n).height, 0.0))).collect();
        // Each row's top, as far as is known before the rows below it: no
        // lower than it ends up (a cell over several rows only makes them
        // taller), so a cell's content can stop where the page's does.
        let until = self.until;
        let mut row_top = cursor + spacing;
        for (ri, row) in grid.rows.iter().enumerate() {
            if row_top > until {
                self.cuts += 1;
                nrows = ri;
                break;
            }
            self.until = until - row_top;
            for slot in &row.cells {
                let cw = widths[slot.col..slot.col + slot.colspan].iter().sum::<f32>()
                    + spacing * (slot.colspan as f32 - 1.0);
                let under_at = self.sink.paints.len();
                let under_n = slot
                    .node
                    .map_or(0, |n| self.reserve_box_paints(Some(n), self.style(n), slot.edges.is_none()));
                let from = self.sink.mark();
                let laid = self.cell(slot, cw, opacity);
                let to = self.sink.mark();
                if slot.rowspan == 1 {
                    row_h[ri] = row_h[ri].max(self.cell_height(slot, cw, &laid));
                }
                laid_cells.push((ri, slot, Held { under_at, under_n, from, to }, cw, laid));
            }
            row_top += row_h[ri] + spacing;
        }
        self.until = until;
        // Rows left out have no background.
        for i in row_bg[nrows..].iter().flatten() {
            self.sink.paints[*i] =
                Paint::Fill { rect: Rect::default(), color: Rgba::TRANSPARENT, radius: Corners::SQUARE };
        }
        row_h.truncate(nrows);
        // Cells over several rows stretch the last row they cover if need be.
        for (ri, slot, _, cw, laid) in &laid_cells {
            if slot.rowspan > 1 {
                let end = (ri + slot.rowspan).min(nrows);
                let have: f32 = row_h[*ri..end].iter().sum::<f32>() + spacing * (end - ri - 1) as f32;
                let need = self.cell_height(slot, *cw, laid);
                if need > have {
                    row_h[end - 1] += need - have;
                }
            }
        }
        let mut row_y = Vec::with_capacity(nrows + 1);
        let mut at = cursor + spacing;
        for h in &row_h {
            row_y.push(at);
            at += h + spacing;
        }
        row_y.push(at);
        let grid_bottom = if nrows == 0 { cursor } else { at };
        let table_right = col_x[grid.ncols] - spacing;
        for (ri, row) in grid.rows.iter().enumerate().take(nrows) {
            if let Some(n) = row.node {
                let rs = self.style(n);
                let rect = Rect {
                    x: inner_x + spacing,
                    y: row_y[ri],
                    // A row of no cells (no columns) is no width, not minus a gap.
                    w: (table_right - inner_x - spacing).max(0.0),
                    h: row_h[ri],
                };
                self.sink.boxes.push((n, rect, true));
                if let Some(i) = row_bg[ri] {
                    self.sink.paints[i] =
                        Paint::Fill { rect, color: faded(rs.background, opacity), radius: Corners::SQUARE };
                }
            }
        }
        let mut first_baseline = None;
        for (ri, slot, Held { under_at, under_n, from, to }, cw, laid) in laid_cells {
            let end = (ri + slot.rowspan).min(nrows);
            // Its rows and the gaps between them, summed rather than the
            // difference of two edges, which rounding can make less than
            // nothing beside a huge cellspacing (#559).
            let h = row_h[ri..end].iter().sum::<f32>() + spacing * end.saturating_sub(ri + 1) as f32;
            // Right to left, the columns run from the right: the first is
            // the rightmost (mirrored across the grid, spacing and all).
            let x = if rtl { inner_x + col_x[grid.ncols] - col_x[slot.col] - cw } else { col_x[slot.col] };
            let rect = Rect { x, y: row_y[ri], w: cw, h };
            let valign = slot.node.map_or(VerticalAlign::Top, |n| self.style(n).vertical_align);
            let dy = match valign {
                VerticalAlign::Middle => (h - laid.height) / 2.0,
                VerticalAlign::Bottom => h - laid.height,
                _ => 0.0,
            }
            .max(0.0);
            if let Some(n) = slot.node {
                self.sink.boxes.push((n, rect, true));
                let bordered = slot.edges.is_none();
                self.fill_box_paints(under_at, under_n, Some(n), self.style(n), rect, opacity, bordered);
            }
            if ri == 0 {
                first_baseline = first_baseline.or(laid.first_baseline.map(|b| b + rect.y + dy));
            }
            self.sink.offset_between(from, to, rect.x, rect.y + dy);
        }
        if let Some(c) = collapsed {
            if rtl {
                let mirrored: Vec<f32> = col_x.iter().map(|c| inner_x + col_x[grid.ncols] - c).collect();
                self.paint_collapsed(c, &mirrored, &row_y, opacity);
            } else {
                self.paint_collapsed(c, &col_x, &row_y, opacity);
            }
        }
        let height = grid_bottom - y + pad[2] + b[2];
        let height = if anonymous { height } else { height.max(px(s.height, 0.0)) };
        if !anonymous {
            let rect = Rect { x, y, w, h: height };
            self.sink.boxes.push((id, rect, true));
            self.fill_box_paints(paint_start, table_n, Some(id), s, rect, opacity, collapsed.is_none());
        }
        Laid { height, first_baseline, last_baseline: None }
    }

    /// Lays out one cell's content at (0, 0), `w` wide (moved into place later).
    /// Laid out at that width last time, it's copied instead.
    fn cell(&mut self, slot: &Slot, w: f32, opacity: f32) -> Laid {
        let Some(n) = slot.node else {
            self.stats.boxes += 1;
            let b = self.cell_borders(slot);
            let cw = (w - b[1] - b[3]).max(0.0);
            let mut laid = self.content(slot.style_from, &slot.anon, None, b[3], b[0], cw, opacity);
            laid.height += b[0] + b[2];
            return laid;
        };
        if self.cells.len() < self.doc.nodes.len() {
            self.cells.resize(self.doc.nodes.len(), None);
        }
        let seen = match &self.cells[n as usize] {
            Some(KeptCell::Laid(f)) => {
                let f = f.clone();
                if self.reusable(&f, w, opacity, true) {
                    self.stats.cells_reused += 1;
                    let s = &f.sink;
                    self.sink.paints.extend_from_slice(&s.paints);
                    self.sink.links.extend_from_slice(&s.links);
                    self.sink.anchors.extend_from_slice(&s.anchors);
                    self.sink.boxes.extend_from_slice(&s.boxes);
                    return f.laid;
                }
                false
            }
            Some(KeptCell::Seen { w: sw, opacity: so }) => *sw == w.to_bits() && *so == opacity.to_bits(),
            None => false,
        };
        if !seen {
            self.cells[n as usize] = Some(KeptCell::Seen { w: w.to_bits(), opacity: opacity.to_bits() });
            return self.cell_box(n, slot, w, opacity);
        }
        let (laid, fragment) = self.fragment(w, opacity, true, |e| e.cell_box(n, slot, w, opacity));
        match fragment {
            Some(f) => {
                self.cells[n as usize] = Some(KeptCell::Laid(Arc::new(f)));
            }
            None => {
                self.cells[n as usize] = None;
            }
        }
        laid
    }

    /// Lays out cell `n`'s content at (0, 0), `w` wide.
    fn cell_box(&mut self, n: NodeId, slot: &Slot, w: f32, opacity: f32) -> Laid {
        self.stats.boxes += 1;
        {
            {
                let s = self.style(n);
                let b = self.cell_borders(slot);
                let pad = s.padding.map(|p| px(p, w));
                let link = self.link_of(n).map(|l| (n, l));
                let kids = self.shown_children(n);
                let cw = (w - b[1] - b[3] - pad[1] - pad[3]).max(0.0);
                if let Some(a) = &self.node(n).anchor {
                    self.sink.anchors.push((a.clone(), 0.0));
                }
                let outer_width = std::mem::replace(&mut self.containing_width, cw);
                let outer_height = self.containing_height.take();
                let mut laid =
                    self.content(n, &kids, link, b[3] + pad[3], b[0] + pad[0], cw, opacity * s.opacity);
                (self.containing_width, self.containing_height) = (outer_width, outer_height);
                // Its content's height: what `height` asks for (of its row)
                // is in [`Self::cell_height`], as `vertical-align` needs this.
                laid.height += b[0] + b[2] + pad[0] + pad[2];
                laid
            }
        }
    }

    /// A cell's borders' widths: its own, or its share of collapsed ones.
    fn cell_borders(&self, slot: &Slot) -> [f32; 4] {
        match (slot.edges, slot.node) {
            (Some(edges), _) => edges,
            (None, Some(n)) => self.style(n).border.map(|b| b.used_width()),
            (None, None) => [0.0; 4],
        }
    }

    /// The height a cell asks of its row: its content's, or its `height`
    /// (of its content box, as in a browser) with its padding and border.
    fn cell_height(&self, slot: &Slot, w: f32, laid: &Laid) -> f32 {
        let Some(n) = slot.node else { return laid.height };
        let s = self.style(n);
        match s.height {
            Length::Px(_) => {
                let b = self.cell_borders(slot);
                let edges = px(s.padding[0], w) + px(s.padding[2], w) + b[0] + b[2];
                laid.height.max(sized(s, s.height, w, edges))
            }
            _ => laid.height,
        }
    }

    /// A row of the cells there are `loose`, if any, taking them.
    fn loose_row(
        &self,
        g: &mut Grid,
        taken: &mut Vec<usize>,
        table: NodeId,
        group: Option<NodeId>,
        loose: &mut Vec<NodeId>,
    ) {
        if !loose.is_empty() {
            let most = loose.len();
            self.grid_row(g, taken, table, (None, group), loose.drain(..), most);
        }
    }

    /// Puts a row of `kids`, `most` at most, on the grid, the row and its group
    /// `node` and `group`. Anonymous cells' content flows in `style_from`'s
    /// style.
    fn grid_row(
        &self,
        g: &mut Grid,
        taken: &mut Vec<usize>,
        style_from: NodeId,
        (node, group): (Option<NodeId>, Option<NodeId>),
        kids: impl Iterator<Item = NodeId>,
        most: usize,
    ) {
        const MAX_COLS: usize = 1000;
        let mut cells = Vec::with_capacity(most);
        let mut col = 0;
        let mut anon: Vec<NodeId> = Vec::new();
        let mut place = |slot_node: Option<NodeId>,
                         anon_kids: Vec<NodeId>,
                         colspan: usize,
                         rowspan: usize,
                         taken: &mut Vec<usize>,
                         col: &mut usize| {
            while *col < taken.len() && taken[*col] > 0 {
                *col += 1;
            }
            if *col >= MAX_COLS {
                return;
            }
            let colspan = colspan.min(MAX_COLS - *col);
            if taken.len() < *col + colspan {
                taken.resize(*col + colspan, 0);
            }
            for t in &mut taken[*col..*col + colspan] {
                *t = rowspan;
            }
            cells.push(Slot {
                node: slot_node,
                anon: anon_kids,
                style_from,
                col: *col,
                colspan,
                rowspan,
                edges: None,
            });
            *col += colspan;
        };
        for k in kids {
            // Anything shown as a cell gets a cell of its own, a `<td>` or
            // not (`<span style="display: table-cell">`). Wrapped in an
            // anonymous cell instead, its content would be itself, which
            // makes the same anonymous table again, without end.
            if self.display(k) == Display::TableCell {
                let (colspan, rowspan) = match self.node(k).kind {
                    Kind::Cell { colspan, rowspan } => (colspan as usize, rowspan as usize),
                    _ => (1, 1),
                };
                if !anon.is_empty() {
                    place(None, std::mem::take(&mut anon), 1, 1, taken, &mut col);
                }
                place(Some(k), Vec::new(), colspan, rowspan, taken, &mut col);
            } else {
                anon.push(k);
            }
        }
        if !anon.is_empty() {
            place(None, anon, 1, 1, taken, &mut col);
        }
        g.ncols = g.ncols.max(col).max(taken.len());
        for t in taken.iter_mut() {
            *t = t.saturating_sub(1);
        }
        g.rows.push(Row { node, group, cells });
    }

    /// A table's rows and cells placed on a grid of columns.
    fn grid(&self, table: NodeId, parts: &[NodeId]) -> Grid {
        let mut g =
            Grid { rows: Vec::new(), ncols: 0, captions: Vec::new(), cols: Vec::new(), collapsed: None };
        let mut taken: Vec<usize> = Vec::new(); // rows left for each column, from rowspans above
        let mut loose: Vec<NodeId> = Vec::new();
        for &p in parts {
            match self.display(p) {
                Display::TableCaption => g.captions.push(p),
                Display::TableColumn => {
                    let kids = self.shown_children(p);
                    if kids.is_empty() {
                        g.cols.push(p);
                    } else {
                        g.cols.extend(kids);
                    }
                }
                Display::TableRowGroup => {
                    self.loose_row(&mut g, &mut taken, table, None, &mut loose);
                    // Loose cells between rows share one anonymous row, as in CSS.
                    for r in self.shown(p) {
                        if self.display(r) == Display::TableRow {
                            self.loose_row(&mut g, &mut taken, table, Some(p), &mut loose);
                            let most = self.node(r).children.len();
                            self.grid_row(&mut g, &mut taken, r, (Some(r), Some(p)), self.shown(r), most);
                        } else {
                            loose.push(r);
                        }
                    }
                    self.loose_row(&mut g, &mut taken, table, Some(p), &mut loose);
                }
                Display::TableRow => {
                    self.loose_row(&mut g, &mut taken, table, None, &mut loose);
                    let most = self.node(p).children.len();
                    self.grid_row(&mut g, &mut taken, p, (Some(p), None), self.shown(p), most);
                }
                _ => loose.push(p),
            }
        }
        self.loose_row(&mut g, &mut taken, table, None, &mut loose);
        let n = g.rows.len();
        // Rowspans can't reach past the last row.
        for (ri, row) in g.rows.iter_mut().enumerate() {
            for c in &mut row.cells {
                c.rowspan = c.rowspan.min(n - ri).max(1);
            }
        }
        if self.display(table) == Display::Table && self.style(table).border_collapse {
            g.collapsed = self.collapse_borders(table, &mut g);
        }
        g
    }

    /// Each column's (min, max) widths, and fixed and percentage widths.
    fn columns(&mut self, grid: &Grid, table: NodeId) -> Columns {
        self.spend();
        if self.fixed_table(table) {
            return self.fixed_columns(grid);
        }
        let n = grid.ncols;
        let mut min = vec![0.0f32; n];
        let mut max = vec![0.0f32; n];
        let mut fixed: Vec<Option<f32>> = vec![None; n];
        let mut pct: Vec<Option<f32>> = vec![None; n];
        let spacing = self.spacing(table);
        // <col width>.
        let mut c = 0;
        for &col in &grid.cols {
            let span = match self.node(col).kind {
                Kind::Column { span } => span as usize,
                _ => 1,
            };
            for i in c..(c + span).min(n) {
                match self.style(col).width {
                    Length::Px(p) => fixed[i] = Some(p),
                    Length::Percent(p) => pct[i] = Some(p),
                    // As `auto`, as in browsers.
                    Length::Auto | Length::Calc(_) => {}
                }
            }
            c += span;
        }
        let mut multi = Vec::new();
        for row in &grid.rows {
            for slot in &row.cells {
                let (cmin, cmax, cw) = self.cell_intrinsic(slot);
                if slot.colspan == 1 {
                    let i = slot.col;
                    min[i] = min[i].max(cmin);
                    max[i] = max[i].max(cmax);
                    match cw {
                        Length::Px(p) => fixed[i] = Some(fixed[i].map_or(p, |f| f.max(p))),
                        Length::Percent(p) => pct[i] = Some(pct[i].map_or(p, |f| f.max(p))),
                        Length::Auto | Length::Calc(_) => {}
                    }
                } else {
                    multi.push((slot.col, slot.colspan, cmin, cmax));
                }
            }
        }
        multi.sort_by_key(|m| m.1);
        for (col, span, cmin, cmax) in multi {
            let range = col..(col + span).min(n);
            let gaps = spacing * (span as f32 - 1.0);
            // Extra width goes to the columns that want more already.
            let weights: Vec<f32> = range.clone().map(|i| max[i]).collect();
            let total: f32 = weights.iter().sum();
            for (want, have) in [(cmin, &mut min), (cmax, &mut max)] {
                let sum: f32 = have[range.clone()].iter().sum::<f32>() + gaps;
                if want > sum {
                    let extra = want - sum;
                    for (k, i) in range.clone().enumerate() {
                        have[i] += if total > 0.0 { extra * weights[k] / total } else { extra / span as f32 };
                    }
                }
            }
        }
        for i in 0..n {
            if let Some(f) = fixed[i] {
                max[i] = f.max(min[i]);
            }
            max[i] = max[i].max(min[i]);
        }
        Columns { min, max, fixed, pct }
    }

    /// Whether `id` is a table with `table-layout: fixed` and a width (with
    /// no width, the automatic layout is used, as in browsers).
    fn fixed_table(&self, id: NodeId) -> bool {
        let s = self.style(id);
        self.display(id) == Display::Table && s.table_fixed && s.width != Length::Auto
    }

    /// The columns of a table with `table-layout: fixed` (CSS 2.1 17.5.2.1):
    /// a `<col>`'s width, else a first-row cell's (shared evenly among the
    /// columns it spans), with what's in the cells left out. The rest of the
    /// table's width is shared evenly among the columns left without one
    /// ([`share_columns`], their widths all 0); and columns that ask for more
    /// than the table's width make it wider.
    fn fixed_columns(&mut self, grid: &Grid) -> Columns {
        let n = grid.ncols;
        let mut fixed: Vec<Option<f32>> = vec![None; n];
        let mut pct: Vec<Option<f32>> = vec![None; n];
        let mut c = 0;
        for &col in &grid.cols {
            let span = match self.node(col).kind {
                Kind::Column { span } => span as usize,
                _ => 1,
            };
            for i in c..(c + span).min(n) {
                match self.style(col).width {
                    Length::Px(p) => fixed[i] = Some(p),
                    Length::Percent(p) => pct[i] = Some(p),
                    // As `auto`, as in browsers.
                    Length::Auto | Length::Calc(_) => {}
                }
            }
            c += span;
        }
        for slot in grid.rows.first().map_or(&[][..], |r| &r.cells[..]) {
            let Some(cell) = slot.node else { continue };
            let s = self.style(cell);
            let range = slot.col..(slot.col + slot.colspan).min(n);
            if range.clone().any(|i| fixed[i].is_some() || pct[i].is_some()) {
                continue;
            }
            let span = range.len().max(1) as f32;
            match s.width {
                Length::Px(p) => {
                    let b = self.cell_borders(slot);
                    let w = (p + px(s.padding[1], 0.0) + px(s.padding[3], 0.0) + b[1] + b[3]) / span;
                    range.for_each(|i| fixed[i] = Some(w));
                }
                Length::Percent(p) => range.for_each(|i| pct[i] = Some(p / span)),
                Length::Auto | Length::Calc(_) => {}
            }
        }
        let min: Vec<f32> = fixed.iter().map(|f| f.unwrap_or(0.0)).collect();
        Columns { max: min.clone(), min, fixed, pct }
    }

    /// A cell's (min, max) border-box widths and its `width`.
    fn cell_intrinsic(&mut self, slot: &Slot) -> (f32, f32, Length) {
        let b = self.cell_borders(slot);
        match slot.node {
            Some(n) => {
                let s = self.style(n);
                let edges = px(s.padding[1], 0.0) + px(s.padding[3], 0.0) + b[1] + b[3];
                let (min, max) = self.intrinsic_of(n);
                let w = match s.width {
                    Length::Px(_) => Length::Px(sized(s, s.width, 0.0, edges)),
                    l => l,
                };
                (min + edges, max + edges, w)
            }
            None => {
                let (min, max) = self.content_intrinsic(slot.style_from, &slot.anon);
                (min + b[1] + b[3], max + b[1] + b[3], Length::Auto)
            }
        }
    }

    /// Shares `avail` among the columns, as browsers' automatic table layout does.
    /// Shares `avail` among the columns: as last time, if that was at the same width.
    fn column_widths(&mut self, key: TableKey, shape: &TableShape, avail: f32) -> Vec<f32> {
        let avail = avail.max(0.0);
        if let Some((bits, w)) = self.tables.widths.get(&key)
            && *bits == avail.to_bits()
        {
            return w.clone();
        }
        let w = share_columns(&shape.columns, shape.grid.ncols, avail);
        self.tables.widths.insert(key, (avail.to_bits(), w.clone()));
        w
    }

    /// Counts a pass over table `key`.
    fn pass(&mut self, key: TableKey) {
        self.stats.table_passes += 1;
        let n = self.passes.entry(key).or_default();
        *n += 1;
        self.stats.most_table_passes = self.stats.most_table_passes.max(*n);
    }

    /// Table `id`'s grid of `parts` and its columns, worked out once a band
    /// (that's a pass over it, counted).
    fn table_shape(&mut self, id: NodeId, parts: Option<&[NodeId]>) -> Arc<TableShape> {
        self.table_shape_at(self.table_key(id, parts), parts)
    }

    /// What's kept of table `id` made of `parts`, or of its children, is under
    /// this: found without listing them.
    fn table_key(&self, id: NodeId, parts: Option<&[NodeId]>) -> TableKey {
        let first = parts.map_or_else(|| self.shown(id).next(), |p| p.first().copied());
        (id, first.unwrap_or(NodeId::MAX))
    }

    fn table_shape_at(&mut self, key: TableKey, parts: Option<&[NodeId]>) -> Arc<TableShape> {
        let id = key.0;
        if let Some(t) = self.tables.shapes.get(&key) {
            return t.clone();
        }
        self.pass(key);
        let grid = match parts {
            Some(parts) => self.grid(id, parts),
            None => self.grid(id, &self.shown_children(id)),
        };
        let columns = self.columns(&grid, id);
        let shape = Arc::new(TableShape { grid, columns });
        self.tables.shapes.insert(key, shape.clone());
        shape
    }
}

/// Shares `avail` among `n` columns, as browsers' automatic table layout does.
fn share_columns(columns: &Columns, n: usize, avail: f32) -> Vec<f32> {
    let Columns { min, max, fixed, pct } = columns;
    {
        let mut w: Vec<f32> = (0..n)
            .map(|i| match (pct[i], fixed[i]) {
                (Some(p), _) => (p / 100.0 * avail).max(min[i]),
                (None, Some(f)) => f.max(min[i]),
                _ => max[i],
            })
            .collect();
        let sum: f32 = w.iter().sum();
        if sum < avail {
            let extra = avail - sum;
            let auto: Vec<usize> = (0..n).filter(|&i| pct[i].is_none() && fixed[i].is_none()).collect();
            let grow: Vec<usize> = if auto.is_empty() { (0..n).collect() } else { auto };
            let total: f32 = grow
                .iter()
                .map(|&i| if pct[i].is_some() || fixed[i].is_some() { w[i] } else { max[i] })
                .sum();
            for &i in &grow {
                let weight = if pct[i].is_some() || fixed[i].is_some() { w[i] } else { max[i] };
                w[i] += if total > 0.0 { extra * weight / total } else { extra / grow.len() as f32 };
            }
        } else if sum > avail {
            // Shrink toward the minimums: automatic columns first, then the others.
            let mut over = sum - avail;
            for pass in 0..2 {
                let which: Vec<usize> =
                    (0..n).filter(|&i| (pass == 0) == (pct[i].is_none() && fixed[i].is_none())).collect();
                let room: f32 = which.iter().map(|&i| w[i] - min[i]).sum();
                if room <= 0.0 {
                    continue;
                }
                let take = over.min(room);
                for &i in &which {
                    // Rounding can take a hair more than a column has to
                    // give, leaving it below its minimum: below nothing, for
                    // an empty one (#730).
                    w[i] = (w[i] - take * (w[i] - min[i]) / room).max(min[i]);
                }
                over -= take;
                if over <= 0.0 {
                    break;
                }
            }
        }
        w
    }
}

/// A table's columns: content widths, and widths the markup asks for.
#[derive(Debug)]
struct Columns {
    min: Vec<f32>,
    max: Vec<f32>,
    fixed: Vec<Option<f32>>,
    pct: Vec<Option<f32>>,
}

#[derive(Debug, Clone)]
struct Grid {
    rows: Vec<Row>,
    ncols: usize,
    captions: Vec<NodeId>,
    cols: Vec<NodeId>,
    /// Its borders, when they're collapsed.
    collapsed: Option<collapse::Collapsed>,
}

#[derive(Debug, Clone)]
struct Row {
    node: Option<NodeId>,
    /// The `<tbody>` or the like it's in.
    group: Option<NodeId>,
    cells: Vec<Slot>,
}

#[derive(Debug, Clone)]
struct Slot {
    /// The cell, or `None` for an anonymous cell around `anon`.
    node: Option<NodeId>,
    anon: Vec<NodeId>,
    /// Whose style an anonymous cell's content flows in.
    style_from: NodeId,
    col: usize,
    colspan: usize,
    rowspan: usize,
    /// Its share of the table's collapsed borders: top, right, bottom, left.
    edges: Option<[f32; 4]>,
}

/// Box `s`'s outer shadows (or, `inset`, its inset ones) for its border box
/// `rect`, the last first, so the first is drawn on top. An inset shadow
/// is of the padding box, with the corners the border leaves inside.
fn shadow_paints(s: &Style, rect: Rect, opacity: f32, inset: bool, put: &mut impl FnMut(Paint)) {
    let b = s.border.map(|b| b.used_width());
    let (rect, radius) = if inset {
        let pad = Rect {
            x: rect.x + b[3],
            y: rect.y + b[0],
            w: (rect.w - b[1] - b[3]).max(0.0),
            h: (rect.h - b[0] - b[2]).max(0.0),
        };
        (pad, corner_radii(&s.border_radius, rect).inside(b))
    } else {
        (rect, corner_radii(&s.border_radius, rect))
    };
    for sh in s.shadows().iter().rev().filter(|sh| sh.inset == inset) {
        // Made even when it can't be seen: [`Engine::box_paint_count`]
        // counts every shadow.
        let color = faded(sh.color.unwrap_or(s.color), opacity);
        put(Paint::Shadow {
            rect,
            radius,
            offset: [sh.x, sh.y],
            blur: sh.blur,
            spread: sh.spread,
            color,
            inset,
        });
    }
}

/// Box `s`'s gradient `g` for its border box `rect`: drawn over that box,
/// sized and placed by its padding box, as CSS's gradient images are (though
/// a browser repeats that tile under the border, and this carries the
/// gradient on instead).
fn gradient_paint(g: &Gradient, s: &Style, rect: Rect, opacity: f32) -> Paint {
    let b = s.border.map(|b| b.used_width());
    let (x, y) = (rect.x + b[3], rect.y + b[0]);
    let (w, h) = ((rect.w - b[1] - b[3]).max(0.0), (rect.h - b[0] - b[2]).max(0.0));
    // The gradient line (or ray) and its length, for the stops' lengths.
    let (shape, line) = match g.kind {
        GradientKind::Linear { .. } | GradientKind::Corner { .. } => {
            let (dx, dy) = match g.kind {
                GradientKind::Linear { angle } => match angle {
                    // Exactly, for the common ones.
                    0.0 => (0.0, -1.0),
                    90.0 => (1.0, 0.0),
                    180.0 => (0.0, 1.0),
                    270.0 => (-1.0, 0.0),
                    _ => {
                        let a = angle.to_radians();
                        (a.sin(), -a.cos())
                    }
                },
                // Perpendicular to the diagonal through the other corners.
                GradientKind::Corner { right, bottom } => {
                    let (dx, dy) = (if right { h } else { -h }, if bottom { w } else { -w });
                    let n = dx.hypot(dy);
                    if n > 0.0 { (dx / n, dy / n) } else { (0.0, 1.0) }
                }
                GradientKind::Radial { .. } => unreachable!(),
            };
            let half = (w * dx.abs() + h * dy.abs()) / 2.0;
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            (
                GradientShape::Linear {
                    from: [cx - dx * half, cy - dy * half],
                    to: [cx + dx * half, cy + dy * half],
                },
                half * 2.0,
            )
        }
        GradientKind::Radial { circle, size, at } => {
            let cx = px(at[0], w);
            let cy = px(at[1], h);
            let (near, far) = (
                (cx.abs().min((w - cx).abs()), cy.abs().min((h - cy).abs())),
                (cx.abs().max((w - cx).abs()), cy.abs().max((h - cy).abs())),
            );
            let (rx, ry) = match size {
                RadialSize::ClosestSide if circle => (near.0.min(near.1), near.0.min(near.1)),
                RadialSize::FarthestSide if circle => (far.0.max(far.1), far.0.max(far.1)),
                RadialSize::ClosestSide => near,
                RadialSize::FarthestSide => far,
                // Through the corner: a circle, or an ellipse of the sides'
                // shape (which is √2 times their distances).
                RadialSize::ClosestCorner | RadialSize::FarthestCorner => {
                    let (dx, dy) = if size == RadialSize::ClosestCorner { near } else { far };
                    if circle {
                        (dx.hypot(dy), dx.hypot(dy))
                    } else {
                        (dx * std::f32::consts::SQRT_2, dy * std::f32::consts::SQRT_2)
                    }
                }
                RadialSize::Given(gw, gh) => (px(gw, w), px(gh, h)),
            };
            // A flat ellipse draws as a thin one.
            let (rx, ry) = (rx.clamp(0.01, MAX_LENGTH), ry.clamp(0.01, MAX_LENGTH));
            (GradientShape::Radial { center: [x + cx, y + cy], radii: [rx, ry] }, rx)
        }
    };
    let (shape, stops) = gradient_stops(g, shape, line, opacity);
    let radius = corner_radii(&s.border_radius, rect);
    Paint::Gradient { clip: rect, radius, shape, stops: stops.into_boxed_slice(), repeating: g.repeating }
}

/// Gradient `g`'s stops for a gradient line (or ray) `line` long, as
/// offsets from 0 to 1, and `shape` moved so those are its ends: CSS fixes
/// up stops out of order or without a place, and places them anywhere,
/// even before the line starts (or, radial, before the centre).
fn gradient_stops(
    g: &Gradient,
    shape: GradientShape,
    line: f32,
    opacity: f32,
) -> (GradientShape, Vec<(f32, Rgba)>) {
    let n = g.stops.len();
    let line = line.max(0.0);
    // Where each stop is, in pixels along the line: the first is at 0 and
    // the last at the end, unless they say; none is before the one before;
    // and ones without a place share the room between those that have one.
    // (One list, made at its final size: a paint keeps it as a boxed slice,
    // and this runs for every gradient on every layout. NaN marks a stop
    // without a place yet.)
    let mut stops: Vec<(f32, Rgba)> = Vec::with_capacity(n);
    stops.extend(g.stops.iter().map(|c| {
        let at = c.at.map_or(f32::NAN, |l| {
            let v = px(l, line).clamp(-MAX_LENGTH, MAX_LENGTH);
            if v.is_nan() { 0.0 } else { v }
        });
        (at, faded(c.color, opacity))
    }));
    if stops[0].0.is_nan() {
        stops[0].0 = 0.0;
    }
    if stops[n - 1].0.is_nan() {
        stops[n - 1].0 = line;
    }
    let mut most = f32::MIN;
    for st in stops.iter_mut().filter(|st| !st.0.is_nan()) {
        most = most.max(st.0);
        st.0 = most;
    }
    let mut i = 0;
    while i < n {
        if !stops[i].0.is_nan() {
            i += 1;
            continue;
        }
        let start = stops[i - 1].0;
        // The last stop has a place, so there's one.
        let j = (i..n).find(|&j| !stops[j].0.is_nan()).unwrap_or(n - 1);
        let end = stops[j].0;
        for (k, st) in stops[i..j].iter_mut().enumerate() {
            st.0 = start + (end - start) * (k + 1) as f32 / (j + 1 - i) as f32;
        }
        i = j;
    }
    let (first, last) = (stops[0].0, stops[n - 1].0);
    let span = last - first;
    if span < 0.01 {
        // All at one place: a repeating one is its colours' average; any
        // other, a sharp edge there.
        if g.repeating {
            let c = average(&stops);
            stops = vec![(0.0, c), (1.0, c)];
            return (shape, stops);
        }
    }
    let span = span.max(0.01);
    match shape {
        GradientShape::Linear { from, to } => {
            // Move the ends to the first stop and the last.
            let d = [(to[0] - from[0]) / line.max(0.01), (to[1] - from[1]) / line.max(0.01)];
            let d = if line > 0.0 { d } else { [0.0, 1.0] };
            let start = [from[0] + d[0] * first, from[1] + d[1] * first];
            let end = [start[0] + d[0] * span, start[1] + d[1] * span];
            for st in &mut stops {
                st.0 = ((st.0 - first) / span).clamp(0.0, 1.0);
            }
            (GradientShape::Linear { from: start, to: end }, stops)
        }
        GradientShape::Radial { center, radii } => {
            // The centre must stay offset 0: scale the ellipse to the last
            // stop (or, repeating, to one repeat, turned to start there).
            let k = radii[1] / radii[0];
            let r = if g.repeating {
                let phase = first.rem_euclid(span);
                for st in &mut stops {
                    st.0 -= first;
                }
                stops = rotate(&stops, span, phase);
                span
            } else {
                if first < 0.0 {
                    // Cut the stops before the centre, keeping its colour.
                    let c = color_at(&stops, 0.0);
                    stops.retain(|st| st.0 > 0.0);
                    stops.insert(0, (0.0, c));
                }
                last.max(0.01)
            };
            for st in &mut stops {
                st.0 = (st.0 / r).clamp(0.0, 1.0);
            }
            if stops.len() < 2 {
                stops.push((1.0, stops[0].1));
            }
            (GradientShape::Radial { center, radii: [r, (r * k).max(0.01)] }, stops)
        }
    }
}

/// The colour of `stops` (in order) at `t`, interpolated as CSS does, with
/// alpha premultiplied.
fn color_at(stops: &[(f32, Rgba)], t: f32) -> Rgba {
    let i = stops.iter().position(|st| st.0 > t).unwrap_or(stops.len());
    if i == 0 {
        return stops[0].1;
    }
    if i == stops.len() {
        return stops[i - 1].1;
    }
    let ((a, ca), (b, cb)) = (stops[i - 1], stops[i]);
    mix(ca, cb, if b > a { (t - a) / (b - a) } else { 1.0 })
}

/// `a` and `b` mixed, `t` of the way to `b`, with alpha premultiplied.
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let (pa, pb) = (a.0[3] as f32 / 255.0, b.0[3] as f32 / 255.0);
    let alpha = pa + (pb - pa) * t;
    let mut out = [0u8; 4];
    for (i, o) in out.iter_mut().take(3).enumerate() {
        let v = a.0[i] as f32 * pa + (b.0[i] as f32 * pb - a.0[i] as f32 * pa) * t;
        *o = if alpha > 0.0 { (v / alpha).round().clamp(0.0, 255.0) as u8 } else { 0 };
    }
    out[3] = (alpha * 255.0).round() as u8;
    Rgba(out)
}

/// The average colour of a gradient's stops, weighted by the room each
/// part between them takes (all alike, when they take none).
fn average(stops: &[(f32, Rgba)]) -> Rgba {
    let mut c = stops[0].1;
    for (i, st) in stops.iter().enumerate().skip(1) {
        c = mix(c, st.1, 1.0 / (i + 1) as f32);
    }
    c
}

/// One repeat of `stops` (from 0 to `span`) as it looks from `phase` into
/// it: the part from `span - phase` on comes first.
fn rotate(stops: &[(f32, Rgba)], span: f32, phase: f32) -> Vec<(f32, Rgba)> {
    let cut = span - phase;
    let edge = color_at(stops, cut);
    let mut out = vec![(0.0, edge)];
    out.extend(stops.iter().filter(|st| st.0 > cut).map(|st| (st.0 - cut, st.1)));
    out.extend(stops.iter().filter(|st| st.0 < cut).map(|st| (st.0 + phase, st.1)));
    out.push((span, edge));
    out
}

/// Fades paints laid out at full opacity.
fn fade_all(paints: &mut [Paint], opacity: f32) {
    for p in paints {
        match p {
            Paint::Fill { color, .. }
            | Paint::Line { color, .. }
            | Paint::Text { color, .. }
            | Paint::Shadow { color, .. } => *color = faded(*color, opacity),
            Paint::Border { colors, .. } => *colors = colors.map(|c| faded(c, opacity)),
            Paint::Gradient { stops, .. } => stops.iter_mut().for_each(|(_, c)| *c = faded(*c, opacity)),
            Paint::Image { opacity: o, .. } | Paint::Background { opacity: o, .. } => *o *= opacity,
            Paint::Clip { .. } | Paint::EndClip => {}
        }
    }
}

fn alpha(mut n: usize) -> String {
    let mut s = Vec::new();
    while n > 0 {
        n -= 1;
        s.push((b'a' + (n % 26) as u8) as char);
        n /= 26;
    }
    s.iter().rev().collect()
}

fn roman(mut n: usize) -> String {
    if n == 0 || n >= 4000 {
        return n.to_string();
    }
    let mut s = String::new();
    for (v, r) in [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ] {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// A box's (`min-height`, `max-height`) content heights. Lengths only: a
/// percentage of a containing block whose height is its content's is no
/// limit, as in a browser. `edges` are its padding and borders above and
/// below, which `box-sizing: border-box` limits take in.
fn height_limits(s: &Style, edges: f32) -> (f32, f32) {
    let lo = match s.min_height {
        Length::Px(_) => content_size(s, s.min_height, 0.0, edges),
        _ => 0.0,
    };
    let hi = match s.max_height {
        Length::Px(_) => content_size(s, s.max_height, 0.0, edges),
        _ => f32::INFINITY,
    };
    (lo, hi)
}

/// Where a picture of `natural` size goes in its content box `inner`, for
/// `object-fit: fit`, placed by `object-position` `at` (a percentage of the
/// room left over, or a length from the left or top).
fn object_fit(fit: ObjectFit, natural: (f32, f32), inner: Rect, at: [Length; 2]) -> Rect {
    let (nw, nh) = natural;
    let contain = (inner.w / nw).min(inner.h / nh);
    let k = match fit {
        ObjectFit::Contain => contain,
        ObjectFit::Cover => (inner.w / nw).max(inner.h / nh),
        ObjectFit::None => 1.0,
        ObjectFit::ScaleDown => contain.min(1.0),
    };
    let (w, h) = ((nw * k).clamp(0.0, MAX_LENGTH), (nh * k).clamp(0.0, MAX_LENGTH));
    let place = |l: Length, room: f32| match l {
        Length::Px(p) => p,
        Length::Percent(p) => room * p / 100.0,
        Length::Calc(c) => c.of(room),
        Length::Auto => room / 2.0,
    };
    Rect { x: inner.x + place(at[0], inner.w - w), y: inner.y + place(at[1], inner.h - h), w, h }
}

/// A picture's height for each unit of its width, from its own size
/// (`natural`) once it's here, or else its width and height attributes.
fn ratio_of(natural: Option<(f32, f32)>, img: &Image) -> Option<f32> {
    natural.filter(|n| n.0 > 0.0 && n.1 > 0.0).map(|n| n.1 / n.0).or(match (img.width, img.height) {
        (Some(w), Some(h)) if w > 0 => Some(h as f32 / w as f32),
        _ => None,
    })
}

/// The limits a tree is checked against where its embedder's aren't known:
/// its profile's, with whatever drawings the embedder asked for.
fn check_limits(doc: &Doc) -> crate::Limits {
    crate::Limits { inline_svg: usize::MAX, ..crate::Limits::of(doc.profile) }
}

#[cfg(test)]
mod tests {
    /// Corners keep their radii to a sixteenth of a pixel, at most
    /// `Corners::MOST`; a corner with no radius either way is square.
    #[test]
    fn corners_keep_radii_to_a_sixteenth_of_a_pixel() {
        use super::Corners;
        let c = Corners::new([[10.03, 4.5], [0.0, 8.0], [1e9, 2.0], [-3.0, 5.0]]);
        assert_eq!(c.get(), [[10.0, 4.5], [0.0, 0.0], [Corners::MOST, 2.0], [0.0, 0.0]]);
        assert!(!c.is_square());
        assert!(Corners::new([[0.0, 5.0]; 4]).is_square());
        assert_eq!(Corners::new([[0.0, 5.0]; 4]), Corners::SQUARE);
        assert_eq!(std::mem::size_of::<Corners>(), 16);
    }

    #[test]
    fn corners_fit_a_box_their_size_and_shrink_in_a_smaller_one() {
        use super::Corners;
        let c = Corners::new([[10.0, 4.0], [6.0, 8.0], [2.0, 12.0], [20.0, 3.0]]);
        // Across: 10 + 6 on top, 20 + 2 below; down: 4 + 3 left, 8 + 12 right.
        assert_eq!(c.fits(), [22.0, 20.0]);
        assert_eq!(c.fitted(22.0, 20.0), c);
        assert_ne!(c.fitted(21.0, 20.0), c);
        assert_ne!(c.fitted(22.0, 19.0), c);
        assert_eq!(Corners::SQUARE.fits(), [0.0, 0.0]);
    }

    /// The quick levels (see `simple_levels`) are the whole algorithm's,
    /// wherever they're used, for text built from letters of both
    /// directions, spaces, punctuation, marks, brackets and digits.
    #[test]
    fn right_to_left_text_is_found_by_its_bytes() {
        let rtl = |c: char| {
            matches!(c,
                '\u{590}'..='\u{8FF}'
                | '\u{FB1D}'..='\u{FDFF}'
                | '\u{FE70}'..='\u{FEFF}'
                | '\u{10800}'..='\u{10FFF}'
                | '\u{1E800}'..='\u{1EFFF}'
                | '\u{200F}' | '\u{202B}' | '\u{202E}' | '\u{2067}')
        };
        for c in (0..=0x10FFFu32).filter_map(char::from_u32) {
            // Alone, among other text, and across a 32-byte chunk's end.
            let across = format!("{}\u{201C}{c}", "a".repeat(30));
            for text in [format!("{c}"), format!("ab {c} cd"), format!("\u{201C}{c}"), across] {
                assert_eq!(super::has_rtl(&text), rtl(c), "{c:?} in {text:?}");
            }
        }
    }

    #[test]
    fn simple_bidi_levels_are_the_full_algorithms() {
        use super::{EDGE, Quick};
        let alphabet = [
            'a', 'b', 'א', 'ב', 'ا', 'ب', ' ', ' ', ' ', '.', ',', '!', '-', '+', '%', '\u{300}', '(', ')',
            '1', '2', '٣', '\u{FFFC}', '"', '\u{AD}',
        ];
        // Levels by byte where the quick way covers `text`, each character's
        // at its first byte.
        let quick = |text: &str, rtl: bool| -> Option<Vec<u8>> {
            let mut out = vec![EDGE; text.len()];
            let mut q = Quick::new(rtl);
            text.char_indices().all(|(i, c)| q.push(i, c, &mut out)).then(|| {
                q.finish(&mut out);
                out
            })
        };
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut covered = 0;
        for _ in 0..20_000 {
            let mut text = String::new();
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            for _ in 0..(seed % 16) {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                text.push(alphabet[(seed >> 33) as usize % alphabet.len()]);
            }
            for rtl in [false, true] {
                if let Some(out) = quick(&text, rtl) {
                    covered += 1;
                    let level = if rtl { unicode_bidi::Level::rtl() } else { unicode_bidi::Level::ltr() };
                    let info = unicode_bidi::ParagraphBidiInfo::new(&text, Some(level));
                    for (i, _) in text.char_indices() {
                        assert_eq!(out[i], info.levels[i].number(), "{text:?} rtl {rtl} at {i}");
                    }
                }
            }
        }
        assert!(covered > 10_000, "the quick way covers most text: {covered}");
        // Text like most mail's takes it, numbers and all.
        for (text, rtl) in
            [("مرحبا بكم من فريقنا 0", true), ("abc 12 שלום עולם!", false), ("שלום, world.", true)]
        {
            assert!(quick(text, rtl).is_some(), "{text}");
        }
        // The classes it knows without the table are the table's.
        for c in ('\0'..='\u{7F}').chain('\u{5D0}'..='\u{5EA}').chain('\u{620}'..='\u{64A}') {
            assert_eq!(super::class_of(c), unicode_bidi::bidi_class(c), "{c:?}");
        }
    }

    use super::*;

    #[test]
    fn list_counters() {
        assert_eq!(alpha(1), "a");
        assert_eq!(alpha(27), "aa");
        assert_eq!(roman(14), "xiv");
        assert_eq!(roman(1999), "mcmxcix");
    }

    #[test]
    fn ascii_words_break_as_unicode_says() {
        use super::{breaks_inside, may_break_inside};
        // Every three printable characters, one letter and one digit
        // standing for them all, but for the breaks Chrome doesn't have.
        let chars: Vec<u8> =
            (b'!'..=b'~').filter(|c| !c.is_ascii_alphanumeric() || b"a1".contains(c)).collect();
        let mut out = Vec::new();
        for i in 0..chars.len().pow(3) {
            let n = chars.len();
            let bytes = [chars[i / n / n], chars[i / n % n], chars[i % n]];
            let word = str::from_utf8(&bytes).unwrap();
            breaks_inside(word, &mut out);
            let unicode: Vec<usize> = unicode_linebreak::linebreaks(word)
                .map(|(at, _)| at)
                .filter(|&at| at < 3 && !b"!|}".contains(&bytes[at - 1]))
                .collect();
            assert_eq!(out, unicode, "{word}");
            assert_eq!(may_break_inside(word), !out.is_empty(), "{word}");
        }
    }

    #[test]
    fn letters_and_quotes_never_break_a_word() {
        // Every such character, between any two that aren't looked at either.
        let quiet: Vec<char> = (b'!'..=b'~')
            .filter(|&b| !BEFORE_BREAK[b as usize])
            .map(char::from)
            .chain("éשبж’“\u{a0}".chars())
            .collect();
        for c in ('\u{80}'..='\u{ffff}').filter(|&c| never_breaks(c)) {
            for a in &quiet {
                for b in &quiet {
                    let word: String = [*a, c, *b].iter().collect();
                    let mut out = Vec::new();
                    breaks_inside(&word, &mut out);
                    assert!(out.is_empty() && !may_break_inside(&word), "{word}: {out:?}");
                }
            }
        }
    }

    #[test]
    fn shrinking_columns_leaves_none_below_its_minimum() {
        // Fuzzing found rounding take a hair more than an empty column had,
        // leaving it a little less than no width (#730).
        let columns = Columns {
            min: vec![0.0, 0.0, 30.0],
            max: vec![0.0, 0.0, 30.0],
            fixed: vec![None; 3],
            pct: vec![Some(40.0), Some(40.0), None],
        };
        for avail in (0..2000).map(|i| i as f32 * 0.37) {
            let w = share_columns(&columns, 3, avail);
            for (i, w) in w.iter().enumerate() {
                assert!(*w >= columns.min[i], "column {i} {w} at {avail}");
            }
        }
    }

    #[test]
    fn margins_collapse_as_css_does() {
        assert_eq!(collapse(10.0, 20.0), 20.0);
        assert_eq!(collapse(-5.0, 20.0), 15.0);
        assert_eq!(collapse(-5.0, -8.0), -8.0);
    }
}
