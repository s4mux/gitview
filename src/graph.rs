//! Turns a flat commit list into the lane layout that the graph pane draws.
//!
//! Each commit is assigned a *lane* (a vertical column). A lane stays alive as
//! long as it is waiting for a specific commit to show up; when that commit
//! appears, the lane continues with the commit's first parent and extra lanes
//! are opened for any further parents.
//!
//! Rows are emitted in three flavours:
//!   * a commit row, carrying the commit marker,
//!   * a *collapse* link row above a commit whose children sat in several
//!     lanes (branches joining),
//!   * an *expand* link row below a merge commit (branches splitting).
//!
//! Glyphs are not chosen directly. Every cell records which sides have a line
//! attached (up/down/left/right) and [`glyph`] maps that bitmask onto a
//! box-drawing character, which keeps all the junction cases consistent.

use crate::git::log::Commit;

pub const UP: u8 = 1;
pub const DOWN: u8 = 2;
pub const LEFT: u8 = 4;
pub const RIGHT: u8 = 8;

/// One character cell of the graph.
#[derive(Clone, Copy, Default)]
pub struct Cell {
    pub mask: u8,
    /// Lane this cell belongs to; drives the colour.
    pub lane: usize,
    /// Set for commit markers, which override the mask-derived glyph.
    pub marker: Option<char>,
}

impl Cell {
    pub fn is_empty(&self) -> bool {
        self.mask == 0 && self.marker.is_none()
    }

    pub fn glyph(&self) -> char {
        self.marker.unwrap_or_else(|| glyph(self.mask))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// Index into the commit list.
    Commit(usize),
    /// Pure connector row, belongs to no commit.
    Link,
}

pub struct Row {
    pub kind: RowKind,
    pub cells: Vec<Cell>,
}

impl Row {
    pub fn commit_index(&self) -> Option<usize> {
        match self.kind {
            RowKind::Commit(i) => Some(i),
            RowKind::Link => None,
        }
    }
}

/// The laid-out graph.
pub struct Graph {
    pub rows: Vec<Row>,
    /// `row_of_commit[i]` is the row index of commit `i`.
    pub row_of_commit: Vec<usize>,
    /// Widest row, in characters.
    pub width: usize,
}

/// Maps an edge bitmask onto a box-drawing character.
pub fn glyph(mask: u8) -> char {
    match mask {
        0 => ' ',
        m if m == UP | DOWN || m == UP || m == DOWN => '\u{2502}', // │
        m if m == LEFT | RIGHT || m == LEFT || m == RIGHT => '\u{2500}', // ─
        m if m == UP | RIGHT => '\u{2570}',                        // ╰
        m if m == UP | LEFT => '\u{256f}',                         // ╯
        m if m == DOWN | RIGHT => '\u{256d}',                      // ╭
        m if m == DOWN | LEFT => '\u{256e}',                       // ╮
        m if m == UP | DOWN | RIGHT => '\u{251c}',                 // ├
        m if m == UP | DOWN | LEFT => '\u{2524}',                  // ┤
        m if m == DOWN | LEFT | RIGHT => '\u{252c}',               // ┬
        m if m == UP | LEFT | RIGHT => '\u{2534}',                 // ┴
        _ => '\u{253c}',                                           // ┼
    }
}

/// Column a lane's vertical line occupies. Lanes are two columns apart so the
/// odd columns are free for horizontal connectors.
fn col(lane: usize) -> usize {
    lane * 2
}

/// A lane that a link row connects to, with the extra edges it carries.
struct End {
    lane: usize,
    mask: u8,
}

pub fn build(commits: &[Commit]) -> Graph {
    // `active[lane]` holds the id of the commit that lane is waiting for.
    let mut active: Vec<Option<String>> = Vec::new();
    let mut rows: Vec<Row> = Vec::new();
    let mut row_of_commit = vec![0usize; commits.len()];

    for (index, commit) in commits.iter().enumerate() {
        // Lanes whose awaited commit is this one. Several means branches join.
        let targets: Vec<usize> = active
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.as_deref() == Some(commit.id.as_str()))
            .map(|(lane, _)| lane)
            .collect();

        let lane = match targets.first() {
            Some(&lane) => lane,
            None => {
                // A branch tip: nothing below pointed here yet.
                let lane = free_lane(&mut active, 0);
                active[lane] = Some(commit.id.clone());
                lane
            }
        };

        if targets.len() > 1 {
            let ends: Vec<End> = targets[1..]
                .iter()
                .map(|&lane| End { lane, mask: UP })
                .collect();
            rows.push(link_row(lane, &ends, &active));
            for end in &ends {
                active[end.lane] = None;
            }
        }

        row_of_commit[index] = rows.len();
        rows.push(commit_row(index, lane, commit, &active));

        // Continue this lane with the first parent, branch off for the rest.
        let mut ends: Vec<End> = Vec::new();
        if commit.parents.is_empty() {
            active[lane] = None;
        } else {
            active[lane] = Some(commit.parents[0].clone());
            for parent in &commit.parents[1..] {
                match active
                    .iter()
                    .position(|slot| slot.as_deref() == Some(parent.as_str()))
                {
                    // The parent is already tracked: connect across to it
                    // instead of opening a redundant lane.
                    Some(existing) => ends.push(End {
                        lane: existing,
                        mask: UP | DOWN,
                    }),
                    None => {
                        let new_lane = free_lane(&mut active, lane + 1);
                        active[new_lane] = Some(parent.clone());
                        ends.push(End {
                            lane: new_lane,
                            mask: DOWN,
                        });
                    }
                }
            }
        }
        if !ends.is_empty() {
            rows.push(link_row(lane, &ends, &active));
        }

        // Keep the active vector tight so the graph narrows again.
        while matches!(active.last(), Some(None)) {
            active.pop();
        }
    }

