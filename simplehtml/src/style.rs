//! Computed styles: the properties the renderer understands, their values
//! after the cascade, and how one declaration changes them.
//!
//! Values are resolved as far as they can be without a layout: `em`, `rem`
//! and `pt` become pixels, keywords become enums, colours become RGBA.
//! Percentages stay percentages, since they depend on the width laid out at.
//! Anything the renderer doesn't support is ignored, never guessed at.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::color::{self, Rgba};
use crate::css::split_number;
use crate::values;

/// Lengths past this many pixels are clamped: nothing in a message needs more,
/// and it keeps layout arithmetic finite.
pub const MAX_LENGTH: f32 = 10_000.0;
/// The smallest font size, in CSS pixels: smaller ones are raised to it. A size
/// of exactly 0 stays 0, as in browsers: its text takes no room and isn't drawn
/// (email puts `font-size: 0` around side-by-side columns to close the gaps the
/// spaces between them would leave).
pub const MIN_FONT_SIZE: f32 = 6.0;
/// The largest font size, in CSS pixels: larger ones are lowered to it.
pub const MAX_FONT_SIZE: f32 = 96.0;

/// A length as a style holds it, before layout knows what it's a share of.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Length {
    /// `auto`, or what a field says it stands for instead.
    Auto,
    /// CSS pixels.
    Px(f32),
    /// A percentage, as written (50.0 is 50%), of a length layout knows.
    Percent(f32),
    /// A percentage and pixels together: `calc(100% - 20px)`,
    /// `min(100%, 600px)`.
    Calc(Calc),
}

/// A share of a length layout knows, plus pixels, held between two limits:
/// what `calc()`, `min()`, `max()` and `clamp()` come to when they have a
/// percentage.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Calc {
    /// The percentage, as written.
    pub percent: f32,
    /// CSS pixels added to it.
    pub px: f32,
    /// The least it comes to, in CSS pixels: `-MAX_LENGTH` for no limit.
    pub min: f32,
    /// The most it comes to, unless `min` is more: `MAX_LENGTH` for no limit.
    pub max: f32,
}

impl Calc {
    /// Pixels alone, within no limits.
    pub fn px(px: f32) -> Calc {
        Calc { percent: 0.0, px, min: -MAX_LENGTH, max: MAX_LENGTH }
    }

    /// What it comes to where the percentage is of `whole`.
    pub fn of(&self, whole: f32) -> f32 {
        (self.percent / 100.0 * whole + self.px).min(self.max).max(self.min)
    }

    /// Whether it's the same whatever the percentage is of.
    pub(crate) fn fixed(&self) -> bool {
        self.percent == 0.0
    }

    /// Whether it has a limit.
    pub(crate) fn limited(&self) -> bool {
        self.min > -MAX_LENGTH || self.max < MAX_LENGTH
    }

    fn nonnegative(self) -> Calc {
        Calc { min: self.min.max(0.0), ..self }
    }
}

/// `display`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Display {
    /// `none`: not laid out, nor anything in it.
    None,
    /// `block`, `flow-root`, and `grid` (laid out as blocks); `flex` too in untrusted documents.
    Block,
    /// `inline` (and `contents`).
    Inline,
    /// `inline-block` (and `inline-flex`, `inline-grid` and `inline-table`).
    InlineBlock,
    /// `list-item`: a block with a marker.
    ListItem,
    /// `table`.
    Table,
    /// `table-row-group`, `table-header-group` or `table-footer-group`.
    TableRowGroup,
    /// `table-row`.
    TableRow,
    /// `table-cell`.
    TableCell,
    /// `table-caption`.
    TableCaption,
    /// `table-column` or `table-column-group`.
    TableColumn,
    /// A flex container (`display: flex`), in first-party documents only:
    /// in untrusted ones it's a block, as before profiles. See [`Flex`].
    Flex,
}

/// Flexbox's properties, on a flex container (`display: flex`) and on its
/// items. Kept apart from the rest of [`Style`], and only where a first-party
/// page sets one, so untrusted documents' styles are as they were.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Flex {
    // The container's.
    /// `flex-direction`.
    pub direction: FlexDirection,
    /// `flex-wrap`: whether items wrap onto more lines (`wrap-reverse` too).
    pub wrap: bool,
    /// `justify-content`.
    pub justify: Justify,
    /// `align-items`.
    pub align_items: Align,
    /// `row-gap`, in CSS pixels.
    pub row_gap: f32,
    /// `column-gap`, in CSS pixels.
    pub column_gap: f32,
    // An item's.
    /// `flex-grow`: its share of the free space, from 0 to [`MAX_FLEX`].
    pub grow: f32,
    /// `flex-shrink`: its share of the overflow, from 0 to [`MAX_FLEX`].
    pub shrink: f32,
    /// `Auto` is `flex-basis: auto`: the item's width (or height), or its content's.
    pub basis: Length,
    /// `None` is `auto`: the container's `align-items`.
    pub align_self: Option<Align>,
}

impl Default for Flex {
    fn default() -> Flex {
        Flex {
            direction: FlexDirection::Row,
            wrap: false,
            justify: Justify::Start,
            align_items: Align::Stretch,
            row_gap: 0.0,
            column_gap: 0.0,
            grow: 0.0,
            shrink: 1.0,
            basis: Length::Auto,
            align_self: None,
        }
    }
}

/// `fill` on a drawing in the page.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum SvgFill {
    /// `currentColor`: the text colour.
    Current,
    /// Not filled.
    None,
    /// One colour.
    Color(Rgba),
}

/// What first-party pages get besides flexbox (#713): kept apart from the
/// rest of [`Style`] and made only where a first-party page sets one of
/// them, as [`Flex`] is, so untrusted documents' styles (and their size,
/// and the work of telling them apart) are as they were.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Extras {
    /// `box-shadow`, the first (topmost) first; at most [`MAX_SHADOWS`].
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub shadows: Vec<Shadow>,
    /// A `linear-gradient()` or `radial-gradient()` as `background-image`
    /// (its first layer), drawn over the background colour.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub gradient: Option<Gradient>,
    /// Whether the `background` shorthand that gave [`Extras::gradient`]
    /// gave no colour, so no background colour is drawn under it (the
    /// shorthand resets it to transparent). Kept apart from
    /// [`Style::background`] because untrusted content, which gets no
    /// gradients, keeps the colour, as a browser without them would.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub gradient_alone: bool,
    /// `aspect-ratio`, unless it's `auto`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub aspect_ratio: Option<AspectRatio>,
    /// `object-fit`, unless it's `fill`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub object_fit: Option<ObjectFit>,
    /// `object-position`, unless it's `50% 50%`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub object_position: Option<[Length; 2]>,
    /// `fill`, where a style gives one: what fills the shapes of a drawing
    /// in the page (`<svg>`). Kept for the drawing's own element only.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub fill: Option<SvgFill>,
    /// The colour a `mask-image` lets through: the box's background colour,
    /// which shows only where its background picture (the mask's, here) is
    /// opaque, and isn't drawn as a fill. An icon in the text's colour.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub mask: Option<Rgba>,
    /// `position`, unless it's `static`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub position: Option<Position>,
    /// `z-index`, unless it's `auto`: where a positioned box is drawn among
    /// the others, and what keeps those inside it together.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub z_index: Option<i32>,
    /// `top`, `right`, `bottom` and `left` (`inset`), unless all are `auto`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub inset: Option<[Length; 4]>,
    /// `display: grid` (or `inline-grid`): its children are laid out in
    /// [`Extras::grid`]'s tracks. (Its `display` is `block`, as an untrusted
    /// page has it.)
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub display_grid: bool,
    /// A grid container's tracks and how its items are aligned, if any are
    /// given.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub grid: Option<Box<GridTemplate>>,
    /// Where a grid item goes (`grid-column`, `grid-row`) and how it's
    /// aligned across its area (`justify-self`), if given.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub grid_place: Option<GridPlace>,
}

/// The most tracks a grid has across or down: more are left out.
pub const MAX_TRACKS: usize = 1000;

/// A grid track's size: its least and most, as `minmax()` gives them. A
/// plain size is both (`1fr` is `minmax(auto, 1fr)`).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Track {
    /// The least it may be: never [`Breadth::Fr`].
    pub min: Breadth,
    /// The most it may be.
    pub max: Breadth,
}

/// One end of a [`Track`]'s size.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Breadth {
    /// CSS pixels.
    Px(f32),
    /// A percentage of the grid's content box.
    Percent(f32),
    /// A share of the room left (`fr`): only ever a track's most.
    Fr(f32),
    /// As much as what's in it asks for.
    Auto,
    /// As narrow as what's in it can go.
    MinContent,
    /// As wide as what's in it is on one line.
    MaxContent,
}

impl Track {
    /// A track as wide as its content: `auto`.
    pub const AUTO: Track = Track { min: Breadth::Auto, max: Breadth::Auto };
}

/// A grid container's tracks (`grid-template-columns` and `-rows`, and
/// the implicit ones), and `justify-items`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct GridTemplate {
    /// The columns given, `repeat()`s written out; at most [`MAX_TRACKS`].
    pub columns: Vec<Track>,
    /// The rows given, the same way.
    pub rows: Vec<Track>,
    /// A `repeat(auto-fill, ...)` or `repeat(auto-fit, ...)` among the
    /// columns: repeated as often as fits.
    pub repeat_columns: Option<AutoRepeat>,
    /// The same among the rows: in a grid whose height isn't given, once.
    pub repeat_rows: Option<AutoRepeat>,
    /// `grid-auto-columns`: the size of columns past those given.
    pub auto_columns: Track,
    /// `grid-auto-rows`.
    pub auto_rows: Track,
    /// `justify-items`: how items sit across their areas.
    pub justify_items: Align,
    /// `grid-template-areas`: the named areas, at most [`MAX_AREAS`].
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub areas: Vec<GridArea>,
    /// The names given to lines among the columns (`[name] 1fr`): each
    /// name's first line.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub column_names: Vec<LineName>,
    /// The same among the rows.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub row_names: Vec<LineName>,
}

/// A grid line's name. `[NAME-start]` also names its line `NAME` for an
/// item's start, and `[NAME-end]` for its end, as an area's edges are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct LineName {
    /// The name.
    pub name: GridName,
    /// The line, from 1.
    pub line: u16,
    /// Which end of an item it's for: `Some(true)` its end only.
    pub end: Option<bool>,
}

/// The most areas and line names a grid has: more are left out.
pub const MAX_AREAS: usize = 64;

/// The name of a grid area or line, as a number that stands for it (names
/// that differ only in case are the same one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct GridName(pub u32);

impl GridName {
    /// The number that stands for `name`.
    pub fn of(name: &str) -> GridName {
        // FNV-1a.
        let mut h: u32 = 0x811c_9dc5;
        for b in name.bytes() {
            h = (h ^ b.to_ascii_lowercase() as u32).wrapping_mul(0x0100_0193);
        }
        GridName(h)
    }
}

/// A named area of a grid (`grid-template-areas`), between lines counted
/// from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct GridArea {
    /// Its name.
    pub name: GridName,
    /// The name `NAME-start`, of the lines it starts at.
    pub start: GridName,
    /// The name `NAME-end`, of the lines it ends at.
    pub end: GridName,
    /// Its first row line and the one after its last row.
    pub rows: [u16; 2],
    /// Its first column line and the one after its last column.
    pub columns: [u16; 2],
}

impl GridTemplate {
    /// How many columns and rows its areas take.
    pub fn areas_size(&self) -> (usize, usize) {
        let most = |of: fn(&GridArea) -> u16| {
            (self.areas.iter().map(of).max().unwrap_or(1) as usize).saturating_sub(1).min(MAX_AREAS)
        };
        (most(|a| a.columns[1]), most(|a| a.rows[1]))
    }

    /// The line `name` stands for at one end of an item (`end`) along the
    /// columns or the `rows`: an area's edge, or a line with that name.
    pub fn line(&self, name: GridName, rows: bool, end: bool) -> Option<u16> {
        let lines = |a: &GridArea| if rows { a.rows } else { a.columns };
        let area = self.areas.iter().find(|a| a.name == name).map(|a| lines(a)[end as usize]);
        let edge = || {
            self.areas
                .iter()
                .find_map(|a| (a.start == name).then(|| lines(a)[0]).or((a.end == name).then(|| lines(a)[1])))
        };
        let names = if rows { &self.row_names } else { &self.column_names };
        let named = |of: Option<bool>| names.iter().find(|n| n.name == name && n.end == of).map(|n| n.line);
        area.or_else(edge).or_else(|| named(Some(end))).or_else(|| named(None))
    }
}

impl Default for GridTemplate {
    fn default() -> GridTemplate {
        GridTemplate {
            columns: Vec::new(),
            rows: Vec::new(),
            repeat_columns: None,
            repeat_rows: None,
            auto_columns: Track::AUTO,
            auto_rows: Track::AUTO,
            justify_items: Align::Stretch,
            areas: Vec::new(),
            column_names: Vec::new(),
            row_names: Vec::new(),
        }
    }
}

/// Tracks repeated as many times as fit (`repeat(auto-fill, ...)`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct AutoRepeat {
    /// `auto-fit`: repeats no item is in take no room.
    pub fit: bool,
    /// Where they go among the tracks given: before the track at this index.
    pub at: u16,
    /// The tracks repeated.
    pub tracks: Vec<Track>,
}

/// Where a grid item goes: its column's and row's start and end lines,
/// and `justify-self`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct GridPlace {
    /// `grid-column-start` and `-end`.
    pub column: [GridLine; 2],
    /// `grid-row-start` and `-end`.
    pub row: [GridLine; 2],
    /// `justify-self`, unless it's `auto` (the container's `justify-items`).
    pub justify_self: Option<Align>,
}

/// One edge of a grid item's area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum GridLine {
    /// Placed for it.
    #[default]
    Auto,
    /// A line by number, from 1; a negative one counts back from the end
    /// of the tracks given. Never 0; within [`MAX_TRACKS`] either way.
    Line(i16),
    /// So many tracks from the other edge: at least 1, at most [`MAX_TRACKS`].
    Span(u16),
    /// An area's edge, or a line by its name: see [`GridTemplate::line`].
    Named(GridName),
}

/// How a box is positioned (`position`), other than in the flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Position {
    /// Laid out in the flow, then moved by its offsets (`top`, `left`...).
    Relative,
    /// Out of the flow, placed by its offsets in its containing block: its
    /// nearest positioned ancestor's padding box, or the page.
    Absolute,
}

/// How a picture fits its box (`object-fit`), other than stretched to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ObjectFit {
    /// As big as it can be and still be whole: its shape kept.
    Contain,
    /// As small as it can be and still cover the box, cut to it.
    Cover,
    /// Its own size, cut to the box.
    None,
    /// `None` or `Contain`, whichever is smaller.
    ScaleDown,
}

/// A box's `aspect-ratio`: its width over its height, used for the side
/// that's `auto` (by `box-sizing`, of its content box or its border box).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct AspectRatio {
    /// Width over height, more than 0.
    pub ratio: f32,
    /// `auto` too: a picture keeps its own shape, once it's here.
    pub auto: bool,
}

/// The widest (and, as its inverse, the narrowest) `aspect-ratio`.
pub const MAX_ASPECT_RATIO: f32 = 10_000.0;

impl Extras {
    /// Whether it sets nothing: then a style has none.
    pub fn is_empty(&self) -> bool {
        *self == Extras::default()
    }
}

/// The most shadows a box has: more are left out.
pub const MAX_SHADOWS: usize = 8;

/// One of a box's `box-shadow`s.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Shadow {
    /// How far right of the box it is, in CSS pixels; may be negative.
    pub x: f32,
    /// How far down.
    pub y: f32,
    /// The blur radius, in CSS pixels: the shadow's edge fades over twice
    /// this, half outside where it would be unblurred and half inside.
    pub blur: f32,
    /// How much bigger than the box it is (smaller, if negative).
    pub spread: f32,
    /// `None` is `currentcolor` until the style is finished.
    pub color: Option<Rgba>,
    /// `inset`: drawn inside the padding box, not outside the border box.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "std::ops::Not::not"))]
    pub inset: bool,
}

/// The most colour stops a gradient has: more are left out.
pub const MAX_STOPS: usize = 16;

/// A gradient, as `linear-gradient()` or `radial-gradient()` gives it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Gradient {
    /// Which way it goes, and what shape it is.
    pub kind: GradientKind,
    /// Its colour stops, in order: at least two, at most [`MAX_STOPS`].
    pub stops: Vec<ColorStop>,
    /// `repeating-linear-gradient()` and `repeating-radial-gradient()`:
    /// the stops repeat past the last one.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "std::ops::Not::not"))]
    pub repeating: bool,
}

/// What sort of gradient a [`Gradient`] is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum GradientKind {
    /// Along a line through the box's centre at `angle` degrees: 0 goes up,
    /// 90 to the right, 180 (the default) down.
    Linear {
        /// The angle, from 0 to 360.
        angle: f32,
    },
    /// Towards a corner (`to top right`): the angle that depends on the
    /// box's shape, so that the line at the middle joins the other two
    /// corners.
    Corner {
        /// To a right corner, or a left one.
        right: bool,
        /// To a bottom corner, or a top one.
        bottom: bool,
    },
    /// Out from a point as circles or ellipses.
    Radial {
        /// A circle, or an ellipse with the box's proportions.
        circle: bool,
        /// How big the ending shape is.
        size: RadialSize,
        /// The centre, across and down from the padding box's top left: a
        /// percentage is of the box's width (or height).
        at: [Length; 2],
    },
}

/// How big a radial gradient's ending shape is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum RadialSize {
    /// Meets the side of the box nearest the centre.
    ClosestSide,
    /// Meets the side farthest from it.
    FarthestSide,
    /// Meets the corner nearest.
    ClosestCorner,
    /// Meets the corner farthest (the default).
    FarthestCorner,
    /// Given: its radius across and down (the same for a circle).
    Given(Length, Length),
}

/// One colour stop of a gradient.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ColorStop {
    /// Its colour.
    pub color: Rgba,
    /// Where along the gradient it is, if the page says: a percentage is of
    /// the gradient's length. Stops without one are spread out evenly
    /// between their neighbours.
    pub at: Option<Length>,
}

/// `flex-direction`: which way a flex container's items go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum FlexDirection {
    /// Side by side, in order.
    Row,
    /// Side by side, in reverse order.
    RowReverse,
    /// Stacked, in order.
    Column,
    /// Stacked, in reverse order.
    ColumnReverse,
}

/// `justify-content`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Justify {
    /// Packed at the start.
    Start,
    /// Packed at the end.
    End,
    /// Packed in the middle.
    Center,
    /// Spread out, the first and last at the edges.
    SpaceBetween,
    /// Spread out, half a gap at each edge.
    SpaceAround,
    /// Spread out, a whole gap at each edge.
    SpaceEvenly,
}

/// `align-items` and `align-self`. `baseline` is taken as `flex-start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Align {
    /// Stretched across the line.
    Stretch,
    /// At the start.
    Start,
    /// At the end.
    End,
    /// In the middle.
    Center,
}

/// A typeface, from `font-family`: the first one named that there's a face for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Family {
    /// A sans-serif face; also what a list of unknown faces gets.
    Sans,
    /// A serif face.
    Serif,
    /// A monospace face.
    Mono,
    // The faces email names most, each drawn with a built-in font whose glyphs
    // are as wide as the named one's, so lines break and columns fit as the
    // sender saw them. Added after version 1 of the tree format, at the end.
    /// Arial or Helvetica (drawn with Liberation Sans).
    Arial,
    /// Times or Times New Roman (Liberation Serif).
    Times,
    /// Courier or Courier New (Liberation Mono).
    Courier,
    /// Georgia (Gelasio).
    Georgia,
    /// Calibri (Carlito).
    Calibri,
    /// Cambria (Caladea).
    Cambria,
}

/// `line-height`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum LineHeight {
    /// `normal`: what the font asks for (`Measure::normal_line_height`).
    Normal,
    /// CSS pixels.
    Px(f32),
    /// A multiple of the font size.
    Factor(f32),
}

/// `text-align`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum TextAlign {
    /// `start` (or `end`): left, or right in right-to-left text.
    Start,
    /// `left`.
    Left,
    /// `right`.
    Right,
    /// `center`.
    Center,
    /// `justify`.
    Justify,
}

/// `vertical-align`, of an inline box or a table cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum VerticalAlign {
    /// `baseline`.
    Baseline,
    /// `top` (or `text-top`).
    Top,
    /// `middle`.
    Middle,
    /// `bottom` (or `text-bottom`).
    Bottom,
    /// `sub`: lowered, as a subscript.
    Sub,
    /// `super`: raised, as a superscript.
    Super,
}

