//! The editor: cursor, key handling, prompts, autosave and screen rendering.

use crate::document::{Document, Stamp};
use crate::fileio::{self, Format};
use crate::term::{self, Key};
use crate::timefmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const HELP: &str = "Ctrl-S save | Ctrl-A save as | Ctrl-O open | Ctrl-T autosave | Ctrl-Q quit";
const STATUS_TTL: Duration = Duration::from_secs(6);
const TAB_WIDTH: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextKind {
    SaveAs,
    Open,
}

enum Pending {
    Overwrite(PathBuf),
    DiscardThenOpen(PathBuf),
}

#[derive(Default)]
enum Prompt {
    #[default]
    None,
    Text {
        kind: TextKind,
        label: &'static str,
        input: String,
    },
    Confirm {
        msg: String,
        action: Pending,
    },
}

pub struct Editor {
    doc: Document,
    path: Option<PathBuf>,
    cx: usize,
    cy: usize,
    want_col: usize,
    row_off: usize,
    col_off: usize,
    rows: usize,
    cols: usize,
    dirty: bool,
    autosave: bool,
    autosave_secs: u64,
    last_save: Instant,
    warned_no_path: bool,
    quit_warned: bool,
    status: String,
    status_at: Instant,
    prompt: Prompt,
}

impl Editor {
    pub fn new(path: Option<PathBuf>, autosave: bool, autosave_secs: u64) -> Editor {
        let (rows, cols) = term::size();
        let mut ed = Editor {
            doc: Document::new(),
            path: None,
            cx: 0,
            cy: 0,
            want_col: 0,
            row_off: 0,
            col_off: 0,
            rows,
            cols,
            dirty: false,
            autosave,
            autosave_secs,
            last_save: Instant::now(),
            warned_no_path: false,
            quit_warned: false,
            status: String::new(),
            status_at: Instant::now(),
            prompt: Prompt::None,
        };
        match path {
            Some(p) => ed.open_startup(p),
            None => ed.set_status(HELP),
        }
        ed
    }

