//! Drawing one layout's paints into a pixmap.

use cosmic_text::FontSystem;
use simplehtml::Rgba;
use simplehtml::layout::{Corners, GradientShape, Paint, Rect};
use simplehtml::style::BorderStyle;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LinearGradient, Mask, Paint as Brush, Path,
    PathBuilder, Pattern, PixmapMut, Point, RadialGradient, SpreadMode, Stroke, StrokeDash, Transform,
};

use crate::text::Text;
use crate::{Images, View};

/// What an image with no picture draws: a faint box, with a faint edge.
const IMAGE_FILL: Rgba = Rgba([128, 128, 128, 24]);
const IMAGE_EDGE: Rgba = Rgba([128, 128, 128, 64]);
/// A missing picture thinner than this, in CSS pixels, draws nothing.
const SPACER: f32 = 3.0;
/// Most dashes one line or border side is cut into; past that it's solid.
const MOST_DASHES: f32 = 4096.0;

/// A clip in whole device pixels: the pixels whose centres it covers.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Clip {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

/// A rectangle in device pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Area {
    fn cut(self, o: Area) -> Option<Area> {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = ((self.x + self.w).min(o.x + o.w), (self.y + self.h).min(o.y + o.h));
        (r > x && b > y).then_some(Area { x, y, w: r - x, h: b - y })
    }

    fn skia(self) -> Option<tiny_skia::Rect> {
        tiny_skia::Rect::from_xywh(self.x, self.y, self.w, self.h)
    }
}

pub(crate) struct Canvas<'a, 'b> {
    pixmap: &'a mut PixmapMut<'b>,
    scale: f32,
    scroll: f32,
    /// The clips in force, each already cut to the one before.
    clips: Vec<Area>,
    /// The innermost clip as a mask, for shapes a rectangle can't be cut
    /// to: made when first needed.
    mask: Option<(Area, Mask)>,
}

fn color(c: Rgba) -> Color {
    Color::from_rgba8(c.0[0], c.0[1], c.0[2], c.0[3])
}

fn brush(c: Rgba) -> Brush<'static> {
    let mut b = Brush::default();
    b.set_color(color(c));
    b.anti_alias = true;
    b
}

/// A rectangle with its corners rounded by `radius` (in device pixels):
/// quarter ellipses, shrunk together until they meet if they'd overlap.
fn rounded(a: Area, radius: &Corners) -> Option<Path> {
    let finite = radius.get().iter().flatten().all(|r| r.is_finite());
    if radius.is_square() || !finite || a.w <= 0.0 || a.h <= 0.0 {
        return Some(PathBuilder::from_rect(a.skia()?));
    }
    let [tl, tr, br, bl] = radius.fitted(a.w, a.h).get();
    // How far a cubic's handles reach to look like a quarter ellipse.
    const K: f32 = 0.552_284_8;
    let (x, y, right, bottom) = (a.x, a.y, a.x + a.w, a.y + a.h);
    let mut p = PathBuilder::new();
    p.move_to(x + tl[0], y);
    p.line_to(right - tr[0], y);
    p.cubic_to(right - tr[0] + tr[0] * K, y, right, y + tr[1] - tr[1] * K, right, y + tr[1]);
    p.line_to(right, bottom - br[1]);
    p.cubic_to(right, bottom - br[1] + br[1] * K, right - br[0] + br[0] * K, bottom, right - br[0], bottom);
    p.line_to(x + bl[0], bottom);
    p.cubic_to(x + bl[0] - bl[0] * K, bottom, x, bottom - bl[1] + bl[1] * K, x, bottom - bl[1]);
    p.line_to(x, y + tl[1]);
    p.cubic_to(x, y + tl[1] - tl[1] * K, x + tl[0] - tl[0] * K, y, x + tl[0], y);
    p.close();
    p.finish()
}

/// How many steps a gradient's colours take between two stops whose
/// alpha differs: tiny-skia mixes colours with alpha apart, CSS with it
/// premultiplied, and these steps (mixed as CSS does) bring it close.
const ALPHA_STEPS: usize = 8;