/// How a text decoration's lines are drawn (`text-decoration-style`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum DecorationStyle {
    /// One line.
    Solid,
    /// Two lines.
    Double,
    /// Dots.
    Dotted,
    /// Dashes.
    Dashed,
    /// Drawn as a solid line: a wave is a curve layout's paints don't have.
    Wavy,
}

/// What a line too wide for a box that clips its overflow shows at its end
/// (`text-overflow`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum TextOverflow {
    /// Cut off at the box's edge.
    Clip,
    /// Ended with "…" where it fits.
    Ellipsis,
}

/// `text-transform`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum TextTransform {
    /// As written.
    None,
    /// Upper case.
    Uppercase,
    /// Lower case.
    Lowercase,
    /// Each word's first letter in upper case.
    Capitalize,
}

/// `white-space`: whether spaces collapse and lines wrap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum WhiteSpace {
    /// Spaces collapse; lines wrap.
    Normal,
    /// Spaces collapse; lines don't wrap.
    NoWrap,
    /// Spaces and line breaks kept; lines don't wrap.
    Pre,
    /// Spaces and line breaks kept; lines wrap (`break-spaces` too).
    PreWrap,
    /// Spaces collapse, line breaks kept; lines wrap.
    PreLine,
}

/// Where a word too long for its line may break (`overflow-wrap`, or
/// `word-wrap`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum OverflowWrap {
    /// Never: it overflows its line.
    Normal,
    /// Between any two letters, when it doesn't fit on a line of its own.
    BreakWord,
    /// The same, and its narrowest is one letter, so a box that shrinks to
    /// fit its content can be that narrow.
    Anywhere,
}

/// Which side a box floats to (`float`), or which floats a box goes below
/// (`clear`): `Both` is only a clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Side {
    /// Neither.
    None,
    /// The left.
    Left,
    /// The right.
    Right,
    /// Both sides (only for `clear`).
    Both,
}

/// `background-size`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum BackgroundSize {
    /// The picture's own size.
    Auto,
    /// As small as covers the box.
    Cover,
    /// As large as fits in it.
    Contain,
    /// A width and height, either `Auto` (from the other, by the picture's
    /// proportions).
    Size(Length, Length),
}

/// `list-style-type`: a list item's marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ListStyle {
    /// No marker.
    None,
    /// A filled circle.
    Disc,
    /// A hollow circle.
    Circle,
    /// A filled square.
    Square,
    /// 1., 2., 3.
    Decimal,
    /// a., b., c.
    LowerAlpha,
    /// A., B., C.
    UpperAlpha,
    /// i., ii., iii.
    LowerRoman,
    /// I., II., III.
    UpperRoman,
}

/// A border's `border-style`: `double`, `groove`, `ridge`, `inset` and `outset` are drawn `Solid`, `hidden` is `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum BorderStyle {
    /// No border.
    None,
    /// One line.
    Solid,
    /// Dashes.
    Dashed,
    /// Dots.
    Dotted,
}

/// One side's border.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Border {
    /// `border-width`, in CSS pixels, from 0 to [`MAX_BORDER`].
    pub width: f32,
    /// `border-style`.
    pub style: BorderStyle,
    /// `None` is `currentcolor` until the style is finished.
    pub color: Option<Rgba>,
}

impl Border {
    /// No border: CSS's initial `medium none` (3 pixels, not drawn).
    pub const NONE: Border = Border { width: 3.0, style: BorderStyle::None, color: None };

    /// The width that's drawn: none when the style is none.
    pub fn used_width(&self) -> f32 {
        if self.style == BorderStyle::None { 0.0 } else { self.width }
    }
}

/// Sides in CSS order: top, right, bottom, left.
pub type Sides<T> = [T; 4];

/// Each corner's radius, across and down: top-left, top-right,
/// bottom-right, bottom-left (CSS's order). Each is in CSS pixels or a
/// percentage of the border box (of its width across, its height down),
/// and never `Auto` or negative. Square corners, most boxes', keep
/// nothing, and styles share one copy of the rest, so a style is no bigger
/// for them: normalize copies and compares styles all the time.
#[derive(Clone, Default, PartialEq)]
pub struct Radii(Option<std::sync::Arc<Rounded>>);

/// A rounded box's radii, and, when all are in pixels (most pages'), their
/// [`Corners`](crate::layout::Corners) ready made: layout then only checks
/// they fit, every time it lays the box out, instead of making them anew.
#[derive(PartialEq)]
struct Rounded {
    lengths: [[Length; 2]; 4],
    /// The corners, and the smallest box (wide, tall) they fit as they are.
    px: Option<(crate::layout::Corners, [f32; 2])>,
}

/// Short: normalize keys styles by their `Debug` text (`Builder::intern`),
/// so a corner's eight lengths printed in full would cost every rounded
/// box's style. Square is `square`, eight alike one length, else all eight;
/// no two radii print alike.
impl std::fmt::Debug for Radii {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            None => f.write_str("square"),
            Some(r) if r.lengths.iter().flatten().all(|l| l == &r.lengths[0][0]) => {
                write!(f, "{:?}", r.lengths[0][0])
            }
            Some(r) => write!(f, "{:?}", r.lengths),
        }
    }
}

impl Radii {
    /// Four square corners.
    pub const SQUARE: Radii = Radii(None);

    /// These radii.
    pub fn new(r: [[Length; 2]; 4]) -> Radii {
        thread_local! {
            static RECENT: std::cell::RefCell<crate::recent::Recent<Rounded>> =
                const { std::cell::RefCell::new(crate::recent::Recent::new()) };
        }
        let square = r.iter().flatten().all(|l| *l == Length::Px(0.0));
        Radii((!square).then(|| {
            let px = |l: Length| match l {
                Length::Px(v) => Some(v),
                _ => None,
            };
            let px = r.iter().flatten().all(|l| px(*l).is_some()).then(|| {
                let c = crate::layout::Corners::new(r.map(|c| c.map(|l| px(l).unwrap_or(0.0))));
                let fits = c.fits();
                (c, fits)
            });
            crate::recent::share(&RECENT, Rounded { lengths: r, px })
        }))
    }

    /// The radii as [`Corners`](crate::layout::Corners), when all are in
    /// pixels: what a box of any size has before they're fitted to it.
    /// With them, the smallest box (wide, tall) they fit as they are.
    pub(crate) fn px(&self) -> Option<&(crate::layout::Corners, [f32; 2])> {
        self.0.as_ref()?.px.as_ref()
    }

    /// The same radius, across and down, at every corner.
    pub fn each(r: Length) -> Radii {
        Radii::new([[r; 2]; 4])
    }

    /// The radii, `0px` for a square corner.
    pub fn get(&self) -> [[Length; 2]; 4] {
        self.0.as_ref().map_or([[Length::Px(0.0); 2]; 4], |r| r.lengths)
    }

    /// Corner `i`'s radii, across and down.
    pub fn corner(&self, i: usize) -> [Length; 2] {
        self.get()[i]
    }

    /// The same with corner `i`'s radii (across and down) set.
    pub fn with_corner(&self, i: usize, r: [Length; 2]) -> Radii {
        let mut all = self.get();
        all[i] = r;
        Radii::new(all)
    }
}

/// Serialized with only what differs from [`Style::default`]: a document has
/// thousands of styles, most of them mostly initial values.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Style {
    /// `display`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::display"))]
    pub display: Display,
    /// `color`: the text's colour.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::color"))]
    pub color: Rgba,
    /// `background-color`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::background"))]
    pub background: Rgba,
    /// A `background-image` in this band. The picture itself is the box's
    /// first child: an image node marked as its background.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::background_image"))]
    pub background_image: bool,
    /// `background-size`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::background_size"))]
    pub background_size: BackgroundSize,
    /// Across and down, from the padding box's top left: a percentage puts
    /// that point of the picture at that point of the box.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::background_position"))]
    pub background_position: [Length; 2],
    /// Repeated across, and down.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::background_repeat"))]
    pub background_repeat: [bool; 2],
    /// `font-family`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::family"))]
    pub family: Family,
    /// `font-size`, in CSS pixels: 0, or from [`MIN_FONT_SIZE`] to [`MAX_FONT_SIZE`].
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::font_size"))]
    pub font_size: f32,
    /// `font-weight`: 1 to 1000, 400 normal and 700 bold.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::font_weight"))]
    pub font_weight: u16,
    /// `font-style: italic` (or `oblique`).
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::italic"))]
    pub italic: bool,
    /// `line-height`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::line_height"))]
    pub line_height: LineHeight,
    /// `letter-spacing`, in CSS pixels: added between letters; may be negative.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::letter_spacing"))]
    pub letter_spacing: f32,
    /// `word-spacing`, in CSS pixels: added to each space; may be negative.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::word_spacing"))]
    pub word_spacing: f32,
    /// `text-align`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::text_align"))]
    pub text_align: TextAlign,
    /// `vertical-align`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::vertical_align"))]
    pub vertical_align: VerticalAlign,
    /// `text-decoration-line`: `underline`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::underline"))]
    pub underline: bool,
    /// `text-decoration-line`: `line-through`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::line_through"))]
    pub line_through: bool,
    /// `text-decoration-line`: `overline`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::overline"))]
    pub overline: bool,
    /// The decoration lines' colour; `None` is the text's own (`currentcolor`).
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::decoration_color"))]
    pub decoration_color: Option<Rgba>,
    /// `text-decoration-style`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::decoration_style"))]
    pub decoration_style: DecorationStyle,
    /// `text-transform`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::text_transform"))]
    pub text_transform: TextTransform,
    /// Not inherited: it applies to the lines of the box that sets it, with
    /// `overflow_hidden` (#804).
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::text_overflow"))]
    pub text_overflow: TextOverflow,
    /// `white-space`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::white_space"))]
    pub white_space: WhiteSpace,
    /// Break-word to begin with, not CSS's `normal`: mail clients set it on
    /// a message (Apple Mail does), as one long address would otherwise
    /// make a whole email wider than its pane.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::overflow_wrap"))]
    pub overflow_wrap: OverflowWrap,
    /// `word-break: break-all`: a line breaks between any two letters, to
    /// fill it.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::break_all"))]
    pub break_all: bool,
    /// `text-indent`: how far a block's first line is indented.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::text_indent"))]
    pub text_indent: Length,
    /// `margin`: top, right, bottom, left. `Auto` is `auto`; may be negative.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::margin"))]
    pub margin: Sides<Length>,
    /// `padding`: top, right, bottom, left; never negative, never `Auto`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::padding"))]
    pub padding: Sides<Length>,
    /// `border`: top, right, bottom, left.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::border"))]
    pub border: Sides<Border>,
    /// `border-radius` and its longhands: each corner's radius across and
    /// down (see [`Radii`]), so `50%` makes a box that isn't square an
    /// ellipse, and `0 0 8px 8px` rounds only the bottom.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "initial::border_radius", with = "radius_format")
    )]
    pub border_radius: Radii,
    /// `width`: of the content box. `Auto` is `auto`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::width"))]
    pub width: Length,
    /// `height`: of the content box. `Auto` is `auto`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::height"))]
    pub height: Length,
    /// `min-width`. `Auto` is `0`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::min_width"))]
    pub min_width: Length,
    /// `Auto` is `none`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::max_width"))]
    pub max_width: Length,
    /// `Auto` is `0`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::min_height"))]
    pub min_height: Length,
    /// `Auto` is `none`. With `overflow: hidden`, `max-height: 0` hides an
    /// email's preheader.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::max_height"))]
    pub max_height: Length,
    /// `list-style-type`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::list_style"))]
    pub list_style: ListStyle,
    /// `visibility`: false for `hidden` (or `collapse`): laid out, but not drawn.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::visible"))]
    pub visible: bool,
    /// `overflow` (or `overflow-x`, `-y`) other than `visible`: its content is cut to the box.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::overflow_hidden"))]
    pub overflow_hidden: bool,
    /// `display: contents`: in a flex or grid container its children are
    /// the container's items and it makes no box. Elsewhere it's an inline.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "std::ops::Not::not"))]
    pub contents: bool,
    /// `float`: `None`, `Left` or `Right`. From HTML's `align` on a picture
    /// or a table too.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::float"))]
    pub float: Side,
    /// `clear`: which floats it goes below.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::clear"))]
    pub clear: Side,
    /// `opacity`, from 0 (unseen) to 1.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::opacity"))]
    pub opacity: f32,
    /// `border-collapse: collapse`: neighbouring cells share their borders.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::border_collapse"))]
    pub border_collapse: bool,
    /// `border-spacing`, in CSS pixels: the room between a table's cells.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::border_spacing"))]
    pub border_spacing: f32,
    /// `table-layout: fixed`: a table with a width sizes its columns from
    /// its `<col>`s and first row alone, not from what's in its cells.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::table_fixed"))]
    pub table_fixed: bool,
    /// `box-sizing: border-box`: `width`, `height` and their limits size the
    /// border box (padding and borders included), not the content box.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::border_box"))]
    pub border_box: bool,
    /// `direction: rtl`: right-to-left.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "initial::rtl"))]
    pub rtl: bool,
    /// Flexbox's properties, only where a first-party page sets one.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub flex: Option<Box<Flex>>,
    /// What else only first-party pages get, where one sets any of it.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub extras: Option<Box<Extras>>,
}

/// `Style::border_radius` as trees store it. When every corner's radii are
/// the same, one radius, as before corners could differ: CSS pixels as a
/// bare number, as version 1 of the format wrote them (so those trees load,
/// and write back the same), and a percentage as a [`Length`]. Otherwise
/// the four corners, each across and down, every radius stored that way.
#[cfg(feature = "serde")]
mod radius_format {
    use super::{Length, Radii};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Clone, Copy, Serialize, Deserialize)]
    #[serde(untagged)]
    enum One {
        Px(f32),
        Length(Length),
    }

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Same(One),
        Corners([[One; 2]; 4]),
    }

    fn one(l: Length) -> One {
        match l {
            Length::Px(px) => One::Px(px),
            other => One::Length(other),
        }
    }

    fn length(o: One) -> Length {
        match o {
            One::Px(px) => Length::Px(px),
            One::Length(l) => l,
        }
    }

    pub fn serialize<S: Serializer>(r: &Radii, s: S) -> Result<S::Ok, S::Error> {
        let r = r.get();
        let first = r[0][0];
        if r.iter().flatten().all(|&l| l == first) {
            Stored::Same(one(first))
        } else {
            Stored::Corners(r.map(|c| c.map(one)))
        }
        .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Radii, D::Error> {
        Ok(match Stored::deserialize(d)? {
            Stored::Same(o) => Radii::each(length(o)),
            Stored::Corners(c) => Radii::new(c.map(|c| c.map(length))),
        })
    }
}

/// Whether each of a style's fields has its initial value, to leave it out.
#[cfg(feature = "serde")]
mod initial {
    use super::*;

    fn style() -> &'static Style {
        static INITIAL: std::sync::OnceLock<Style> = std::sync::OnceLock::new();
        INITIAL.get_or_init(Style::default)
    }

    pub fn display(v: &Display) -> bool {
        *v == style().display
    }
    pub fn color(v: &Rgba) -> bool {
        *v == style().color
    }
    pub fn background(v: &Rgba) -> bool {
        *v == style().background
    }
    pub fn background_image(v: &bool) -> bool {
        *v == style().background_image
    }
    pub fn background_size(v: &BackgroundSize) -> bool {
        *v == style().background_size
    }
    pub fn background_position(v: &[Length; 2]) -> bool {
        *v == style().background_position
    }
    pub fn background_repeat(v: &[bool; 2]) -> bool {
        *v == style().background_repeat
    }
    pub fn family(v: &Family) -> bool {
        *v == style().family
    }
    pub fn font_size(v: &f32) -> bool {
        *v == style().font_size
    }
    pub fn font_weight(v: &u16) -> bool {
        *v == style().font_weight
    }
    pub fn italic(v: &bool) -> bool {
        *v == style().italic
    }
    pub fn line_height(v: &LineHeight) -> bool {
        *v == style().line_height
    }
    pub fn letter_spacing(v: &f32) -> bool {
        *v == style().letter_spacing
    }
    pub fn word_spacing(v: &f32) -> bool {
        *v == style().word_spacing
    }
    pub fn text_align(v: &TextAlign) -> bool {
        *v == style().text_align
    }
    pub fn vertical_align(v: &VerticalAlign) -> bool {
        *v == style().vertical_align
    }
    pub fn underline(v: &bool) -> bool {
        *v == style().underline
    }
    pub fn line_through(v: &bool) -> bool {
        *v == style().line_through
    }
    pub fn overline(v: &bool) -> bool {
        *v == style().overline
    }
    pub fn decoration_color(v: &Option<Rgba>) -> bool {
        *v == style().decoration_color
    }
    pub fn decoration_style(v: &DecorationStyle) -> bool {
        *v == style().decoration_style
    }
    pub fn text_overflow(v: &TextOverflow) -> bool {
        *v == style().text_overflow
    }
    pub fn text_transform(v: &TextTransform) -> bool {
        *v == style().text_transform
    }
    pub fn white_space(v: &WhiteSpace) -> bool {
        *v == style().white_space
    }
    pub fn overflow_wrap(v: &OverflowWrap) -> bool {
        *v == style().overflow_wrap
    }
    pub fn break_all(v: &bool) -> bool {
        *v == style().break_all
    }
    pub fn text_indent(v: &Length) -> bool {
        *v == style().text_indent
    }
    pub fn margin(v: &Sides<Length>) -> bool {
        *v == style().margin
    }
    pub fn padding(v: &Sides<Length>) -> bool {
        *v == style().padding
    }
    pub fn border(v: &Sides<Border>) -> bool {
        *v == style().border
    }
    pub fn border_radius(v: &Radii) -> bool {
        *v == style().border_radius
    }
    pub fn width(v: &Length) -> bool {
        *v == style().width
    }
    pub fn height(v: &Length) -> bool {
        *v == style().height
    }
    pub fn min_width(v: &Length) -> bool {
        *v == style().min_width
    }
    pub fn max_width(v: &Length) -> bool {
        *v == style().max_width
    }
    pub fn min_height(v: &Length) -> bool {
        *v == style().min_height
    }
    pub fn max_height(v: &Length) -> bool {
        *v == style().max_height
    }
    pub fn list_style(v: &ListStyle) -> bool {
        *v == style().list_style
    }
    pub fn visible(v: &bool) -> bool {
        *v == style().visible
    }
    pub fn overflow_hidden(v: &bool) -> bool {
        *v == style().overflow_hidden
    }
    pub fn float(v: &Side) -> bool {
        *v == style().float
    }
    pub fn clear(v: &Side) -> bool {
        *v == style().clear
    }
    pub fn opacity(v: &f32) -> bool {
        *v == style().opacity
    }
    pub fn border_collapse(v: &bool) -> bool {
        *v == style().border_collapse
    }
    pub fn border_spacing(v: &f32) -> bool {
        *v == style().border_spacing
    }
    pub fn table_fixed(v: &bool) -> bool {
        *v == style().table_fixed
    }
    pub fn border_box(v: &bool) -> bool {
        *v == style().border_box
    }
    pub fn rtl(v: &bool) -> bool {
        *v == style().rtl
    }
}

impl Default for Style {
    /// The root's style before any rule: CSS's initial values, with the
    /// browser's 16 px text.
    fn default() -> Style {
        Style {
            display: Display::Inline,
            color: Rgba::BLACK,
            background: Rgba::TRANSPARENT,
            background_image: false,
            background_size: BackgroundSize::Auto,
            background_position: [Length::Percent(0.0); 2],
            background_repeat: [true; 2],
            family: Family::Serif,
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            line_height: LineHeight::Normal,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            text_align: TextAlign::Start,
            vertical_align: VerticalAlign::Baseline,
            underline: false,
            line_through: false,
            overline: false,
            decoration_color: None,
            decoration_style: DecorationStyle::Solid,
            text_overflow: TextOverflow::Clip,
            text_transform: TextTransform::None,
            white_space: WhiteSpace::Normal,
            overflow_wrap: OverflowWrap::BreakWord,
            break_all: false,
            text_indent: Length::Px(0.0),
            margin: [Length::Px(0.0); 4],
            padding: [Length::Px(0.0); 4],
            border: [Border::NONE; 4],
            border_radius: Radii::SQUARE,
            width: Length::Auto,
            height: Length::Auto,
            min_width: Length::Auto,
            max_width: Length::Auto,
            min_height: Length::Auto,
            max_height: Length::Auto,
            list_style: ListStyle::Disc,
            visible: true,
            overflow_hidden: false,
            contents: false,
            float: Side::None,
            clear: Side::None,
            opacity: 1.0,
            border_collapse: false,
            border_spacing: 2.0,
            table_fixed: false,
            border_box: false,
            rtl: false,
            flex: None,
            extras: None,
        }
    }
}