    let width = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    Graph {
        rows,
        row_of_commit,
        width,
    }
}

/// First unused lane at or after `from`, growing the lane list if needed.
fn free_lane(active: &mut Vec<Option<String>>, from: usize) -> usize {
    let start = from.min(active.len());
    if let Some(offset) = active[start..].iter().position(Option::is_none) {
        return start + offset;
    }
    // Nothing free to the right; reuse a gap further left before widening the
    // graph.
    if let Some(lane) = active[..start].iter().position(Option::is_none) {
        return lane;
    }
    active.push(None);
    active.len() - 1
}

fn commit_row(index: usize, lane: usize, commit: &Commit, active: &[Option<String>]) -> Row {
    let max_lane = active
        .iter()
        .rposition(|slot| slot.is_some())
        .unwrap_or(lane)
        .max(lane);
    let mut cells = vec![Cell::default(); col(max_lane) + 1];

    for (other, slot) in active.iter().enumerate() {
        if slot.is_some() && other != lane {
            set(&mut cells, col(other), UP | DOWN, other);
        }
    }

    let marker = if commit.is_merge() {
        '\u{25c6}' // ◆
    } else if commit.is_root() {
        '\u{25cb}' // ○
    } else {
        '\u{25cf}' // ●
    };
    cells[col(lane)] = Cell {
        mask: UP | DOWN,
        lane,
        marker: Some(marker),
    };

    Row {
        kind: RowKind::Commit(index),
        cells,
    }
}

/// Builds a connector row joining `anchor` to each lane in `ends`.
fn link_row(anchor: usize, ends: &[End], active: &[Option<String>]) -> Row {
    let max_lane = active
        .iter()
        .rposition(|slot| slot.is_some())
        .unwrap_or(anchor)
        .max(anchor)
        .max(ends.iter().map(|e| e.lane).max().unwrap_or(anchor));
    let mut cells = vec![Cell::default(); col(max_lane) + 1];

    // Lanes merely passing through this row.
    for (lane, slot) in active.iter().enumerate() {
        let is_end = ends.iter().any(|e| e.lane == lane);
        if slot.is_some() && lane != anchor && !is_end {
            set(&mut cells, col(lane), UP | DOWN, lane);
        }
    }

    // The anchor always has a line above (its commit) and below.
    set(&mut cells, col(anchor), UP | DOWN, anchor);
    for end in ends {
        set(&mut cells, col(end.lane), end.mask, end.lane);
    }

    // One horizontal run per end, coloured by the branch it belongs to.
    for end in ends {
        let (from, to) = if end.lane > anchor {
            (col(anchor), col(end.lane))
        } else {
            (col(end.lane), col(anchor))
        };
        for c in from..=to {
            let mut mask = 0;
            if c > from {
                mask |= LEFT;
            }
            if c < to {
                mask |= RIGHT;
            }
            add(&mut cells, c, mask, end.lane);
        }
    }

    Row {
        kind: RowKind::Link,
        cells,
    }
}

