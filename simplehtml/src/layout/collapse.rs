//! Collapsed borders (`border-collapse: collapse`, CSS 2.1 17.6.2): the
//! borders that meet at each line of a table's grid, its cells', rows', row
//! groups', columns' and its own, become one, the strongest of them, centred
//! on the line. Half of it is in the cell on either side; the outer half of
//! the outermost ones is the table's own border.

use std::ops::Range;

use super::*;

/// How many places on the grid each cell may stand for, and how many any
/// table may have, before its borders are left separate: spans can make a
/// few cells a grid of millions.
const PLACES_PER_CELL: usize = 64;
const PLACES: usize = 1024;

/// A table's collapsed borders, whatever size its columns and rows are.
#[derive(Debug, Default, Clone)]
pub(super) struct Collapsed {
    /// How far the borders reach outside the cells: top, right, bottom, left.
    pub(super) edges: [f32; 4],
    /// How many rows the grid has.
    rows: usize,
    /// The border round the whole grid, when it's one solid line all the way:
    /// drawn as a box's border is, not a side at a time.
    ring: Option<Edge>,
    /// The other borders to draw, the strongest last, so it's on top where
    /// they meet.
    runs: Vec<Run>,
}

/// One border along a line of the grid, over neighbouring places where it's
/// the same.
#[derive(Clone, Copy, Debug)]
struct Run {
    /// Along a line between rows; else, one between columns.
    across: bool,
    /// Which line: 0 is the top, or the first column's start.
    line: usize,
    /// The columns, or rows, it runs along.
    from: usize,
    to: usize,
    /// How far past its ends it reaches, to fill the corner with what it meets.
    ends: [f32; 2],
    edge: Edge,
}

/// The border at one place on a line: whose it is, and which of its sides.
#[derive(Clone, Copy, Debug)]
struct Edge {
    width: f32,
    style: BorderStyle,
    node: NodeId,
    side: usize,
}

/// In [`Engine::holds`], where inlines have whether they hold blocks: what
/// [`Engine::any_borders`] found of a table.
const NO_BORDERS: u8 = 3;
const BORDERS: u8 = 4;

/// Whether `s` has a border on any side.
fn bordered(s: &Style) -> bool {
    s.border.iter().any(|b| b.style != BorderStyle::None && b.width > 0.0)
}

const NO_EDGE: Edge = Edge { width: 0.0, style: BorderStyle::None, node: 0, side: 0 };

impl Edge {
    /// Whether this border wins over `other`, put there before it: the wider
    /// does, then the more solid. Of two alike the first put there stays, so
    /// they're put there in order: cells, rows, groups, columns, the table.
    fn beats(&self, other: &Edge) -> bool {
        let solid = |s: BorderStyle| match s {
            BorderStyle::None => 0,
            BorderStyle::Dotted => 1,
            BorderStyle::Dashed => 2,
            BorderStyle::Solid => 3,
        };
        self.width > other.width || (self.width == other.width && solid(self.style) > solid(other.style))
    }
}

/// The borders along a grid's lines: `rows` + 1 lines across, each of `cols`
/// places, and `cols` + 1 lines down, each of `rows`.
struct Lines {
    rows: usize,
    cols: usize,
    /// The lines across, then those down.
    edges: Vec<Edge>,
    /// The cell at each place, `u32::MAX` where there's none. Empty when no
    /// cell spans, so no line crosses one.
    cells: Vec<u32>,
}

impl Lines {
    fn across(&self, line: usize, col: usize) -> &Edge {
        &self.edges[line * self.cols + col]
    }

    fn down(&self, line: usize, row: usize) -> &Edge {
        &self.edges[self.down_at(line, row)]
    }

    fn down_at(&self, line: usize, row: usize) -> usize {
        (self.rows + 1) * self.cols + line * self.rows + row
    }

    /// Whether places `a` and `b` are both inside one cell, so no border
    /// goes between them.
    fn joined(&self, a: (usize, usize), b: (usize, usize)) -> bool {
        let at = |(row, col): (usize, usize)| self.cells[row * self.cols + col];
        !self.cells.is_empty() && at(a) == at(b) && at(a) != u32::MAX
    }