/// The largest `flex-grow` or `flex-shrink`.
pub const MAX_FLEX: f32 = 1000.0;

/// The largest percentage a length may be, either way, as normalizing keeps it.
pub const MAX_PERCENT: f32 = 1000.0;

/// The thickest a border may be.
pub const MAX_BORDER: f32 = 100.0;

/// The largest shadow blur radius, in CSS pixels: wider ones are clamped,
/// as a painter's work grows with it.
pub const MAX_SHADOW_BLUR: f32 = 200.0;

/// The largest unitless `line-height`.
pub const MAX_LINE_FACTOR: f32 = 10.0;

impl Style {
    /// Feeds the fields that most often tell styles apart to `h`, for
    /// normalizing to find a style it has already kept without writing the
    /// style out. Not every field: styles with the same hash are told apart
    /// with `==`, so a field left out only puts more styles in a bucket.
    /// Floats go in as their bits, so a `-0` and a `0` in a field it reads
    /// land apart, as they did when styles were kept by their `Debug` text.
    pub(crate) fn hash_key<H: std::hash::Hasher>(&self, h: &mut H) {
        use std::hash::Hash;
        use std::mem::discriminant;
        fn length<H: std::hash::Hasher>(l: &Length, h: &mut H) {
            match *l {
                Length::Auto => h.write_u8(0),
                Length::Px(v) => {
                    h.write_u8(1);
                    h.write_u32(v.to_bits());
                }
                Length::Percent(v) => {
                    h.write_u8(2);
                    h.write_u32(v.to_bits());
                }
                Length::Calc(c) => {
                    h.write_u8(3);
                    [c.percent, c.px, c.min, c.max].iter().for_each(|v| h.write_u32(v.to_bits()));
                }
            }
        }
        discriminant(&self.display).hash(h);
        self.color.0.hash(h);
        self.background.0.hash(h);
        self.background_image.hash(h);
        discriminant(&self.family).hash(h);
        h.write_u32(self.font_size.to_bits());
        h.write_u16(self.font_weight);
        self.italic.hash(h);
        match self.line_height {
            LineHeight::Normal => h.write_u8(0),
            LineHeight::Px(v) => h.write_u32(v.to_bits() ^ 1),
            LineHeight::Factor(v) => h.write_u32(v.to_bits() ^ 2),
        }
        h.write_u32(self.letter_spacing.to_bits());
        h.write_u32(self.word_spacing.to_bits());
        discriminant(&self.text_align).hash(h);
        discriminant(&self.vertical_align).hash(h);
        (self.underline, self.line_through, self.overline).hash(h);
        discriminant(&self.white_space).hash(h);
        for l in self.margin.iter().chain(&self.padding) {
            length(l, h);
        }
        for b in &self.border {
            h.write_u32(b.width.to_bits());
            discriminant(&b.style).hash(h);
            b.color.map(|c| c.0).hash(h);
        }
        // By value: equal radii needn't share their copy.
        h.write_u8(u8::from(self.border_radius != Radii::SQUARE));
        if self.border_radius != Radii::SQUARE {
            for l in self.border_radius.get().iter().flatten() {
                length(l, h);
            }
        }
        for l in [&self.width, &self.height, &self.max_width, &self.max_height] {
            length(l, h);
        }
        (self.visible, self.overflow_hidden, self.border_collapse, self.border_box, self.rtl, self.contents)
            .hash(h);
        discriminant(&self.float).hash(h);
        h.write_u32(self.opacity.to_bits());
        h.write_u32(self.border_spacing.to_bits());
        (self.flex.is_some(), self.extras.is_some()).hash(h);
    }

    /// Checks that every value is one normalizing could have made: finite,
    /// and within the ranges it clamps to. A tree from another process
    /// ([`crate::Doc::validate`]) could hold anything, and layout relies on
    /// these (a negative padding would make a negative height).
    pub fn check(&self) -> Result<(), String> {
        let within = |what: &str, v: f32, range: std::ops::RangeInclusive<f32>| {
            if v.is_finite() && range.contains(&v) { Ok(()) } else { Err(format!("{what} {v}")) }
        };
        let length = |what: &str, l: Length, least: f32| match l {
            Length::Auto => Ok(()),
            Length::Px(v) => within(what, v, least..=MAX_LENGTH),
            Length::Percent(v) => within(what, v, least.max(-MAX_PERCENT)..=MAX_PERCENT),
            Length::Calc(c) => {
                within(what, c.percent, -MAX_PERCENT..=MAX_PERCENT)?;
                within(what, c.px, -MAX_LENGTH..=MAX_LENGTH)?;
                within(what, c.min, least..=MAX_LENGTH)?;
                within(what, c.max, -MAX_LENGTH..=MAX_LENGTH)
            }
        };
        if self.font_size != 0.0 {
            within("font size", self.font_size, MIN_FONT_SIZE..=MAX_FONT_SIZE)?;
        }
        within("letter spacing", self.letter_spacing, -MAX_LENGTH..=MAX_LENGTH)?;
        within("word spacing", self.word_spacing, -MAX_LENGTH..=MAX_LENGTH)?;
        for r in self.border_radius.get().iter().flatten() {
            if *r == Length::Auto {
                return Err("border radius auto".into());
            }
            length("border radius", *r, 0.0)?;
        }
        within("opacity", self.opacity, 0.0..=1.0)?;
        within("border spacing", self.border_spacing, 0.0..=MAX_LENGTH)?;
        match self.line_height {
            LineHeight::Normal => {}
            LineHeight::Px(v) => within("line height", v, 0.0..=MAX_LENGTH)?,
            LineHeight::Factor(v) => within("line height", v, 0.0..=MAX_LINE_FACTOR)?,
        }
        length("text indent", self.text_indent, -MAX_LENGTH)?;
        if let Some(f) = &self.flex {
            within("flex grow", f.grow, 0.0..=MAX_FLEX)?;
            within("flex shrink", f.shrink, 0.0..=MAX_FLEX)?;
            within("row gap", f.row_gap, 0.0..=MAX_LENGTH)?;
            within("column gap", f.column_gap, 0.0..=MAX_LENGTH)?;
            length("flex basis", f.basis, 0.0)?;
        }
        if let Some(x) = &self.extras {
            if x.shadows.len() > MAX_SHADOWS {
                return Err(format!("{} shadows", x.shadows.len()));
            }
            for sh in &x.shadows {
                within("shadow offset", sh.x, -MAX_LENGTH..=MAX_LENGTH)?;
                within("shadow offset", sh.y, -MAX_LENGTH..=MAX_LENGTH)?;
                within("shadow blur", sh.blur, 0.0..=MAX_SHADOW_BLUR)?;
                within("shadow spread", sh.spread, -MAX_LENGTH..=MAX_LENGTH)?;
            }
            if let Some(at) = x.object_position {
                length("object position", at[0], -MAX_LENGTH)?;
                length("object position", at[1], -MAX_LENGTH)?;
            }
            if let Some(g) = &x.grid {
                let breadth = |b: Breadth| match b {
                    Breadth::Px(v) => within("track size", v, 0.0..=MAX_LENGTH),
                    Breadth::Percent(v) => within("track size", v, 0.0..=MAX_PERCENT),
                    Breadth::Fr(v) => within("track share", v, 0.0..=MAX_FLEX),
                    _ => Ok(()),
                };
                let tracks = |list: &[Track]| -> Result<(), String> {
                    if list.len() > MAX_TRACKS {
                        return Err(format!("{} tracks", list.len()));
                    }
                    for t in list {
                        if let Breadth::Fr(_) = t.min {
                            return Err("a track's least size is a share".into());
                        }
                        breadth(t.min)?;
                        breadth(t.max)?;
                    }
                    Ok(())
                };
                tracks(&g.columns)?;
                tracks(&g.rows)?;
                tracks(&[g.auto_columns, g.auto_rows])?;
                for r in [&g.repeat_columns, &g.repeat_rows].into_iter().flatten() {
                    if r.tracks.is_empty() || r.at as usize > MAX_TRACKS {
                        return Err("a repeat with no tracks, or past the rest".into());
                    }
                    tracks(&r.tracks)?;
                }
                let line = |l: u16| l >= 1 && l as usize <= MAX_TRACKS + 1;
                let between = |l: [u16; 2]| l[0] >= 1 && l[0] < l[1] && l[1] as usize <= MAX_AREAS + 1;
                let named = g.column_names.iter().chain(&g.row_names).all(|n| line(n.line));
                let most = g.areas.len().max(g.column_names.len()).max(g.row_names.len());
                if most > MAX_AREAS
                    || !named
                    || !g.areas.iter().all(|a| between(a.rows) && between(a.columns))
                {
                    return Err("grid areas or line names out of range".into());
                }
            }
            if let Some(p) = x.grid_place {
                for l in p.column.iter().chain(&p.row) {
                    let ok = match *l {
                        GridLine::Auto => true,
                        GridLine::Line(n) => n != 0 && n.unsigned_abs() as usize <= MAX_TRACKS,
                        GridLine::Span(n) => n >= 1 && n as usize <= MAX_TRACKS,
                        GridLine::Named(_) => true,
                    };
                    if !ok {
                        return Err(format!("grid line {l:?}"));
                    }
                }
            }
            if let Some(inset) = x.inset {
                for l in inset {
                    length("inset", l, -MAX_LENGTH)?;
                }
            }
            if let Some(a) = x.aspect_ratio {
                within("aspect ratio", a.ratio, 1.0 / MAX_ASPECT_RATIO..=MAX_ASPECT_RATIO)?;
            }
            if let Some(g) = &x.gradient {
                if g.stops.len() < 2 || g.stops.len() > MAX_STOPS {
                    return Err(format!("{} gradient stops", g.stops.len()));
                }
                for stop in &g.stops {
                    if let Some(at) = stop.at {
                        length("gradient stop", at, -MAX_LENGTH)?;
                    }
                }
                match g.kind {
                    GradientKind::Linear { angle } => within("gradient angle", angle, 0.0..=360.0)?,
                    GradientKind::Corner { .. } => {}
                    GradientKind::Radial { size, at, .. } => {
                        length("gradient centre", at[0], -MAX_LENGTH)?;
                        length("gradient centre", at[1], -MAX_LENGTH)?;
                        if let RadialSize::Given(w, h) = size {
                            length("gradient size", w, 0.0)?;
                            length("gradient size", h, 0.0)?;
                        }
                    }
                }
            }
        }
        for l in [self.width, self.height, self.min_width, self.max_width, self.min_height, self.max_height] {
            length("size", l, 0.0)?;
        }
        if let BackgroundSize::Size(w, h) = self.background_size {
            length("background size", w, 0.0)?;
            length("background size", h, 0.0)?;
        }
        for l in self.background_position {
            length("background position", l, -MAX_LENGTH)?;
        }
        for i in 0..4 {
            length("margin", self.margin[i], -MAX_LENGTH)?;
            length("padding", self.padding[i], 0.0)?;
            within("border width", self.border[i].width, 0.0..=MAX_BORDER)?;
        }
        Ok(())
    }

    /// A child's style before its own rules: the inherited properties copied,
    /// the rest at their initial values.
    pub fn inherit(&self) -> Style {
        let init = Style::default();
        Style {
            color: self.color,
            family: self.family,
            font_size: self.font_size,
            font_weight: self.font_weight,
            italic: self.italic,
            line_height: self.line_height,
            letter_spacing: self.letter_spacing,
            word_spacing: self.word_spacing,
            text_align: self.text_align,
            // Decorations aren't inherited in CSS, but they're drawn through
            // every inline box inside, which comes to the same for text.
            underline: self.underline,
            line_through: self.line_through,
            overline: self.overline,
            decoration_color: self.decoration_color,
            decoration_style: self.decoration_style,
            text_transform: self.text_transform,
            white_space: self.white_space,
            overflow_wrap: self.overflow_wrap,
            break_all: self.break_all,
            text_indent: self.text_indent,
            list_style: self.list_style,
            visible: self.visible,
            border_collapse: self.border_collapse,
            border_spacing: self.border_spacing,
            rtl: self.rtl,
            ..init
        }
    }

    /// Resolves what waits on the rest of the style (`currentcolor` borders
    /// and shadows).
    pub fn finish(&mut self) {
        if let Some(x) = &mut self.extras {
            for sh in &mut x.shadows {
                sh.color.get_or_insert(self.color);
            }
            if x.is_empty() {
                self.extras = None;
            }
        }
        for b in &mut self.border {
            if b.used_width() <= 0.0 {
                // Nothing drawn: all such borders are alike, so styles that
                // differ only in them are one.
                *b = Border::NONE;
            } else if b.color.is_none() {
                b.color = Some(self.color);
            }
        }
    }

    /// Whether this style has what only first-party and web pages get (flexbox and
    /// [`Extras`]).
    pub fn first_party_only(&self) -> bool {
        self.display == Display::Flex || self.flex.is_some() || self.extras.is_some()
    }

    /// This style as untrusted content gets it: a flex container is a block,
    /// and none of the [`Extras`].
    pub fn untrusted(&mut self) {
        if self.display == Display::Flex {
            self.display = Display::Block;
        }
        self.flex = None;
        self.extras = None;
    }

    /// The [`Extras`], made if there are none yet.
    fn extras(&mut self) -> &mut Extras {
        self.extras.get_or_insert_with(Default::default)
    }

    /// Makes the box's background picture a mask that `tint` shows through
    /// ([`Extras::mask`]), with no fill behind it.
    pub(crate) fn set_mask(&mut self, tint: Rgba) {
        self.background = Rgba::TRANSPARENT;
        self.extras().mask = Some(tint);
    }

    fn grid_template(&mut self) -> &mut GridTemplate {
        self.extras().grid.get_or_insert_with(Default::default)
    }

    fn grid_place_mut(&mut self) -> &mut GridPlace {
        self.extras().grid_place.get_or_insert_with(Default::default)
    }

    /// Takes what [`Extras`] property `name` sets from `from`: a gradient,
    /// for `background` or `background-image`.
    fn take_extras(&mut self, name: &str, from: &Style) {
        if name == "object-fit" {
            let f = from.object_fit();
            if f.is_some() || self.extras.is_some() {
                self.extras().object_fit = f;
            }
        }
        if name == "object-position" {
            let p = from.extras.as_ref().and_then(|x| x.object_position);
            if p.is_some() || self.extras.is_some() {
                self.extras().object_position = p;
            }
        }
        if name == "display" {
            let g = from.is_grid();
            if g || self.extras.is_some() {
                self.extras().display_grid = g;
            }
        }
        if name.starts_with("grid")
            || matches!(name, "justify-items" | "justify-self" | "place-items" | "place-self")
        {
            let x = from.extras.as_ref();
            let (t, p) = (x.and_then(|x| x.grid.clone()), x.and_then(|x| x.grid_place));
            if t.is_some() || p.is_some() || self.extras.is_some() {
                let mine = self.extras();
                (mine.grid, mine.grid_place) = (t, p);
            }
        }
        if name == "position" {
            let p = from.position();
            if p.is_some() || self.extras.is_some() {
                self.extras().position = p;
            }
        }
        if name == "z-index" {
            let z = from.z_index();
            if z.is_some() || self.extras.is_some() {
                self.extras().z_index = z;
            }
        }
        if matches!(name, "top" | "right" | "bottom" | "left" | "inset") {
            let mut inset = self.inset();
            for (i, side) in ["top", "right", "bottom", "left"].iter().enumerate() {
                if name == "inset" || name == *side {
                    inset[i] = from.inset()[i];
                }
            }
            let inset = Some(inset).filter(|i| *i != [Length::Auto; 4]);
            if inset.is_some() || self.extras.is_some() {
                self.extras().inset = inset;
            }
        }
        if name == "aspect-ratio" {
            let a = from.aspect_ratio();
            if a.is_some() || self.extras.is_some() {
                self.extras().aspect_ratio = a;
            }
        }
        if matches!(name, "background" | "background-image") {
            let g = from.gradient().cloned();
            if g.is_some() || self.extras.is_some() {
                self.extras().gradient = g;
            }
        }
        if matches!(name, "background" | "background-color") && self.extras.is_some() {
            self.extras().gradient_alone = name == "background" && from.gradient_alone();
        }
    }

    /// This style with `other`'s paint: its colours, background (colour and
    /// gradient), border colours, shadows, opacity and text decoration.
    /// What a `:hover` or `:focus` rule may change: nothing that moves a
    /// box, so a page's layout holds whatever state it's in.
    pub fn with_paint_of(&self, other: &Style) -> Style {
        let mut s = self.clone();
        s.color = other.color;
        s.background = other.background;
        for i in 0..4 {
            s.border[i].color = other.border[i].color;
        }
        s.opacity = other.opacity;
        s.underline = other.underline;
        s.line_through = other.line_through;
        s.overline = other.overline;
        s.decoration_color = other.decoration_color;
        s.decoration_style = other.decoration_style;
        let shadows = other.shadows().to_vec();
        let gradient = other.gradient().cloned();
        if !shadows.is_empty() || gradient.is_some() || s.extras.is_some() {
            let x = s.extras();
            x.shadows = shadows;
            x.gradient = gradient;
            x.gradient_alone = other.gradient_alone();
            if x.is_empty() {
                s.extras = None;
            }
        }
        s
    }

    /// Its `position`, unless it's `static`.
    pub fn position(&self) -> Option<Position> {
        self.extras.as_ref().and_then(|x| x.position)
    }

    /// `z-index`, unless it's `auto`.
    pub fn z_index(&self) -> Option<i32> {
        self.extras.as_ref().and_then(|x| x.z_index)
    }

    /// Whether it's a grid container (`display: grid`).
    pub fn is_grid(&self) -> bool {
        self.extras.as_ref().is_some_and(|x| x.display_grid)
    }

    /// Its grid's tracks, if it's a grid container.
    pub fn grid(&self) -> Option<&GridTemplate> {
        static EMPTY: std::sync::LazyLock<GridTemplate> = std::sync::LazyLock::new(GridTemplate::default);
        let x = self.extras.as_ref().filter(|x| x.display_grid)?;
        Some(x.grid.as_deref().unwrap_or(&EMPTY))
    }

    /// Where it goes as a grid item.
    pub fn grid_place(&self) -> GridPlace {
        self.extras.as_ref().and_then(|x| x.grid_place).unwrap_or_default()
    }

    /// Its `top`, `right`, `bottom` and `left`.
    pub fn inset(&self) -> [Length; 4] {
        self.extras.as_ref().and_then(|x| x.inset).unwrap_or([Length::Auto; 4])
    }

    /// Its `fill`, if a style gave it one.
    pub fn fill(&self) -> Option<SvgFill> {
        self.extras.as_ref().and_then(|x| x.fill)
    }

    /// Its `object-fit`, if it isn't `fill`.
    pub fn object_fit(&self) -> Option<ObjectFit> {
        self.extras.as_ref().and_then(|x| x.object_fit)
    }

    /// Its `object-position`.
    pub fn object_position(&self) -> [Length; 2] {
        self.extras.as_ref().and_then(|x| x.object_position).unwrap_or([Length::Percent(50.0); 2])
    }

    /// Its `aspect-ratio`, if it isn't `auto`.
    pub fn aspect_ratio(&self) -> Option<AspectRatio> {
        self.extras.as_ref().and_then(|x| x.aspect_ratio)
    }

    /// Its background gradient, if it has one.
    pub fn gradient(&self) -> Option<&Gradient> {
        self.extras.as_ref().and_then(|x| x.gradient.as_ref())
    }

    /// Whether its background colour isn't drawn, because the `background`
    /// shorthand that gave its gradient gave no colour.
    pub fn gradient_alone(&self) -> bool {
        self.extras.as_ref().is_some_and(|x| x.gradient_alone)
    }

    /// Its shadows, if it has any.
    pub fn shadows(&self) -> &[Shadow] {
        self.extras.as_ref().map_or(&[], |x| &x.shadows)
    }

    /// Whether its box is block-level: anything but `inline`, `inline-block` and `none`.
    pub fn is_block_level(&self) -> bool {
        !matches!(self.display, Display::Inline | Display::InlineBlock | Display::None)
    }