    // ----- state helpers -------------------------------------------------

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_at = Instant::now();
    }

    fn touch(&mut self) {
        self.dirty = true;
        self.quit_warned = false;
    }

    pub fn set_size(&mut self, rows: usize, cols: usize) -> bool {
        let changed = rows != self.rows || cols != self.cols;
        self.rows = rows;
        self.cols = cols;
        changed
    }

    fn text_rows(&self) -> usize {
        self.rows.saturating_sub(3).max(1)
    }

    fn gutter_width(&self) -> usize {
        self.doc.lines.len().to_string().len() + 1
    }

    // ----- opening and saving -------------------------------------------

    fn open_startup(&mut self, path: PathBuf) {
        let path = if path.exists() {
            path
        } else {
            fileio::with_default_extension(path)
        };
        if path.is_dir() {
            self.set_status(format!("{} is a directory", path.display()));
        } else if path.exists() {
            self.open_path(path);
        } else {
            self.set_status(format!("New file: {}", path.display()));
            self.path = Some(path);
        }
    }

    fn open_path(&mut self, path: PathBuf) {
        match fileio::load_file(&path) {
            Ok(loaded) => {
                let n = loaded.doc.char_count();
                self.doc = loaded.doc;
                self.cx = 0;
                self.cy = 0;
                self.want_col = 0;
                self.row_off = 0;
                self.col_off = 0;
                self.dirty = false;
                self.warned_no_path = false;
                self.last_save = Instant::now();
                let mut msg = format!("Opened {} ({n} chars)", path.display());
                match fileio::format_of(&path) {
                    Format::Plain => msg.push_str(" - plain text, timestamps start from now"),
                    Format::Ron => {}
                }
                if loaded.tabs_converted {
                    msg.push_str("; tabs became spaces");
                }
                self.path = Some(path);
                self.set_status(msg);
            }
            Err(e) => self.set_status(e),
        }
    }

    /// Returns true if the file was written.
    fn write_to(&mut self, path: &Path, auto: bool) -> bool {
        match fileio::save_file(path, &self.doc) {
            Ok(()) => {
                self.dirty = false;
                self.last_save = Instant::now();
                self.path = Some(path.to_path_buf());
                let msg = match (fileio::format_of(path), auto) {
                    (Format::Ron, false) => format!(
                        "Saved {} chars with timestamps: {}",
                        self.doc.char_count(),
                        path.display()
                    ),
                    (Format::Ron, true) => format!("Autosaved: {}", path.display()),
                    (Format::Plain, _) => format!(
                        "Saved as plain text, timestamps NOT stored (Ctrl-A + .ron name keeps them): {}",
                        path.display()
                    ),
                };
                self.set_status(msg);
                true
            }
            Err(e) => {
                // Wait a full interval before an autosave retries.
                self.last_save = Instant::now();
                self.set_status(format!("Save failed: {e}"));
                false
            }
        }
    }

    fn save(&mut self) {
        match self.path.clone() {
            Some(p) => {
                self.write_to(&p, false);
            }
            None => self.start_save_as(),
        }
    }

    fn start_save_as(&mut self) {
        let input = self
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        self.prompt = Prompt::Text {
            kind: TextKind::SaveAs,
            label: "Save as (a .ron name keeps timestamps): ",
            input,
        };
    }

    fn start_open(&mut self) {
        self.prompt = Prompt::Text {
            kind: TextKind::Open,
            label: "Open file: ",
            input: String::new(),
        };
    }

    fn finish_save_as(&mut self, text: &str) {
        let path = fileio::with_default_extension(fileio::expand_tilde(text));
        if path.is_dir() {
            self.set_status(format!("{} is a directory", path.display()));
        } else if path.exists() && self.path.as_ref() != Some(&path) {
            self.prompt = Prompt::Confirm {
                msg: format!("{} exists. Overwrite?", path.display()),
                action: Pending::Overwrite(path),
            };
        } else {
            self.write_to(&path, false);
        }
    }

    fn finish_open(&mut self, text: &str) {
        let mut path = fileio::expand_tilde(text);
        if !path.exists() {
            path = fileio::with_default_extension(path);
        }
        if !path.exists() {
            self.set_status(format!("No such file: {}", path.display()));
        } else if path.is_dir() {
            self.set_status(format!("{} is a directory", path.display()));
        } else if self.dirty {
            self.prompt = Prompt::Confirm {
                msg: "Unsaved changes will be lost. Open anyway?".to_string(),
                action: Pending::DiscardThenOpen(path),
            };
        } else {
            self.open_path(path);
        }
    }

    /// Called regularly; returns true if the screen needs a redraw.
    pub fn tick(&mut self) -> bool {
        let mut redraw = false;
        if self.autosave && self.dirty {
            match self.path.clone() {
                Some(p) => {
                    if self.last_save.elapsed() >= Duration::from_secs(self.autosave_secs) {
                        self.write_to(&p, true);
                        redraw = true;
                    }
                }
                None => {
                    if !self.warned_no_path {
                        self.warned_no_path = true;
                        self.set_status("Autosave is waiting for a file name - press Ctrl-S to choose one");
                        redraw = true;
                    }
                }
            }
        }
        if !self.status.is_empty()
            && matches!(self.prompt, Prompt::None)
            && self.status_at.elapsed() >= STATUS_TTL
        {
            self.status.clear();
            redraw = true;
        }
        redraw
    }

    fn try_quit(&mut self) -> bool {
        if !self.dirty {
            return true;
        }
        if self.autosave {
            if let Some(p) = self.path.clone() {
                if self.write_to(&p, true) {
                    return true;
                }
                // Save failed: fall through to the unsaved-changes warning.
            }
        }
        if self.quit_warned {
            return true;
        }
        self.quit_warned = true;
        self.set_status("Unsaved changes! Press Ctrl-Q again to quit without saving, or Ctrl-S to save");
        false
    }

    // ----- key handling --------------------------------------------------

    /// Returns true when the editor should exit.
    pub fn handle_key(&mut self, key: Key, ts: u64) -> bool {
        if !matches!(self.prompt, Prompt::None) {
            self.handle_prompt_key(key);
            return false;
        }
        let is_quit = matches!(key, Key::Ctrl('q') | Key::Ctrl('c'));
        if !is_quit {
            self.quit_warned = false;
        }
        let vertical = matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown);

        match key {
            Key::Ctrl('q') | Key::Ctrl('c') => return self.try_quit(),
            Key::Ctrl('s') => self.save(),
            Key::Ctrl('a') => self.start_save_as(),
            Key::Ctrl('o') => self.start_open(),
            Key::Ctrl('t') => self.toggle_autosave(),

            Key::Char(c) => {
                self.doc.insert_char(self.cy, self.cx, c, ts);
                self.cx += 1;
                self.touch();
            }
            Key::Tab => {
                for _ in 0..TAB_WIDTH {
                    self.doc.insert_char(self.cy, self.cx, ' ', ts);
                    self.cx += 1;
                }
                self.touch();
            }
            Key::Enter => {
                self.doc.insert_newline(self.cy, self.cx, ts);
                self.cy += 1;
                self.cx = 0;
                self.touch();
            }
            Key::Backspace => {
                if self.cx > 0 || self.cy > 0 {
                    let (r, c) = self.doc.delete_before(self.cy, self.cx);
                    self.cy = r;
                    self.cx = c;
                    self.touch();
                }
            }
            Key::Delete => {
                if self.doc.delete_at(self.cy, self.cx) {
                    self.touch();
                }
            }

            Key::Left => {
                if self.cx > 0 {
                    self.cx -= 1;
                } else if self.cy > 0 {
                    self.cy -= 1;
                    self.cx = self.doc.line_len(self.cy);
                }
            }
            Key::Right => {
                if self.cx < self.doc.line_len(self.cy) {
                    self.cx += 1;
                } else if self.cy + 1 < self.doc.lines.len() {
                    self.cy += 1;
                    self.cx = 0;
                }
            }
            Key::Up => {
                if self.cy > 0 {
                    self.cy -= 1;
                }
            }
            Key::Down => {
                if self.cy + 1 < self.doc.lines.len() {
                    self.cy += 1;
                }
            }
            Key::PageUp => self.cy = self.cy.saturating_sub(self.text_rows()),
            Key::PageDown => {
                self.cy = (self.cy + self.text_rows()).min(self.doc.lines.len() - 1);
            }
            Key::Home => self.cx = 0,
            Key::End => self.cx = self.doc.line_len(self.cy),

            Key::Esc | Key::Unknown | Key::Ctrl(_) => {}
        }

        if vertical {
            self.cx = self.want_col.min(self.doc.line_len(self.cy));
        } else {
            self.cx = self.cx.min(self.doc.line_len(self.cy));
            self.want_col = self.cx;
        }
        false
    }

    fn toggle_autosave(&mut self) {
        self.autosave = !self.autosave;
        self.warned_no_path = false;
        if self.autosave {
            let note = if self.path.is_some() {
                ""
            } else {
                " (waiting for a file name)"
            };
            self.set_status(format!("Autosave ON, every {}s{note}", self.autosave_secs));
        } else {
            self.set_status("Autosave OFF");
        }
    }

    fn handle_prompt_key(&mut self, key: Key) {
        match std::mem::take(&mut self.prompt) {
            Prompt::None => {}
            Prompt::Text { kind, label, mut input } => match key {
                Key::Enter => {
                    let text = input.trim().to_string();
                    if text.is_empty() {
                        self.set_status("Cancelled");
                    } else if kind == TextKind::SaveAs {
                        self.finish_save_as(&text);
                    } else {
                        self.finish_open(&text);
                    }
                }
                Key::Esc | Key::Ctrl('c') | Key::Ctrl('q') => self.set_status("Cancelled"),
                Key::Backspace => {
                    input.pop();
                    self.prompt = Prompt::Text { kind, label, input };
                }
                Key::Char(c) => {
                    input.push(c);
                    self.prompt = Prompt::Text { kind, label, input };
                }
                _ => self.prompt = Prompt::Text { kind, label, input },
            },
            Prompt::Confirm { msg, action } => match key {
                Key::Char('y') | Key::Char('Y') => match action {
                    Pending::Overwrite(p) => {
                        self.write_to(&p, false);
                    }
                    Pending::DiscardThenOpen(p) => self.open_path(p),
                },
                _ => {
                    let _ = msg;
                    self.set_status("Cancelled");
                }
            },
        }
    }

    // ----- rendering -----------------------------------------------------

    fn scroll(&mut self) {
        let h = self.text_rows();
        let w = self.cols.saturating_sub(self.gutter_width()).max(1);
        if self.cy < self.row_off {
            self.row_off = self.cy;
        }
        if self.cy >= self.row_off + h {
            self.row_off = self.cy + 1 - h;
        }
        if self.cx < self.col_off {
            self.col_off = self.cx;
        }
        if self.cx >= self.col_off + w {
            self.col_off = self.cx + 1 - w;
        }
    }

    pub fn render(&mut self, w: &mut impl Write) -> io::Result<()> {
        let mut o = String::with_capacity(self.rows * self.cols * 2);
        o.push_str("\x1b[?25l");
        if self.rows < 5 || self.cols < 24 {
            o.push_str("\x1b[2J\x1b[HTerminal too small");
            w.write_all(o.as_bytes())?;
            return w.flush();
        }
        self.scroll();
        let text_rows = self.text_rows();
        let gw = self.gutter_width();
        let text_cols = self.cols - gw;

        for r in 0..text_rows {
            o.push_str(&format!("\x1b[{};1H\x1b[K", r + 1));
            let file_row = self.row_off + r;
            if let Some(line) = self.doc.lines.get(file_row) {
                o.push_str(&format!("\x1b[2m{:>w$} \x1b[0m", file_row + 1, w = gw - 1));
                let start = self.col_off.min(line.cells.len());
                let end = (start + text_cols).min(line.cells.len());
                o.extend(line.cells[start..end].iter().map(|c| display_char(c.ch)));
            } else {
                o.push_str(&format!("\x1b[2m{:>w$} \x1b[0m", "~", w = gw - 1));
            }
        }

        // Status bar.
        let name = self
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "[no name]".to_string());
        let fmt = match self.path.as_deref().map(fileio::format_of) {
            Some(Format::Plain) => "TXT",
            _ => "RON",
        };
        let auto = if self.autosave {
            format!("autosave {}s", self.autosave_secs)
        } else {
            "autosave off".to_string()
        };
        let left = format!(
            " {}{} [{}] {}",
            name,
            if self.dirty { " *" } else { "" },
            fmt,
            auto
        );
        let right = format!(
            "Ln {}/{}  Col {}  {} chars ",
            self.cy + 1,
            self.doc.lines.len(),
            self.cx + 1,
            self.doc.char_count()
        );
        o.push_str(&format!(
            "\x1b[{};1H\x1b[7m{}\x1b[0m",
            text_rows + 1,
            fit_bar(&left, &right, self.cols)
        ));

        // Timestamp bar: the whole point of the editor.
        let stamp = describe_stamp(self.doc.stamp_at(self.cy, self.cx));
        o.push_str(&format!(
            "\x1b[{};1H\x1b[K\x1b[1m{}\x1b[0m",
            text_rows + 2,
            truncate(&stamp, self.cols)
        ));

        // Message / prompt line.
        o.push_str(&format!("\x1b[{};1H\x1b[K", self.rows));
        let (cursor_row, cursor_col);
        match &self.prompt {
            Prompt::Text { label, input, .. } => {
                let line = tail(&format!("{label}{input}"), self.cols - 1);
                cursor_col = line.chars().count() + 1;
                cursor_row = self.rows;
                o.push_str(&line);
            }
            Prompt::Confirm { msg, .. } => {
                let line = truncate(&format!("{msg} (y/n)"), self.cols - 1);
                cursor_col = line.chars().count() + 1;
                cursor_row = self.rows;
                o.push_str(&line);
            }
            Prompt::None => {
                let msg = if self.status.is_empty() { HELP } else { &self.status };
                o.push_str(&truncate(msg, self.cols));
                cursor_row = self.cy - self.row_off + 1;
                cursor_col = gw + self.cx - self.col_off + 1;
            }
        }
        o.push_str(&format!("\x1b[{};{}H\x1b[?25h", cursor_row, cursor_col));
        w.write_all(o.as_bytes())?;
        w.flush()
    }
}

