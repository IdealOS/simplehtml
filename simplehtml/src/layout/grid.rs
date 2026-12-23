//! Grid layout (`display: grid`), for first-party pages: items placed in
//! rows of columns, by line numbers and spans or in the next free cells,
//! the tracks sized as CSS Grid sizes them (simplified), the items aligned
//! in their areas by `justify-items` / `-self` and `align-items` / `-self`.
//!
//! Left out: named lines and areas, `grid-auto-flow: column` and `dense`,
//! `order`, baseline alignment (taken as `start`), `justify-content` and
//! `align-content` (tracks are packed at the start, `auto` ones stretched),
//! auto margins (taken as 0), and subgrids. Lines before the first are
//! taken as the first.

use super::flex::{Source, shift};
use super::*;
use crate::style::{Align, Breadth, GridLine, GridPlace, GridTemplate, MAX_TRACKS, Track};

/// An item's place: its first column and row (from 0) and how many of each
/// it spans.
#[derive(Clone, Copy, Debug, Default)]
struct Area {
    column: usize,
    columns: usize,
    row: usize,
    rows: usize,
}

/// One grid item, as it's laid out.
struct Cell {
    src: Source,
    /// Where it asks to go, and where it went.
    place: GridPlace,
    area: Area,
    /// Its (min-content, max-content) widths with its side margins.
    widths: (f32, f32),
    /// Its margins: top, right, bottom, left.
    margin: [f32; 4],
    justify: Align,
    align: Align,
    /// Its border box's width, once its columns are sized.
    w: f32,
    /// Laid out at (0, 0) in place: what it put in the sink.
    from: Mark,
    to: Mark,
    laid: Laid,
}

/// The most items placed one by one: past this, the rest go in the next
/// free cells without a search for each.
const MAX_SEARCH: usize = 100_000;

