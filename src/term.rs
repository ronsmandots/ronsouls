//! Minimal terminal handling using only the standard library.
//!
//! Raw mode and window size go through the `stty` utility (present on Linux
//! and macOS). Input is read byte by byte on a background thread and each
//! byte is stamped with the millisecond it arrived, so typed characters get
//! the time they were actually pressed, not the time the editor got to them.

use crate::timefmt;
use std::io::{self, Read, Write};
use std::panic;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

static SAVED_MODE: OnceLock<String> = OnceLock::new();

fn stty(args: &[&str]) -> io::Result<std::process::Output> {
    Command::new("stty")
        .args(args)
        .stdin(Stdio::inherit())
        .output()
}

/// Puts the terminal in raw mode on the alternate screen; restores on drop.
pub struct RawMode;

impl RawMode {
    pub fn enable() -> io::Result<RawMode> {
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
        let mut o = io::stdout();
        o.write_all(b"\x1b[?1049h\x1b[2J")?;
        o.flush()?;

        // Make sure a panic leaves the terminal usable and the message readable.
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            restore();
            previous(info);
        }));
        Ok(RawMode)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        restore();
    }
}

fn restore() {
    let mut o = io::stdout();
    let _ = o.write_all(b"\x1b[?25h\x1b[?1049l");
    let _ = o.flush();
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Enter,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Esc,
    Unknown,
}

pub struct Input {
    rx: Receiver<(u8, u64)>,
}

impl Input {
    pub fn spawn() -> Input {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut stdin = io::stdin().lock();
            let mut b = [0u8; 1];
            loop {
                match stdin.read(&mut b) {
                    Ok(0) => break,
                    Ok(_) => {
                        if tx.send((b[0], timefmt::now_ms())).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
        Input { rx }
    }

    fn byte(&self, timeout: Duration) -> Option<(u8, u64)> {
        self.rx.recv_timeout(timeout).ok()
    }

    /// Next key and the millisecond its first byte arrived, or `None` on timeout.
    pub fn read_key(&self, timeout: Duration) -> Option<(Key, u64)> {
        let (b, ts) = self.byte(timeout)?;
        let key = match b {
            0x1b => self.escape(),
            b'\r' | b'\n' => Key::Enter,
            b'\t' => Key::Tab,
            127 | 8 => Key::Backspace,
            1..=26 => Key::Ctrl((b - 1 + b'a') as char),
            0x20..=0x7e => Key::Char(b as char),
            0xc0..=0xf7 => self.utf8(b),
            _ => Key::Unknown,
        };
        Some((key, ts))
    }

    fn utf8(&self, lead: u8) -> Key {
        let len = match lead {
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            _ => 4,
        };
        let mut bytes = vec![lead];
        for _ in 1..len {
            match self.byte(Duration::from_millis(25)) {
                Some((b, _)) => bytes.push(b),
                None => return Key::Unknown,
            }
        }
        match std::str::from_utf8(&bytes).ok().and_then(|s| s.chars().next()) {
            Some(c) => Key::Char(c),
            None => Key::Unknown,
        }
    }

    fn escape(&self) -> Key {
        let wait = Duration::from_millis(25);
        let Some((b, _)) = self.byte(wait) else {
            return Key::Esc;
        };
        match b {
            b'[' => {
                let mut params = Vec::new();
                loop {
                    let Some((c, _)) = self.byte(wait) else {
                        return Key::Unknown;
                    };
                    if (0x40..=0x7e).contains(&c) {
                        return csi(&params, c);
                    }
                    params.push(c);
                    if params.len() > 16 {
                        return Key::Unknown;
                    }
                }
            }
            b'O' => match self.byte(wait) {
                Some((b'H', _)) => Key::Home,
                Some((b'F', _)) => Key::End,
                Some((b'A', _)) => Key::Up,
                Some((b'B', _)) => Key::Down,
                Some((b'C', _)) => Key::Right,
                Some((b'D', _)) => Key::Left,
                _ => Key::Unknown,
            },
            _ => Key::Unknown,
        }
    }
}

fn csi(params: &[u8], fin: u8) -> Key {
    match fin {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' => Key::Right,
        b'D' => Key::Left,
        b'H' => Key::Home,
        b'F' => Key::End,
        b'~' => {
            let n: u32 = std::str::from_utf8(params)
                .ok()
                .and_then(|s| s.split(';').next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            match n {
                1 | 7 => Key::Home,
                3 => Key::Delete,
                4 | 8 => Key::End,
                5 => Key::PageUp,
                6 => Key::PageDown,
                _ => Key::Unknown,
            }
        }
        _ => Key::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csi_mapping() {
        assert_eq!(csi(b"", b'A'), Key::Up);
        assert_eq!(csi(b"1;5", b'C'), Key::Right); // Ctrl-Right still moves right
        assert_eq!(csi(b"3", b'~'), Key::Delete);
        assert_eq!(csi(b"5", b'~'), Key::PageUp);
        assert_eq!(csi(b"6", b'~'), Key::PageDown);
        assert_eq!(csi(b"99", b'~'), Key::Unknown);
    }
}
