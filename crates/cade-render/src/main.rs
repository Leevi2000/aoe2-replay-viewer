//! Render a replay's building map to a PNG at a given time.
//!
//!   cade-render map <replay.aoe2record> <graphics_dir> <palettes_dir> <seconds|all> <out.png> [size]

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::ExitCode;

use cade_render::{Options, render_map};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("map") || args.len() < 6 {
        eprintln!(
            "usage: cade-render map <replay> <graphics_dir> <palettes_dir> <seconds|all> <out.png> [size]"
        );
        return ExitCode::from(2);
    }
    let (replay, gfx, pals, when, out) =
        (&args[1], &args[2], &args[3], &args[4], &args[5]);
    let size: u32 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(1200);

    let up_to_ms = if when == "all" {
        u64::MAX
    } else {
        match when.parse::<f64>() {
            Ok(s) => (s * 1000.0) as u64,
            Err(_) => {
                eprintln!("time must be seconds or 'all', got {when:?}");
                return ExitCode::from(2);
            }
        }
    };

    let data = match std::fs::read(replay) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{replay}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let analysis = match cade_rec::Replay::parse(&data).and_then(|r| {
        r.analyze().map_err(cade_rec::Error::Body)
    }) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{replay}: {e}");
            return ExitCode::FAILURE;
        }
    };

    let opts = Options {
        graphics_dir: Path::new(gfx),
        palettes_dir: Path::new(pals),
        up_to_ms,
        size,
    };
    let image = match render_map(&analysis.placements, &opts) {
        Ok(img) => img,
        Err(e) => {
            eprintln!("render failed: {e}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(e) = write_png(out, &image) {
        eprintln!("writing {out}: {e}");
        return ExitCode::FAILURE;
    }
    let shown = analysis.placements.iter().filter(|p| p.time_ms <= up_to_ms).count();
    println!("wrote {out}: {}x{}, {shown} buildings", image.width, image.height);
    ExitCode::SUCCESS
}

fn write_png(path: &str, image: &cade_assets::sld::Image) -> std::io::Result<()> {
    let file = std::fs::File::create(path)?;
    let w = std::io::BufWriter::new(file);
    let mut enc = png::Encoder::new(w, image.width, image.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(std::io::Error::other)?;
    writer.write_image_data(&image.rgba).map_err(std::io::Error::other)?;
    Ok(())
}