    /// Applies a logical property (`padding-inline`, `inline-size`) as the
    /// physical one or two it stands for ([`physical`]), and says whether
    /// `name` was one.
    fn apply_logical(&mut self, name: &str, v: &str, parent_size: f32, first_party: bool) -> bool {
        let Some((first, second, split)) = physical(name, self.rtl) else { return false };
        let set = |s: &mut Style, name: &str, v: &str| {
            if first_party {
                s.apply_first_party(name, v, parent_size)
            } else {
                s.apply(name, v, parent_size)
            }
        };
        let Some(second) = second else {
            set(self, &first, v);
            return true;
        };
        // Two sides: a value for each, or one for both.
        let (a, b) = if split {
            let parts: Vec<&str> =
                crate::css::split_outside(v, ' ').into_iter().filter(|p| !p.is_empty()).collect();
            match parts[..] {
                [one] => (one, one),
                [a, b] => (a, b),
                _ => return true,
            }
        } else {
            (v, v)
        };
        set(self, &first, a);
        set(self, &second, b);
        true
    }

    /// Applies one declaration. `parent_size` is the parent's font size, for
    /// `em` in `font-size` and for percentages of it. Unknown properties and
    /// values that don't parse change nothing.
    pub fn apply(&mut self, name: &str, value: &str, parent_size: f32) {
        self.apply_as(name, value, parent_size, false);
    }

    /// [`Self::apply`], for a first-party or web page if `first_party`: a
    /// logical property then sets what such a page may (`inset-inline`).
    fn apply_as(&mut self, name: &str, value: &str, parent_size: f32, first_party: bool) {
        let v = value.trim();
        let lower = v.to_ascii_lowercase();
        let lower = lower.as_str();
        if matches!(lower, "inherit" | "initial" | "unset" | "revert") {
            return;
        }
        let size = self.font_size;
        match name {
            "display" => {
                if let Some(d) = display(lower) {
                    self.display = d;
                    self.contents = lower == "contents";
                }
            }
            "color" => set(&mut self.color, color::parse(v)),
            "background-color" => {
                if let Some(c) = color::parse(v) {
                    self.background = c;
                    if let Some(x) = self.extras.as_deref_mut() {
                        x.gradient_alone = false;
                    }
                }
            }
            "background" => {
                if lower == "none" {
                    self.background = Rgba::TRANSPARENT;
                } else if let Some(c) = tokens(v).find_map(color::parse) {
                    self.background = c;
                } else if tokens(lower).any(|t| url_of(t).is_some() || BACKGROUND_WORDS.contains(&t)) {
                    // A shorthand sets the colour too: to transparent when
                    // it gives none. (One with a gradient and no colour
                    // keeps it, for untrusted content, which draws no
                    // gradients: see `Extras::gradient_alone`.)
                    self.background = Rgba::TRANSPARENT;
                }
                // The shorthand sets the picture's properties too, to their
                // initial values where it doesn't give them.
                // Of its layers, the picture's is the one read: one picture
                // is drawn, the first there is.
                let lower = picture_layer(lower);
                self.background_image = tokens(lower).any(|t| url_of(t).is_some());
                // `position / size`: the slash outside `url(…)`, which may
                // have slashes of its own.
                // The size is the one or two values after the slash; what
                // follows them (`/ 16px no-repeat`) is the rest's.
                let (mut at, mut sized, mut sizes) = (Vec::new(), String::new(), 0);
                let is_size =
                    |t: &str| matches!(t, "auto" | "cover" | "contain") || dimension(t, size).is_some();
                for t in tokens(lower) {
                    let slash = sized.is_empty() && t.contains('/') && !t.contains('(');
                    if slash || (!sized.is_empty() && sizes < 2 && (t.is_empty() || is_size(t))) {
                        let (before, after) =
                            if slash { t.split_once('/').unwrap_or(("", t)) } else { ("", t) };
                        if slash {
                            if !before.is_empty() {
                                at.push(before);
                            }
                            sized.push(' ');
                        }
                        sizes += usize::from(!after.is_empty());
                        sized.push_str(after);
                        sized.push(' ');
                    } else {
                        // No more of the size after anything else.
                        sizes = if sized.is_empty() { 0 } else { 2 };
                        at.push(t);
                    }
                }
                self.background_repeat = at.iter().copied().find_map(repeat).unwrap_or([true; 2]);
                self.background_position = position(at.iter().copied(), |t: &str| length(t, size))
                    .unwrap_or([Length::Percent(0.0); 2]);
                self.background_size =
                    background_size(&sized, |t: &str| dimension(t, size)).unwrap_or(BackgroundSize::Auto);
            }
            "background-image" => {
                self.background_image = tokens(picture_layer(v)).any(|t| url_of(t).is_some())
            }
            // The first layer's, for these three.
            "background-repeat" => {
                set(&mut self.background_repeat, tokens(first_layer(lower)).find_map(repeat))
            }
            "background-position" => set(
                &mut self.background_position,
                position(tokens(first_layer(lower)), |t: &str| length(t, size)),
            ),
            "background-size" => set(
                &mut self.background_size,
                background_size(first_layer(lower), |t: &str| dimension(t, size)),
            ),
            "font-family" => self.family = family(lower),
            "font-size" => set(&mut self.font_size, font_size(lower, parent_size)),
            "font-weight" => {
                let w = weight(lower, self.font_weight);
                set(&mut self.font_weight, w)
            }
            "font-style" => self.italic = matches!(lower, "italic" | "oblique"),
            "font" => self.font_shorthand(lower, parent_size),
            "line-height" => set(&mut self.line_height, line_height(lower, size)),
            "letter-spacing" => {
                set(&mut self.letter_spacing, if lower == "normal" { Some(0.0) } else { px(lower, size) })
            }
            "word-spacing" => {
                set(&mut self.word_spacing, if lower == "normal" { Some(0.0) } else { px(lower, size) })
            }
            "text-align" => set(&mut self.text_align, text_align(lower)),
            "vertical-align" => set(&mut self.vertical_align, vertical_align(lower)),
            "text-decoration" | "text-decoration-line" => {
                if tokens(lower).any(|t| t == "none") {
                    (self.underline, self.line_through, self.overline) = (false, false, false);
                }
                for t in tokens(lower) {
                    match t {
                        "underline" => self.underline = true,
                        "line-through" => self.line_through = true,
                        "overline" => self.overline = true,
                        _ => {}
                    }
                }
                // The shorthand sets the lines' colour and style too: what it
                // leaves out goes back to the text's colour, solid. (Lines
                // are carried down to children as one set, so a child's
                // decoration restyles its parent's lines under its text.)
                if name == "text-decoration" {
                    self.decoration_style =
                        tokens(lower).find_map(decoration_style).unwrap_or(DecorationStyle::Solid);
                    self.decoration_color = tokens(v)
                        .filter(|t| !is_decoration_word(t))
                        .find_map(decoration_color)
                        .unwrap_or(None);
                }
            }
            "text-decoration-color" => set(&mut self.decoration_color, decoration_color(v)),
            "text-decoration-style" => set(&mut self.decoration_style, decoration_style(lower)),
            "text-overflow" => set(
                &mut self.text_overflow,
                match lower {
                    "clip" => Some(TextOverflow::Clip),
                    "ellipsis" => Some(TextOverflow::Ellipsis),
                    _ => None,
                },
            ),
            "text-transform" => set(
                &mut self.text_transform,
                match lower {
                    "none" => Some(TextTransform::None),
                    "uppercase" => Some(TextTransform::Uppercase),
                    "lowercase" => Some(TextTransform::Lowercase),
                    "capitalize" => Some(TextTransform::Capitalize),
                    _ => None,
                },
            ),
            "white-space" => set(
                &mut self.white_space,
                match lower {
                    "normal" => Some(WhiteSpace::Normal),
                    "nowrap" => Some(WhiteSpace::NoWrap),
                    "pre" => Some(WhiteSpace::Pre),
                    "pre-wrap" | "break-spaces" => Some(WhiteSpace::PreWrap),
                    "pre-line" => Some(WhiteSpace::PreLine),
                    _ => None,
                },
            ),
            "overflow-wrap" | "word-wrap" => set(
                &mut self.overflow_wrap,
                match lower {
                    "normal" => Some(OverflowWrap::Normal),
                    "break-word" => Some(OverflowWrap::BreakWord),
                    "anywhere" => Some(OverflowWrap::Anywhere),
                    _ => None,
                },
            ),
            // `break-word` is `normal` with `overflow-wrap: anywhere` (CSS
            // Text 3); `keep-all` only differs in Chinese, Japanese and
            // Korean text, which isn't broken between letters here anyway.
            "word-break" => match lower {
                "normal" | "keep-all" => self.break_all = false,
                "break-all" => self.break_all = true,
                "break-word" => {
                    self.break_all = false;
                    self.overflow_wrap = OverflowWrap::Anywhere;
                }
                _ => {}
            },
            "text-indent" => set(&mut self.text_indent, length(lower, size)),
            "margin" => self.margin = sides(lower, size, true).unwrap_or(self.margin),
            "padding" => self.padding = sides(lower, size, false).unwrap_or(self.padding),
            "border" => {
                let b = border(lower, size);
                if let Some(b) = b {
                    self.border = [b; 4];
                }
            }
            "border-width" => {
                if let Some(w) = four(lower, |t| border_width(t, size)) {
                    for (b, w) in self.border.iter_mut().zip(w) {
                        b.width = w;
                    }
                }
            }
            "border-style" => {
                if let Some(s) = four(lower, border_style) {
                    for (b, s) in self.border.iter_mut().zip(s) {
                        b.style = s;
                    }
                }
            }
            "border-color" => {
                if let Some(c) = four(v, color::parse) {
                    for (b, c) in self.border.iter_mut().zip(c) {
                        b.color = Some(c);
                    }
                }
            }
            "border-radius" => set(&mut self.border_radius, radii(lower, size)),
            "border-top-left-radius"
            | "border-top-right-radius"
            | "border-bottom-right-radius"
            | "border-bottom-left-radius" => {
                if let (Some(i), Some(r)) = (corner_index(name), corner(lower, size)) {
                    self.border_radius = self.border_radius.with_corner(i, r);
                }
            }
            "width" => set(&mut self.width, dimension(lower, size)),
            "height" => set(&mut self.height, dimension(lower, size)),
            "min-width" => set(&mut self.min_width, dimension(lower, size)),
            "max-width" => set(
                &mut self.max_width,
                if lower == "none" { Some(Length::Auto) } else { dimension(lower, size) },
            ),
            "min-height" => set(&mut self.min_height, dimension(lower, size)),
            "max-height" => set(
                &mut self.max_height,
                if lower == "none" { Some(Length::Auto) } else { dimension(lower, size) },
            ),
            "list-style-type" => set(&mut self.list_style, list_style(lower)),
            "list-style" => {
                if let Some(s) = tokens(lower).find_map(list_style) {
                    self.list_style = s;
                }
            }
            "visibility" => self.visible = lower == "visible",
            "overflow" | "overflow-x" | "overflow-y" => self.overflow_hidden = lower != "visible",
            "float" => set(
                &mut self.float,
                match lower {
                    "none" => Some(Side::None),
                    "left" => Some(Side::Left),
                    "right" => Some(Side::Right),
                    _ => None,
                },
            ),
            "clear" => set(
                &mut self.clear,
                match lower {
                    "none" => Some(Side::None),
                    "left" => Some(Side::Left),
                    "right" => Some(Side::Right),
                    "both" => Some(Side::Both),
                    _ => None,
                },
            ),
            "opacity" => {
                if let Some(o) = number(lower) {
                    self.opacity = o.clamp(0.0, 1.0);
                }
            }
            "border-collapse" => self.border_collapse = lower == "collapse",
            "border-spacing" => {
                if let Some(s) = tokens(lower).next().and_then(|t| px(t, size)) {
                    self.border_spacing = s.max(0.0);
                }
            }
            "table-layout" => set(
                &mut self.table_fixed,
                match lower {
                    "fixed" => Some(true),
                    "auto" => Some(false),
                    _ => None,
                },
            ),
            "box-sizing" => set(
                &mut self.border_box,
                match lower {
                    "border-box" => Some(true),
                    "content-box" => Some(false),
                    _ => None,
                },
            ),
            "direction" => self.rtl = lower == "rtl",
            // A side's property, or else a logical one: looked for last,
            // so the usual properties don't pay for the search.
            _ => {
                if !self.apply_side(name, lower, v, size) {
                    self.apply_logical(name, v, parent_size, first_party);
                }
            }
        }
    }

    /// [`Style::apply`], with what first-party and web documents get besides:
    /// flexbox. Anything else goes to `apply`.
    pub fn apply_first_party(&mut self, name: &str, value: &str, parent_size: f32) {
        let lower = value.trim().to_ascii_lowercase();
        let lower = lower.as_str();
        if matches!(lower, "inherit" | "initial" | "unset" | "revert") {
            return;
        }
        let size = self.font_size;
        fn flex(s: &mut Style) -> &mut Flex {
            s.flex.get_or_insert_with(Default::default)
        }
        let gap = |t: &str| px(t, size).filter(|g| *g >= 0.0);
        if name == "display" && self.extras.is_some() {
            self.extras().display_grid = false;
        }
        match name {
            "display" if lower == "flex" => {
                self.display = Display::Flex;
                flex(self);
            }
            "flex-direction" => {
                let d = match lower {
                    "row" => FlexDirection::Row,
                    "row-reverse" => FlexDirection::RowReverse,
                    "column" => FlexDirection::Column,
                    "column-reverse" => FlexDirection::ColumnReverse,
                    _ => return,
                };
                flex(self).direction = d;
            }
            "flex-wrap" => match lower {
                "wrap" | "wrap-reverse" => flex(self).wrap = true,
                "nowrap" => flex(self).wrap = false,
                _ => {}
            },
            "flex-flow" => {
                for t in tokens(lower) {
                    self.apply_first_party(
                        if t.contains("wrap") { "flex-wrap" } else { "flex-direction" },
                        t,
                        parent_size,
                    );
                }
            }
            "justify-content" => {
                let j = match lower {
                    "flex-start" | "start" | "left" | "normal" => Justify::Start,
                    "flex-end" | "end" | "right" => Justify::End,
                    "center" => Justify::Center,
                    "space-between" => Justify::SpaceBetween,
                    "space-around" => Justify::SpaceAround,
                    "space-evenly" => Justify::SpaceEvenly,
                    _ => return,
                };
                flex(self).justify = j;
            }
            "align-items" => {
                if let Some(a) = align(lower) {
                    flex(self).align_items = a;
                }
            }
            "align-self" => {
                if lower == "auto" {
                    flex(self).align_self = None;
                } else if let Some(a) = align(lower) {
                    flex(self).align_self = Some(a);
                }
            }
            "gap" => {
                let mut t = tokens(lower);
                let Some(row) = t.next().and_then(gap) else { return };
                let column = match t.next() {
                    Some(c) => match gap(c) {
                        Some(c) => c,
                        None => return,
                    },
                    None => row,
                };
                let f = flex(self);
                (f.row_gap, f.column_gap) = (row, column);
            }
            "row-gap" => {
                if let Some(g) = gap(lower) {
                    flex(self).row_gap = g;
                }
            }
            "column-gap" => {
                if let Some(g) = gap(lower) {
                    flex(self).column_gap = g;
                }
            }
            "flex-grow" => {
                if let Some(g) = number(lower).filter(|g| *g >= 0.0) {
                    flex(self).grow = g.min(MAX_FLEX);
                }
            }
            "flex-shrink" => {
                if let Some(g) = number(lower).filter(|g| *g >= 0.0) {
                    flex(self).shrink = g.min(MAX_FLEX);
                }
            }
            "flex-basis" => {
                let b = if matches!(lower, "auto" | "content") {
                    Some(Length::Auto)
                } else {
                    dimension(lower, size)
                };
                if let Some(b) = b {
                    flex(self).basis = b;
                }
            }
            "flex" => {
                // `none`, `auto`, or up to a grow, a shrink and a basis.
                let (grow, shrink, basis) = match lower {
                    "none" => (0.0, 0.0, Length::Auto),
                    "auto" => (1.0, 1.0, Length::Auto),
                    _ => {
                        let mut numbers = Vec::new();
                        let mut basis = None;
                        for t in tokens(lower) {
                            match number(t) {
                                Some(n) if basis.is_none() && numbers.len() < 2 && n >= 0.0 => {
                                    numbers.push(n)
                                }
                                _ => match dimension(t, size).or((t == "auto").then_some(Length::Auto)) {
                                    Some(b) if basis.is_none() => basis = Some(b),
                                    _ => return,
                                },
                            }
                        }
                        match (numbers.as_slice(), basis) {
                            ([], None) => return,
                            // `flex: 1` is `1 1 0`.
                            (n, None) => (n[0], n.get(1).copied().unwrap_or(1.0), Length::Px(0.0)),
                            ([], Some(b)) => (1.0, 1.0, b),
                            (n, Some(b)) => (n[0], n.get(1).copied().unwrap_or(1.0), b),
                        }
                    }
                };
                let f = flex(self);
                (f.grow, f.shrink, f.basis) = (grow.min(MAX_FLEX), shrink.min(MAX_FLEX), basis);
            }
            "box-shadow" => {
                if let Some(shadows) = box_shadows(value, size) {
                    self.extras().shadows = shadows;
                }
            }
            "fill" => {
                let f = match lower {
                    "currentcolor" => Some(SvgFill::Current),
                    "none" => Some(SvgFill::None),
                    _ => color::parse(value.trim()).map(SvgFill::Color),
                };
                if let Some(f) = f {
                    self.extras().fill = Some(f);
                }
            }
            "object-fit" => {
                let f = match value.trim().to_ascii_lowercase().as_str() {
                    "fill" => Some(None),
                    "contain" => Some(Some(ObjectFit::Contain)),
                    "cover" => Some(Some(ObjectFit::Cover)),
                    "none" => Some(Some(ObjectFit::None)),
                    "scale-down" => Some(Some(ObjectFit::ScaleDown)),
                    _ => None,
                };
                if let Some(f) = f
                    && (f.is_some() || self.extras.is_some())
                {
                    self.extras().object_fit = f;
                }
            }
            "object-position" => {
                let v = value.to_ascii_lowercase();
                let p = position(tokens(&v), |t: &str| length(t, size))
                    .filter(|&p| p != [Length::Percent(50.0); 2]);
                // One that doesn't parse leaves the one before.
                if (p.is_some() || tokens(&v).all(|t| t == "center"))
                    && (p.is_some() || self.extras.is_some())
                {
                    self.extras().object_position = p;
                }
            }
            "display" if matches!(lower, "grid" | "inline-grid") => {
                self.apply(name, value, parent_size);
                self.extras().display_grid = true;
            }
            "grid-template-columns" | "grid-template-rows" => {
                let Some((tracks, repeat, names)) = track_list(lower, size) else { return };
                let g = self.grid_template();
                if name == "grid-template-columns" {
                    (g.columns, g.repeat_columns, g.column_names) = (tracks, repeat, names);
                } else {
                    (g.rows, g.repeat_rows, g.row_names) = (tracks, repeat, names);
                }
            }
            "grid-template-areas" => {
                let Some(areas) = grid_areas(lower) else { return };
                self.grid_template().areas = areas;
            }
            "grid-template" => {
                // `none`, rows `/` columns, or areas with their rows' sizes
                // `/` columns.
                let (rows, columns) = split_slash(lower).unwrap_or((lower, "none"));
                let Some((rows, areas)) = template_rows(rows, size) else { return };
                let Some(columns) = track_list(columns, size) else { return };
                if columns.1.is_some() && !areas.is_empty() {
                    return;
                }
                let g = self.grid_template();
                (g.rows, g.repeat_rows, g.row_names) = rows;
                (g.columns, g.repeat_columns, g.column_names) = columns;
                g.areas = areas;
            }
            "grid-auto-columns" | "grid-auto-rows" => {
                let Some(t) = tokens(lower).next().and_then(|t| track(t, size)) else { return };
                let g = self.grid_template();
                *if name == "grid-auto-columns" { &mut g.auto_columns } else { &mut g.auto_rows } = t;
            }
            "justify-items" => {
                if let Some(a) = align(lower.trim_start_matches("legacy ").trim()) {
                    self.grid_template().justify_items = a;
                }
            }
            "justify-self" => {
                let a = if lower == "auto" { None } else { align(lower) };
                if a.is_some() || lower == "auto" {
                    self.grid_place_mut().justify_self = a;
                }
            }
            "place-items" | "place-self" => {
                let mut t = tokens(lower);
                let first = t.next().unwrap_or("");
                let second = t.next().unwrap_or(first);
                let (along, across) = if name == "place-items" {
                    ("align-items", "justify-items")
                } else {
                    ("align-self", "justify-self")
                };
                self.apply_first_party(along, first, parent_size);
                self.apply_first_party(across, second, parent_size);
            }
            "grid-gap" | "grid-row-gap" | "grid-column-gap" => {
                self.apply_first_party(&name[5..], value, parent_size);
            }
            "grid-column" | "grid-row" | "grid-column-start" | "grid-column-end" | "grid-row-start"
            | "grid-row-end" | "grid-area" => {
                let parts: Vec<&str> = lower.split('/').map(str::trim).collect();
                let Some(lines) = parts.iter().map(|p| grid_line(p)).collect::<Option<Vec<GridLine>>>()
                else {
                    return;
                };
                if lines.len() > if name == "grid-area" { 4 } else { 2 } {
                    return;
                }
                // A shorthand's end left out is `auto`, or the name its
                // start has.
                let named = |l: GridLine| if let GridLine::Named(_) = l { l } else { GridLine::Auto };
                let at = |i: usize, start: usize| lines.get(i).copied().unwrap_or(named(lines[start]));
                let place = self.grid_place_mut();
                match name {
                    "grid-column" => place.column = [lines[0], at(1, 0)],
                    "grid-row" => place.row = [lines[0], at(1, 0)],
                    "grid-column-start" => place.column[0] = lines[0],
                    "grid-column-end" => place.column[1] = lines[0],
                    "grid-row-start" => place.row[0] = lines[0],
                    "grid-row-end" => place.row[1] = lines[0],
                    _ => {
                        let column = at(1, 0);
                        place.row = [lines[0], at(2, 0)];
                        place.column = [column, lines.get(3).copied().unwrap_or(named(column))];
                    }
                }
            }
            "position" => {
                let p = match lower {
                    "static" => None,
                    "relative" => Some(Position::Relative),
                    "absolute" => Some(Position::Absolute),
                    // `fixed` and `sticky` aren't laid out: as if not given.
                    _ => return,
                };
                if p.is_some() || self.extras.is_some() {
                    self.extras().position = p;
                }
            }
            "z-index" => {
                // Whole numbers only; far more than any page has layers.
                let z = match lower {
                    "auto" => None,
                    _ => match lower.parse::<i32>() {
                        Ok(z) => Some(z.clamp(-MAX_Z_INDEX, MAX_Z_INDEX)),
                        Err(_) => return,
                    },
                };
                if z.is_some() || self.extras.is_some() {
                    self.extras().z_index = z;
                }
            }
            "top" | "right" | "bottom" | "left" | "inset" => {
                let mut inset = self.inset();
                if name == "inset" {
                    let v: Vec<Length> = tokens(lower).map_while(|t| length(t, size)).collect();
                    if v.is_empty() || v.len() > 4 || v.len() != tokens(lower).count() {
                        return;
                    }
                    // As `margin` takes them: top, right, bottom, left.
                    let at = |i: usize| v[i.min(v.len() - 1)];
                    let left = if v.len() == 4 { v[3] } else { at(1) };
                    inset = [v[0], at(1), if v.len() >= 3 { v[2] } else { v[0] }, left];
                } else {
                    let Some(l) = length(lower, size) else { return };
                    inset[["top", "right", "bottom", "left"].iter().position(|n| *n == name).unwrap_or(0)] =
                        l;
                }
                let inset = Some(inset).filter(|i| *i != [Length::Auto; 4]);
                if inset.is_some() || self.extras.is_some() {
                    self.extras().inset = inset;
                }
            }
            "aspect-ratio" => {
                if let Some(a) = aspect_ratio(value)
                    && (a.is_some() || self.extras.is_some())
                {
                    self.extras().aspect_ratio = a;
                }
            }
            "background" | "background-image" => {
                self.apply(name, value, parent_size);
                // The first layer's gradient, if it's one. (A shorthand or
                // an image that doesn't parse leaves none, as a browser
                // drops the declaration: the colour it may give stays.)
                let first = split_commas(value).next().unwrap_or("");
                let g = tokens(first).find_map(|t| gradient(t, size));
                let alone = name == "background"
                    && g.is_some()
                    && !split_commas(value)
                        .last()
                        .is_some_and(|l| tokens(l).any(|t| color::parse(t).is_some()));
                if g.is_some() || self.extras.is_some() {
                    let x = self.extras();
                    x.gradient = g;
                    if name == "background" {
                        x.gradient_alone = alone;
                    }
                }
            }
            _ => self.apply_as(name, value, parent_size, true),
        }
    }

