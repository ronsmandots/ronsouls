# ronsouls

A terminal text editor with its own file format, `.ron`, which records the
**exact millisecond every character was written**. Move the cursor onto any
character and the bar at the bottom tells you when it was typed.

```
 notes.ron [RON] autosave 10s                       Ln 2/3  Col 4  27 chars
 'k' under cursor - written 2026-12-01 12:57:44.915 UTC
```

Written in Rust with **no dependencies** (standard library only).

## Build and run

```
cargo build --release
./target/release/ronsouls notes.ron
```

Works on Linux, macOS and Windows 10 or newer, in a real terminal (Windows
Terminal, PowerShell, cmd). On Unix, raw mode and window size go through the
`stty` utility. On Windows the console is switched to ANSI/virtual-terminal
mode with a few kernel32 calls, so keys and drawing use the same escape
sequences as on Unix. See `src/sys_unix.rs` and `src/sys_windows.rs`.

The Windows build is checked by CI (`.github/workflows/ci.yml`) but has only
been compile-checked, not run interactively, by its author so far. If a key
or the display misbehaves in your Windows console, please open an issue.

## Keys

| Key | Action |
| --- | --- |
| Ctrl-S | Save (asks for a name if the file has none) |
| Ctrl-A | Save as: choose where to save |
| Ctrl-O | Open a file |
| Ctrl-T | Toggle autosave |
| Ctrl-Q | Quit (saves first if autosave is on; otherwise asks twice if there are unsaved changes) |
| Arrows, Home, End, PageUp, PageDown, Delete, Backspace, Tab | Editing and movement |

`~` is expanded in file prompts. Saving over an existing file under a new name
asks for confirmation.

## Autosave

On by default, every 10 seconds while there are unsaved changes and the file
has a name. Change it with `--autosave SECS` or turn it off with
`--no-autosave`. Saves are atomic: the editor writes a temporary file and
renames it, so a crash cannot leave a half-written file.

## Command line

```
ronsouls [--autosave SECS | --no-autosave] [FILE]
ronsouls dump FILE.ron          # every character with its timestamp
ronsouls export FILE.ron [OUT]  # plain text only
```

## How timestamps behave

- Each typed character is stamped with the moment its key arrived, not when
  the screen was redrawn.
- Pasted text is stamped as the terminal delivers it, so a paste lands within
  a few milliseconds.
- Editing earlier text keeps the original timestamps of the characters you did
  not touch.
- Opening a plain file (`.txt`, etc.) works, but its existing text has an
  unknown time (shown as such). Only new typing gets timestamps, and saving
  under a non-`.ron` name writes plain text without them. A name with no
  extension gets `.ron` automatically.
- Times are shown in UTC.

The format is documented in [FORMAT.md](FORMAT.md).

## Limitations

- No undo, search, or selection yet.
- Characters are drawn one column wide, so double-width (CJK, emoji) text
  displays misaligned, though it is stored correctly.
- Tabs are inserted and imported as four spaces.
- A `.ron` file edited outside ronsouls fails its checksum and is refused,
  by design.

## Tests

```
cargo test
```