    /// Offers `s`'s borders, `node`'s, to the lines round `rows` and `cols`,
    /// where they don't cross a cell.
    fn offer(&mut self, node: NodeId, s: &Style, rows: Range<usize>, cols: Range<usize>, rtl: bool) {
        // Most have none: a row, or a cell with a border on one side.
        if !bordered(s) {
            return;
        }
        let edge = |side: usize| Edge {
            width: s.border[side].used_width(),
            style: s.border[side].style,
            node,
            side,
        };
        for (line, side) in [(rows.start, 0), (rows.end, 2)] {
            let e = edge(side);
            if e.width <= 0.0 {
                continue;
            }
            for c in cols.clone() {
                let inside = line > 0 && line < self.rows && self.joined((line - 1, c), (line, c));
                let at = line * self.cols + c;
                if !inside && e.beats(&self.edges[at]) {
                    self.edges[at] = e;
                }
            }
        }
        // Right to left, the first column's start is its right side.
        let (start, end) = if rtl { (1, 3) } else { (3, 1) };
        for (line, side) in [(cols.start, start), (cols.end, end)] {
            let e = edge(side);
            if e.width <= 0.0 {
                continue;
            }
            for r in rows.clone() {
                let inside = line > 0 && line < self.cols && self.joined((r, line - 1), (r, line));
                let at = self.down_at(line, r);
                if !inside && e.beats(&self.edges[at]) {
                    self.edges[at] = e;
                }
            }
        }
    }

    /// Half the widest border on each side of the places in `rows` and
    /// `cols`: top, right, bottom, left.
    fn halves(&self, rows: Range<usize>, cols: Range<usize>, rtl: bool) -> [f32; 4] {
        let across = |line: usize| cols.clone().fold(0.0f32, |w, c| w.max(self.across(line, c).width)) / 2.0;
        let down = |line: usize| rows.clone().fold(0.0f32, |w, r| w.max(self.down(line, r).width)) / 2.0;
        let (start, end) = (down(cols.start), down(cols.end));
        let (left, right) = if rtl { (end, start) } else { (start, end) };
        [across(rows.start), right, across(rows.end), left]
    }
}

