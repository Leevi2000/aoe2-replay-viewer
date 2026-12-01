//! CLI for inspecting art assets.
//!
//!   cade-assets sld   <file.sld>     structural dump of one sprite
//!   cade-assets verify <dir>         parse every *.sld under <dir>, report clean/fail
//!
//! `verify` runs the structural parser across a whole asset tree, the way the
//! replay parser is checked against the rec corpus.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cade_assets::sld::Sld;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((mode, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match mode.as_str() {
        "sld" if rest.len() == 1 => dump(&rest[0]),
        "verify" if rest.len() == 1 => verify(Path::new(&rest[0])),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

const USAGE: &str = "usage:\n  cade-assets sld    <file.sld>\n  cade-assets verify <dir>";

fn dump(path: &str) -> ExitCode {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    match Sld::parse(&data) {
        Ok(sld) => {
            println!("{path}");
            println!("  version {}  frames {}  layers {}", sld.version, sld.frames.len(), sld.layer_count());
            for (i, f) in sld.frames.iter().enumerate().take(12) {
                let layers: Vec<&str> = f.layers.iter().map(|l| l.kind.name()).collect();
                println!(
                    "  frame {i:>3}  {}x{}  hotspot({},{})  type 0x{:02x}  [{}]",
                    f.width, f.height, f.hotspot_x, f.hotspot_y, f.frame_type, layers.join(", ")
                );
            }
            if sld.frames.len() > 12 {
                println!("  … {} more frames", sld.frames.len() - 12);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{path}: {e}");
            ExitCode::FAILURE
        }
    }
}

fn verify(dir: &Path) -> ExitCode {
    let mut files: Vec<PathBuf> = Vec::new();
    collect_sld(dir, &mut files);
    files.sort();
    if files.is_empty() {
        eprintln!("no .sld files under {}", dir.display());
        return ExitCode::FAILURE;
    }

    let mut clean = 0usize;
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    for path in &files {
        match std::fs::read(path).map_err(|e| e.to_string()).and_then(|d| {
            Sld::parse(&d).map(|_| ()).map_err(|e| e.to_string())
        }) {
            Ok(()) => clean += 1,
            Err(e) => {
                // Bucket by error kind (strip specifics) for a readable summary.
                let kind = e.split(" at ").next().unwrap_or(&e).split(" in frame").next().unwrap_or(&e);
                *errors.entry(kind.to_owned()).or_default() += 1;
            }
        }
    }
    let total = files.len();
    println!("{clean}/{total} parsed cleanly ({:.1}%)", 100.0 * clean as f64 / total as f64);
    for (kind, n) in &errors {
        println!("  {n:>5}  {kind}");
    }
    // A high structural pass rate is the bar here, not 100%: a few known
    // placeholder/variant files are expected to fail.
    if clean == total { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn collect_sld(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_sld(&path, out);
        } else if path.extension().is_some_and(|x| x == "sld") {
            out.push(path);
        }
    }
}
