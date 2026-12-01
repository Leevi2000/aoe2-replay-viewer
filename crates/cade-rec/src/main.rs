//! CLI for the `.aoe2record` parser.
//!
//!   cade-rec summary <file>...     one-line-plus stats per replay
//!   cade-rec verify  <dir>         parse every *.aoe2record under <dir>, report clean/fail
//!
//! `verify` exists so the parser can be exercised against a large local corpus
//! of real replays without committing any into the repository.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cade_rec::Replay;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((mode, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    match mode.as_str() {
        "summary" if !rest.is_empty() => summary(rest),
        "verify" if rest.len() == 1 => verify(Path::new(&rest[0])),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

const USAGE: &str = "usage:\n  cade-rec summary <file>...\n  cade-rec verify <dir>";

fn summary(paths: &[String]) -> ExitCode {
    let mut failed = false;
    for path in paths {
        match std::fs::read(path).map_err(|e| e.to_string()).and_then(|d| {
            Replay::parse(&d).map_err(|e| e.to_string())
        }) {
            Ok(r) => {
                let s = r.summary();
                println!("{path}");
                println!("  version        {}", r.version().unwrap_or("?"));
                if s.aborted {
                    println!("  (aborted at load — no gameplay recorded)");
                    continue;
                }
                println!(
                    "  duration       {:.1} min ({} ms, {} ticks)",
                    s.duration_ms as f64 / 60_000.0,
                    s.duration_ms,
                    s.sync_count
                );
                println!(
                    "  actions        {} ({:.1} APM overall)",
                    s.action_count,
                    s.actions_per_minute()
                );
                println!("  checksums      {}", s.checksum_count);
                println!("  camera moves   {}", s.viewlock_count);
                if !s.chat.is_empty() {
                    println!("  chat lines     {}", s.chat.len());
                }
                let top: Vec<String> = {
                    let mut h = s.action_histogram.clone();
                    h.sort_by_key(|a| std::cmp::Reverse(a.1));
                    h.iter()
                        .take(6)
                        .map(|(id, n)| format!("0x{id:02x}×{n}"))
                        .collect()
                };
                println!("  top commands   {}", top.join("  "));
                if let Some(op) = s.tail_op {
                    println!("  postgame tail  op {op}");
                }
            }
            Err(e) => {
                eprintln!("{path}: {e}");
                failed = true;
            }
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn verify(dir: &Path) -> ExitCode {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "aoe2record"))
            .collect(),
        Err(e) => {
            eprintln!("{}: {e}", dir.display());
            return ExitCode::FAILURE;
        }
    };
    files.sort();

    if files.is_empty() {
        eprintln!("no .aoe2record files under {}", dir.display());
        return ExitCode::FAILURE;
    }

    let mut clean = 0usize;
    let mut total_min = 0.0f64;
    for path in &files {
        match std::fs::read(path).map_err(|e| e.to_string()).and_then(|d| {
            Replay::parse(&d).map_err(|e| e.to_string())
        }) {
            Ok(r) => {
                clean += 1;
                total_min += r.summary().duration_ms as f64 / 60_000.0;
            }
            Err(e) => eprintln!("FAIL {}: {e}", path.file_name().unwrap().to_string_lossy()),
        }
    }
    println!(
        "{clean}/{} parsed cleanly; {:.0} minutes of games total",
        files.len(),
        total_min
    );
    if clean == files.len() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