impl Engine<'_> {
    /// Grid container `id`'s content, its content box at (`x`, `y`), `w`
    /// wide and, where it's given, `height` high.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn grid_box(
        &mut self,
        id: NodeId,
        kids: &[NodeId],
        link: Option<(NodeId, u32)>,
        x: f32,
        y: f32,
        w: f32,
        height: Option<f32>,
        opacity: f32,
    ) -> Laid {
        if !self.spend() || !self.descend() {
            return Laid::default();
        }
        let laid = self.grid_in(id, kids, link, x, y, w, height, opacity);
        self.ascend();
        laid
    }

    #[allow(clippy::too_many_arguments)]
    fn grid_in(
        &mut self,
        id: NodeId,
        kids: &[NodeId],
        link: Option<(NodeId, u32)>,
        x: f32,
        y: f32,
        w: f32,
        height: Option<f32>,
        opacity: f32,
    ) -> Laid {
        let t = self.style(id).grid().cloned().unwrap_or_default();
        let f = self.flex_of(id).clone();
        let (col_gap, row_gap) = (f.column_gap, f.row_gap);
        let (area_cols, area_rows) = t.areas_size();
        let columns = template(&t.columns, t.repeat_columns.as_ref(), Some(w), col_gap);
        let columns = tracks(&columns, columns.len().max(area_cols), t.auto_columns);
        let rows = template(&t.rows, t.repeat_rows.as_ref(), height, row_gap);
        let rows = tracks(&rows, rows.len().max(area_rows), t.auto_rows);
        let mut cells = self.grid_cells(kids, w, f.align_items, t.justify_items);
        by_number(&mut cells, &t, columns.len(), rows.len());
        let (ncols, nrows) = place(&mut cells, columns.len(), rows.len());
        let columns = tracks(&columns, ncols, t.auto_columns);
        let rows = tracks(&rows, nrows, t.auto_rows);
        // The columns, from what's in them; auto-fit's empty repeats none.
        let spans: Vec<Spanned> =
            cells.iter().map(|c| (c.area.column, c.area.columns, c.widths.0, c.widths.1)).collect();
        let empty = collapsed(&t, &cells, ncols, columns_made(&t, Some(w), col_gap));
        let widths = size(&columns, &spans, Some(w), Some(w), col_gap, Fill::Room, &empty);
        let col_at = starts(&widths, col_gap, &empty);
        let until = std::mem::replace(&mut self.until, f32::INFINITY);
        // Each item laid out in place at (0, 0), as wide as its area (or its
        // content, if it isn't stretched across), to learn its height.
        for c in cells.iter_mut() {
            let room = span_size(&widths, c.area.column, c.area.columns, col_gap, &empty);
            let [_, mr, _, ml] = c.margin;
            let inner = (room - ml - mr).max(0.0);
            let item_w = match (c.src.0, c.justify) {
                (Some(n), Align::Stretch) if self.style(n).width == Length::Auto => inner,
                (Some(n), _) => self.grid_item_width(n, inner, w),
                (None, _) => inner,
            };
            let from = self.sink.mark();
            c.laid = match c.src.0 {
                Some(n) => self.flex_item_kept(id, n, link, item_w, opacity),
                None => self.flex_item_at(id, kids, &c.src.clone(), link, 0.0, 0.0, item_w, None, opacity),
            };
            (c.w, c.from, c.to) = (item_w, from, self.sink.mark());
        }
        // The rows, from the items' heights.
        let spans: Vec<Spanned> = cells
            .iter()
            .map(|c| {
                let h = c.laid.height + c.margin[0] + c.margin[2];
                (c.area.row, c.area.rows, h, h)
            })
            .collect();
        let heights = size(&rows, &spans, height, height, row_gap, Fill::Room, &[]);
        let row_at = starts(&heights, row_gap, &[]);
        // Stretched items as high as their areas, then each moved to its place.
        for i in 0..cells.len() {
            let c = &cells[i];
            let area_h = span_size(&heights, c.area.row, c.area.rows, row_gap, &[]);
            let [mt, _, mb, _] = c.margin;
            let want = (area_h - mt - mb).max(0.0);
            if let (Some(n), Align::Stretch) = (c.src.0, c.align)
                && self.style(n).height == Length::Auto
                && want > c.laid.height
            {
                let (from, to) = (c.from, c.to);
                let (laid, sink) =
                    self.flex_item_box(id, kids, &(Some(n), 0..0), link, c.w, Some(want), opacity);
                let new_to = self.flex_replace(from, to, sink, 0.0, 0.0);
                for later in &mut cells[i + 1..] {
                    later.from = shift(later.from, to, new_to);
                    later.to = shift(later.to, to, new_to);
                }
                (cells[i].to, cells[i].laid) = (new_to, laid);
            }
        }
        let mut out = Laid::default();
        for c in &cells {
            let room_w = span_size(&widths, c.area.column, c.area.columns, col_gap, &empty);
            let room_h = span_size(&heights, c.area.row, c.area.rows, row_gap, &[]);
            let [mt, mr, mb, ml] = c.margin;
            let free_w = room_w - ml - mr - c.w;
            let free_h = room_h - mt - mb - c.laid.height;
            let along = |a: Align, free: f32| match a {
                Align::Start | Align::Stretch => 0.0,
                Align::End => free,
                Align::Center => free / 2.0,
            };
            let ix = x + col_at[c.area.column] + ml + along(c.justify, free_w);
            let iy = y + row_at[c.area.row] + mt + along(c.align, free_h);
            self.sink.offset_between(c.from, c.to, ix, iy);
            // The first item's baseline, or the bottom of its box.
            if out.first_baseline.is_none() && c.area.row == 0 {
                out.first_baseline = Some(c.laid.first_baseline.unwrap_or(c.laid.height) + iy - y);
            }
        }
        self.until = until;
        out.height = total(&heights, row_gap, &[]);
        // A grid has one baseline (an inline one sits on its first item's).
        out.first_baseline = out.first_baseline.map(|b| b + y);
        out.last_baseline = out.first_baseline;
        out
    }

    /// The items `kids` make, with their widths and alignment, `cw` the
    /// grid's content width.
    fn grid_cells(
        &mut self,
        kids: &[NodeId],
        cw: f32,
        align_items: Align,
        justify_items: Align,
    ) -> Vec<Cell> {
        let sources = self.flex_items(kids);
        let mut out = Vec::with_capacity(sources.len());
        for src in sources {
            let (place, widths, margin, justify, align) = match src.0 {
                Some(c) => {
                    let s = self.style(c);
                    let place = s.grid_place();
                    let margin = s.margin.map(|m| px(m, cw));
                    let justify = place.justify_self.unwrap_or(justify_items);
                    let align = self.flex_of(c).align_self.unwrap_or(align_items);
                    (place, self.contribution(c), margin, justify, align)
                }
                None => {
                    let widths = self.run_intrinsic(&kids[src.1.clone()]);
                    (GridPlace::default(), widths, [0.0; 4], justify_items, align_items)
                }
            };
            out.push(Cell {
                src,
                place,
                area: Area::default(),
                widths,
                margin,
                justify,
                align,
                w: 0.0,
                from: Mark::default(),
                to: Mark::default(),
                laid: Laid::default(),
            });
        }
        out
    }

    /// Element item `c`'s border-box width when it isn't stretched across
    /// its area `room` wide (`cw` the grid's content width): its own, or as
    /// wide as its content (shrink-to-fit).
    fn grid_item_width(&mut self, c: NodeId, room: f32, cw: f32) -> f32 {
        let s = self.style(c);
        if s.width != Length::Auto || matches!(self.node(c).kind, Kind::Image(_)) {
            return self.block_width(c, room, TextAlign::Start, false).0;
        }
        let pb = self.h_edges(c, cw);
        let (min, max) = self.intrinsic_of(c);
        (max + pb).min(room).max(min + pb)
    }

    /// A grid container's (min-content, max-content) widths: its columns
    /// sized to its items' narrowest and widest.
    pub(super) fn grid_intrinsic(&mut self, id: NodeId) -> (f32, f32) {
        let t = self.style(id).grid().cloned().unwrap_or_default();
        let gap = self.flex_of(id).column_gap;
        let kids = self.shown_children(id);
        let (area_cols, area_rows) = t.areas_size();
        let columns = template(&t.columns, t.repeat_columns.as_ref(), None, gap);
        let columns = tracks(&columns, columns.len().max(area_cols), t.auto_columns);
        let mut cells = self.grid_cells(&kids, 0.0, Align::Stretch, Align::Stretch);
        by_number(&mut cells, &t, columns.len(), t.rows.len().max(area_rows));
        let (ncols, _) = place(&mut cells, columns.len(), t.rows.len().max(area_rows));
        let columns = tracks(&columns, ncols, t.auto_columns);
        let spans: Vec<Spanned> =
            cells.iter().map(|c| (c.area.column, c.area.columns, c.widths.0, c.widths.1)).collect();
        let min = size(&columns, &spans, None, None, gap, Fill::Least, &[]);
        let max = size(&columns, &spans, None, None, gap, Fill::Most, &[]);
        (total(&min, gap, &[]), total(&max, gap, &[]))
    }
}

