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
        "players" if rest.len() == 1 => players(&rest[0]),
        "timeline" if rest.len() == 1 => timeline(&rest[0]),
        "verify" if rest.len() == 1 => verify(Path::new(&rest[0])),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

const USAGE: &str = "usage:\n  cade-rec summary  <file>...\n  cade-rec players  <file>\n  cade-rec timeline <file>\n  cade-rec verify   <dir>";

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
                if let Some(pg) = &s.postgame {
                    if let Some(wt) = pg.world_time_ms {
                        println!("  engine time    {:.1} min ({wt} ms)", wt as f64 / 60_000.0);
                    }
                    for lb in &pg.leaderboards {
                        let ratings: Vec<String> = lb
                            .entries
                            .iter()
                            .map(|e| format!("P{}:{}", e.player_num, e.rating))
                            .collect();
                        println!("  leaderboard {}  {}", lb.id, ratings.join("  "));
                    }
                } else if let Some(op) = s.tail_op {
                    println!("  postgame tail  op {op} (not a leaderboard block)");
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

fn load(path: &str) -> Result<Replay, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    Replay::parse(&data).map_err(|e| e.to_string())
}

fn players(path: &str) -> ExitCode {
    let r = match load(path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let a = match r.analyze() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{path}: body: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("{path}  ({:.1} min)", a.duration_ms as f64 / 60_000.0);
    println!("  player   actions    APM   eAPM   ages");
    for p in &a.players {
        let ages: Vec<String> = ["Feudal", "Castle", "Imperial"]
            .iter()
            .filter_map(|name| p.age_up_ms.get(*name).map(|&ms| format!("{}@{}", &name[..1], clock(ms))))
            .collect();
        let resigned = p.resigned_ms.map(|ms| format!("  resigned@{}", clock(ms))).unwrap_or_default();
        println!(
            "  {:>6}   {:>7}   {:>4.0}   {:>4.0}   {}{resigned}",
            p.player_id,
            p.actions,
            p.apm(a.duration_ms),
            p.eapm(a.duration_ms),
            ages.join(" "),
        );
    }
    ExitCode::SUCCESS
}

/// Format milliseconds as `m:ss`.
fn clock(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, (ms % 60_000) / 1000)
}

/// Building ids share the unit namespace but arrive as u32 in Build commands.
fn unit_label_u32(id: u32) -> String {
    match i16::try_from(id) {
        Ok(i) => cade_rec::names::unit_label(i),
        Err(_) => format!("building {id}"),
    }
}

fn timeline(path: &str) -> ExitCode {
    use cade_rec::analysis::EventKind;
    let r = match load(path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let a = match r.analyze() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{path}: body: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("{path}  ({} events)", a.events.len());
    for e in &a.events {
        let desc = match &e.kind {
            EventKind::AgeUp(age) => format!("age up → {}", age.name()),
            EventKind::Research { technology_id } => {
                format!("research {}", cade_rec::names::tech_label(*technology_id))
            }
            EventKind::Build { building_id } => {
                format!("build {}", unit_label_u32(*building_id))
            }
            EventKind::Make { unit_id } => format!("make {}", cade_rec::names::unit_label(*unit_id)),
            EventKind::Queue { unit_id, amount } => {
                format!("queue {amount}× {}", cade_rec::names::unit_label(*unit_id))
            }
            EventKind::Resign => "resign".to_string(),
        };
        println!("  {:>6}  P{}  {desc}", clock(e.time_ms), e.player_id);
    }
    ExitCode::SUCCESS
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
