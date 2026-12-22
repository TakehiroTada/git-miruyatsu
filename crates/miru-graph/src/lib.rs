//! Lane layout for the commit graph.
//!
//! Input: commits in topological order (children before parents), each given
//! as the list of its parents' row indices. Output: one [`GraphRow`] per
//! commit describing where its node sits and which line segments cross the
//! row. The renderer draws each row independently, so rows can be virtualized.
//!
//! A row is split into an upper half (row top → node centre) and a lower half
//! (node centre → row bottom). Every segment lives in exactly one half, so a
//! line that crosses many rows is drawn as a chain of half-row segments.

/// Where a segment starts or ends vertically inside a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Half {
    /// From the top edge of the row to the node centre line.
    Upper,
    /// From the node centre line to the bottom edge of the row.
    Lower,
}

/// A line inside one half of a row, from lane `from` to lane `to`.
///
/// In the upper half, `from` is at the row top and `to` on the centre line.
/// In the lower half, `from` is on the centre line and `to` at the row bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Segment {
    pub half: Half,
    pub from: u16,
    pub to: u16,
    pub color: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    /// Lane (column) of this commit's node.
    pub lane: u16,
    /// Colour index of this commit's node, an index into the palette.
    pub color: u8,
    /// Whether the commit has more than one parent.
    pub is_merge: bool,
    pub segments: Vec<Segment>,
    /// Number of lanes this row touches (the max lane index + 1).
    pub width: u16,
}

#[derive(Clone, Copy, Debug)]
struct Lane {
    /// Row index of the commit this lane is heading towards.
    target: u32,
    color: u8,
}

/// Incremental layout engine: feed commits in topological order.
#[derive(Debug, Default)]
pub struct GraphBuilder {
    lanes: Vec<Option<Lane>>,
    next_color: u8,
    palette_size: u8,
    row: u32,
}

impl GraphBuilder {
    /// `palette_size` is how many distinct colour indices to cycle through.
    pub fn new(palette_size: u8) -> Self {
        Self {
            lanes: Vec::new(),
            next_color: 0,
            palette_size: palette_size.max(1),
            row: 0,
        }
    }

    fn take_color(&mut self) -> u8 {
        let color = self.next_color;
        self.next_color = (self.next_color + 1) % self.palette_size;
        color
    }

    fn free_slot(&mut self, avoid: usize) -> usize {
        match self
            .lanes
            .iter()
            .enumerate()
            .position(|(ix, lane)| lane.is_none() && ix != avoid)
        {
            Some(ix) => ix,
            None => {
                self.lanes.push(None);
                self.lanes.len() - 1
            }
        }
    }

    /// Lays out the next commit. `parents` are row indices of its parents
    /// (which must be greater than the current row); parents that were not
    /// loaded should be left out.
    pub fn push(&mut self, parents: &[u32]) -> GraphRow {
        let row = self.row;
        self.row += 1;
        let mut segments = Vec::new();

        // ---- Upper half: lines arriving from the row above.
        let waiting: Vec<usize> = self
            .lanes
            .iter()
            .enumerate()
            .filter_map(|(ix, lane)| lane.filter(|lane| lane.target == row).map(|_| ix))
            .collect();

        let (lane_ix, color) = match waiting.first() {
            Some(&ix) => (ix, self.lanes[ix].map(|lane| lane.color).unwrap_or(0)),
            None => {
                // A branch tip: nothing above points at it.
                let ix = self.free_slot(usize::MAX);
                (ix, self.take_color())
            }
        };

        for (ix, lane) in self.lanes.iter().enumerate() {
            if let Some(lane) = lane {
                let to = if lane.target == row { lane_ix } else { ix };
                segments.push(Segment {
                    half: Half::Upper,
                    from: ix as u16,
                    to: to as u16,
                    color: lane.color,
                });
            }
        }
        for &ix in &waiting {
            self.lanes[ix] = None;
        }

        // ---- Lower half: lines leaving towards the rows below.
        let mut fresh = vec![false; self.lanes.len()];
        let mut first = true;
        for &parent in parents {
            debug_assert!(parent > row, "parents must come after their children");
            if first {
                first = false;
                // The first parent continues this lane, keeping its colour, so
                // a branch reads as one coloured line.
                self.lanes[lane_ix] = Some(Lane {
                    target: parent,
                    color,
                });
                fresh[lane_ix] = true;
                segments.push(Segment {
                    half: Half::Lower,
                    from: lane_ix as u16,
                    to: lane_ix as u16,
                    color,
                });
                continue;
            }
            // Merge parents: join a lane already heading there, or open one.
            if let Some(existing) = self
                .lanes
                .iter()
                .position(|lane| lane.is_some_and(|lane| lane.target == parent))
            {
                let lane_color = self.lanes[existing].map(|lane| lane.color).unwrap_or(0);
                segments.push(Segment {
                    half: Half::Lower,
                    from: lane_ix as u16,
                    to: existing as u16,
                    color: lane_color,
                });
            } else {
                let ix = self.free_slot(lane_ix);
                let new_color = self.take_color();
                self.lanes[ix] = Some(Lane {
                    target: parent,
                    color: new_color,
                });
                if fresh.len() < self.lanes.len() {
                    fresh.resize(self.lanes.len(), false);
                }
                fresh[ix] = true;
                segments.push(Segment {
                    half: Half::Lower,
                    from: lane_ix as u16,
                    to: ix as u16,
                    color: new_color,
                });
            }
        }
        for (ix, lane) in self.lanes.iter().enumerate() {
            if let Some(lane) = lane
                && !fresh.get(ix).copied().unwrap_or(false)
            {
                segments.push(Segment {
                    half: Half::Lower,
                    from: ix as u16,
                    to: ix as u16,
                    color: lane.color,
                });
            }
        }

        while matches!(self.lanes.last(), Some(None)) {
            self.lanes.pop();
        }

        let width = segments
            .iter()
            .map(|segment| segment.from.max(segment.to))
            .chain(std::iter::once(lane_ix as u16))
            .max()
            .unwrap_or(0)
            + 1;

        GraphRow {
            lane: lane_ix as u16,
            color,
            is_merge: parents.len() > 1,
            segments,
            width,
        }
    }
}