/// The tracks given, with an auto repeat written out as many times as fit
/// in `room` (once, if that isn't known).
fn template(
    given: &[Track],
    repeat: Option<&crate::style::AutoRepeat>,
    room: Option<f32>,
    gap: f32,
) -> Vec<Track> {
    let Some(r) = repeat else { return given.to_vec() };
    let fixed = |t: &Track, of: f32| {
        let b = |b: Breadth| match b {
            Breadth::Px(v) => Some(v),
            Breadth::Percent(p) => Some(p / 100.0 * of),
            _ => None,
        };
        b(t.max).or(b(t.min)).unwrap_or(0.0)
    };
    let times = match room {
        Some(room) => {
            let rest: f32 = given.iter().map(|t| fixed(t, room)).sum::<f32>() + gap * given.len() as f32;
            let one: f32 = r.tracks.iter().map(|t| fixed(t, room)).sum::<f32>() + gap * r.tracks.len() as f32;
            if one > 0.0 { (((room - rest + gap) / one).floor().max(1.0)) as usize } else { 1 }
        }
        None => 1,
    };
    let times = times.min(MAX_TRACKS.saturating_sub(given.len()) / r.tracks.len().max(1)).max(1);
    let at = (r.at as usize).min(given.len());
    let mut out = Vec::with_capacity(given.len() + times * r.tracks.len());
    out.extend_from_slice(&given[..at]);
    for _ in 0..times {
        out.extend_from_slice(&r.tracks);
    }
    out.extend_from_slice(&given[at..]);
    out.truncate(MAX_TRACKS);
    out
}