/// Overwrites a cell's mask, claiming it for `lane`.
fn set(cells: &mut [Cell], index: usize, mask: u8, lane: usize) {
    if let Some(cell) = cells.get_mut(index) {
        cell.mask = mask;
        cell.lane = lane;
    }
}

/// Merges extra edges into a cell, keeping the colour of whoever claimed it.
fn add(cells: &mut [Cell], index: usize, mask: u8, lane: usize) {
    if let Some(cell) = cells.get_mut(index) {
        if cell.is_empty() {
            cell.lane = lane;
        }
        cell.mask |= mask;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::log::Commit;

    /// Builds commits from `(id, parents)` pairs, newest first.
    fn commits(spec: &[(&str, &[&str])]) -> Vec<Commit> {
        spec.iter()
            .map(|(id, parents)| Commit {
                id: id.to_string(),
                parents: parents.iter().map(|p| p.to_string()).collect(),
                refs: Vec::new(),
                author: "a".into(),
                email: "a@b".into(),
                timestamp: 0,
                date: String::new(),
                subject: "s".into(),
                is_head: false,
            })
            .collect()
    }

    /// Renders a row as text, for readable assertions.
    fn render(row: &Row) -> String {
        row.cells.iter().map(|c| c.glyph()).collect()
    }

    #[test]
    fn linear_history_uses_one_lane() {
        let cs = commits(&[("c", &["b"]), ("b", &["a"]), ("a", &[])]);
        let g = build(&cs);
        assert_eq!(g.rows.len(), 3, "no link rows expected");
        assert_eq!(render(&g.rows[0]), "\u{25cf}");
        assert_eq!(render(&g.rows[2]), "\u{25cb}", "root commit marker");
        assert_eq!(g.width, 1);
    }

    #[test]
    fn merge_opens_and_closes_a_second_lane() {
        // m is a merge of b and c; both go back to a.
        let cs = commits(&[("m", &["b", "c"]), ("b", &["a"]), ("c", &["a"]), ("a", &[])]);
        let g = build(&cs);
        let text: Vec<String> = g.rows.iter().map(render).collect();

        // merge commit, split, b, c, join, root
        assert_eq!(text[0], "\u{25c6}", "merge marker");
        assert_eq!(text[1], "\u{251c}\u{2500}\u{256e}", "branches split");
        assert_eq!(text[2], "\u{25cf} \u{2502}");
        assert_eq!(text[3], "\u{2502} \u{25cf}");
        assert_eq!(text[4], "\u{251c}\u{2500}\u{256f}", "branches join");
        assert_eq!(text[5], "\u{25cb}");
        assert_eq!(g.width, 3);
    }

    #[test]
    fn independent_tips_get_their_own_lanes() {
        let cs = commits(&[("x", &[]), ("y", &[])]);
        let g = build(&cs);
        assert_eq!(render(&g.rows[0]), "\u{25cb}");
        // y cannot reuse lane 0 only if x were still active; x is a root, so
        // its lane is released and y sits in lane 0 again.
        assert_eq!(render(&g.rows[1]), "\u{25cb}");
    }

    #[test]
    fn row_of_commit_points_at_commit_rows() {
        let cs = commits(&[("m", &["b", "c"]), ("b", &["a"]), ("c", &["a"]), ("a", &[])]);
        let g = build(&cs);
        for (i, &row) in g.row_of_commit.iter().enumerate() {
            assert_eq!(g.rows[row].commit_index(), Some(i));
        }
    }

    #[test]
    fn glyph_covers_every_junction() {
        assert_eq!(glyph(0), ' ');
        assert_eq!(glyph(UP | DOWN), '\u{2502}');
        assert_eq!(glyph(LEFT | RIGHT), '\u{2500}');
        assert_eq!(glyph(UP | LEFT), '\u{256f}');
        assert_eq!(glyph(DOWN | RIGHT), '\u{256d}');
        assert_eq!(glyph(UP | DOWN | RIGHT), '\u{251c}');
        assert_eq!(glyph(UP | DOWN | LEFT | RIGHT), '\u{253c}');
    }
}