/// A gradient's stops for tiny-skia: those given, with steps between
/// any two whose alpha differs, so that `red` to `transparent` fades red
/// out rather than through grey.
fn gradient_stops(stops: &[(f32, Rgba)]) -> Vec<GradientStop> {
    let premul = |c: Rgba| {
        let a = c.0[3] as f32 / 255.0;
        [c.0[0] as f32 / 255.0 * a, c.0[1] as f32 / 255.0 * a, c.0[2] as f32 / 255.0 * a, a]
    };
    let mut out = Vec::with_capacity(stops.len() * 2);
    for (i, &(at, c)) in stops.iter().enumerate() {
        if let Some(&(before, b)) = i.checked_sub(1).map(|j| &stops[j])
            && b.0[3] != c.0[3]
            && at > before
        {
            let (pb, pc) = (premul(b), premul(c));
            for k in 1..ALPHA_STEPS {
                let t = k as f32 / ALPHA_STEPS as f32;
                let m: Vec<f32> = (0..4).map(|n| pb[n] + (pc[n] - pb[n]) * t).collect();
                let color = if m[3] > 0.0 {
                    Color::from_rgba(m[0] / m[3], m[1] / m[3], m[2] / m[3], m[3])
                } else {
                    Color::from_rgba(0.0, 0.0, 0.0, 0.0)
                };
                if let Some(color) = color {
                    out.push(GradientStop::new(before + (at - before) * t, color));
                }
            }
        }
        out.push(GradientStop::new(at, color(c)));
    }
    out
}

fn shown(widths: [f32; 4], colors: [Rgba; 4], styles: [BorderStyle; 4], i: usize) -> bool {
    widths[i] > 0.0 && styles[i] != BorderStyle::None && colors[i].0[3] > 0
}

/// The dash pattern for a `style` line `width` thick, or None for solid.
fn dash(style: BorderStyle, width: f32) -> Option<(StrokeDash, LineCap)> {
    match style {
        // Round dots a line wide, with a gap as wide between them.
        BorderStyle::Dotted => Some((StrokeDash::new(vec![0.0, width * 2.0], 0.0)?, LineCap::Round)),
        BorderStyle::Dashed => Some((StrokeDash::new(vec![width * 3.0, width * 3.0], 0.0)?, LineCap::Butt)),
        _ => None,
    }
}

impl<'a, 'b> Canvas<'a, 'b> {
    pub(crate) fn new(pixmap: &'a mut PixmapMut<'b>, view: View) -> Canvas<'a, 'b> {
        let whole = Area { x: 0.0, y: 0.0, w: pixmap.width() as f32, h: pixmap.height() as f32 };
        Canvas { pixmap, scale: view.scale, scroll: view.scroll, clips: vec![whole], mask: None }
    }

    /// `r`, in CSS pixels on the page, in device pixels.
    fn area(&self, r: Rect) -> Area {
        let s = self.scale;
        Area { x: r.x * s, y: (r.y - self.scroll) * s, w: r.w * s, h: r.h * s }
    }

    fn clip(&self) -> Area {
        *self.clips.last().expect("the whole pixmap is always a clip")
    }

    fn is_cut(&self) -> bool {
        self.clips.len() > 1
    }

    /// Make `mask` the innermost clip's, if there is a clip but the
    /// pixmap's edge. False when that clip is empty, so nothing shows.
    fn masked(&mut self) -> bool {
        let clip = self.clip();
        if clip.w <= 0.0 || clip.h <= 0.0 {
            return false;
        }
        if self.is_cut() && self.mask.as_ref().is_none_or(|(a, _)| *a != clip) {
            let (Some(mut mask), Some(r)) =
                (Mask::new(self.pixmap.width(), self.pixmap.height()), clip.skia())
            else {
                return false;
            };
            mask.fill_path(&PathBuilder::from_rect(r), FillRule::Winding, true, Transform::identity());
            self.mask = Some((clip, mask));
        }
        true
    }

    /// Fill the whole pixmap with `c`, over what's there.
    pub(crate) fn background(&mut self, c: Rgba) {
        if c.0[3] == 0 {
            return;
        }
        let whole = self.clips[0];
        self.fill_area(whole, &brush(c));
    }