/// How many columns an auto repeat made, in `room`.
fn columns_made(t: &GridTemplate, room: Option<f32>, gap: f32) -> usize {
    template(&t.columns, t.repeat_columns.as_ref(), room, gap).len() - t.columns.len().min(MAX_TRACKS)
}

/// Which of `ncols` columns `auto-fit` collapsed: of the `made` it
/// repeated, those no item is in.
fn collapsed(t: &GridTemplate, cells: &[Cell], ncols: usize, made: usize) -> Vec<bool> {
    let Some(r) = t.repeat_columns.as_ref().filter(|r| r.fit) else { return Vec::new() };
    let mut used = vec![false; ncols];
    for c in cells {
        for u in &mut used[c.area.column.min(ncols)..(c.area.column + c.area.columns).min(ncols)] {
            *u = true;
        }
    }
    let at = (r.at as usize).min(t.columns.len());
    (0..ncols).map(|i| i >= at && i < at + made && !used[i]).collect()
}

/// Gives the items' named lines their numbers in `t`, which has `columns`
/// columns and `rows` rows. A name it doesn't have is the first line past
/// them all, as every line there has every name.
fn by_number(cells: &mut [Cell], t: &GridTemplate, columns: usize, rows: usize) {
    for c in cells {
        for (rows, lines, tracks) in [(false, &mut c.place.column, columns), (true, &mut c.place.row, rows)] {
            let past = GridLine::Line((tracks + 2).min(MAX_TRACKS) as i16);
            let mut start_past = false;
            for end in [false, true] {
                if let GridLine::Named(name) = lines[end as usize] {
                    lines[end as usize] = match t.line(name, rows, end) {
                        Some(l) => GridLine::Line(l.clamp(1, MAX_TRACKS as u16) as i16),
                        None if end && start_past => GridLine::Auto,
                        None => {
                            start_past = !end;
                            past
                        }
                    };
                }
            }
        }
    }
}

/// `explicit` with implicit tracks (`auto`) after them, `n` in all.
fn tracks(explicit: &[Track], n: usize, auto: Track) -> Vec<Track> {
    let mut out = explicit.to_vec();
    out.truncate(n);
    out.resize(n, auto);
    out
}

