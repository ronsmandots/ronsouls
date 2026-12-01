//! Windows console control through a handful of kernel32 calls.
//!
//! The console is switched to "virtual terminal" mode on both input and
//! output, so keys arrive as the same ANSI/VT byte sequences as on Unix and
//! the same escape codes draw the screen. This needs Windows 10 or newer
//! (Windows Terminal, or the classic console host with VT support).

use std::ffi::c_void;
use std::io;
use std::sync::OnceLock;

/// Windows can report a spurious zero-length read (e.g. for Ctrl-Z), so the
/// input thread must keep reading instead of treating it as end of input.
pub const EOF_IS_FINAL: bool = false;

type Handle = *mut c_void;

const STD_INPUT_HANDLE: u32 = 0xFFFF_FFF6; // (DWORD)-10
const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5; // (DWORD)-11

const ENABLE_PROCESSED_INPUT: u32 = 0x0001;
const ENABLE_LINE_INPUT: u32 = 0x0002;
const ENABLE_ECHO_INPUT: u32 = 0x0004;
const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x0200;

const ENABLE_PROCESSED_OUTPUT: u32 = 0x0001;
const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

#[repr(C)]
#[derive(Clone, Copy)]
struct Coord {
    x: i16,
    y: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SmallRect {
    left: i16,
    top: i16,
    right: i16,
    bottom: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ConsoleScreenBufferInfo {
    size: Coord,
    cursor: Coord,
    attributes: u16,
    window: SmallRect,
    max_window_size: Coord,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(std_handle: u32) -> Handle;
    fn GetConsoleMode(console: Handle, mode: *mut u32) -> i32;
    fn SetConsoleMode(console: Handle, mode: u32) -> i32;
    fn GetConsoleScreenBufferInfo(console: Handle, info: *mut ConsoleScreenBufferInfo) -> i32;
}

/// The console modes from before we changed them: (input, output).
static SAVED_MODES: OnceLock<(u32, u32)> = OnceLock::new();

fn std_handle(which: u32) -> io::Result<Handle> {
    // SAFETY: GetStdHandle has no preconditions.
    let h = unsafe { GetStdHandle(which) };
    if h.is_null() || h as isize == -1 {
        Err(not_a_terminal())
    } else {
        Ok(h)
    }
}

fn not_a_terminal() -> io::Error {
    io::Error::new(io::ErrorKind::Other, "standard input is not a terminal")
}

pub fn enable_raw() -> io::Result<()> {
    let hin = std_handle(STD_INPUT_HANDLE)?;
    let hout = std_handle(STD_OUTPUT_HANDLE)?;
    let mut in_mode = 0u32;
    let mut out_mode = 0u32;
    // SAFETY: the handles are valid and the pointers refer to live locals.
    unsafe {
        if GetConsoleMode(hin, &mut in_mode) == 0 || GetConsoleMode(hout, &mut out_mode) == 0 {
            return Err(not_a_terminal());
        }
    }
    let _ = SAVED_MODES.set((in_mode, out_mode));

    let new_in = (in_mode & !(ENABLE_PROCESSED_INPUT | ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT))
        | ENABLE_VIRTUAL_TERMINAL_INPUT;
    let new_out = out_mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;

    // SAFETY: the handles are valid.
    unsafe {
        if SetConsoleMode(hin, new_in) == 0 {
            return Err(io::Error::last_os_error());
        }
        if SetConsoleMode(hout, new_out) == 0 {
            let err = io::Error::new(
                io::ErrorKind::Other,
                "this console does not support ANSI escape sequences (Windows 10 or newer is required)",
            );
            SetConsoleMode(hin, in_mode);
            return Err(err);
        }
    }
    Ok(())
}

pub fn restore_mode() {
    if let Some(&(in_mode, out_mode)) = SAVED_MODES.get() {
        // SAFETY: restoring modes previously read from the same handles.
        unsafe {
            if let Ok(h) = std_handle(STD_INPUT_HANDLE) {
                SetConsoleMode(h, in_mode);
            }
            if let Ok(h) = std_handle(STD_OUTPUT_HANDLE) {
                SetConsoleMode(h, out_mode);
            }
        }
    }
}

/// (rows, columns) of the visible console window; 24x80 if it cannot be read.
pub fn size() -> (usize, usize) {
    if let Ok(h) = std_handle(STD_OUTPUT_HANDLE) {
        // SAFETY: the struct is plain integers, so all-zero is valid, and the
        // pointer refers to a live local.
        unsafe {
            let mut info: ConsoleScreenBufferInfo = std::mem::zeroed();
            if GetConsoleScreenBufferInfo(h, &mut info) != 0 {
                let rows = info.window.bottom as i32 - info.window.top as i32 + 1;
                let cols = info.window.right as i32 - info.window.left as i32 + 1;
                if rows > 0 && cols > 0 {
                    return (rows as usize, cols as usize);
                }
            }
        }
    }
    (24, 80)
}