// ----- free helpers ------------------------------------------------------

fn display_char(c: char) -> char {
    if c.is_control() {
        '·'
    } else {
        c
    }
}

fn truncate(s: &str, width: usize) -> String {
    s.chars().take(width).collect()
}

/// The last `width` characters of `s` (so a long path being typed stays visible).
fn tail(s: &str, width: usize) -> String {
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(width)).collect()
}

fn fit_bar(left: &str, right: &str, width: usize) -> String {
    let right = tail(right, width);
    let avail = width - right.chars().count();
    let left = truncate(left, avail);
    let pad = avail - left.chars().count();
    format!("{left}{}{right}", " ".repeat(pad))
}

fn describe_char(c: char) -> String {
    match c {
        '\n' => "newline".to_string(),
        ' ' => "space".to_string(),
        c if c.is_control() => format!("U+{:04X}", c as u32),
        c => format!("'{c}'"),
    }
}

fn describe_stamp(stamp: Stamp) -> String {
    match stamp {
        Stamp::Under(c, ts) => format!(" {} under cursor - {}", describe_char(c), timefmt::describe(ts)),
        Stamp::Before(c, ts) => format!(" {} before cursor - {}", describe_char(c), timefmt::describe(ts)),
        Stamp::Newline(ts) => format!(" newline - {}", timefmt::describe(ts)),
        Stamp::Nothing => " nothing here yet".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        Editor::new(None, false, 10)
    }

    fn type_str(ed: &mut Editor, s: &str, ts0: u64) {
        for (i, c) in s.chars().enumerate() {
            let key = if c == '\n' { Key::Enter } else { Key::Char(c) };
            ed.handle_key(key, ts0 + i as u64);
        }
    }

    #[test]
    fn typing_stamps_each_character_with_its_own_time() {
        let mut ed = editor();
        type_str(&mut ed, "ab", 1000);
        ed.handle_key(Key::Enter, 5000);
        type_str(&mut ed, "c", 9000);
        let cells = ed.doc.to_cells();
        let got: Vec<(char, u64)> = cells.iter().map(|c| (c.ch, c.ts)).collect();
        assert_eq!(got, vec![('a', 1000), ('b', 1001), ('\n', 5000), ('c', 9000)]);
    }

    #[test]
    fn editing_in_the_middle_keeps_old_stamps() {
        let mut ed = editor();
        type_str(&mut ed, "ac", 100);
        ed.handle_key(Key::Left, 0);
        ed.handle_key(Key::Char('b'), 777);
        let got: Vec<(char, u64)> = ed.doc.to_cells().iter().map(|c| (c.ch, c.ts)).collect();
        assert_eq!(got, vec![('a', 100), ('b', 777), ('c', 101)]);
    }

    #[test]
    fn cursor_navigation_across_lines() {
        let mut ed = editor();
        type_str(&mut ed, "hello\nhi\nworld", 1);
        // Cursor is at end of "world"; Up should clamp to "hi", then remember the column.
        ed.handle_key(Key::Up, 0);
        assert_eq!((ed.cy, ed.cx), (1, 2));
        ed.handle_key(Key::Up, 0);
        assert_eq!((ed.cy, ed.cx), (0, 5));
        ed.handle_key(Key::Right, 0);
        assert_eq!((ed.cy, ed.cx), (1, 0));
        ed.handle_key(Key::Left, 0);
        assert_eq!((ed.cy, ed.cx), (0, 5));
        ed.handle_key(Key::Home, 0);
        assert_eq!(ed.cx, 0);
        ed.handle_key(Key::End, 0);
        assert_eq!(ed.cx, 5);
    }

    #[test]
    fn backspace_and_delete_join_lines() {
        let mut ed = editor();
        type_str(&mut ed, "ab\ncd", 1);
        ed.handle_key(Key::Home, 0);
        ed.handle_key(Key::Backspace, 0);
        assert_eq!(ed.doc.to_plain(), "abcd");
        assert_eq!((ed.cy, ed.cx), (0, 2));
        ed.handle_key(Key::Delete, 0);
        assert_eq!(ed.doc.to_plain(), "abd");
    }

    #[test]
    fn save_and_reopen_keeps_timestamps() {
        let dir = std::env::temp_dir().join(format!("ronsouls-ed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.ron");
        let mut ed = Editor::new(Some(path.clone()), false, 10);
        type_str(&mut ed, "hey\nyou", 1_700_000_000_000);
        assert!(ed.dirty);
        ed.handle_key(Key::Ctrl('s'), 0);
        assert!(!ed.dirty);

        let reopened = Editor::new(Some(path.clone()), false, 10);
        assert_eq!(reopened.doc, ed.doc);
        assert_eq!(reopened.doc.lines[0].cells[2].ts, 1_700_000_000_002);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn autosave_writes_after_the_interval() {
        let dir = std::env::temp_dir().join(format!("ronsouls-auto-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("auto.ron");
        let mut ed = Editor::new(Some(path.clone()), true, 1);
        type_str(&mut ed, "x", 42);
        assert!(!path.exists());
        assert!(!ed.tick()); // interval not reached yet
        ed.last_save = Instant::now() - Duration::from_secs(2);
        assert!(ed.tick());
        assert!(path.exists());
        assert!(!ed.dirty);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn autosave_without_a_path_waits_and_warns_once() {
        let mut ed = Editor::new(None, true, 1);
        type_str(&mut ed, "x", 1);
        assert!(ed.tick());
        assert!(ed.status.contains("waiting for a file name"));
        assert!(!ed.tick());
    }

    #[test]
    fn quit_needs_confirmation_when_unsaved_and_no_autosave() {
        let mut ed = editor();
        assert!(ed.handle_key(Key::Ctrl('q'), 0)); // clean: quits at once
        let mut ed = editor();
        type_str(&mut ed, "x", 1);
        assert!(!ed.handle_key(Key::Ctrl('q'), 0));
        assert!(ed.status.contains("Unsaved"));
        assert!(ed.handle_key(Key::Ctrl('q'), 0));
        // Any other key in between resets the warning.
        let mut ed = editor();
        type_str(&mut ed, "x", 1);
        assert!(!ed.handle_key(Key::Ctrl('q'), 0));
        ed.handle_key(Key::Left, 0);
        assert!(!ed.handle_key(Key::Ctrl('q'), 0));
    }

    #[test]
    fn quit_with_autosave_saves_first() {
        let dir = std::env::temp_dir().join(format!("ronsouls-quit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("q.ron");
        let mut ed = Editor::new(Some(path.clone()), true, 60);
        type_str(&mut ed, "bye", 5);
        assert!(ed.handle_key(Key::Ctrl('q'), 0));
        assert!(path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_as_prompt_flow() {
        let dir = std::env::temp_dir().join(format!("ronsouls-sa-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("chosen"); // no extension -> .ron
        let mut ed = editor();
        type_str(&mut ed, "hi", 9);
        ed.handle_key(Key::Ctrl('s'), 0); // no path yet -> prompt
        assert!(matches!(ed.prompt, Prompt::Text { .. }));
        for c in target.display().to_string().chars() {
            ed.handle_key(Key::Char(c), 0);
        }
        ed.handle_key(Key::Enter, 0);
        let saved = dir.join("chosen.ron");
        assert!(saved.exists());
        assert_eq!(ed.path.as_deref(), Some(saved.as_path()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn helpers_fit_text() {
        assert_eq!(fit_bar("ab", "yz", 6), "ab  yz");
        assert_eq!(fit_bar("abcdef", "yz", 5), "abcyz");
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(describe_char('\u{1}'), "U+0001");
    }
}