impl Engine<'_> {
    /// Collapses table `table`'s borders on its grid: gives each cell its
    /// share of them, and the table what's left. None when the grid is too
    /// big for its cells, whose borders are then left as they are.
    pub(super) fn collapse_borders(&self, table: NodeId, grid: &mut Grid) -> Option<Collapsed> {
        if !self.any_borders(table) {
            return Some(Collapsed::default());
        }
        let (rows, cols) = (grid.rows.len(), grid.ncols);
        let cells: usize = grid.rows.iter().map(|r| r.cells.len()).sum();
        if rows * cols == 0 || rows * cols > PLACES + PLACES_PER_CELL * cells {
            return None;
        }
        let rtl = self.style(table).rtl;
        let mut lines = Lines {
            rows,
            cols,
            edges: vec![NO_EDGE; (rows + 1) * cols + (cols + 1) * rows],
            cells: Vec::new(),
        };
        // Where each cell is, then the borders, those that win a tie first.
        if grid.rows.iter().any(|r| r.cells.iter().any(|c| c.colspan > 1 || c.rowspan > 1)) {
            lines.cells = vec![u32::MAX; rows * cols];
            let mut n = 0;
            for (ri, row) in grid.rows.iter().enumerate() {
                for slot in &row.cells {
                    for r in ri..ri + slot.rowspan {
                        lines.cells[r * cols + slot.col..][..slot.colspan].fill(n);
                    }
                    n += 1;
                }
            }
        }
        for (ri, row) in grid.rows.iter().enumerate() {
            for slot in &row.cells {
                if let Some(c) = slot.node {
                    let (r, c_) = (ri..ri + slot.rowspan, slot.col..slot.col + slot.colspan);
                    lines.offer(c, self.style(c), r, c_, rtl);
                }
            }
        }
        for (ri, row) in grid.rows.iter().enumerate() {
            if let Some(r) = row.node {
                lines.offer(r, self.style(r), ri..ri + 1, 0..cols, rtl);
            }
        }
        let mut from = 0;
        for group in grid.rows.chunk_by(|a, b| a.group == b.group) {
            let to = from + group.len();
            if let Some(g) = group[0].group {
                lines.offer(g, self.style(g), from..to, 0..cols, rtl);
            }
            from = to;
        }
        let mut from = 0;
        for &c in &grid.cols {
            let span = if let Kind::Column { span } = self.node(c).kind { span as usize } else { 1 };
            let to = (from + span).min(cols);
            if from < to {
                lines.offer(c, self.style(c), 0..rows, from..to, rtl);
            }
            from = to;
        }
        lines.offer(table, self.style(table), 0..rows, 0..cols, rtl);

        for (ri, row) in grid.rows.iter_mut().enumerate() {
            for slot in &mut row.cells {
                let (r, c) = (ri..ri + slot.rowspan, slot.col..slot.col + slot.colspan);
                slot.edges = Some(lines.halves(r, c, rtl));
            }
        }
        let ring = self.ring_of(&lines);
        let runs = self.runs_of(&lines, ring.is_some());
        Some(Collapsed { edges: lines.halves(0..rows, 0..cols, rtl), rows, ring, runs })
    }

    /// The border round the whole grid, if it's one solid line.
    fn ring_of(&self, lines: &Lines) -> Option<Edge> {
        let (rows, cols) = (lines.rows, lines.cols);
        let first = *lines.across(0, 0);
        let same = |e: &Edge| self.look_alike(&first, e);
        let ring = first.width > 0.0
            && first.style == BorderStyle::Solid
            && (0..cols).all(|c| same(lines.across(0, c)) && same(lines.across(rows, c)))
            && (0..rows).all(|r| same(lines.down(0, r)) && same(lines.down(cols, r)));
        ring.then_some(first)
    }

    /// The borders along `lines`, neighbours that look the same as one; only
    /// those inside the grid if there's a `ring` round it.
    fn runs_of(&self, lines: &Lines, ring: bool) -> Vec<Run> {
        let (rows, cols) = (lines.rows, lines.cols);
        // Half the widest border going the other way at a corner.
        let corner = |across: bool, line: usize, at: usize| {
            let (r, c) = if across { (line, at) } else { (at, line) };
            let mut w = 0.0f32;
            if across {
                w = if r > 0 { w.max(lines.down(c, r - 1).width) } else { w };
                w = if r < rows { w.max(lines.down(c, r).width) } else { w };
            } else {
                w = if c > 0 { w.max(lines.across(r, c - 1).width) } else { w };
                w = if c < cols { w.max(lines.across(r, c).width) } else { w };
            }
            w / 2.0
        };
        let mut runs: Vec<Run> = Vec::new();
        for (across, count, length) in [(true, rows + 1, cols), (false, cols + 1, rows)] {
            for line in usize::from(ring)..count - usize::from(ring) {
                let edge = |i| if across { *lines.across(line, i) } else { *lines.down(line, i) };
                let mut i = 0;
                while i < length {
                    let (from, e) = (i, edge(i));
                    i += 1;
                    if e.width <= 0.0 {
                        continue;
                    }
                    while i < length && self.look_alike(&e, &edge(i)) {
                        i += 1;
                    }
                    let ends = [corner(across, line, from), corner(across, line, i)];
                    runs.push(Run { across, line, from, to: i, ends, edge: e });
                }
            }
        }
        runs.sort_by(|a, b| a.edge.width.total_cmp(&b.edge.width));
        runs
    }

    fn look_alike(&self, a: &Edge, b: &Edge) -> bool {
        if (a.width, a.style) != (b.width, b.style) {
            return false;
        }
        // A page shown in another state (Doc::set_state) may change one's
        // colour and not the other's.
        a.node == b.node && a.side == b.side
            || self.doc.states.is_empty() && self.edge_color(a, 1.0) == self.edge_color(b, 1.0)
    }

    fn edge_color(&self, e: &Edge, opacity: f32) -> Rgba {
        let s = self.style(e.node);
        if !s.visible {
            return Rgba::TRANSPARENT;
        }
        faded(s.border[e.side].color.unwrap_or(s.color), opacity)
    }

    /// Draws a table's collapsed borders: `col_x` are its columns' edges and
    /// `row_y` its rows' (fewer than the grid's, when the page is cut short).
    pub(super) fn paint_collapsed(&mut self, c: &Collapsed, col_x: &[f32], row_y: &[f32], opacity: f32) {
        // Rows not laid out have no borders.
        let last = row_y.len() - 1;
        let under = c.ring.map_or(0, |ring| c.runs.partition_point(|r| r.edge.width < ring.width));
        for run in &c.runs[..under] {
            self.paint_run(run, col_x, row_y, opacity);
        }
        if let Some(edge) = c.ring {
            let (cols, half) = (col_x.len() - 1, edge.width / 2.0);
            if last == c.rows {
                let (a, b) = (col_x[0].min(col_x[cols]), col_x[0].max(col_x[cols]));
                let color = self.edge_color(&edge, opacity);
                if color.0[3] > 0 {
                    self.sink.paints.push(Paint::Border {
                        rect: Rect {
                            x: a - half,
                            y: row_y[0] - half,
                            w: b - a + edge.width,
                            h: row_y[last] - row_y[0] + edge.width,
                        },
                        widths: [edge.width; 4],
                        colors: [color; 4],
                        styles: [edge.style; 4],
                        radius: Corners::SQUARE,
                    });
                }
            } else {
                // Cut short: its top and sides.
                for (across, line, to) in [(true, 0, cols), (false, 0, last), (false, cols, last)] {
                    let run = Run { across, line, from: 0, to, ends: [half; 2], edge };
                    self.paint_run(&run, col_x, row_y, opacity);
                }
            }
        }
        for run in &c.runs[under..] {
            self.paint_run(run, col_x, row_y, opacity);
        }
    }

    fn paint_run(&mut self, run: &Run, col_x: &[f32], row_y: &[f32], opacity: f32) {
        let last = row_y.len() - 1;
        let Run { across, line, from, to, ends, edge } = *run;
        let color = self.edge_color(&edge, opacity);
        let to = if across { to } else { to.min(last) };
        if color.0[3] == 0 || from >= to || across && line > last {
            return;
        }
        // Right to left, columns' edges go down as they're counted.
        let along = if across { col_x } else { row_y };
        let (a, b) = (along[from], along[to]);
        let (a, b) = if a <= b { (a - ends[0], b + ends[1]) } else { (b - ends[1], a + ends[0]) };
        let at = if across { row_y[line] } else { col_x[line] } - edge.width / 2.0;
        let rect = if across {
            Rect { x: a, y: at, w: b - a, h: edge.width }
        } else {
            Rect { x: at, y: a, w: edge.width, h: b - a }
        };
        self.sink.paints.push(if edge.style == BorderStyle::Solid {
            Paint::Fill { rect, color, radius: Corners::SQUARE }
        } else {
            // One side of a box as thin as the border: its top, or its left.
            let side = if across { 0 } else { 3 };
            let mut widths = [0.0; 4];
            let mut styles = [BorderStyle::None; 4];
            (widths[side], styles[side]) = (edge.width, edge.style);
            Paint::Border { rect, widths, colors: [color; 4], styles, radius: Corners::SQUARE }
        });
    }

    /// Table `id`'s own borders and padding at the sides: half its outermost
    /// borders and no padding, when they're collapsed.
    pub(super) fn h_edges(&mut self, id: NodeId, cw: f32) -> f32 {
        let s = self.style(id);
        if s.border_collapse
            && self.display(id) == Display::Table
            && let Some(e) = self.collapsed_edges(id)
        {
            return e[1] + e[3];
        }
        self.h_padding_border(s, cw)
    }

    /// [`Collapsed::edges`] of table `id`, worked out once a band.
    fn collapsed_edges(&mut self, id: NodeId) -> Option<[f32; 4]> {
        if !self.any_borders(id) {
            return Some([0.0; 4]);
        }
        // Its columns are wanted next, so they're worked out too.
        self.table_shape(id, None).grid.collapsed.as_ref().map(|c| c.edges)
    }

    /// Whether table `id` or any part of it has a border, found once a band:
    /// most have none, so there's nothing to collapse.
    fn any_borders(&self, id: NodeId) -> bool {
        let known = self.holds.get(id as usize);
        if let Some(known @ (NO_BORDERS | BORDERS)) = known.map(Cell::get) {
            return known == BORDERS;
        }
        let bordered = |n: NodeId| bordered(self.style(n));
        let kids = |n: NodeId| self.node(n).children.iter().copied();
        let any = bordered(id)
            || kids(id).any(|p| {
                bordered(p)
                    || match self.display(p) {
                        Display::TableRow | Display::TableColumn => kids(p).any(bordered),
                        Display::TableRowGroup => kids(p).any(|r| {
                            bordered(r) || self.display(r) == Display::TableRow && kids(r).any(bordered)
                        }),
                        _ => false,
                    }
            });
        if let Some(known) = known {
            known.set(if any { BORDERS } else { NO_BORDERS });
        }
        any
    }
}