    /// Applies a CSS-wide keyword to property `name`: `inherit` takes the
    /// parent's value, `initial` the initial one, and `unset` (and `revert`,
    /// read the same way) the parent's for an inherited property and the
    /// initial one for the rest. A shorthand takes all of its longhands.
    /// Properties [`Style::take`] doesn't know keep what they had.
    pub fn apply_wide(&mut self, name: &str, wide: Wide, parent: &Style) {
        let initial;
        let unset;
        let from = match wide {
            Wide::Inherit => parent,
            Wide::Initial => {
                initial = Style::default();
                &initial
            }
            Wide::Unset => {
                // A child's style before its own rules: the inherited
                // properties are the parent's, the rest initial.
                unset = parent.inherit();
                &unset
            }
        };
        self.take(name, from);
    }

    /// Sets what property `name` (a longhand or a shorthand) decides to
    /// `from`'s values.
    pub fn take(&mut self, name: &str, from: &Style) {
        if let Some((first, second, _)) = physical(name, self.rtl) {
            self.take(&first, from);
            if let Some(second) = second {
                self.take(&second, from);
            }
            return;
        }
        if self.extras.is_some() || from.extras.is_some() {
            self.take_extras(name, from);
        }
        match name {
            "display" => {
                self.display = from.display;
                self.contents = from.contents;
            }
            "color" => self.color = from.color,
            "background-color" => self.background = from.background,
            "background" => {
                self.background = from.background;
                // The picture is the element's own (normalize keeps its
                // address apart), so it isn't taken from the parent.
                self.background_image = false;
                self.background_size = from.background_size;
                self.background_position = from.background_position;
                self.background_repeat = from.background_repeat;
            }
            "background-image" => self.background_image = false,
            "background-repeat" => self.background_repeat = from.background_repeat,
            "background-position" => self.background_position = from.background_position,
            "background-size" => self.background_size = from.background_size,
            "font-family" => self.family = from.family,
            "font-size" => self.font_size = from.font_size,
            "font-weight" => self.font_weight = from.font_weight,
            "font-style" => self.italic = from.italic,
            "font" => {
                self.family = from.family;
                self.font_size = from.font_size;
                self.font_weight = from.font_weight;
                self.italic = from.italic;
                self.line_height = from.line_height;
            }
            "line-height" => self.line_height = from.line_height,
            "letter-spacing" => self.letter_spacing = from.letter_spacing,
            "word-spacing" => self.word_spacing = from.word_spacing,
            "text-align" => self.text_align = from.text_align,
            "vertical-align" => self.vertical_align = from.vertical_align,
            "text-decoration" | "text-decoration-line" => {
                (self.underline, self.line_through, self.overline) =
                    (from.underline, from.line_through, from.overline);
                if name == "text-decoration" {
                    self.decoration_color = from.decoration_color;
                    self.decoration_style = from.decoration_style;
                }
            }
            "text-decoration-color" => self.decoration_color = from.decoration_color,
            "text-decoration-style" => self.decoration_style = from.decoration_style,
            "text-overflow" => self.text_overflow = from.text_overflow,
            "text-transform" => self.text_transform = from.text_transform,
            "white-space" => self.white_space = from.white_space,
            "overflow-wrap" | "word-wrap" => self.overflow_wrap = from.overflow_wrap,
            "word-break" => self.break_all = from.break_all,
            "text-indent" => self.text_indent = from.text_indent,
            "margin" => self.margin = from.margin,
            "padding" => self.padding = from.padding,
            "border" => self.border = from.border,
            "border-width" => (0..4).for_each(|i| self.border[i].width = from.border[i].width),
            "border-style" => (0..4).for_each(|i| self.border[i].style = from.border[i].style),
            "border-color" => (0..4).for_each(|i| self.border[i].color = from.border[i].color),
            "border-radius" => self.border_radius = from.border_radius.clone(),
            "border-top-left-radius"
            | "border-top-right-radius"
            | "border-bottom-right-radius"
            | "border-bottom-left-radius" => {
                if let Some(i) = corner_index(name) {
                    self.border_radius = self.border_radius.with_corner(i, from.border_radius.corner(i));
                }
            }
            "width" => self.width = from.width,
            "height" => self.height = from.height,
            "min-width" => self.min_width = from.min_width,
            "max-width" => self.max_width = from.max_width,
            "min-height" => self.min_height = from.min_height,
            "max-height" => self.max_height = from.max_height,
            "list-style-type" | "list-style" => self.list_style = from.list_style,
            "visibility" => self.visible = from.visible,
            "overflow" | "overflow-x" | "overflow-y" => self.overflow_hidden = from.overflow_hidden,
            "float" => self.float = from.float,
            "clear" => self.clear = from.clear,
            "opacity" => self.opacity = from.opacity,
            "border-collapse" => self.border_collapse = from.border_collapse,
            "border-spacing" => self.border_spacing = from.border_spacing,
            "direction" => self.rtl = from.rtl,
            "box-sizing" => self.border_box = from.border_box,
            "table-layout" => self.table_fixed = from.table_fixed,
            "box-shadow" => {
                let shadows = from.shadows().to_vec();
                if !shadows.is_empty() || self.extras.is_some() {
                    self.extras().shadows = shadows;
                }
            }
            _ => {
                let rtl = self.rtl;
                if let Some(i) = name.strip_prefix("margin-").and_then(|s| side_index(s, rtl)) {
                    self.margin[i] = from.margin[i];
                } else if let Some(i) = name.strip_prefix("padding-").and_then(|s| side_index(s, rtl)) {
                    self.padding[i] = from.padding[i];
                } else if let Some(rest) = name.strip_prefix("border-") {
                    let (s, part) = rest.split_once('-').unwrap_or((rest, ""));
                    let Some(i) = side_index(s, rtl) else { return };
                    match part {
                        "" => self.border[i] = from.border[i],
                        "width" => self.border[i].width = from.border[i].width,
                        "style" => self.border[i].style = from.border[i].style,
                        "color" => self.border[i].color = from.border[i].color,
                        _ => {}
                    }
                }
            }
        }
    }

    /// The per-side longhands: `margin-top`, `border-left-color`, ...
    /// A side's margin, padding or border; false if `name` isn't one.
    fn apply_side(&mut self, name: &str, lower: &str, original: &str, size: f32) -> bool {
        let rtl = self.rtl;
        let side = |s: &str| side_index(s, rtl);
        if let Some(rest) = name.strip_prefix("margin-") {
            let Some(i) = side(rest) else { return false };
            if let Some(l) = length(lower, size) {
                self.margin[i] = l;
            }
        } else if let Some(rest) = name.strip_prefix("padding-") {
            let Some(i) = side(rest) else { return false };
            if let Some(l) = length(lower, size) {
                self.padding[i] = nonnegative(l);
            }
        } else if let Some(rest) = name.strip_prefix("border-") {
            let (s, part) = rest.split_once('-').unwrap_or((rest, ""));
            let Some(i) = side(s) else { return false };
            match part {
                "" => {
                    if let Some(b) = border(lower, size) {
                        self.border[i] = b;
                    }
                }
                "width" => set(&mut self.border[i].width, border_width(lower, size)),
                "style" => set(&mut self.border[i].style, border_style(lower)),
                "color" => {
                    if let Some(c) = color::parse(original) {
                        self.border[i].color = Some(c);
                    }
                }
                _ => {}
            }
        } else {
            return false;
        }
        true
    }

    /// `font: [style] [weight] size[/line-height] family`.
    fn font_shorthand(&mut self, lower: &str, parent_size: f32) {
        let words: Vec<&str> = tokens(lower).collect();
        let Some(at) = words
            .iter()
            .position(|w| font_size(split_slash(w).map_or(*w, |(s, _)| s), parent_size).is_some())
        else {
            return;
        };
        let mut italic = false;
        let mut weight_value = 400;
        for w in &words[..at] {
            match *w {
                "italic" | "oblique" => italic = true,
                "normal" | "small-caps" => {}
                w => match weight(w, self.font_weight) {
                    Some(n) => weight_value = n,
                    None => return,
                },
            }
        }
        let (size_word, lh) = match split_slash(words[at]) {
            Some((s, l)) => (s, Some(l)),
            None => (words[at], None),
        };
        let Some(size) = font_size(size_word, parent_size) else { return };
        self.italic = italic;
        self.font_weight = weight_value;
        self.font_size = size;
        self.line_height = lh.and_then(|l| line_height(l, size)).unwrap_or(LineHeight::Normal);
        let family_text = words[at + 1..].join(" ");
        if !family_text.is_empty() {
            self.family = family(&family_text);
        }
    }
}

/// The properties [`Style::apply`] reads; per-side longhands (`margin-top`,
/// `border-left-color`) are recognized by [`known_property`].
const PROPERTIES: &[&str] = &[
    "display",
    "color",
    "background-color",
    "background",
    "background-image",
    "background-repeat",
    "background-position",
    "background-size",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "font",
    "line-height",
    "letter-spacing",
    "word-spacing",
    "text-align",
    "vertical-align",
    "text-decoration",
    "text-decoration-line",
    "text-decoration-color",
    "text-decoration-style",
    "text-overflow",
    "text-transform",
    "white-space",
    "overflow-wrap",
    "word-wrap",
    "word-break",
    "text-indent",
    "margin",
    "padding",
    "border",
    "border-width",
    "border-style",
    "border-color",
    "border-radius",
    "width",
    "height",
    "min-width",
    "max-width",
    "min-height",
    "max-height",
    "list-style-type",
    "list-style",
    "visibility",
    "overflow",
    "float",
    "clear",
    "overflow-x",
    "overflow-y",
    "opacity",
    "border-collapse",
    "border-spacing",
    "table-layout",
    "box-sizing",
    "direction",
];

/// The furthest a `z-index` goes, either way.
pub const MAX_Z_INDEX: i32 = 1_000_000;

/// Properties [`Style::apply`] doesn't read whose values a census counts too
/// ([`crate::Dropped::UnreadValue`]): positioning, so the census shows how
/// pages use it (`relative` in place, `absolute` over something, or a box
/// sent off-screen to hide it) before the renderer does.
pub const UNREAD_COUNTED: [&str; 6] = ["position", "top", "right", "bottom", "left", "inset"];

/// A value of one of [`UNREAD_COUNTED`] as a census counts it: its
/// [`value_class`], or `<off-screen>` for an offset far enough out to hide a
/// box (-500px, -30em or more; mail's `left: -9999px`).
pub fn unread_value_class(name: &str, value: &str) -> String {
    let v = value.trim().to_ascii_lowercase();
    if name != "position" {
        let first = v.split_whitespace().next().unwrap_or("");
        let split = first.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(first.len());
        let (n, unit) = first.split_at(split);
        let far = match (n.parse::<f32>(), unit) {
            (Ok(n), "px" | "") => n <= -500.0,
            (Ok(n), "em" | "rem") => n <= -30.0,
            _ => false,
        };
        if far {
            return "<off-screen>".into();
        }
    }
    value_class(&v)
}

/// Whether [`Style::apply`] reads property `name` at all.
pub fn known_property(name: &str) -> bool {
    const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
    if PROPERTIES.contains(&name) {
        return true;
    }
    if let Some((first, _, _)) = physical(name, false) {
        return known_property(&first) || UNREAD_COUNTED.contains(&first.as_str());
    }
    if let Some(side) = name.strip_prefix("margin-").or_else(|| name.strip_prefix("padding-")) {
        return SIDES.contains(&side) || matches!(side, "inline-start" | "inline-end");
    }
    if corner_index(name).is_some() {
        return true;
    }
    if let Some(rest) = name.strip_prefix("border-") {
        let (side, part) = rest.split_once('-').unwrap_or((rest, ""));
        return SIDES.contains(&side) && matches!(part, "" | "width" | "style" | "color");
    }
    false
}

/// A side's index in [`Sides`] (top, right, bottom, left), with the logical
/// sides (`inline-start`) by the direction set so far (`direction` is applied
/// before the rest).
fn side_index(s: &str, rtl: bool) -> Option<usize> {
    match s {
        "top" => Some(0),
        "right" => Some(1),
        "bottom" => Some(2),
        "left" => Some(3),
        "inline-start" => Some(if rtl { 1 } else { 3 }),
        "inline-end" => Some(if rtl { 3 } else { 1 }),
        _ => None,
    }
}

/// The physical property, or the two, that a logical one (`padding-inline`,
/// `margin-block-start`, `inline-size`, `inset-inline-end`,
/// `border-start-end-radius`) sets, in a horizontal writing mode going right
/// to left (`rtl`) or not. With two, whether the value has one for each
/// (`padding-inline: 1px 2px`) or is given to both whole (`border-inline`).
/// `margin-` and `padding-inline-start` and `-end` are sides already
/// ([`side_index`]).
pub(crate) fn physical(name: &str, rtl: bool) -> Option<(String, Option<String>, bool)> {
    // Asked of every declaration, and nearly none is one: one pass over the
    // name for `block`'s k, `inl`, `-sta` or `-end` settles most.
    let b = name.as_bytes();
    let maybe = (0..b.len()).any(|i| match b[i] {
        b'k' => true,
        b'i' => b[i + 1..].starts_with(b"nl"),
        b'-' => b[i + 1..].starts_with(b"sta") || b[i + 1..].starts_with(b"end"),
        _ => false,
    });
    if !maybe
        || (!name.contains("inline")
            && !name.contains("block")
            && !name.contains("-start-")
            && !name.contains("-end-"))
    {
        return None;
    }
    let (start, end) = if rtl { ("right", "left") } else { ("left", "right") };
    // A logical side, or both of an axis.
    let sides = |s: &str| -> Option<(&'static str, Option<&'static str>)> {
        Some(match s {
            "inline-start" => (start, None),
            "inline-end" => (end, None),
            "block-start" => ("top", None),
            "block-end" => ("bottom", None),
            "inline" => (start, Some(end)),
            "block" => ("top", Some("bottom")),
            _ => return None,
        })
    };
    let one = |n: &str| Some((n.to_string(), None, false));
    let corner = |ltr: &str, other: &str| one(if rtl { other } else { ltr });
    match name {
        "inline-size" => return one("width"),
        "block-size" => return one("height"),
        "min-inline-size" => return one("min-width"),
        "max-inline-size" => return one("max-width"),
        "min-block-size" => return one("min-height"),
        "max-block-size" => return one("max-height"),
        "overflow-inline" => return one("overflow-x"),
        "overflow-block" => return one("overflow-y"),
        "border-start-start-radius" => return corner("border-top-left-radius", "border-top-right-radius"),
        "border-start-end-radius" => return corner("border-top-right-radius", "border-top-left-radius"),
        "border-end-start-radius" => {
            return corner("border-bottom-left-radius", "border-bottom-right-radius");
        }
        "border-end-end-radius" => return corner("border-bottom-right-radius", "border-bottom-left-radius"),
        _ => {}
    }
    if let Some(rest) = name.strip_prefix("inset-") {
        let (a, b) = sides(rest)?;
        return Some((a.to_string(), b.map(str::to_string), true));
    }
    for prefix in ["margin-", "padding-"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            // `inline-start` and `inline-end` are read as sides.
            if matches!(rest, "inline-start" | "inline-end") {
                return None;
            }
            let (a, b) = sides(rest)?;
            return Some((format!("{prefix}{a}"), b.map(|b| format!("{prefix}{b}")), true));
        }
    }
    if let Some(rest) = name.strip_prefix("border-") {
        // `border-inline-start-width`: the side, then what of it.
        let (side, part) = ["-width", "-style", "-color"]
            .iter()
            .find_map(|p| rest.strip_suffix(p).map(|s| (s, *p)))
            .unwrap_or((rest, ""));
        let (a, b) = sides(side)?;
        // `border-inline-width: 1px 2px` has a value a side; `border-inline:
        // 1px solid` is all for both.
        return Some((format!("border-{a}{part}"), b.map(|b| format!("border-{b}{part}")), !part.is_empty()));
    }
    None
}

