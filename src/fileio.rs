//! Loading and saving documents, in `.ron` or plain text depending on extension.

use crate::document::Document;
use crate::ron;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Ron,
    Plain,
}

/// `.ron` files keep timestamps; every other extension is plain text.
pub fn format_of(path: &Path) -> Format {
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("ron") => Format::Ron,
        _ => Format::Plain,
    }
}

/// A file name with no extension gets `.ron` so timestamps are not lost by accident.
pub fn with_default_extension(mut path: PathBuf) -> PathBuf {
    if path.extension().is_none() && path.file_name().is_some() {
        path.set_extension("ron");
    }
    path
}

/// Expand a leading `~` to the home directory (`HOME`, or `USERPROFILE` on Windows).
pub fn expand_tilde(s: &str) -> PathBuf {
    let rest = s
        .strip_prefix("~/")
        .or_else(|| s.strip_prefix("~\\").filter(|_| cfg!(windows)));
    if s == "~" || rest.is_some() {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let mut p = PathBuf::from(home);
            if let Some(rest) = rest {
                p.push(rest);
            }
            return p;
        }
    }
    PathBuf::from(s)
}

#[derive(Debug)]
pub struct Loaded {
    pub doc: Document,
    /// Plain text only: tabs were replaced by spaces on import.
    pub tabs_converted: bool,
}

pub fn load_file(path: &Path) -> Result<Loaded, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    match format_of(path) {
        Format::Ron => {
            let cells = ron::decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(Loaded {
                doc: Document::from_cells(&cells),
                tabs_converted: false,
            })
        }
        Format::Plain => {
            let text = String::from_utf8(bytes)
                .map_err(|_| format!("{} is not valid UTF-8 text", path.display()))?;
            Ok(Loaded {
                tabs_converted: text.contains('\t'),
                doc: Document::from_plain(&text),
            })
        }
    }
}

pub fn save_file(path: &Path, doc: &Document) -> io::Result<()> {
    let bytes = match format_of(path) {
        Format::Ron => ron::encode(&doc.to_cells()),
        Format::Plain => doc.to_plain().into_bytes(),
    };
    atomic_write(path, &bytes)
}

/// Write to a temporary file in the same directory, then rename over the
/// target, so a crash mid-save never leaves a half-written file.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let mut tmp_name = OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(".tmp");
    let tmp = dir.join(tmp_name);
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ron::Cell;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ronsouls-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn ron_file_round_trip() {
        let path = scratch("rt.ron");
        let doc = Document::from_cells(&[
            Cell { ch: 'a', ts: 1_700_000_000_001 },
            Cell { ch: '\n', ts: 1_700_000_000_002 },
            Cell { ch: 'b', ts: 1_700_000_000_003 },
        ]);
        save_file(&path, &doc).unwrap();
        let loaded = load_file(&path).unwrap();
        assert_eq!(loaded.doc, doc);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn plain_file_import_and_save() {
        let path = scratch("plain.txt");
        fs::write(&path, "one\r\n\ttwo").unwrap();
        let loaded = load_file(&path).unwrap();
        assert!(loaded.tabs_converted);
        assert_eq!(loaded.doc.to_plain(), "one\n    two");
        save_file(&path, &loaded.doc).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one\n    two");
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn corrupt_ron_is_reported_not_loaded() {
        let path = scratch("bad.ron");
        fs::write(&path, "just some text").unwrap();
        assert!(load_file(&path).unwrap_err().contains("not a .ron file"));
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn save_leaves_no_temp_file() {
        let path = scratch("clean.ron");
        save_file(&path, &Document::new()).unwrap();
        let tmp = path.with_file_name(".clean.ron.tmp");
        assert!(!tmp.exists());
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn extension_rules() {
        assert_eq!(format_of(Path::new("a.ron")), Format::Ron);
        assert_eq!(format_of(Path::new("a.RON")), Format::Ron);
        assert_eq!(format_of(Path::new("a.txt")), Format::Plain);
        assert_eq!(
            with_default_extension(PathBuf::from("notes")),
            PathBuf::from("notes.ron")
        );
        assert_eq!(
            with_default_extension(PathBuf::from("notes.txt")),
            PathBuf::from("notes.txt")
        );
    }
}