/// Places the items, given `ncols` columns and `nrows` rows: those with a
/// row and a column first, then those with a row, then the rest in turn, in
/// the next free cells along the rows. The grid's columns and rows, with
/// the implicit ones added.
fn place(cells: &mut [Cell], explicit_cols: usize, explicit_rows: usize) -> (usize, usize) {
    // Lines (from 1, negative from the end) to a start and a span.
    let resolve = |l: [GridLine; 2], explicit: usize| -> (Option<usize>, usize) {
        let line = |n: i16| -> usize {
            let n = n as i64;
            let at = if n > 0 { n - 1 } else { explicit as i64 + 1 + n };
            at.clamp(0, MAX_TRACKS as i64 - 1) as usize
        };
        // Names have their numbers by now.
        match l.map(|l| if let GridLine::Named(_) = l { GridLine::Auto } else { l }) {
            [_, GridLine::Named(_)] | [GridLine::Named(_), _] => (None, 1),
            [GridLine::Line(a), GridLine::Line(b)] => {
                let (a, b) = (line(a), line(b));
                let (a, b) = if a <= b { (a, b) } else { (b, a) };
                (Some(a), (b - a).max(1))
            }
            [GridLine::Line(a), GridLine::Span(s)] => (Some(line(a)), s as usize),
            [GridLine::Line(a), GridLine::Auto] => (Some(line(a)), 1),
            [GridLine::Span(s), GridLine::Line(b)] => {
                let b = line(b);
                (Some(b.saturating_sub(s as usize)), (s as usize).min(b.max(1)))
            }
            [GridLine::Auto, GridLine::Line(b)] => (Some(line(b).saturating_sub(1)), 1),
            [GridLine::Span(s), _] | [GridLine::Auto, GridLine::Span(s)] => (None, s as usize),
            [GridLine::Auto, GridLine::Auto] => (None, 1),
        }
    };
    let mut ncols = explicit_cols.max(1);
    let mut want: Vec<(Option<usize>, usize, Option<usize>, usize)> = Vec::with_capacity(cells.len());
    for c in cells.iter() {
        let p = c.place;
        let (col, cols) = resolve(p.column, explicit_cols);
        let (row, rows) = resolve(p.row, explicit_rows);
        let cols = cols.min(MAX_TRACKS);
        ncols = ncols.max(col.unwrap_or(0) + cols).max(cols);
        want.push((col, cols, row, rows.min(MAX_TRACKS)));
    }
    let ncols = ncols.min(MAX_TRACKS);
    let mut taken = Taken { cols: ncols, cells: Vec::new() };
    let mut nrows = explicit_rows;
    let mut put = |i: usize,
                   col: usize,
                   cols: usize,
                   row: usize,
                   rows: usize,
                   taken: &mut Taken,
                   cells: &mut [Cell]| {
        let cols = cols.min(ncols - col.min(ncols - 1));
        taken.take(col, cols, row, rows);
        cells[i].area = Area { column: col.min(ncols - 1), columns: cols.max(1), row, rows };
        nrows = nrows.max(row + rows);
    };
    // Both given.
    for (i, &(col, cols, row, rows)) in want.iter().enumerate() {
        if let (Some(col), Some(row)) = (col, row) {
            put(i, col, cols, row, rows, &mut taken, cells);
        }
    }
    // A row given: the first columns free in it.
    for (i, &(col, cols, row, rows)) in want.iter().enumerate() {
        if let (None, Some(row)) = (col, row) {
            let cols = cols.min(ncols);
            let mut at = 0;
            let mut tries = 0;
            while at + cols <= ncols && !taken.free(at, cols, row, rows) && tries < MAX_SEARCH {
                at += 1;
                tries += 1;
            }
            put(i, at.min(ncols - cols), cols, row, rows, &mut taken, cells);
        }
    }
    // The rest, from a cursor going along the rows.
    let (mut cur_row, mut cur_col) = (0usize, 0usize);
    let mut searched = 0;
    for (i, &(col, cols, row, rows)) in want.iter().enumerate() {
        if row.is_some() {
            continue;
        }
        let cols = cols.min(ncols);
        match col {
            Some(col) => {
                if col < cur_col {
                    cur_row += 1;
                }
                while !taken.free(col, cols, cur_row, rows) && searched < MAX_SEARCH {
                    cur_row += 1;
                    searched += 1;
                }
                put(i, col, cols, cur_row, rows, &mut taken, cells);
                cur_col = col + cols;
            }
            None => loop {
                if cur_col + cols > ncols {
                    (cur_row, cur_col) = (cur_row + 1, 0);
                }
                if searched >= MAX_SEARCH || taken.free(cur_col, cols, cur_row, rows) {
                    put(i, cur_col, cols, cur_row, rows, &mut taken, cells);
                    cur_col += cols;
                    break;
                }
                cur_col += 1;
                searched += 1;
            },
        }
    }
    (ncols, nrows.max(explicit_rows))
}

/// The cells items are in, row by row.
struct Taken {
    cols: usize,
    cells: Vec<bool>,
}

impl Taken {
    fn free(&self, col: usize, cols: usize, row: usize, rows: usize) -> bool {
        (row..row + rows).all(|r| {
            (col..(col + cols).min(self.cols))
                .all(|c| !self.cells.get(r * self.cols + c).copied().unwrap_or(false))
        })
    }

    fn take(&mut self, col: usize, cols: usize, row: usize, rows: usize) {
        let end = (row + rows) * self.cols;
        if self.cells.len() < end {
            self.cells.resize(end, false);
        }
        for r in row..row + rows {
            for c in col..(col + cols).min(self.cols) {
                self.cells[r * self.cols + c] = true;
            }
        }
    }
}

/// An item's tracks and what it asks of them: its first track, how many
/// it spans, and its least and most (min-content and max-content) size.
type Spanned = (usize, usize, f32, f32);

/// What tracks are sized for when there's no room given.
#[derive(Clone, Copy, PartialEq)]
enum Fill {
    /// The room there is, or, if there's none given, what's in them.
    Room,
    /// As small as what's in them can be (min-content).
    Least,
    /// As big as what's in them asks (max-content).
    Most,
}