    /// Fill `a`, cut to the clip. As a path, not with `fill_rect`: in a
    /// debug build, tiny-skia 0.11's anti-aliased `fill_rect` asserts on a
    /// rectangle that covers parts of only two pixels across.
    fn fill_area(&mut self, a: Area, b: &Brush) {
        if let Some(r) = a.cut(self.clip()).and_then(Area::skia) {
            self.pixmap.fill_path(
                &PathBuilder::from_rect(r),
                b,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }

    fn fill_path(&mut self, path: &Path, rule: FillRule, b: &Brush) {
        if self.masked() {
            let mask = self.mask.as_ref().filter(|_| self.clips.len() > 1).map(|(_, m)| m);
            self.pixmap.fill_path(path, b, rule, Transform::identity(), mask);
        }
    }

    fn stroke_path(&mut self, path: &Path, stroke: &Stroke, b: &Brush) {
        if self.masked() {
            let mask = self.mask.as_ref().filter(|_| self.clips.len() > 1).map(|(_, m)| m);
            self.pixmap.stroke_path(path, b, stroke, Transform::identity(), mask);
        }
    }

    /// A disclosure triangle for text `size` px on a baseline at `y`, from
    /// `x`: pointing right, or down when `open`.
    fn triangle(&mut self, x: f32, y: f32, size: f32, open: bool, c: Rgba) {
        if c.0[3] == 0 {
            return;
        }
        // Chrome's, in a square 0.66em wide, centred a third of an em up.
        let side = size * 0.66;
        let (left, top) = (x, y - size * 0.33 - side * 0.5);
        let points = if open {
            [
                (left, top + side * 0.07),
                (left + side, top + side * 0.07),
                (left + side * 0.5, top + side * 0.93),
            ]
        } else {
            [(left, top), (left + side * 0.86, top + side * 0.5), (left, top + side)]
        };
        let mut pb = tiny_skia::PathBuilder::new();
        for (i, (px, py)) in points.into_iter().enumerate() {
            let a = self.area(Rect { x: px, y: py, w: 0.0, h: 0.0 });
            if i == 0 { pb.move_to(a.x, a.y) } else { pb.line_to(a.x, a.y) }
        }
        pb.close();
        if let Some(path) = pb.finish() {
            self.fill_path(&path, FillRule::Winding, &brush(c));
        }
    }

    fn fill(&mut self, a: Area, c: Rgba, radius: &Corners) {
        if c.0[3] == 0 {
            return;
        }
        let b = brush(c);
        if !radius.is_square() {
            if let Some(path) = rounded(a, &radius.scaled(self.scale)) {
                self.fill_path(&path, FillRule::Winding, &b);
            }
        } else {
            self.fill_area(a, &b);
        }
    }

    /// A line `w` thick along the middle of `a`, the long way, in `style`.
    fn styled_bar(&mut self, a: Area, c: Rgba, style: BorderStyle) {
        let across = a.w >= a.h;
        let w = if across { a.h } else { a.w };
        let Some((dash, cap)) = dash(style, w) else {
            return self.fill(a, c, &Corners::SQUARE);
        };
        if (if across { a.w } else { a.h }) / (w * 2.0) > MOST_DASHES {
            return self.fill(a, c, &Corners::SQUARE);
        }
        let mut p = PathBuilder::new();
        if across {
            // Round caps reach past the ends: start and end half a dot in.
            let inset = if cap == LineCap::Round { w / 2.0 } else { 0.0 };
            p.move_to(a.x + inset, a.y + w / 2.0);
            p.line_to(a.x + a.w - inset, a.y + w / 2.0);
        } else {
            let inset = if cap == LineCap::Round { w / 2.0 } else { 0.0 };
            p.move_to(a.x + w / 2.0, a.y + inset);
            p.line_to(a.x + w / 2.0, a.y + a.h - inset);
        }
        if let Some(path) = p.finish() {
            let stroke = Stroke { width: w, line_cap: cap, dash: Some(dash), ..Stroke::default() };
            self.stroke_path(&path, &stroke, &brush(c));
        }
    }

    fn border(
        &mut self,
        a: Area,
        widths: [f32; 4],
        colors: [Rgba; 4],
        styles: [BorderStyle; 4],
        radius: &Corners,
    ) {
        let s = self.scale;
        // The corners of the line's middle, and of the border's inner edge.
        let less = |d: f32| radius.scaled(s).inside([d; 4]);
        let shown: [bool; 4] = std::array::from_fn(|i| shown(widths, colors, styles, i));
        let even = shown.iter().all(|&s| s)
            && widths.iter().all(|&w| w == widths[0])
            && colors.iter().all(|&c| c == colors[0]);
        if even {
            let (w, c, style) = (widths[0] * s, colors[0], styles[0]);
            let same_style = styles.iter().all(|&st| st == style);
            match dash(style, w).filter(|_| same_style) {
                Some((dash, cap)) => {
                    let mid = Area { x: a.x + w / 2.0, y: a.y + w / 2.0, w: a.w - w, h: a.h - w };
                    if let Some(path) = rounded(mid, &less(w / 2.0)) {
                        let stroke =
                            Stroke { width: w, line_cap: cap, dash: Some(dash), ..Stroke::default() };
                        self.stroke_path(&path, &stroke, &brush(c));
                    }
                }
                None => {
                    // The outer edge, and the inner one cut out of it.
                    let inner = Area { x: a.x + w, y: a.y + w, w: a.w - 2.0 * w, h: a.h - 2.0 * w };
                    let mut p = PathBuilder::new();
                    if let Some(outer) = rounded(a, &less(0.0)) {
                        p.push_path(&outer);
                    }
                    if inner.w > 0.0
                        && inner.h > 0.0
                        && let Some(inner) = rounded(inner, &less(w))
                    {
                        p.push_path(&inner);
                    }
                    if let Some(ring) = p.finish() {
                        self.fill_path(&ring, FillRule::EvenOdd, &brush(c));
                    }
                }
            }
            return;
        }
        let drawn: [f32; 4] = std::array::from_fn(|i| if shown[i] { widths[i] * s } else { 0.0 });
        // Rounded, in one solid colour: what's between the outer edge and the
        // inner one, however wide each side is, and with sides missing (an
        // inline box's part on one of its lines).
        let first = shown.iter().position(|&s| s);
        if !radius.is_square()
            && let Some(first) = first
            && (0..4)
                .all(|i| !shown[i] || (colors[i] == colors[first] && dash(styles[i], drawn[i]).is_none()))
        {
            let [t, r, b, l] = drawn;
            let inner = Area { x: a.x + l, y: a.y + t, w: a.w - l - r, h: a.h - t - b };
            let outer = radius.scaled(s).fitted(a.w, a.h);
            let mut p = PathBuilder::new();
            if let Some(outer) = rounded(a, &outer) {
                p.push_path(&outer);
            }
            if inner.w > 0.0
                && inner.h > 0.0
                && let Some(inner) = rounded(inner, &outer.inside(drawn))
            {
                p.push_path(&inner);
            }
            if let Some(ring) = p.finish() {
                self.fill_path(&ring, FillRule::EvenOdd, &brush(colors[first]));
            }
            return;
        }
        // Uneven sides: a bar along each edge.
        let [t, r, b, l] = widths.map(|w| w * s);
        let sides = [
            Area { h: t, ..a },
            Area { x: a.x + a.w - r, w: r, ..a },
            Area { y: a.y + a.h - b, h: b, ..a },
            Area { w: l, ..a },
        ];
        for i in 0..4 {
            if shown[i] {
                self.styled_bar(sides[i], colors[i], styles[i]);
            }
        }
    }

    /// `a` filled in dashes `dash` long with gaps as long, from its left.
    fn dashes(&mut self, a: Area, c: Rgba, dash: f32) {
        if dash.is_nan() || dash <= 0.0 || a.w / (dash * 2.0) > MOST_DASHES {
            return self.fill(a, c, &Corners::SQUARE);
        }
        let mut x = a.x;
        while x < a.x + a.w {
            self.fill(Area { x, w: dash.min(a.x + a.w - x), ..a }, c, &Corners::SQUARE);
            x += dash * 2.0;
        }
    }

    /// A picture's first copy at `first`, repeated across and down as
    /// `repeat` says, cut to `clip` with its corners rounded by `radius`
    /// (in device pixels).
    fn picture(
        &mut self,
        picture: tiny_skia::PixmapRef,
        first: Area,
        (clip, radius): (Area, &Corners),
        repeat: [bool; 2],
        opacity: f32,
    ) {
        let (pw, ph) = (picture.width() as f32, picture.height() as f32);
        if first.w <= 0.0 || first.h <= 0.0 || opacity <= 0.0 {
            return;
        }
        // Along an axis it doesn't repeat, only the first copy's span.
        let area = Area {
            x: if repeat[0] { clip.x } else { first.x },
            y: if repeat[1] { clip.y } else { first.y },
            w: if repeat[0] { clip.w } else { first.w },
            h: if repeat[1] { clip.h } else { first.h },
        };
        let Some(area) = area.cut(clip) else { return };
        let spread = if repeat[0] || repeat[1] { SpreadMode::Repeat } else { SpreadMode::Pad };
        let transform = Transform::from_row(first.w / pw, 0.0, 0.0, first.h / ph, first.x, first.y);
        let shader =
            Pattern::new(picture, spread, FilterQuality::Bilinear, opacity.clamp(0.0, 1.0), transform);
        let b = Brush { shader, anti_alias: true, ..Brush::default() };
        if radius.is_square() {
            return self.fill_area(area, &b);
        }
        // Rounded: drawn in a pixmap of its own, just big enough, cut to
        // the corners there, then drawn over this one. (A mask here would
        // be the whole page's size, for each picture.)
        let Some(shown) = area.cut(self.clip()) else { return };
        let (x0, y0) = (shown.x.floor(), shown.y.floor());
        let w = ((shown.x + shown.w).ceil() - x0) as u32;
        let h = ((shown.y + shown.h).ceil() - y0) as u32;
        let here = Transform::from_translate(-x0, -y0);
        let (Some(r), Some(shape), Some(mut own), Some(mut mask)) =
            (shown.skia(), rounded(clip, radius), tiny_skia::Pixmap::new(w, h), Mask::new(w, h))
        else {
            return;
        };
        own.fill_path(&PathBuilder::from_rect(r), &b, FillRule::Winding, here, None);
        mask.fill_path(&shape, FillRule::Winding, true, here);
        own.apply_mask(&mask);
        let plain = tiny_skia::PixmapPaint::default();
        self.pixmap.draw_pixmap(x0 as i32, y0 as i32, own.as_ref(), &plain, Transform::identity(), None);
    }

    /// A box shadow (see [`Paint::Shadow`]), in device pixels: `a` the box,
    /// the rest scaled already.
    #[allow(clippy::too_many_arguments)]
    fn shadow(
        &mut self,
        a: Area,
        radius: &Corners,
        offset: [f32; 2],
        blur: f32,
        spread: f32,
        c: Rgba,
        inset: bool,
    ) {
        if c.0[3] == 0 {
            return;
        }
        // CSS's blur radius is twice the Gaussian's standard deviation; the
        // blur reaches about three deviations.
        let sigma = blur / 2.0;
        let reach = (sigma * 3.0).ceil();
        // The shape: the box grown by the spread (its corners' radius with
        // it, where it has one) and moved.
        let grown = Area {
            x: a.x - spread + offset[0],
            y: a.y - spread + offset[1],
            w: (a.w + 2.0 * spread).max(0.0),
            h: (a.h + 2.0 * spread).max(0.0),
        };
        let grown_radius = radius.grown(spread);
        // Where it can show: around the moved shape (outside), or the box
        // itself (inset); never past the clip.
        let around = if inset {
            a
        } else {
            Area {
                x: grown.x - reach,
                y: grown.y - reach,
                w: grown.w + 2.0 * reach,
                h: grown.h + 2.0 * reach,
            }
        };
        let Some(shown) = around.cut(self.clip()) else { return };
        let (x0, y0) = (shown.x.floor().max(0.0) as i32, shown.y.floor().max(0.0) as i32);
        let x1 = ((shown.x + shown.w).ceil() as i32).min(self.pixmap.width() as i32);
        let y1 = ((shown.y + shown.h).ceil() as i32).min(self.pixmap.height() as i32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        // The mask is worked out over the area that shows and as far again
        // as the blur reaches, so the blur sees what's just outside.
        let r = reach as i32;
        let (mx, my) = (x0 - r, y0 - r);
        let (mw, mh) = ((x1 - x0 + 2 * r) as u32, (y1 - y0 + 2 * r) as u32);
        let Some(mut shape) = Mask::new(mw, mh) else { return };
        let to_mask = Transform::from_translate(-mx as f32, -my as f32);
        if grown.w > 0.0
            && grown.h > 0.0
            && let Some(path) = rounded(grown, &grown_radius)
        {
            shape.fill_path(&path, FillRule::Winding, true, to_mask);
        }
        let mut alpha: Vec<u8> = shape.data().to_vec();
        if inset {
            // An inset shadow is everything but the shape.
            alpha.iter_mut().for_each(|v| *v = 255 - *v);
        }
        blur_alpha(&mut alpha, mw as usize, mh as usize, sigma);
        // Cut to outside the box (outer) or inside it (inset).
        let Some(mut boxed) = Mask::new(mw, mh) else { return };
        if let Some(path) = rounded(a, radius) {
            boxed.fill_path(&path, FillRule::Winding, true, to_mask);
        }
        let boxed = boxed.data();
        let [cr, cg, cb, ca] = c.0.map(u32::from);
        let stride = self.pixmap.width() as usize;
        let data = self.pixmap.data_mut();
        for y in y0..y1 {
            for x in x0..x1 {
                let m = ((y - my) as usize) * mw as usize + (x - mx) as usize;
                let cut = if inset { u32::from(boxed[m]) } else { 255 - u32::from(boxed[m]) };
                let k = u32::from(alpha[m]) * cut / 255 * ca / 255;
                if k == 0 {
                    continue;
                }
                let i = (y as usize * stride + x as usize) * 4;
                // Source-over, premultiplied.
                let keep = 255 - k;
                for (ch, src) in [cr, cg, cb].into_iter().enumerate() {
                    data[i + ch] = ((src * k + u32::from(data[i + ch]) * keep + 127) / 255) as u8;
                }
                data[i + 3] = ((255 * k + u32::from(data[i + 3]) * keep + 127) / 255) as u8;
            }
        }
    }

    fn placeholder(&mut self, a: Area) {
        let edge = self.scale;
        let inner = Area { x: a.x + edge, y: a.y + edge, w: a.w - 2.0 * edge, h: a.h - 2.0 * edge };
        if inner.w > 0.0 && inner.h > 0.0 {
            self.fill(inner, IMAGE_FILL, &Corners::SQUARE);
        }
        let c = [IMAGE_EDGE; 4];
        self.border(a, [1.0; 4], c, [BorderStyle::Solid; 4], &Corners::SQUARE);
    }

    pub(crate) fn paint(
        &mut self,
        paint: &Paint,
        images: &dyn Images,
        fonts: &mut FontSystem,
        text: &mut Text,
    ) {
        match paint {
            Paint::Fill { rect, color, radius } => self.fill(self.area(*rect), *color, radius),
            Paint::Line { rect, color, dash } => self.dashes(self.area(*rect), *color, dash * self.scale),
            Paint::Border { rect, widths, colors, styles, radius } => {
                self.border(self.area(*rect), *widths, *colors, *styles, radius)
            }
            Paint::Text { x, y, w, text: run, font, color, letter_spacing, .. } => {
                // Off the pixmap, or cut away: not shaped at all. A line's
                // glyphs reach at most its height above the baseline, and
                // half below.
                let around = Rect {
                    x: x - font.size,
                    y: y - font.size * 1.5,
                    w: w + font.size * 2.0,
                    h: font.size * 2.5,
                };
                if self.area(around).cut(self.clip()).is_none() {
                    return;
                }
                let clip = self.clip();
                let clip = Clip {
                    x0: clip.x.round() as i32,
                    y0: clip.y.round() as i32,
                    x1: (clip.x + clip.w).round() as i32,
                    y1: (clip.y + clip.h).round() as i32,
                };
                // A <summary>'s disclosure triangle, which few fonts have
                // (the built-in ones don't): drawn as a shape, in the room
                // layout measured for the character.
                let (x, run) = match run.chars().next() {
                    Some(c @ ('▸' | '▾')) => {
                        let (marker, rest) = run.split_at(c.len_utf8());
                        self.triangle(*x, *y, font.size, c == '▾', *color);
                        (x + text.width(fonts, marker, font), rest)
                    }
                    _ => (*x, run.as_str()),
                };
                let width = self.pixmap.width();
                text.draw(
                    fonts,
                    (x, *y, run),
                    font,
                    *color,
                    *letter_spacing,
                    (self.scale, self.scroll),
                    (self.pixmap.data_mut(), width, clip),
                );
            }
            Paint::Image { rect, clip, radius, node, opacity } => {
                let a = self.area(*rect);
                match images.picture(*node) {
                    Some(p) => {
                        let clip = (self.area(*clip), &radius.scaled(self.scale));
                        self.picture(p, a, clip, [false; 2], *opacity)
                    }
                    // One this thin is a spacer: a box would be only a line.
                    None if rect.w.min(rect.h) < SPACER => {}
                    None => self.placeholder(a),
                }
            }
            Paint::Background { clip, rect, radius, repeat, tint, node, opacity } => {
                if let Some(p) = images.picture(*node) {
                    let clip = (self.area(*clip), &radius.scaled(self.scale));
                    // A mask: its colour, as opaque as the picture is.
                    let tinted = tint.and_then(|t| tinted(p, t));
                    let p = tinted.as_ref().map_or(p, |t| t.as_ref());
                    self.picture(p, self.area(*rect), clip, *repeat, *opacity);
                }
            }
            Paint::Shadow { rect, radius, offset, blur, spread, color, inset } => {
                let s = self.scale;
                self.shadow(
                    self.area(*rect),
                    &radius.scaled(s),
                    [offset[0] * s, offset[1] * s],
                    blur * s,
                    spread * s,
                    *color,
                    *inset,
                )
            }
            Paint::Gradient { clip, radius, shape, stops, repeating } => {
                let s = self.scale;
                let at = |p: [f32; 2]| Point::from_xy(p[0] * s, (p[1] - self.scroll) * s);
                let mode = if *repeating { SpreadMode::Repeat } else { SpreadMode::Pad };
                let shader = match *shape {
                    GradientShape::Linear { from, to } => LinearGradient::new(
                        at(from),
                        at(to),
                        gradient_stops(stops),
                        mode,
                        Transform::identity(),
                    ),
                    // A circle of the ellipse's width, squashed to its height.
                    GradientShape::Radial { center, radii } => {
                        let c = at(center);
                        RadialGradient::new(
                            Point::zero(),
                            Point::zero(),
                            radii[0] * s,
                            gradient_stops(stops),
                            mode,
                            Transform::from_row(1.0, 0.0, 0.0, radii[1] / radii[0], c.x, c.y),
                        )
                    }
                };
                if let (Some(shader), Some(path)) = (shader, rounded(self.area(*clip), &radius.scaled(s))) {
                    let b = Brush { shader, anti_alias: true, ..Brush::default() };
                    self.fill_path(&path, FillRule::Winding, &b);
                }
            }
            Paint::Clip { rect } => {
                let cut = self.area(*rect).cut(self.clip()).unwrap_or(Area { w: 0.0, h: 0.0, ..self.clip() });
                self.clips.push(cut);
            }
            Paint::EndClip => {
                if self.clips.len() > 1 {
                    self.clips.pop();
                }
            }
        }
    }
}

/// Blurs an alpha mask `w` by `h` as a Gaussian of deviation `sigma` would:
/// three box blurs across, then three down, each as wide as makes their
/// sum that Gaussian's (Kovesi's "boxes for Gauss"). Pixels past the edge
/// count as the edge's.
fn blur_alpha(data: &mut [u8], w: usize, h: usize, sigma: f32) {
    if sigma < 0.5 || w == 0 || h == 0 {
        return;
    }
    // Box widths whose three passes make a Gaussian of `sigma`.
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut lower = ideal.floor() as i32;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let upper = lower + 2;
    let m = ((12.0 * sigma * sigma - 3.0 * (lower * lower) as f32 - 12.0 * lower as f32 - 9.0)
        / (-4.0 * lower as f32 - 4.0))
        .round() as i32;
    let radii: Vec<usize> = (0..3).map(|i| (if i < m { lower } else { upper } as usize - 1) / 2).collect();
    let mut line = Vec::new();
    for &r in &radii {
        for y in 0..h {
            line.clear();
            line.extend_from_slice(&data[y * w..(y + 1) * w]);
            box_pass(&line, &mut data[y * w..(y + 1) * w], 1, r);
        }
    }
    let mut column = vec![0u8; h];
    let mut out = vec![0u8; h];
    for &r in &radii {
        for x in 0..w {
            for y in 0..h {
                column[y] = data[y * w + x];
            }
            box_pass(&column, &mut out, 1, r);
            for y in 0..h {
                data[y * w + x] = out[y];
            }
        }
    }
}

/// One box blur of radius `r` from `src` to `dst` (the same length, every
/// `step`th value), with the edges' values carried on past them.
fn box_pass(src: &[u8], dst: &mut [u8], step: usize, r: usize) {
    let n = src.len() / step;
    if n == 0 {
        return;
    }
    let at = |i: isize| u32::from(src[(i.clamp(0, n as isize - 1) as usize) * step]);
    let width = (2 * r + 1) as u32;
    let mut sum: u32 = (-(r as isize)..=r as isize).map(at).sum();
    for i in 0..n {
        dst[i * step] = ((sum + width / 2) / width) as u8;
        sum += at(i as isize + r as isize + 1);
        sum -= at(i as isize - r as isize);
    }
}

/// `picture` with every pixel `tint`, as opaque as that pixel was (times
/// the tint's own alpha): what a `mask-image` shows of a box's colour.
fn tinted(picture: tiny_skia::PixmapRef, tint: simplehtml::Rgba) -> Option<tiny_skia::Pixmap> {
    let mut out = tiny_skia::Pixmap::new(picture.width(), picture.height())?;
    let [r, g, b, a] = tint.0.map(u32::from);
    for (to, from) in out.pixels_mut().iter_mut().zip(picture.pixels()) {
        let alpha = u32::from(from.alpha()) * a / 255;
        let part = |c: u32| (c * alpha / 255) as u8;
        *to = tiny_skia::PremultipliedColorU8::from_rgba(part(r), part(g), part(b), alpha as u8)?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_takes_the_tint_and_keeps_its_own_alpha() {
        let mut mask = tiny_skia::Pixmap::new(3, 1).unwrap();
        let px = |r, g, b, a| tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
        mask.pixels_mut().copy_from_slice(&[px(255, 0, 0, 255), px(0, 255, 0, 128), px(0, 0, 255, 0)]);
        let out = tinted(mask.as_ref(), simplehtml::Rgba([0x33, 0x66, 0xcc, 255])).unwrap();
        let got: Vec<_> = out.pixels().iter().map(|p| [p.red(), p.green(), p.blue(), p.alpha()]).collect();
        // Premultiplied: the tint at full, at half, and nothing.
        assert_eq!(got, [[0x33, 0x66, 0xcc, 255], [0x19, 0x33, 0x66, 128], [0, 0, 0, 0]]);
        // A tint that's half see-through halves it again.
        let out = tinted(mask.as_ref(), simplehtml::Rgba([255, 255, 255, 128])).unwrap();
        assert_eq!(out.pixels()[0].alpha(), 128);
        assert_eq!(out.pixels()[1].alpha(), 64);
    }
}