/// A CSS-wide keyword, which any property takes: see [`Style::apply_wide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wide {
    /// `inherit`: the parent's value.
    Inherit,
    /// `initial`: the property's initial value.
    Initial,
    /// `unset`, and `revert`: `inherit` for an inherited property, `initial`
    /// for the rest. (`revert` goes back to the browser's own style, which
    /// is read as the same here.)
    Unset,
}

/// `value` as a CSS-wide keyword, if it is one.
pub fn wide_keyword(value: &str) -> Option<Wide> {
    let v = value.trim();
    [("inherit", Wide::Inherit), ("initial", Wide::Initial), ("unset", Wide::Unset), ("revert", Wide::Unset)]
        .into_iter()
        .find(|(k, _)| v.eq_ignore_ascii_case(k))
        .map(|(_, w)| w)
}

/// What [`Style::apply`] makes of a declaration, for the dropped-feature census.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// It changes the style (or would, from some other style).
    Applied,
    /// A property it doesn't read.
    UnknownProperty,
    /// A property it reads, with a value it can't use.
    UnusedValue,
    /// Used, but as something simpler: `display: flex` lays out as a block.
    Approximated,
}

/// Whether `name: value` is something this draws, for `@supports`. With
/// `page_styles`, as [`Style::apply_first_party`] has it.
pub(crate) fn supports(name: &str, value: &str, page_styles: bool) -> bool {
    if name.starts_with("--") {
        return true;
    }
    let name = name.to_ascii_lowercase();
    // What a `var()` comes to isn't asked.
    if values::Needs::of(value).vars {
        return known_property(&name);
    }
    if page_styles && mask_property(&name).is_some() {
        return true;
    }
    if page_styles {
        let base = Style::default();
        let mut s = base.clone();
        s.apply_first_party(&name, value, 16.0);
        if s != base {
            return true;
        }
    }
    let sizes = values::Sizes { width: 1000.0, height: 800.0, rem: 16.0, share: false };
    verdict(&name, &values::with_sizes(value, &sizes)) == Verdict::Applied
}

/// The background property that mask property `name` is read as (a mask is
/// kept as the box's background picture): for `mask`, `mask-image`,
/// `mask-size`, `mask-position` and `mask-repeat`, and their `-webkit-` names.
pub(crate) fn mask_property(name: &str) -> Option<&'static str> {
    Some(match name.strip_prefix("-webkit-").unwrap_or(name) {
        "mask" => "background",
        "mask-image" => "background-image",
        "mask-size" => "background-size",
        "mask-position" => "background-position",
        "mask-repeat" => "background-repeat",
        _ => return None,
    })
}

/// Whether declaration `name: value` changes anything: tried on the initial
/// style and on one that differs from it in every property, so a value that
/// happens to equal one of them still shows up as used.
pub fn verdict(name: &str, value: &str) -> Verdict {
    static OTHER: std::sync::OnceLock<Style> = std::sync::OnceLock::new();
    if !known_property(name) {
        return Verdict::UnknownProperty;
    }
    // Normalize applies these with the parent's style (Style::apply_wide).
    if wide_keyword(value).is_some() {
        return Verdict::Applied;
    }
    let approximated = ["flex", "grid", "inline-flex", "inline-grid", "inline-table", "contents"];
    if name == "display" && approximated.contains(&value.trim().to_ascii_lowercase().as_str()) {
        return Verdict::Approximated;
    }
    let other = OTHER.get_or_init(|| {
        let mut s = Style::default();
        for (n, v) in [
            ("display", "inline-block"),
            ("color", "#123456"),
            ("background-color", "#654321"),
            ("background-image", "url(a.png)"),
            ("background-repeat", "no-repeat"),
            ("background-position", "center"),
            ("background-size", "cover"),
            ("font-family", "monospace"),
            ("font-size", "31px"),
            ("font-weight", "900"),
            ("font-style", "italic"),
            ("line-height", "3.3"),
            ("letter-spacing", "3px"),
            ("word-spacing", "5px"),
            ("text-align", "justify"),
            ("vertical-align", "super"),
            ("text-decoration", "underline overline line-through"),
            ("text-decoration-color", "red"),
            ("text-decoration-style", "dotted"),
            ("text-overflow", "ellipsis"),
            ("text-transform", "capitalize"),
            ("white-space", "pre-line"),
            ("overflow-wrap", "anywhere"),
            ("word-break", "break-all"),
            ("text-indent", "33px"),
            ("margin", "33px"),
            ("padding", "33px"),
            ("border", "3px dashed #222"),
            ("border-radius", "3px"),
            ("width", "333px"),
            ("height", "333px"),
            ("min-width", "33px"),
            ("max-width", "3333px"),
            ("min-height", "33px"),
            ("max-height", "3333px"),
            ("list-style-type", "upper-roman"),
            ("visibility", "hidden"),
            ("overflow", "hidden"),
            ("float", "left"),
            ("clear", "both"),
            ("opacity", "0.33"),
            ("border-collapse", "collapse"),
            ("border-spacing", "3px"),
            ("table-layout", "fixed"),
            ("box-sizing", "border-box"),
            ("direction", "rtl"),
        ] {
            s.apply(n, v, 16.0);
        }
        s
    });
    for base in [&Style::default(), other] {
        let mut s = base.clone();
        s.apply(name, value, 16.0);
        if s != *base {
            return Verdict::Applied;
        }
    }
    Verdict::UnusedValue
}

/// A value's kind, for counting unused values together: a function's name
/// (`calc()`, `var()`, `url()`), a number's unit (`<number>vw`), or the first
/// keyword (`flex`).
pub fn value_class(value: &str) -> String {
    let v = value.trim().to_ascii_lowercase();
    if let Some(open) = v.find('(') {
        let name = v[..open].rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).next().unwrap_or("");
        return format!("{name}()");
    }
    let first = v.split_whitespace().next().unwrap_or("");
    let numeric = first.trim_start_matches(['-', '+']).starts_with(|c: char| c.is_ascii_digit() || c == '.');
    if numeric {
        let unit: String = first.chars().skip_while(|c| !c.is_ascii_alphabetic() && *c != '%').collect();
        return format!("<number>{unit}");
    }
    first.chars().take(32).collect()
}

fn set<T>(slot: &mut T, value: Option<T>) {
    if let Some(v) = value {
        *slot = v;
    }
}

/// `box-shadow`: `none`, or a comma-separated list of shadows, each up to
/// four lengths (offsets, blur, spread), a colour and `inset`, in any order
/// as long as the lengths are together. `None` if any shadow doesn't parse,
/// which leaves the property as it was.
fn box_shadows(v: &str, em: f32) -> Option<Vec<Shadow>> {
    if v.trim().eq_ignore_ascii_case("none") {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for part in split_commas(v) {
        let mut lengths = Vec::new();
        let (mut color, mut inset, mut done_lengths) = (None, false, false);
        for t in tokens(part) {
            if t.eq_ignore_ascii_case("inset") {
                if inset {
                    return None;
                }
                inset = true;
                done_lengths |= !lengths.is_empty();
            } else if let Some(l) = px(&t.to_ascii_lowercase(), em) {
                if done_lengths || lengths.len() == 4 {
                    return None;
                }
                lengths.push(l);
            } else {
                let c = color::parse(t)?;
                if color.is_some() {
                    return None;
                }
                color = Some(c);
                done_lengths |= !lengths.is_empty();
            }
        }
        let [x, y, ref rest @ ..] = lengths[..] else { return None };
        let blur = rest.first().copied().unwrap_or(0.0);
        if blur < 0.0 {
            return None;
        }
        let spread = rest.get(1).copied().unwrap_or(0.0);
        let clamp = |v: f32| v.clamp(-MAX_LENGTH, MAX_LENGTH);
        out.push(Shadow {
            x: clamp(x),
            y: clamp(y),
            blur: blur.min(MAX_SHADOW_BLUR),
            spread: clamp(spread),
            color,
            inset,
        });
    }
    out.truncate(MAX_SHADOWS);
    Some(out)
}

/// An `aspect-ratio` value: `Some(None)` for `auto`, `None` for one that
/// doesn't parse.
/// One end of a grid track's size: a length, a percentage, `fr`, `auto`,
/// `min-content` or `max-content`.
fn breadth(t: &str, em: f32) -> Option<Breadth> {
    Some(match t {
        "auto" => Breadth::Auto,
        "min-content" => Breadth::MinContent,
        "max-content" => Breadth::MaxContent,
        _ => {
            if let Some(n) = t.strip_suffix("fr") {
                let n = number(n)?;
                return (n >= 0.0).then_some(Breadth::Fr(n.min(MAX_FLEX)));
            }
            match length(t, em)? {
                Length::Px(v) if v >= 0.0 => Breadth::Px(v),
                Length::Percent(p) if p >= 0.0 => Breadth::Percent(p),
                // `min(100%, 300px)`, as a track that shrinks with a narrow
                // grid: its limit, as tracks have no such size.
                Length::Calc(c) if c.max < MAX_LENGTH => Breadth::Px(c.max.max(c.min).max(0.0)),
                Length::Calc(c) if c.min > 0.0 => Breadth::Px(c.min),
                _ => return None,
            }
        }
    })
}

/// A grid track's size: a [`breadth`], `minmax(a, b)` or `fit-content(l)`
/// (taken as `minmax(auto, l)`).
fn track(t: &str, em: f32) -> Option<Track> {
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
        let mut sizes = split_commas(inner);
        let (a, b) = (sizes.next()?, sizes.next()?);
        if sizes.next().is_some() {
            return None;
        }
        let (min, max) = (breadth(a.trim(), em)?, breadth(b.trim(), em)?);
        return (!matches!(min, Breadth::Fr(_))).then_some(Track { min, max });
    }
    if let Some(inner) = t.strip_prefix("fit-content(").and_then(|r| r.strip_suffix(')')) {
        let max = breadth(inner.trim(), em).filter(|b| matches!(b, Breadth::Px(_) | Breadth::Percent(_)))?;
        return Some(Track { min: Breadth::Auto, max });
    }
    let b = breadth(t, em)?;
    Some(Track { min: if let Breadth::Fr(_) = b { Breadth::Auto } else { b }, max: b })
}

/// A grid track list (`grid-template-columns`): its tracks, `repeat()`s
/// written out, a `repeat(auto-fill, ...)` or `(auto-fit, ...)` apart, and
/// the lines' names (not those in a `repeat()`). `none` is no tracks.
fn track_list(v: &str, em: f32) -> Option<TrackList> {
    let mut out = Vec::new();
    let mut auto: Option<AutoRepeat> = None;
    let mut names: Vec<LineName> = Vec::new();
    if v.trim() == "none" {
        return Some((out, auto, names));
    }
    // Names in brackets go apart: `[a b]` may hold spaces.
    let (mut v, mut rest) = (String::new(), v);
    while let Some(open) = rest.find('[') {
        let close = rest[open..].find(']').map_or(rest.len(), |c| open + c);
        v.push_str(&rest[..open]);
        v.push_str(" [");
        v.push_str(&rest[open + 1..close].replace(char::is_whitespace, ","));
        v.push_str("] ");
        rest = rest.get(close + 1..).unwrap_or("");
    }
    v.push_str(rest);
    for t in tokens(&v) {
        if let Some(inside) = t.strip_prefix('[') {
            // Names after an auto repeat are on lines not known yet.
            for name in inside.trim_end_matches(']').split(',').filter(|n| !n.is_empty()) {
                let line = out.len() as u16 + 1;
                let start = name.strip_suffix("-start").map(|n| (n, Some(false)));
                let edge = start.or(name.strip_suffix("-end").map(|n| (n, Some(true))));
                for (name, end) in [Some((name, None)), edge].into_iter().flatten() {
                    let name = GridName::of(name);
                    let new = names.iter().all(|n| (n.name, n.end) != (name, end));
                    if auto.is_none() && names.len() < MAX_AREAS && new {
                        names.push(LineName { name, line, end });
                    }
                }
            }
            continue;
        }
        if let Some(inner) = t.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) {
            let (count, list) = inner.split_once(',')?;
            let sizes = tokens(list).filter(|t| !t.starts_with('['));
            let tracks: Vec<Track> = sizes.map(|t| track(t, em)).collect::<Option<_>>()?;
            if tracks.is_empty() {
                return None;
            }
            match count.trim() {
                c @ ("auto-fill" | "auto-fit") => {
                    // One a list, and only of sizes it can count.
                    let fixed = |b: Breadth| matches!(b, Breadth::Px(_) | Breadth::Percent(_));
                    if auto.is_some() || !tracks.iter().all(|t| fixed(t.min) || fixed(t.max)) {
                        return None;
                    }
                    auto = Some(AutoRepeat { fit: c == "auto-fit", at: out.len() as u16, tracks });
                }
                c => {
                    let n: usize = c.parse().ok().filter(|&n| n >= 1)?;
                    for _ in 0..n.min(MAX_TRACKS) {
                        if out.len() + tracks.len() > MAX_TRACKS {
                            break;
                        }
                        out.extend_from_slice(&tracks);
                    }
                }
            }
        } else {
            out.push(track(t, em)?);
        }
        out.truncate(MAX_TRACKS);
    }
    names.retain(|n| n.line as usize <= out.len() + 1);
    Some((out, auto, names))
}

/// A track list's tracks, its auto repeat and its lines' names.
type TrackList = (Vec<Track>, Option<AutoRepeat>, Vec<LineName>);

/// `grid-template-areas`: a string a row, a name a column (`.` for none).
/// Each area is one rectangle, and every row as long. `none` is no areas.
fn grid_areas(v: &str) -> Option<Vec<GridArea>> {
    if v.trim() == "none" {
        return Some(Vec::new());
    }
    let mut rows: Vec<&str> = Vec::new();
    let mut rest = v.trim();
    while let Some(quote) = rest.chars().next() {
        if quote != '"' && quote != '\'' {
            return None;
        }
        let close = rest[1..].find(quote)? + 1;
        rows.push(&rest[1..close]);
        rest = rest[close + 1..].trim_start();
    }
    areas_of(&rows)
}

fn areas_of(rows: &[&str]) -> Option<Vec<GridArea>> {
    let mut areas: Vec<GridArea> = Vec::new();
    let mut columns = None;
    if rows.is_empty() || rows.len() > MAX_AREAS {
        return None;
    }
    for (r, row) in rows.iter().enumerate() {
        let names: Vec<&str> = row.split_whitespace().collect();
        if names.is_empty() || names.len() > MAX_AREAS || *columns.get_or_insert(names.len()) != names.len() {
            return None;
        }
        let (r, mut c) = (r as u16 + 1, 0);
        while c < names.len() {
            let name = names[c];
            let run = names[c..].iter().take_while(|n| **n == name).count();
            let (from, to) = (c as u16 + 1, (c + run) as u16 + 1);
            c += run;
            if name.bytes().all(|b| b == b'.') {
                continue;
            }
            if !name.chars().all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_') {
                return None;
            }
            let id = GridName::of(name);
            let full = areas.len() >= MAX_AREAS;
            match areas.iter_mut().find(|a| a.name == id) {
                // The row below, across the same columns.
                Some(a) if a.rows[1] == r && a.columns == [from, to] => a.rows[1] = r + 1,
                Some(_) => return None,
                None if full => {}
                None => areas.push(GridArea {
                    name: id,
                    start: GridName::of(&format!("{name}-start")),
                    end: GridName::of(&format!("{name}-end")),
                    rows: [r, r + 1],
                    columns: [from, to],
                }),
            }
        }
    }
    Some(areas)
}

/// The rows of `grid-template`: a track list, or strings of area names,
/// each with its row's size after it (`auto` if none) and lines' names
/// round it.
fn template_rows(v: &str, em: f32) -> Option<(TrackList, Vec<GridArea>)> {
    if !v.contains(['"', '\'']) {
        return Some((track_list(v, em)?, Vec::new()));
    }
    let (mut strings, mut sizes) = (Vec::new(), String::new());
    let mut rest = v.trim();
    // Whether the row before has its size yet.
    let mut sized = true;
    while !rest.is_empty() {
        let first = rest.chars().next()?;
        if first == '"' || first == '\'' {
            if !sized {
                sizes.push_str(" auto");
            }
            let close = rest[1..].find(first)? + 1;
            strings.push(&rest[1..close]);
            rest = rest[close + 1..].trim_start();
            sized = false;
            continue;
        }
        let end = if first == '[' { rest.find(']')? + 1 } else { tokens(rest).next()?.len() };
        // Names after a row are on the line below it.
        if first == '[' && !sized {
            sizes.push_str(" auto");
            sized = true;
        } else if first != '[' {
            if sized {
                return None;
            }
            sized = true;
        }
        sizes.push(' ');
        sizes.push_str(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    if !sized {
        sizes.push_str(" auto");
    }
    let rows = track_list(&sizes, em)?;
    (rows.1.is_none() && rows.0.len() == strings.len()).then_some(())?;
    Some((rows, areas_of(&strings)?))
}

/// A grid line: `auto`, a number other than 0, `span` and one, or a name.
/// A name with a number or `span` isn't read: it's the number alone.
fn grid_line(v: &str) -> Option<GridLine> {
    let mut span = false;
    let mut n: Option<i64> = None;
    let mut name = None;
    for t in v.split_whitespace() {
        match t {
            "span" => span = true,
            "auto" => return Some(GridLine::Auto),
            _ => match t.parse::<i64>() {
                Ok(v) => n = Some(v),
                Err(_) if t.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') => {
                    name = Some(GridName::of(t));
                }
                Err(_) => return None,
            },
        }
    }
    if let (false, None, Some(name)) = (span, n, name) {
        return Some(GridLine::Named(name));
    }
    let max = MAX_TRACKS as i64;
    Some(match (span, n) {
        (true, Some(n)) if n >= 1 => GridLine::Span(n.min(max) as u16),
        (true, None) => GridLine::Span(1),
        (true, _) => return None,
        (false, Some(0)) => return None,
        (false, Some(n)) => GridLine::Line(n.clamp(-max, max) as i16),
        (false, None) => GridLine::Auto,
    })
}

fn aspect_ratio(v: &str) -> Option<Option<AspectRatio>> {
    let v = v.trim().to_ascii_lowercase();
    let (auto, rest) = if let Some(r) = v.strip_prefix("auto") {
        (true, r.trim())
    } else if let Some(r) = v.strip_suffix("auto") {
        (true, r.trim())
    } else {
        (false, v.as_str())
    };
    if rest.is_empty() {
        return auto.then_some(None);
    }
    let number = |t: &str| t.trim().parse::<f32>().ok().filter(|n| n.is_finite() && *n >= 0.0);
    let (w, h) = match rest.split_once('/') {
        Some((w, h)) => (number(w)?, number(h)?),
        None => (number(rest)?, 1.0),
    };
    // A ratio with a zero in it is `auto` (CSS Sizing 4 says it's degenerate).
    if w == 0.0 || h == 0.0 {
        return Some(None);
    }
    let ratio = (w / h).clamp(1.0 / MAX_ASPECT_RATIO, MAX_ASPECT_RATIO);
    Some(Some(AspectRatio { ratio, auto }))
}

/// A gradient function (`linear-gradient(…)`, `radial-gradient(…)` or a
/// `repeating-` one) as a [`Gradient`]; `None` for anything else, or one
/// that doesn't parse.
fn gradient(t: &str, em: f32) -> Option<Gradient> {
    let open = t.find('(')?;
    let name = t[..open].trim().to_ascii_lowercase();
    let inner = t[open + 1..].strip_suffix(')')?;
    let (repeating, name) = match name.strip_prefix("repeating-") {
        Some(n) => (true, n.to_string()),
        None => (false, name),
    };
    let mut parts: Vec<&str> = split_commas(inner).map(str::trim).collect();
    let lower = parts.first()?.to_ascii_lowercase();
    let kind = match name.as_str() {
        "linear-gradient" => match linear_direction(&lower) {
            Some(k) => {
                parts.remove(0);
                k
            }
            None => GradientKind::Linear { angle: 180.0 },
        },
        "radial-gradient" => match radial_shape(&lower, em) {
            Some(k) => {
                parts.remove(0);
                k
            }
            None => GradientKind::Radial {
                circle: false,
                size: RadialSize::FarthestCorner,
                at: [Length::Percent(50.0); 2],
            },
        },
        _ => return None,
    };
    let mut stops = Vec::new();
    for p in parts {
        let mut words = tokens(p);
        let color = color::parse(words.next()?)?;
        let mut ats = 0;
        for w in words {
            let at = length(&w.to_ascii_lowercase(), em).filter(|l| *l != Length::Auto)?;
            // `red 10% 20%` is two stops of one colour.
            stops.push(ColorStop { color, at: Some(at) });
            ats += 1;
            if ats > 2 {
                return None;
            }
        }
        if ats == 0 {
            stops.push(ColorStop { color, at: None });
        }
    }
    if stops.len() < 2 {
        return None;
    }
    stops.truncate(MAX_STOPS);
    Some(Gradient { kind, stops, repeating })
}

/// A linear gradient's first argument, if it's a direction: an angle or
/// `to` a side or corner.
fn linear_direction(v: &str) -> Option<GradientKind> {
    if let Some(sides) = v.strip_prefix("to ") {
        let (mut x, mut y) = (None, None);
        for w in sides.split_whitespace() {
            match w {
                "left" | "right" if x.is_none() => x = Some(w == "right"),
                "top" | "bottom" if y.is_none() => y = Some(w == "bottom"),
                _ => return None,
            }
        }
        return Some(match (x, y) {
            (Some(right), Some(bottom)) => GradientKind::Corner { right, bottom },
            (Some(right), None) => GradientKind::Linear { angle: if right { 90.0 } else { 270.0 } },
            (None, Some(bottom)) => GradientKind::Linear { angle: if bottom { 180.0 } else { 0.0 } },
            (None, None) => return None,
        });
    }
    let (n, unit) = split_number(v)?;
    let degrees = match unit {
        "deg" => n,
        "grad" => n * 0.9,
        "rad" => n.to_degrees(),
        "turn" => n * 360.0,
        "" if n == 0.0 => 0.0,
        _ => return None,
    };
    degrees.is_finite().then(|| GradientKind::Linear { angle: degrees.rem_euclid(360.0) })
}

/// A radial gradient's first argument, if it's its shape, size and centre:
/// `circle`, `ellipse`, a size keyword or lengths, then `at` a position.
fn radial_shape(v: &str, em: f32) -> Option<GradientKind> {
    let (shape, at) = match v.split_once("at ") {
        Some((s, a)) if s.is_empty() || s.ends_with(' ') => (s.trim(), Some(a)),
        _ => (v.trim(), None),
    };
    let (mut circle, mut size, mut lengths) = (None, None, Vec::new());
    for w in shape.split_whitespace() {
        match w {
            "circle" | "ellipse" if circle.is_none() => circle = Some(w == "circle"),
            "closest-side" if size.is_none() => size = Some(RadialSize::ClosestSide),
            "farthest-side" if size.is_none() => size = Some(RadialSize::FarthestSide),
            "closest-corner" if size.is_none() => size = Some(RadialSize::ClosestCorner),
            "farthest-corner" if size.is_none() => size = Some(RadialSize::FarthestCorner),
            _ => match length(w, em) {
                Some(l @ (Length::Px(_) | Length::Percent(_))) if size.is_none() && lengths.len() < 2 => {
                    lengths.push(nonnegative(l))
                }
                _ => return None,
            },
        }
    }
    let size = match (size, lengths.as_slice()) {
        (Some(s), []) => s,
        (None, []) => RadialSize::FarthestCorner,
        // One length is a circle's radius; a circle's can't be a percentage.
        (None, [Length::Px(r)]) if circle != Some(false) => {
            circle = Some(true);
            RadialSize::Given(Length::Px(*r), Length::Px(*r))
        }
        (None, [w, h]) if circle != Some(true) => {
            circle = Some(false);
            RadialSize::Given(*w, *h)
        }
        _ => return None,
    };
    let at = match at {
        Some(a) => position(tokens(a), |t: &str| length(t, em))?,
        None if shape.is_empty() => return None,
        None => [Length::Percent(50.0); 2],
    };
    Some(GradientKind::Radial { circle: circle.unwrap_or(false), size, at })
}

/// `v` either side of its first `/` that isn't in a function (`calc(1px / 2)`).
fn split_slash(v: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    for (i, c) in v.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            '/' if depth <= 0 => return Some((&v[..i], &v[i + 1..])),
            _ => {}
        }
    }
    None
}