/// The tracks' sizes (CSS Grid 11, simplified): each's least, then grown
/// to what single-track items ask, then what spanning ones ask, then into
/// the room left (`room`, if it's known), then the `fr` tracks share what's
/// still left, then `auto` ones stretch into what remains. `of` is what
/// percentages are of. Collapsed tracks (`empty`) are 0.
fn size(
    tracks: &[Track],
    items: &[Spanned],
    room: Option<f32>,
    of: Option<f32>,
    gap: f32,
    fill: Fill,
    empty: &[bool],
) -> Vec<f32> {
    let n = tracks.len();
    // Collapsed tracks have no gaps either.
    let shown = (0..n).filter(|&i| !is(empty, i)).count();
    let gaps = gap * shown.saturating_sub(1) as f32;
    let fixed = |b: Breadth| match b {
        Breadth::Px(v) => Some(v),
        Breadth::Percent(p) => of.map(|of| p / 100.0 * of),
        _ => None,
    };
    let flexible = |t: &Track| matches!(t.max, Breadth::Fr(_));
    let mut base: Vec<f32> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| if is(empty, i) { 0.0 } else { fixed(t.min).unwrap_or(0.0) })
        .collect();
    let mut limit: Vec<Option<f32>> = tracks.iter().map(|t| fixed(t.max)).collect();
    let in_range = |c: &&Spanned| c.0 < n && c.1 >= 1;
    let least = |t: &Track, (min, max): (f32, f32)| match t.min {
        Breadth::MaxContent => max,
        _ if fill == Fill::Most && t.min == Breadth::Auto && room.is_none() => max,
        _ => min,
    };
    // Items in one track.
    for &(start, _, min, max) in items.iter().filter(in_range).filter(|i| i.1 == 1) {
        let t = &tracks[start];
        if fixed(t.min).is_none() {
            base[start] = base[start].max(least(t, (min, max)));
        }
        if !flexible(t) && fixed(t.max).is_none() {
            let ask = if t.max == Breadth::MinContent { min } else { max };
            limit[start] = Some(limit[start].unwrap_or(0.0).max(ask));
        }
    }
    // Items spanning more: what more they ask shared by the tracks sized by
    // content (the flexible ones, if they span any).
    for &(start, span, min, max) in items.iter().filter(in_range).filter(|i| i.1 > 1) {
        let end = (start + span).min(n);
        let spanned = &tracks[start..end];
        let between = gap * (end - start - 1) as f32;
        let any_flex = spanned.iter().any(flexible);
        let grows: Vec<usize> = (start..end)
            .filter(|&i| fixed(tracks[i].min).is_none() && (!any_flex || flexible(&tracks[i])))
            .collect();
        if grows.is_empty() {
            continue;
        }
        let have: f32 = base[start..end].iter().sum::<f32>() + between;
        let ask = least(&tracks[grows[0]], (min, max));
        if ask > have {
            let each = (ask - have) / grows.len() as f32;
            for &i in &grows {
                base[i] += each;
            }
        }
        if !any_flex {
            let have: f32 = (start..end).map(|i| limit[i].unwrap_or(base[i])).sum::<f32>() + between;
            if max > have {
                let open: Vec<usize> = (start..end).filter(|&i| fixed(tracks[i].max).is_none()).collect();
                for &i in &open {
                    limit[i] = Some(limit[i].unwrap_or(base[i]) + (max - have) / open.len() as f32);
                }
            }
        }
    }
    let mut sizes: Vec<f32> = base.clone();
    let limits: Vec<f32> = (0..n).map(|i| limit[i].unwrap_or(base[i]).max(base[i])).collect();
    // Grown to their limits, into the room there is (or all the way, sized
    // to their content).
    let grow_all = room.is_none() && fill != Fill::Least;
    if grow_all {
        for i in (0..n).filter(|&i| !flexible(&tracks[i])) {
            sizes[i] = limits[i];
        }
    } else if let Some(room) = room {
        let mut free = room - gaps - sizes.iter().sum::<f32>();
        for _ in 0..n {
            let open: Vec<usize> =
                (0..n).filter(|&i| !flexible(&tracks[i]) && sizes[i] < limits[i] && !is(empty, i)).collect();
            if free <= 0.0 || open.is_empty() {
                break;
            }
            let each = free / open.len() as f32;
            for &i in &open {
                let add = each.min(limits[i] - sizes[i]);
                sizes[i] += add;
                free -= add;
            }
        }
    }
    // The `fr` tracks: an `fr`'s size, from the room left, or from what's in
    // them if there's none given.
    let flex: Vec<usize> = (0..n).filter(|&i| flexible(&tracks[i]) && !is(empty, i)).collect();
    if !flex.is_empty() {
        let fr = |i: usize| if let Breadth::Fr(f) = tracks[i].max { f } else { 0.0 };
        let unit = match room {
            Some(room) => {
                let others: f32 = (0..n).filter(|i| !flex.contains(i)).map(|i| sizes[i]).sum();
                let mut left = room - gaps - others;
                let mut sharing = flex.clone();
                let mut unit = 0.0;
                for _ in 0..=flex.len() {
                    let shares: f32 = sharing.iter().map(|&i| fr(i)).sum::<f32>().max(1.0);
                    unit = (left / shares).max(0.0);
                    // One whose least is more than its share keeps its least.
                    let (keep, rest): (Vec<usize>, Vec<usize>) =
                        sharing.iter().partition(|&&i| base[i] > fr(i) * unit);
                    if keep.is_empty() {
                        break;
                    }
                    left -= keep.iter().map(|&i| base[i]).sum::<f32>();
                    sharing = rest;
                }
                unit
            }
            None if fill == Fill::Least => 0.0,
            None => {
                let mut unit = flex.iter().map(|&i| base[i] / fr(i).max(1.0)).fold(0.0, f32::max);
                for &(start, span, min, max) in items.iter().filter(in_range) {
                    let end = (start + span).min(n);
                    let shares: f32 = (start..end).filter(|i| flex.contains(i)).map(fr).sum();
                    if shares > 0.0 {
                        let ask = if fill == Fill::Most || room.is_none() { max } else { min };
                        let others: f32 = (start..end).filter(|i| !flex.contains(i)).map(|i| sizes[i]).sum();
                        unit = unit.max((ask - others - gap * (end - start - 1) as f32) / shares.max(1.0));
                    }
                }
                unit
            }
        };
        for &i in &flex {
            sizes[i] = base[i].max(fr(i) * unit);
        }
    } else if let Some(room) = room {
        // No `fr` tracks: `auto` ones stretch into the room left.
        let free = room - gaps - sizes.iter().sum::<f32>();
        let stretch: Vec<usize> =
            (0..n).filter(|&i| tracks[i].max == Breadth::Auto && !is(empty, i)).collect();
        if free > 0.0 && !stretch.is_empty() {
            for &i in &stretch {
                sizes[i] += free / stretch.len() as f32;
            }
        }
    }
    for (i, s) in sizes.iter_mut().enumerate() {
        *s = if is(empty, i) { 0.0 } else { s.clamp(0.0, MAX_LENGTH) };
    }
    sizes
}

fn is(empty: &[bool], i: usize) -> bool {
    empty.get(i).copied().unwrap_or(false)
}

/// Where each track starts, from the content box's edge; a collapsed one
/// has no gap after it.
fn starts(sizes: &[f32], gap: f32, empty: &[bool]) -> Vec<f32> {
    let mut at = 0.0;
    let mut out = Vec::with_capacity(sizes.len() + 1);
    for (i, s) in sizes.iter().enumerate() {
        out.push(at);
        if !is(empty, i) {
            at += s + gap;
        }
    }
    out.push(at);
    out
}

/// The size of `span` tracks from `start`, with the gaps between them.
fn span_size(sizes: &[f32], start: usize, span: usize, gap: f32, empty: &[bool]) -> f32 {
    let end = (start + span).min(sizes.len());
    let shown = (start..end).filter(|&i| !is(empty, i)).count();
    sizes[start.min(end)..end].iter().sum::<f32>() + gap * shown.saturating_sub(1) as f32
}

/// All the tracks' size, with the gaps between them.
fn total(sizes: &[f32], gap: f32, empty: &[bool]) -> f32 {
    span_size(sizes, 0, sizes.len(), gap, empty)
}
