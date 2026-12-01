//! The in-memory text buffer: lines of characters that each carry a timestamp.

use crate::ron::Cell;

/// One line of text. `nl_ts` is when the newline that ends this line was
/// written (unused for the last line, which has no newline after it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub cells: Vec<Cell>,
    pub nl_ts: u64,
}

/// What the timestamp bar should describe for a cursor position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stamp {
    Under(char, u64),
    Before(char, u64),
    Newline(u64),
    Nothing,
}

/// Always holds at least one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub lines: Vec<Line>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Document {
            lines: vec![Line::default()],
        }
    }

    /// Build from a flat character stream (newlines are `'\n'` cells).
    pub fn from_cells(cells: &[Cell]) -> Self {
        let mut lines = Vec::new();
        let mut cur = Line::default();
        for &c in cells {
            if c.ch == '\n' {
                cur.nl_ts = c.ts;
                lines.push(std::mem::take(&mut cur));
            } else {
                cur.cells.push(c);
            }
        }
        lines.push(cur);
        Document { lines }
    }

    /// Flatten back to a character stream; inverse of `from_cells`.
    pub fn to_cells(&self) -> Vec<Cell> {
        let mut out = Vec::with_capacity(self.char_count());
        let last = self.lines.len() - 1;
        for (i, line) in self.lines.iter().enumerate() {
            out.extend_from_slice(&line.cells);
            if i < last {
                out.push(Cell {
                    ch: '\n',
                    ts: line.nl_ts,
                });
            }
        }
        out
    }

    /// Import plain text. Nobody recorded when it was written, so every
    /// timestamp is 0 (unknown). Line endings become `\n`; tabs become 4 spaces.
    pub fn from_plain(text: &str) -> Self {
        let norm = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut cells = Vec::with_capacity(norm.len());
        for ch in norm.chars() {
            if ch == '\t' {
                cells.extend((0..4).map(|_| Cell { ch: ' ', ts: 0 }));
            } else {
                cells.push(Cell { ch, ts: 0 });
            }
        }
        Self::from_cells(&cells)
    }

    /// The text without any timestamps.
    pub fn to_plain(&self) -> String {
        let mut s = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                s.push('\n');
            }
            s.extend(line.cells.iter().map(|c| c.ch));
        }
        s
    }

    /// Total characters, counting each newline as one.
    pub fn char_count(&self) -> usize {
        self.lines.iter().map(|l| l.cells.len()).sum::<usize>() + self.lines.len() - 1
    }

    pub fn line_len(&self, row: usize) -> usize {
        self.lines.get(row).map_or(0, |l| l.cells.len())
    }

    pub fn insert_char(&mut self, row: usize, col: usize, ch: char, ts: u64) {
        let line = &mut self.lines[row];
        let col = col.min(line.cells.len());
        line.cells.insert(col, Cell { ch, ts });
    }

    /// Split the line at `col`; the newline is stamped `ts`. The tail keeps the
    /// old line's newline timestamp.
    pub fn insert_newline(&mut self, row: usize, col: usize, ts: u64) {
        let line = &mut self.lines[row];
        let col = col.min(line.cells.len());
        let tail = line.cells.split_off(col);
        let old_nl = line.nl_ts;
        line.nl_ts = ts;
        self.lines.insert(
            row + 1,
            Line {
                cells: tail,
                nl_ts: old_nl,
            },
        );
    }

    fn join_with_next(&mut self, row: usize) {
        let next = self.lines.remove(row + 1);
        let line = &mut self.lines[row];
        line.cells.extend(next.cells);
        line.nl_ts = next.nl_ts;
    }

    /// Backspace. Returns the new cursor position.
    pub fn delete_before(&mut self, row: usize, col: usize) -> (usize, usize) {
        let col = col.min(self.line_len(row));
        if col > 0 {
            self.lines[row].cells.remove(col - 1);
            (row, col - 1)
        } else if row > 0 {
            let prev_len = self.line_len(row - 1);
            self.join_with_next(row - 1);
            (row - 1, prev_len)
        } else {
            (0, 0)
        }
    }

    /// Delete key. Returns whether anything changed.
    pub fn delete_at(&mut self, row: usize, col: usize) -> bool {
        if col < self.line_len(row) {
            self.lines[row].cells.remove(col);
            true
        } else if row + 1 < self.lines.len() {
            self.join_with_next(row);
            true
        } else {
            false
        }
    }

    pub fn stamp_at(&self, row: usize, col: usize) -> Stamp {
        let Some(line) = self.lines.get(row) else {
            return Stamp::Nothing;
        };
        if let Some(c) = line.cells.get(col) {
            Stamp::Under(c.ch, c.ts)
        } else if col > 0 && col <= line.cells.len() {
            let c = line.cells[col - 1];
            Stamp::Before(c.ch, c.ts)
        } else if row + 1 < self.lines.len() {
            Stamp::Newline(line.nl_ts)
        } else {
            Stamp::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(doc: &mut Document, row: usize, col: usize, text: &str, ts0: u64) {
        for (i, ch) in text.chars().enumerate() {
            doc.insert_char(row, col + i, ch, ts0 + i as u64);
        }
    }

    #[test]
    fn cells_round_trip_including_trailing_newline() {
        for text in ["", "a", "a\n", "a\nb", "\n\n", "héllo\nwörld\n"] {
            let doc = Document::from_plain(text);
            let again = Document::from_cells(&doc.to_cells());
            assert_eq!(doc, again, "{text:?}");
            assert_eq!(doc.to_plain(), text);
            assert_eq!(doc.to_cells().len(), doc.char_count());
        }
    }

    #[test]
    fn plain_import_normalises_and_marks_unknown() {
        let doc = Document::from_plain("a\r\n\tb\rc");
        assert_eq!(doc.to_plain(), "a\n    b\nc");
        assert!(doc.to_cells().iter().all(|c| c.ts == 0));
    }

    #[test]
    fn newline_split_and_backspace_merge_keep_timestamps() {
        let mut doc = Document::new();
        typed(&mut doc, 0, 0, "abcd", 100); // a=100 b=101 c=102 d=103
        doc.insert_newline(0, 2, 500); // "ab" | "cd"
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(doc.lines[0].nl_ts, 500);
        assert_eq!(doc.lines[1].cells[0], Cell { ch: 'c', ts: 102 });
        assert_eq!(doc.lines[1].cells[1], Cell { ch: 'd', ts: 103 });

        let (row, col) = doc.delete_before(1, 0); // join again
        assert_eq!((row, col), (0, 2));
        assert_eq!(doc.to_plain(), "abcd");
        assert_eq!(doc.lines[0].cells[2].ts, 102);
    }

    #[test]
    fn splitting_the_middle_line_keeps_its_own_newline_stamp() {
        let mut doc = Document::from_cells(&[
            Cell { ch: 'a', ts: 1 },
            Cell { ch: '\n', ts: 2 },
            Cell { ch: 'b', ts: 3 },
            Cell { ch: 'c', ts: 4 },
            Cell { ch: '\n', ts: 5 },
            Cell { ch: 'd', ts: 6 },
        ]);
        doc.insert_newline(1, 1, 99); // split "bc" between b and c
        let cells = doc.to_cells();
        let stamps: Vec<(char, u64)> = cells.iter().map(|c| (c.ch, c.ts)).collect();
        assert_eq!(
            stamps,
            vec![('a', 1), ('\n', 2), ('b', 3), ('\n', 99), ('c', 4), ('\n', 5), ('d', 6)]
        );
    }

    #[test]
    fn delete_forward_joins_lines() {
        let mut doc = Document::from_plain("ab\ncd");
        assert!(doc.delete_at(0, 2));
        assert_eq!(doc.to_plain(), "abcd");
        assert!(doc.delete_at(0, 0));
        assert!(!doc.delete_at(0, 3));
        assert_eq!(doc.to_plain(), "bcd");
    }

    #[test]
    fn stamp_lookup() {
        let mut doc = Document::new();
        typed(&mut doc, 0, 0, "hi", 10);
        doc.insert_newline(0, 2, 20);
        assert_eq!(doc.stamp_at(0, 0), Stamp::Under('h', 10));
        assert_eq!(doc.stamp_at(0, 2), Stamp::Before('i', 11));
        assert_eq!(doc.stamp_at(1, 0), Stamp::Nothing);
        let mut doc2 = Document::from_plain("a\n\nb");
        doc2.lines[1].nl_ts = 7;
        assert_eq!(doc2.stamp_at(1, 0), Stamp::Newline(7));
    }

    #[test]
    fn backspace_at_origin_is_a_no_op() {
        let mut doc = Document::from_plain("x");
        assert_eq!(doc.delete_before(0, 0), (0, 0));
        assert_eq!(doc.to_plain(), "x");
    }
}