/// The parts of a comma-separated list, keeping functions (`rgb(1, 2, 3)`)
/// whole.
fn split_commas(v: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(v);
    std::iter::from_fn(move || {
        let s = rest?;
        let mut depth = 0i32;
        for (i, c) in s.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                ',' if depth <= 0 => {
                    rest = Some(&s[i + 1..]);
                    return Some(&s[..i]);
                }
                _ => {}
            }
        }
        rest = None;
        Some(s)
    })
}

/// Space-separated words, keeping functions such as `rgb(1, 2, 3)` whole.
/// A `background` or `background-image` value's picture, if it has one:
/// `Some(None)` where it sets none (`none`, a gradient, a colour alone).
/// `None` for any other property, or a value that keeps what was there.
pub fn background_url<'v>(name: &str, value: &'v str) -> Option<Option<&'v str>> {
    let keeps = |v: &str| {
        matches!(v.trim().to_ascii_lowercase().as_str(), "inherit" | "initial" | "unset" | "revert")
    };
    match name {
        "background" | "background-image" if !keeps(value) => {
            Some(tokens(picture_layer(value)).find_map(url_of))
        }
        _ => None,
    }
}

/// Of a background value's comma-separated layers, the first with a picture
/// (`url(…)`), or the first if none has.
fn picture_layer(value: &str) -> &str {
    split_commas(value).find(|l| tokens(l).any(|t| url_of(t).is_some())).unwrap_or_else(|| first_layer(value))
}

fn first_layer(value: &str) -> &str {
    split_commas(value).next().unwrap_or(value)
}

/// The keywords a `background` shorthand may give besides a colour and a
/// picture: its repeat, attachment, position, size and boxes.
const BACKGROUND_WORDS: &[&str] = &[
    "repeat",
    "repeat-x",
    "repeat-y",
    "no-repeat",
    "space",
    "round",
    "scroll",
    "fixed",
    "local",
    "top",
    "bottom",
    "left",
    "right",
    "center",
    "cover",
    "contain",
    "border-box",
    "padding-box",
    "content-box",
];

/// `url(…)`'s address, unquoted.
fn url_of(t: &str) -> Option<&str> {
    t.get(..4).filter(|p| p.eq_ignore_ascii_case("url("))?;
    let rest = t[4..].strip_suffix(')')?.trim();
    let rest = rest
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .or_else(|| rest.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))
        .unwrap_or(rest)
        .trim();
    (!rest.is_empty()).then_some(rest)
}

fn repeat(t: &str) -> Option<[bool; 2]> {
    match t {
        "repeat" => Some([true, true]),
        "no-repeat" => Some([false, false]),
        "repeat-x" => Some([true, false]),
        "repeat-y" => Some([false, true]),
        _ => None,
    }
}

/// `background-position` from its words: up to two, keywords or lengths.
/// With one, the other is `center`.
fn position<'v>(
    words: impl Iterator<Item = &'v str>,
    size: impl Fn(&str) -> Option<Length>,
) -> Option<[Length; 2]> {
    let (mut x, mut y) = (None, None);
    let mut lengths = Vec::new();
    let mut any = false;
    for w in words {
        match w {
            "left" => x = Some(Length::Percent(0.0)),
            "right" => x = Some(Length::Percent(100.0)),
            "top" => y = Some(Length::Percent(0.0)),
            "bottom" => y = Some(Length::Percent(100.0)),
            "center" => lengths.push(Length::Percent(50.0)),
            _ => match size(w) {
                Some(l) if l != Length::Auto => lengths.push(l),
                _ => continue,
            },
        }
        any = true;
    }
    if !any {
        return None;
    }
    let mut more = lengths.into_iter();
    let x = x.or_else(|| more.next());
    let y = y.or_else(|| more.next());
    Some([x.unwrap_or(Length::Percent(50.0)), y.unwrap_or(Length::Percent(50.0))])
}

fn background_size(v: &str, size: impl Fn(&str) -> Option<Length>) -> Option<BackgroundSize> {
    let mut words = tokens(v);
    let first = words.next()?;
    match first {
        "cover" => return Some(BackgroundSize::Cover),
        "contain" => return Some(BackgroundSize::Contain),
        _ => {}
    }
    let w = size(first)?;
    let h = words.next().map_or(Some(Length::Auto), &size)?;
    Some(if (w, h) == (Length::Auto, Length::Auto) {
        BackgroundSize::Auto
    } else {
        BackgroundSize::Size(w, h)
    })
}

fn tokens(v: &str) -> impl Iterator<Item = &str> {
    let mut rest = v.trim();
    std::iter::from_fn(move || {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }
        let mut depth = 0;
        let mut end = rest.len();
        for (i, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                c if c.is_whitespace() && depth <= 0 => {
                    end = i;
                    break;
                }
                _ => {}
            }
        }
        let t = &rest[..end];
        rest = &rest[end..];
        Some(t)
    })
}

/// One to four values, expanded to four sides as CSS does. (Into an
/// array, not a `Vec`: it runs for every `margin`, `padding` and corner.)
fn four<T: Copy>(v: &str, parse: impl Fn(&str) -> Option<T>) -> Option<[T; 4]> {
    let mut vals = [None; 4];
    for (n, t) in tokens(v).enumerate() {
        *vals.get_mut(n)? = Some(parse(t)?);
    }
    Some(match vals {
        [Some(a), None, None, None] => [a; 4],
        [Some(a), Some(b), None, None] => [a, b, a, b],
        [Some(a), Some(b), Some(c), None] => [a, b, c, b],
        [Some(a), Some(b), Some(c), Some(d)] => [a, b, c, d],
        _ => return None,
    })
}

/// A corner's longhand (`border-top-left-radius`), as its index in [`Radii`].
fn corner_index(name: &str) -> Option<usize> {
    let corner = name.strip_prefix("border-")?.strip_suffix("-radius")?;
    ["top-left", "top-right", "bottom-right", "bottom-left"].iter().position(|&c| c == corner)
}

/// One corner's radius: a length or percentage, never negative.
fn radius(t: &str, size: f32) -> Option<Length> {
    length(t, size)
        .filter(|l| matches!(*l, Length::Px(v) | Length::Percent(v) if v >= 0.0) || of_calc(l))
        .map(nonnegative)
}

/// `border-radius`: one to four radii across, then, after a `/`, one to
/// four down (the same as across without one), each set expanded to the
/// corners as `margin`'s values are to its sides. Any radius that isn't
/// one makes the whole value invalid, as CSS has it.
fn radii(v: &str, size: f32) -> Option<Radii> {
    if v == "0" || v == "0px" {
        return Some(Radii::SQUARE);
    }
    let (across, down) = match split_slash(v) {
        Some((a, d)) => (a, Some(d)),
        None => (v, None),
    };
    let x = four(across, |t| radius(t, size))?;
    let y = match down {
        Some(d) => four(d, |t| radius(t, size))?,
        None => x,
    };
    Some(Radii::new(std::array::from_fn(|i| [x[i], y[i]])))
}

/// One corner's longhand: its radius across, then down (the same if there's
/// only one).
fn corner(v: &str, size: f32) -> Option<[Length; 2]> {
    let mut t = tokens(v);
    let x = radius(t.next()?, size)?;
    let y = match t.next() {
        Some(d) => radius(d, size)?,
        None => x,
    };
    t.next().is_none().then_some([x, y])
}

fn sides(v: &str, size: f32, auto_ok: bool) -> Option<Sides<Length>> {
    let s = four(v, |t| length(t, size))?;
    if !auto_ok && s.contains(&Length::Auto) {
        return None;
    }
    Some(if auto_ok { s } else { s.map(nonnegative) })
}

fn of_calc(l: &Length) -> bool {
    matches!(l, Length::Calc(_))
}

fn nonnegative(l: Length) -> Length {
    match l {
        Length::Px(p) => Length::Px(p.max(0.0)),
        Length::Percent(p) => Length::Percent(p.max(0.0)),
        Length::Calc(c) => Length::Calc(c.nonnegative()),
        Length::Auto => Length::Auto,
    }
}

fn number(v: &str) -> Option<f32> {
    let v = v.trim();
    if v.ends_with(')') {
        return match values::calc(v, &|t| px(t, 0.0))? {
            values::Sum::Number(n) => Some(n),
            values::Sum::Length(_) => None,
        };
    }
    let n: f32 = v.parse().ok()?;
    n.is_finite().then_some(n)
}

/// A `calc()`, `min()`, `max()` or `clamp()` that's a length.
fn calc_length(v: &str, em: f32) -> Option<Length> {
    match values::calc(v, &|t| px(t, em))? {
        values::Sum::Length(c) => Some(values::length(c)),
        values::Sum::Number(_) => None,
    }
}

/// A length in pixels; `em` is of the element's own font size.
pub fn px(v: &str, em: f32) -> Option<f32> {
    if v.ends_with(')') {
        return match calc_length(v, em)? {
            Length::Px(p) => Some(p.clamp(-MAX_LENGTH, MAX_LENGTH)),
            _ => None,
        };
    }
    let (n, unit) = split_number(v)?;
    let px = match unit {
        "px" => n,
        "" if n == 0.0 => 0.0,
        "pt" => n * 4.0 / 3.0,
        "pc" => n * 16.0,
        "in" => n * 96.0,
        "cm" => n * 96.0 / 2.54,
        "mm" => n * 96.0 / 25.4,
        "em" => n * em,
        "rem" => n * 16.0,
        "ex" | "ch" => n * em * 0.5,
        _ => return None,
    };
    Some(px.clamp(-MAX_LENGTH, MAX_LENGTH))
}

/// A `width`, `height`, `min-width` or `max-width`: a [`length`] that isn't
/// negative, as CSS has no negative sizes (the declaration is ignored).
fn dimension(v: &str, em: f32) -> Option<Length> {
    // A `calc()` that comes to less than nothing is nothing.
    if v.ends_with(')') {
        return calc_length(v, em).map(nonnegative);
    }
    length(v, em).filter(|l| !matches!(l, Length::Px(p) | Length::Percent(p) if *p < 0.0))
}

/// A length as CSS writes it: `auto`, a percentage, or a number with a unit
/// (`px`, `pt`, `em`, `rem` and so on) turned into CSS pixels. The `em`
/// argument is the font size one `em` stands for, in CSS pixels. `None` if
/// it doesn't parse.
pub fn length(v: &str, em: f32) -> Option<Length> {
    let v = v.trim();
    if v == "auto" {
        return Some(Length::Auto);
    }
    if v.ends_with(')') {
        return calc_length(v, em);
    }
    if let Some(p) = v.strip_suffix('%') {
        return number(p).map(|p| Length::Percent(p.clamp(-MAX_PERCENT, MAX_PERCENT)));
    }
    px(v, em).map(Length::Px)
}

/// A length as an HTML attribute writes it: `600`, `600px` or `50%`.
pub fn attr_length(v: &str) -> Option<Length> {
    let v = v.trim();
    if let Some(p) = v.strip_suffix('%') {
        return number(p).filter(|p| *p >= 0.0).map(|p| Length::Percent(p.min(MAX_PERCENT)));
    }
    let (n, unit) = split_number(v)?;
    (n >= 0.0 && matches!(unit, "" | "px")).then(|| Length::Px(n.min(MAX_LENGTH)))
}

fn font_size(v: &str, parent: f32) -> Option<f32> {
    let px = match v {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "smaller" => parent / 1.2,
        "larger" => parent * 1.2,
        v if v.ends_with(')') => match calc_length(v, parent)? {
            Length::Px(p) => p.max(0.0),
            Length::Percent(p) => (p / 100.0 * parent).max(0.0),
            Length::Calc(c) => c.of(parent).max(0.0),
            Length::Auto => return None,
        },
        v => match v.strip_suffix('%') {
            Some(p) => number(p)? / 100.0 * parent,
            None => px(v, parent)?,
        },
    };
    if px == 0.0 {
        return Some(0.0);
    }
    (px > 0.0).then(|| px.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE))
}

fn weight(v: &str, parent: u16) -> Option<u16> {
    Some(match v {
        "normal" => 400,
        "bold" => 700,
        "bolder" => (parent + 300).min(900),
        "lighter" => parent.saturating_sub(300).max(100),
        v => {
            let n = number(v)?;
            if !(1.0..=1000.0).contains(&n) {
                return None;
            }
            n.round() as u16
        }
    })
}

fn line_height(v: &str, size: f32) -> Option<LineHeight> {
    if v == "normal" {
        return Some(LineHeight::Normal);
    }
    if let Some(Length::Calc(c)) = calc_length(v, size) {
        return Some(LineHeight::Px(c.of(size).clamp(0.0, MAX_LENGTH)));
    }
    if let Some(n) = number(v) {
        return (n >= 0.0).then(|| LineHeight::Factor(n.min(MAX_LINE_FACTOR)));
    }
    if let Some(p) = v.strip_suffix('%') {
        return number(p).filter(|p| *p >= 0.0).map(|p| LineHeight::Px((p / 100.0 * size).min(MAX_LENGTH)));
    }
    px(v, size).filter(|p| *p >= 0.0).map(LineHeight::Px)
}

fn family(v: &str) -> Family {
    let names = || v.split(',').map(|n| n.trim().trim_matches(|c| c == '"' || c == '\'').trim());
    // As a browser does: the first name there's a face for, a generic one
    // included.
    for name in names() {
        let found = match name {
            "monospace" | "ui-monospace" => Family::Mono,
            "serif" | "ui-serif" => Family::Serif,
            "sans-serif" | "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" => {
                Family::Sans
            }
            "arial" | "helvetica" => Family::Arial,
            "times" | "times new roman" => Family::Times,
            "courier" | "courier new" => Family::Courier,
            "georgia" => Family::Georgia,
            "calibri" => Family::Calibri,
            "cambria" => Family::Cambria,
            _ => continue,
        };
        return found;
    }
    // None: the first named face's kind (a browser would fall back to its
    // default font, but the kind is closer to what the sender saw).
    for name in names() {
        const MONO: [&str; 6] = ["mono", "courier", "consolas", "menlo", "monaco", "fixed"];
        const SERIF: [&str; 8] =
            ["times", "georgia", "garamond", "palatino", "cambria", "baskerville", "book antiqua", "didot"];
        if MONO.iter().any(|m| name.contains(m)) {
            return Family::Mono;
        }
        if SERIF.iter().any(|s| name.contains(s)) {
            return Family::Serif;
        }
        // Any other named face (Verdana, Roboto, ...) reads as sans-serif.
        if !name.is_empty() {
            return Family::Sans;
        }
    }
    Family::Sans
}

fn align(v: &str) -> Option<Align> {
    Some(match v {
        "stretch" | "normal" => Align::Stretch,
        "flex-start" | "start" | "self-start" | "baseline" | "first baseline" => Align::Start,
        "flex-end" | "end" | "self-end" => Align::End,
        "center" => Align::Center,
        _ => return None,
    })
}

fn display(v: &str) -> Option<Display> {
    Some(match v {
        "none" => Display::None,
        "block" | "flex" | "grid" | "flow-root" => Display::Block,
        "inline" | "contents" => Display::Inline,
        "inline-block" | "inline-flex" | "inline-grid" | "inline-table" => Display::InlineBlock,
        "list-item" => Display::ListItem,
        "table" => Display::Table,
        "table-row-group" | "table-header-group" | "table-footer-group" => Display::TableRowGroup,
        "table-row" => Display::TableRow,
        "table-cell" => Display::TableCell,
        "table-caption" => Display::TableCaption,
        "table-column" | "table-column-group" => Display::TableColumn,
        _ => return None,
    })
}

/// `text-align`'s value `v`, in lower case, or `None` if it isn't one.
pub fn text_align(v: &str) -> Option<TextAlign> {
    Some(match v {
        "left" | "-webkit-left" | "-moz-left" => TextAlign::Left,
        "right" | "-webkit-right" | "-moz-right" => TextAlign::Right,
        "center" | "middle" | "-webkit-center" | "-moz-center" => TextAlign::Center,
        "justify" => TextAlign::Justify,
        "start" | "end" => TextAlign::Start,
        _ => return None,
    })
}

/// `vertical-align`'s value `v`, in lower case, or `None` if it isn't one.
pub fn vertical_align(v: &str) -> Option<VerticalAlign> {
    Some(match v {
        "baseline" => VerticalAlign::Baseline,
        "top" | "text-top" => VerticalAlign::Top,
        "middle" | "center" => VerticalAlign::Middle,
        "bottom" | "text-bottom" => VerticalAlign::Bottom,
        "sub" => VerticalAlign::Sub,
        "super" => VerticalAlign::Super,
        _ => return None,
    })
}

