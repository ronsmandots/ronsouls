mod document;
mod editor;
mod fileio;
mod ron;
mod term;
mod timefmt;

use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::process;
use std::time::{Duration, Instant};

const DEFAULT_AUTOSAVE_SECS: u64 = 10;

const USAGE: &str = "\
ronsouls - a text editor that remembers when every character was written

USAGE:
    ronsouls [OPTIONS] [FILE]       edit FILE (a .ron file keeps timestamps)
    ronsouls dump FILE.ron          list every character with its timestamp
    ronsouls export FILE.ron [OUT]  write the plain text (to OUT or stdout)

OPTIONS:
    --autosave SECS    autosave every SECS seconds (default 10)
    --no-autosave      start with autosave off
    -h, --help         show this help
    -V, --version      show the version

KEYS:
    Ctrl-S  save              Ctrl-A  save as (choose where)
    Ctrl-O  open a file       Ctrl-T  toggle autosave
    Ctrl-Q  quit              arrows, Home, End, PageUp, PageDown, Delete

A file name without an extension gets .ron. Other extensions (e.g. .txt) are
saved as plain text, which cannot store timestamps.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(msg) = run(args) {
        eprintln!("ronsouls: {msg}");
        process::exit(1);
    }
}

fn run(args: Vec<String>) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("dump") => return cmd_dump(&args[1..]),
        Some("export") => return cmd_export(&args[1..]),
        _ => {}
    }

    let mut autosave = true;
    let mut secs = DEFAULT_AUTOSAVE_SECS;
    let mut file: Option<PathBuf> = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("ronsouls {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--no-autosave" => autosave = false,
            "--autosave" => {
                let v = it.next().ok_or("--autosave needs a number of seconds")?;
                secs = v
                    .parse::<u64>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or("--autosave needs a whole number of seconds, 1 or more")?;
                autosave = true;
            }
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("unknown option {s} (try --help)"));
            }
            _ => {
                if file.is_some() {
                    return Err("only one file can be opened at a time".to_string());
                }
                file = Some(fileio::expand_tilde(&a));
            }
        }
    }
    run_editor(file, autosave, secs)
}

fn run_editor(file: Option<PathBuf>, autosave: bool, secs: u64) -> Result<(), String> {
    let _raw = term::RawMode::enable()
        .map_err(|e| format!("cannot start the terminal UI: {e} (ronsouls needs an interactive terminal)"))?;
    let input = term::Input::spawn();
    let mut ed = editor::Editor::new(file, autosave, secs);
    let mut out = io::stdout();
    let mut last_size_check = Instant::now();
    let mut redraw = true;

    loop {
        if redraw {
            ed.render(&mut out).map_err(|e| e.to_string())?;
            redraw = false;
        }

        if let Some((key, ts)) = input.read_key(Duration::from_millis(100)) {
            let mut next = Some((key, ts));
            // Drain whatever else is already waiting (e.g. a paste) before redrawing.
            while let Some((k, t)) = next {
                if ed.handle_key(k, t) {
                    return Ok(());
                }
                next = input.read_key(Duration::ZERO);
            }
            redraw = true;
        }

        if ed.tick() {
            redraw = true;
        }

        if last_size_check.elapsed() >= Duration::from_millis(500) {
            last_size_check = Instant::now();
            let (rows, cols) = term::size();
            if ed.set_size(rows, cols) {
                redraw = true;
            }
        }
    }
}

fn read_ron(args: &[String], usage: &str) -> Result<Vec<ron::Cell>, String> {
    let path = args.first().ok_or_else(|| usage.to_string())?;
    let bytes = fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    ron::decode(&bytes).map_err(|e| format!("{path}: {e}"))
}

/// Treat a closed pipe (e.g. `| head`) as success.
fn finish(result: io::Result<()>) -> Result<(), String> {
    match result {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn cmd_dump(args: &[String]) -> Result<(), String> {
    let cells = read_ron(args, "usage: ronsouls dump FILE.ron")?;
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let result = (|| -> io::Result<()> {
        writeln!(out, "index\tunix_ms\tutc\tchar")?;
        for (i, c) in cells.iter().enumerate() {
            let utc = if c.ts == 0 {
                "-".to_string()
            } else {
                timefmt::iso(c.ts)
            };
            writeln!(out, "{i}\t{}\t{utc}\t{}", c.ts, c.ch.escape_debug())?;
        }
        out.flush()
    })();
    finish(result)
}

fn cmd_export(args: &[String]) -> Result<(), String> {
    let cells = read_ron(args, "usage: ronsouls export FILE.ron [OUT.txt]")?;
    let text = document::Document::from_cells(&cells).to_plain();
    match args.get(1) {
        Some(dest) => fileio::atomic_write(&PathBuf::from(dest), text.as_bytes())
            .map_err(|e| format!("cannot write {dest}: {e}")),
        None => finish(io::stdout().write_all(text.as_bytes())),
    }
}
