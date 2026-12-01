//! Unix (Linux, macOS) terminal control through the `stty` utility.

use std::io;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// A zero-length read from stdin means the input is gone for good.
pub const EOF_IS_FINAL: bool = true;

static SAVED_MODE: OnceLock<String> = OnceLock::new();

fn stty(args: &[&str]) -> io::Result<std::process::Output> {
    Command::new("stty")
        .args(args)
        .stdin(Stdio::inherit())
        .output()
}

pub fn enable_raw() -> io::Result<()> {
    let out = stty(&["-g"])?;
    if !out.status.success() {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "standard input is not a terminal",
        ));
    }
    let saved = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let _ = SAVED_MODE.set(saved);
    let raw = stty(&["raw", "-echo"])?;
    if !raw.status.success() {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "could not switch the terminal to raw mode",
        ));
    }
    Ok(())
}

pub fn restore_mode() {
    if let Some(saved) = SAVED_MODE.get() {
        let _ = stty(&[saved]);
    }
}

/// (rows, columns); falls back to 24x80 if the size cannot be read.
pub fn size() -> (usize, usize) {
    if let Ok(out) = stty(&["size"]) {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut it = text.split_whitespace();
            if let (Some(r), Some(c)) = (it.next(), it.next()) {
                if let (Ok(r), Ok(c)) = (r.parse::<usize>(), c.parse::<usize>()) {
                    if r > 0 && c > 0 {
                        return (r, c);
                    }
                }
            }
        }
    }
    (24, 80)
}