fn list_style(v: &str) -> Option<ListStyle> {
    Some(match v {
        "none" => ListStyle::None,
        "disc" => ListStyle::Disc,
        "circle" => ListStyle::Circle,
        "square" => ListStyle::Square,
        "decimal" | "decimal-leading-zero" => ListStyle::Decimal,
        "lower-alpha" | "lower-latin" => ListStyle::LowerAlpha,
        "upper-alpha" | "upper-latin" => ListStyle::UpperAlpha,
        "lower-roman" => ListStyle::LowerRoman,
        "upper-roman" => ListStyle::UpperRoman,
        _ => return None,
    })
}

fn border_width(v: &str, size: f32) -> Option<f32> {
    match v {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        v => px(v, size).map(|w| w.clamp(0.0, MAX_BORDER)),
    }
}

fn decoration_style(v: &str) -> Option<DecorationStyle> {
    Some(match v {
        "solid" => DecorationStyle::Solid,
        "double" => DecorationStyle::Double,
        "dotted" => DecorationStyle::Dotted,
        "dashed" => DecorationStyle::Dashed,
        "wavy" => DecorationStyle::Wavy,
        _ => return None,
    })
}

/// A decoration colour: `currentcolor` is the text's own (`None`).
fn decoration_color(v: &str) -> Option<Option<Rgba>> {
    if v.eq_ignore_ascii_case("currentcolor") {
        return Some(None);
    }
    color::parse(v).map(Some)
}

/// A `text-decoration` word that isn't a colour: a line or a style.
fn is_decoration_word(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    matches!(t.as_str(), "none" | "underline" | "overline" | "line-through" | "blink")
        || decoration_style(&t).is_some()
}

fn border_style(v: &str) -> Option<BorderStyle> {
    Some(match v {
        "none" | "hidden" => BorderStyle::None,
        "solid" | "double" | "groove" | "ridge" | "inset" | "outset" => BorderStyle::Solid,
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        _ => return None,
    })
}

/// `border: [width] [style] [color]` in any order; what's left out takes its
/// initial value, as in CSS.
fn border(v: &str, size: f32) -> Option<Border> {
    let mut b = Border::NONE;
    if v == "none" || v == "0" {
        return Some(Border { width: 0.0, ..b });
    }
    for t in tokens(v) {
        if let Some(s) = border_style(t) {
            b.style = s;
        } else if let Some(w) = border_width(t, size) {
            b.width = w;
        } else {
            b.color = Some(color::parse(t)?);
        }
    }
    Some(b)
}

/// HTML's `align` attribute (on a `<p>`, `<div>` or cell, say), as a [`TextAlign`].
pub fn text_align_attr(v: &str) -> Option<TextAlign> {
    text_align(&v.trim().to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    #[test]
    fn logical_properties_set_the_physical_ones() {
        let s = styled(&[("padding-inline", "10px 30px"), ("margin-block", "4px"), ("inline-size", "200px")]);
        assert_eq!((s.padding[3], s.padding[1]), (Length::Px(10.0), Length::Px(30.0)));
        assert_eq!(
            (s.margin[0], s.margin[2], s.width),
            (Length::Px(4.0), Length::Px(4.0), Length::Px(200.0))
        );
        // Right to left, the start is the right. `direction` is applied first.
        let s = styled(&[
            ("direction", "rtl"),
            ("padding-inline", "10px 30px"),
            ("border-inline-start", "2px solid"),
        ]);
        assert_eq!((s.padding[1], s.padding[3]), (Length::Px(10.0), Length::Px(30.0)));
        assert_eq!((s.border[1].used_width(), s.border[3].used_width()), (2.0, 0.0));
        // A value a side, or all of it for both.
        let s = styled(&[
            ("border-block", "3px solid"),
            ("border-inline-width", "1px 5px"),
            ("border-inline-style", "solid"),
        ]);
        assert_eq!([0, 1, 2, 3].map(|i| s.border[i].used_width()), [3.0, 5.0, 3.0, 1.0]);
        // Three values are too many, and change nothing.
        assert_eq!(styled(&[("padding-inline", "1px 2px 3px")]).padding, Style::default().padding);
        for name in [
            "margin-inline",
            "padding-block-end",
            "border-block-start-color",
            "max-block-size",
            "border-end-end-radius",
        ] {
            assert!(known_property(name), "{name}");
        }
        assert!(!known_property("margin-inline-middle") && !known_property("border-inline-shape"));
        assert_eq!(physical("width", false), None);
    }

    #[test]
    fn radii_print_short_and_never_alike() {
        use Length::{Percent, Px};
        let one = format!("{:?}", Radii::each(Px(4.0)));
        assert_eq!(one, "Px(4.0)");
        assert_eq!(format!("{:?}", Radii::SQUARE), "square");
        let other = [
            Radii::each(Percent(4.0)),
            Radii::each(Px(4.0)).with_corner(2, [Px(4.0), Px(5.0)]),
            Radii::each(Px(4.0)).with_corner(0, [Px(0.0), Px(0.0)]),
            Radii::SQUARE,
        ];
        let printed: Vec<String> = other.iter().map(|r| format!("{r:?}")).collect();
        for (i, a) in printed.iter().enumerate() {
            assert_ne!(a, &one);
            assert!(printed[i + 1..].iter().all(|b| b != a), "{a} twice");
        }
    }

    #[test]
    fn border_radius_sets_each_corner_as_css_expands_it() {
        use Length::{Percent, Px};
        let r = |v: &str| {
            let mut s = Style::default();
            s.apply("border-radius", v, 16.0);
            s.border_radius.get()
        };
        let same = |x: Length, y: Length| [x, y];
        // Corners in CSS's order: top-left, top-right, bottom-right, bottom-left.
        assert_eq!(r("6px"), [same(Px(6.0), Px(6.0)); 4]);
        assert_eq!(r("1px 2px"), [[Px(1.0); 2], [Px(2.0); 2], [Px(1.0); 2], [Px(2.0); 2]]);
        assert_eq!(r("1px 2px 3px"), [[Px(1.0); 2], [Px(2.0); 2], [Px(3.0); 2], [Px(2.0); 2]]);
        assert_eq!(r("0 0 8px 8px"), [[Px(0.0); 2], [Px(0.0); 2], [Px(8.0); 2], [Px(8.0); 2]]);
        // After a slash, the radii down, expanded the same way.
        assert_eq!(r("10px / 20%"), [same(Px(10.0), Percent(20.0)); 4]);
        assert_eq!(
            r("10px 20px/ 5px"),
            [
                same(Px(10.0), Px(5.0)),
                same(Px(20.0), Px(5.0)),
                same(Px(10.0), Px(5.0)),
                same(Px(20.0), Px(5.0))
            ]
        );
        assert_eq!(r("1em"), [[Px(16.0); 2]; 4]);
        // Invalid values change nothing, as CSS drops the declaration.
        let square = [[Px(0.0); 2]; 4];
        for bad in ["-4px", "4px -1px", "auto", "1px 2px 3px 4px 5px", "4px /", "/ 4px", "red"] {
            assert_eq!(r(bad), square, "{bad}");
        }

        let mut s = Style::default();
        s.apply("border-radius", "4px", 16.0);
        s.apply("border-top-left-radius", "10px 50%", 16.0);
        s.apply("border-bottom-right-radius", "0", 16.0);
        s.apply("border-top-right-radius", "1px 2px 3px", 16.0);
        assert_eq!(
            s.border_radius.get(),
            [same(Px(10.0), Percent(50.0)), [Px(4.0); 2], [Px(0.0); 2], [Px(4.0); 2]],
            "a longhand sets its corner, across then down; three values are invalid"
        );

        // `inherit` on a longhand takes only that corner.
        let mut child = Style::default();
        child.apply_wide("border-top-left-radius", Wide::Inherit, &s);
        assert_eq!(child.border_radius.corner(0), s.border_radius.corner(0));
        assert_eq!(child.border_radius.corner(1), [Px(0.0); 2]);
        assert!(child.check().is_ok());
    }

    use super::*;

    #[test]
    fn every_property_the_census_knows_is_read() {
        // A value each listed property uses: if apply stops reading one, or
        // reads a new one, the census would count it wrongly.
        for &p in PROPERTIES {
            let value = match p {
                "display" => "inline",
                "color" | "background-color" | "background" | "border-color" => "#abcdef",
                "background-image" => "url(a.png)",
                "table-layout" => "fixed",
                "box-sizing" => "border-box",
                "background-repeat" => "no-repeat",
                "background-position" => "center",
                "background-size" => "cover",
                "font-family" => "serif",
                "font" => "italic 20px serif",
                "font-weight" => "bold",
                "font-style" => "italic",
                "text-align" => "center",
                "vertical-align" => "middle",
                "text-decoration" | "text-decoration-line" => "underline",
                "text-decoration-color" => "red",
                "text-decoration-style" => "dotted",
                "text-transform" => "uppercase",
                "text-overflow" => "ellipsis",
                "white-space" => "pre",
                "overflow-wrap" | "word-wrap" => "normal",
                "word-break" => "break-all",
                "border" => "2px solid red",
                "border-style" => "dotted",
                "list-style-type" | "list-style" => "square",
                "visibility" => "hidden",
                "overflow" | "overflow-x" | "overflow-y" => "hidden",
                "float" => "left",
                "clear" => "both",
                "opacity" => "0.5",
                "border-collapse" => "collapse",
                "direction" => "rtl",
                _ => "7px",
            };
            assert_eq!(verdict(p, value), Verdict::Applied, "{p}: {value}");
        }
        assert_eq!(verdict("margin-left", "7px"), Verdict::Applied);
        assert_eq!(verdict("border-top-color", "red"), Verdict::Applied);
        assert_eq!(verdict("position", "absolute"), Verdict::UnknownProperty);
        assert_eq!(verdict("border-top-left-radius", "4px"), Verdict::Applied);
        assert_eq!(verdict("border-bottom-right-radius", "4px 50%"), Verdict::Applied);
        assert_eq!(verdict("border-radius", "0 0 8px 8px"), Verdict::Applied);
        assert_eq!(verdict("border-radius", "10px / 20px"), Verdict::Applied);
        assert_eq!(verdict("display", "flex"), Verdict::Approximated);
        assert_eq!(verdict("display", "-webkit-box"), Verdict::UnusedValue);
        assert_eq!(verdict("table-layout", "fixed"), Verdict::Applied);
        assert_eq!(verdict("table-layout", "auto"), Verdict::Applied);
        assert_eq!(verdict("font-size", "0px"), Verdict::Applied);
        assert_eq!(verdict("font-size", "0"), Verdict::Applied);
        for (p, value) in [
            ("color", "inherit"),
            ("font-size", "INHERIT"),
            ("background-color", "unset"),
            ("font", "initial"),
            ("width", "inherit"),
            ("text-align", "inherit"),
            ("color", "revert"),
            ("box-sizing", "inherit"),
            ("table-layout", "initial"),
        ] {
            assert_eq!(verdict(p, value), Verdict::Applied, "{p}: {value}");
        }
        assert_eq!(verdict("position", "inherit"), Verdict::UnknownProperty);
        assert_eq!(verdict("box-sizing", "border-box"), Verdict::Applied);
        assert_eq!(verdict("box-sizing", "content-box"), Verdict::Applied);
        assert_eq!(verdict("box-sizing", "padding-box"), Verdict::UnusedValue, "never in a browser");
        assert_eq!(verdict("width", "calc(100% - 2px)"), Verdict::Applied);
        assert_eq!(verdict("width", "calc(100% - 2)"), Verdict::UnusedValue);
        // A value the initial style has already is still a value it uses.
        assert_eq!(verdict("text-align", "left"), Verdict::Applied);
        assert_eq!(verdict("border-radius", "50%"), Verdict::Applied);
        assert_eq!(verdict("border-radius", "12px"), Verdict::Applied);
        assert_eq!(verdict("font-weight", "normal"), Verdict::Applied);
        assert_eq!(value_class("calc(100% - 2px)"), "calc()");
        assert_eq!(value_class("10VW"), "<number>vw");
        assert_eq!(value_class("-webkit-box"), "-webkit-box");
        assert_eq!(value_class("url(x.png) no-repeat"), "url()");
    }

    fn styled(decls: &[(&str, &str)]) -> Style {
        let mut s = Style::default();
        for (n, v) in decls {
            s.apply(n, v, 16.0);
        }
        s.finish();
        s
    }

    #[test]
    fn a_background_in_layers_gives_its_first_picture() {
        // Hacker News's vote arrow.
        let arrow = "url(\"triangle.svg\"), linear-gradient(transparent, transparent) no-repeat";
        assert_eq!(background_url("background", arrow), Some(Some("triangle.svg")));
        let s = styled(&[("background", arrow), ("background-size", "10px, auto")]);
        assert!(s.background_image);
        assert_eq!(s.background_repeat, [true; 2], "the gradient's no-repeat isn't the picture's");
        assert_eq!(s.background_size, BackgroundSize::Size(Length::Px(10.0), Length::Auto));
        // The picture's layer gives its place, wherever it is among them.
        let under = "linear-gradient(red, blue), url(a.png) no-repeat 5px 7px / 20px, #123456";
        assert_eq!(background_url("background-image", under), Some(Some("a.png")));
        let s = styled(&[("background", under)]);
        assert!(s.background_image);
        assert_eq!((s.background_repeat, s.background), ([false; 2], color::parse("#123456").unwrap()));
        assert_eq!(s.background_position, [Length::Px(5.0), Length::Px(7.0)]);
        // No picture: the first layer's, as before.
        let s = styled(&[("background", "linear-gradient(red, blue) no-repeat, none")]);
        assert_eq!((s.background_image, s.background_repeat), (false, [false; 2]));
        assert_eq!(background_url("background", "linear-gradient(red, blue), none"), Some(None));
    }

    #[test]
    fn units_resolve_to_pixels() {
        let s = styled(&[
            ("font-size", "12pt"),
            ("margin", "1em 10px"),
            ("padding-left", "5%"),
            ("width", "auto"),
        ]);
        assert_eq!(s.font_size, 16.0);
        assert_eq!(s.margin, [Length::Px(16.0), Length::Px(10.0), Length::Px(16.0), Length::Px(10.0)]);
        assert_eq!(s.padding[3], Length::Percent(5.0));
        assert_eq!(s.width, Length::Auto);
        assert_eq!(styled(&[("font-size", "200%")]).font_size, 32.0);
        assert_eq!(styled(&[("font-size", "small")]).font_size, 13.0);
        assert_eq!(styled(&[("font-size", "1000px")]).font_size, MAX_FONT_SIZE, "clamped");
        assert_eq!(styled(&[("font-size", "0")]).font_size, 0.0, "zero is kept, as in browsers");
        assert_eq!(styled(&[("font-size", "0pt")]).font_size, 0.0);
        assert_eq!(styled(&[("font", "0/0 a")]).font_size, 0.0, "the image-replacement hack");
        assert!(styled(&[("font-size", "0")]).check().is_ok());
        assert_eq!(styled(&[("font-size", "1px")]).font_size, MIN_FONT_SIZE, "raised");
        assert_eq!(styled(&[("font-size", "-3px")]).font_size, 16.0, "negative is refused");
        assert_eq!(styled(&[("font-size", "14")]).font_size, 16.0, "a bare number needs quirks mode");
    }

    #[test]
    fn shorthands_expand_and_bad_values_change_nothing() {
        let s = styled(&[("border", "1px solid #ccc"), ("border-left", "4px dashed red")]);
        assert_eq!(
            s.border[0],
            Border { width: 1.0, style: BorderStyle::Solid, color: Some(Rgba([204, 204, 204, 255])) }
        );
        assert_eq!(s.border[3].style, BorderStyle::Dashed);
        assert_eq!(s.border[3].width, 4.0);
        let s = styled(&[("color", "red"), ("color", "not a colour"), ("margin", "1px 2px 3px 4px 5px")]);
        assert_eq!(s.color, Rgba([255, 0, 0, 255]));
        assert_eq!(s.margin, [Length::Px(0.0); 4]);
        // A border with no colour takes the text colour.
        let s = styled(&[("color", "blue"), ("border-bottom", "2px solid")]);
        assert_eq!(s.border[2].color, Some(Rgba([0, 0, 255, 255])));
    }

    #[test]
    fn calc_and_its_kin_wherever_a_length_or_number_goes() {
        let of = |decls: &[(&str, &str)]| {
            let mut s = Style::default();
            decls.iter().for_each(|(n, v)| s.apply_first_party(n, v, 20.0));
            s
        };
        let s = of(&[
            ("font-size", "calc(50% + 1em)"),
            ("line-height", "calc(1 + 0.5)"),
            ("margin", "calc(1px + 1px) auto max(3px, 1em)"),
            ("padding-left", "calc(10px - 20px)"),
            ("border", "calc(1px * 3) solid red"),
            ("border-radius", "calc(10px / 2) / calc(100% - 4px)"),
            ("width", "calc(50% + 10px)"),
            ("letter-spacing", "calc(-1 * 2px)"),
            ("opacity", "calc(1 / 2)"),
            ("flex", "1 1 calc(50% - 10px)"),
            ("display", "grid"),
            ("grid-template-columns", "repeat(2, minmax(min(100%, 300px), 1fr))"),
        ]);
        assert_eq!((s.font_size, s.line_height), (30.0, LineHeight::Factor(1.5)));
        assert_eq!(s.margin, [Length::Px(2.0), Length::Auto, Length::Px(30.0), Length::Auto]);
        assert_eq!((s.padding[3], s.border[0].width), (Length::Px(0.0), 3.0));
        let calc = |percent, px, min| Length::Calc(Calc { percent, px, min, max: MAX_LENGTH });
        assert_eq!(s.border_radius.corner(0), [Length::Px(5.0), calc(100.0, -4.0, 0.0)]);
        assert_eq!((s.width, s.letter_spacing, s.opacity), (calc(50.0, 10.0, 0.0), -2.0, 0.5));
        assert_eq!(s.flex.as_ref().unwrap().basis, calc(50.0, -10.0, 0.0));
        let track = &s.grid().unwrap().columns[0];
        assert_eq!(track.min, Breadth::Px(300.0));
        // Shorthands with a slash in a function, and one that isn't valid.
        let s = of(&[
            ("font", "calc(20px / 2)/calc(4px * 2) serif"),
            ("width", "9px"),
            ("width", "calc(1px + 1)"),
        ]);
        assert_eq!((s.font_size, s.line_height, s.width), (10.0, LineHeight::Px(8.0), Length::Px(9.0)));
    }

    #[test]
    fn fonts_from_their_families_and_the_shorthand() {
        // The first name there's a face for: a face email names most, or a
        // generic family.
        assert_eq!(styled(&[("font-family", "'Helvetica Neue', Arial, sans-serif")]).family, Family::Arial);
        assert_eq!(styled(&[("font-family", "Georgia, serif")]).family, Family::Georgia);
        assert_eq!(styled(&[("font-family", "\"Courier New\", monospace")]).family, Family::Courier);
        assert_eq!(styled(&[("font-family", "Helvetica")]).family, Family::Arial);
        assert_eq!(styled(&[("font-family", "'Times New Roman', Times, serif")]).family, Family::Times);
        assert_eq!(styled(&[("font-family", "Calibri, Candara, sans-serif")]).family, Family::Calibri);
        assert_eq!(styled(&[("font-family", "Cambria")]).family, Family::Cambria);
        assert_eq!(styled(&[("font-family", "Verdana, sans-serif")]).family, Family::Sans);
        assert_eq!(styled(&[("font-family", "-apple-system, Helvetica, Arial")]).family, Family::Sans);
        assert_eq!(styled(&[("font-family", "'Segoe UI', Roboto, Helvetica, Arial")]).family, Family::Arial);
        // No face for any name: the first one's kind, as before.
        assert_eq!(styled(&[("font-family", "Garamond, 'Some Font'")]).family, Family::Serif);
        assert_eq!(styled(&[("font-family", "Consolas")]).family, Family::Mono);
        let s = styled(&[("font", "italic bold 14px/20px Arial, sans-serif")]);
        assert!(s.italic);
        assert_eq!((s.font_weight, s.font_size, s.line_height), (700, 14.0, LineHeight::Px(20.0)));
        assert_eq!(s.family, Family::Arial);
        assert_eq!(styled(&[("background", "#fff url(x.png) no-repeat")]).background, Rgba([255; 4]));
    }

    #[test]
    fn inheritance_copies_text_properties_only() {
        let parent =
            styled(&[("color", "red"), ("font-size", "20px"), ("margin", "5px"), ("background", "blue")]);
        let child = parent.inherit();
        assert_eq!(child.color, parent.color);
        assert_eq!(child.font_size, 20.0);
        assert_eq!(child.margin, [Length::Px(0.0); 4]);
        assert!(child.background.is_transparent());
    }
}