/// Lays out a whole history at once.
pub fn layout(parents: &[Vec<u32>], palette_size: u8) -> Vec<GraphRow> {
    let mut builder = GraphBuilder::new(palette_size);
    parents
        .iter()
        .map(|parents| builder.push(parents))
        .collect()
}

/// Renders rows as text, one line per row, for tests and debugging.
///
/// Each lane is two characters wide: the node is `*` (or `M` for a merge),
/// lanes passing straight through are `|`, and lanes that bend in this row are
/// marked with `/` or `\` for their direction.
pub fn ascii(rows: &[GraphRow]) -> String {
    let mut out = String::new();
    for row in rows {
        let width = row.width as usize;
        let mut cells = vec![' '; width];
        for segment in &row.segments {
            let (from, to) = (segment.from as usize, segment.to as usize);
            if from == to {
                if cells[from] == ' ' {
                    cells[from] = '|';
                }
            } else {
                // Mark the lane end that is not the node.
                let (ix, mark) = match segment.half {
                    Half::Upper => (from, if to < from { '/' } else { '\\' }),
                    Half::Lower => (to, if to > from { '\\' } else { '/' }),
                };
                cells[ix] = mark;
            }
        }
        cells[row.lane as usize] = if row.is_merge { 'M' } else { '*' };
        let line: String = cells.iter().flat_map(|c| [*c, ' ']).collect();
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(parents: &[&[u32]], expected: &str) {
        let parents: Vec<Vec<u32>> = parents.iter().map(|p| p.to_vec()).collect();
        let rows = layout(&parents, 8);
        assert_eq!(ascii(&rows), expected, "\n{}", ascii(&rows));
        validate(&parents, &rows);
    }

    /// Every lane leaving a row's bottom must arrive at the next row's top,
    /// and every parent edge must end at the parent's node.
    fn validate(parents: &[Vec<u32>], rows: &[GraphRow]) {
        for window in rows.windows(2) {
            let mut bottoms: Vec<u16> = window[0]
                .segments
                .iter()
                .filter(|s| s.half == Half::Lower)
                .map(|s| s.to)
                .collect();
            bottoms.sort();
            bottoms.dedup();
            let mut tops: Vec<u16> = window[1]
                .segments
                .iter()
                .filter(|s| s.half == Half::Upper)
                .map(|s| s.from)
                .collect();
            tops.sort();
            tops.dedup();
            assert_eq!(bottoms, tops, "rows must connect");
        }
        for (ix, row) in rows.iter().enumerate() {
            let arriving = row
                .segments
                .iter()
                .filter(|s| s.half == Half::Upper && s.to == row.lane)
                .count();
            let has_child = parents.iter().any(|p| p.contains(&(ix as u32)));
            assert_eq!(arriving > 0, has_child, "row {ix} child edges");
        }
    }

    #[test]
    fn linear() {
        check(&[&[1], &[2], &[]], "*\n*\n*\n");
    }

    #[test]
    fn branch_and_merge() {
        // 0: merge of 1 and 2; 1 and 2 both have parent 3.
        check(&[&[1, 2], &[3], &[3], &[]], "M \\\n* |\n| *\n* /\n");
    }

    #[test]
    fn two_tips_share_a_parent() {
        // Two branch tips (0 and 1) forking from 2.
        check(&[&[2], &[2], &[]], "*\n| *\n* /\n");
    }

    #[test]
    fn multiple_roots() {
        check(&[&[1], &[], &[3], &[]], "*\n*\n*\n*\n");
    }

    #[test]
    fn octopus_merge() {
        check(
            &[&[1, 2, 3], &[4], &[4], &[4], &[]],
            "M \\ \\\n* | |\n| * |\n| | *\n* / /\n",
        );
    }

    #[test]
    fn merge_parent_already_in_lane_reuses_it() {
        // 0 -> 2, 1 merges 2 and 3; 2 already has a lane from row 0.
        let parents = vec![vec![2], vec![3, 2], vec![3], vec![]];
        let rows = layout(&parents, 8);
        validate(&parents, &rows);
        let row = &rows[1];
        assert_eq!(row.lane, 1);
        // The merge edge bends into lane 0 instead of opening a third lane.
        assert!(row.segments.contains(&Segment {
            half: Half::Lower,
            from: 1,
            to: 0,
            color: 0
        }));
        assert_eq!(row.width, 2);
    }

    #[test]
    fn freed_lanes_are_reused() {
        // Tip 0 on lane 0 ends at root 1; tip 2 should reuse lane 0.
        let rows = layout(&[vec![1], vec![], vec![3], vec![]], 8);
        assert!(rows.iter().all(|row| row.lane == 0));
    }

    #[test]
    fn colors_follow_first_parent() {
        let rows = layout(&[vec![1, 2], vec![3], vec![3], vec![]], 8);
        assert_eq!(rows[0].color, rows[1].color);
        assert_eq!(rows[0].color, rows[3].color);
        assert_ne!(rows[0].color, rows[2].color);
    }
}
