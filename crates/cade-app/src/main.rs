//! Native AoE2:DE replay viewer.
//!
//! A scrubbable map of building placements plus per-player stats, driven by the
//! replay parser and the sprite renderer. The timeline slider is the rewind
//! control — drag it anywhere and the map and highlighted build order follow.
//!
//!   cade-app <replay.aoe2record> <graphics_dir> <palettes_dir>
//!
//! `graphics_dir` is `resources/_common/drs/graphics`, `palettes_dir` is
//! `resources/_common/palettes`.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use cade_rec::Replay;
use cade_rec::analysis::{Analysis, EventKind};
use cade_render::MapRenderer;

/// Size (px) the map is rendered at, off-screen, before display.
const MAP_SIZE: u32 = 1100;

/// Player colours for the UI chrome, matching cade-render's palette order.
const PLAYER_UI_COLORS: [egui::Color32; 8] = [
    egui::Color32::from_rgb(60, 120, 255),  // blue
    egui::Color32::from_rgb(230, 60, 60),   // red
    egui::Color32::from_rgb(60, 200, 70),   // green
    egui::Color32::from_rgb(200, 160, 60),  // yellow/brown
    egui::Color32::from_rgb(60, 200, 200),  // teal
    egui::Color32::from_rgb(190, 90, 220),  // purple
    egui::Color32::from_rgb(170, 170, 170), // grey
    egui::Color32::from_rgb(240, 150, 50),  // orange
];

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        eprintln!("usage: cade-app <replay.aoe2record> <graphics_dir> <palettes_dir>");
        std::process::exit(2);
    }
    let replay_path = PathBuf::from(&args[0]);
    let graphics_dir = PathBuf::from(&args[1]);
    let palettes_dir = PathBuf::from(&args[2]);

    let data = std::fs::read(&replay_path).unwrap_or_else(|e| {
        eprintln!("{}: {e}", replay_path.display());
        std::process::exit(1);
    });
    let replay = Replay::parse(&data).unwrap_or_else(|e| {
        eprintln!("parse: {e}");
        std::process::exit(1);
    });
    let analysis = replay.analyze().unwrap_or_else(|e| {
        eprintln!("analyze: {e}");
        std::process::exit(1);
    });

    let title = replay_path.file_name().and_then(|n| n.to_str()).unwrap_or("replay").to_owned();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 860.0]),
        ..Default::default()
    };
    eframe::run_native(
        &format!("cade — {title}"),
        options,
        Box::new(move |_cc| {
            let mut renderer = MapRenderer::new(&graphics_dir, &palettes_dir);
            renderer.fit_to(&analysis.placements, MAP_SIZE);
            Ok(Box::new(App::new(replay, analysis, renderer)))
        }),
    )
}

struct App {
    summary: cade_rec::Summary,
    analysis: Analysis,
    renderer: MapRenderer,

    current_ms: u64,
    playing: bool,
    /// Playback speed as a multiple of real time.
    speed: f32,

    texture: Option<egui::TextureHandle>,
    /// Visible-building count at the last render; re-render only when it changes.
    rendered_count: Option<usize>,
}

impl App {
    fn new(replay: Replay, analysis: Analysis, renderer: MapRenderer) -> Self {
        Self {
            summary: replay.summary().clone(),
            analysis,
            renderer,
            current_ms: 0,
            playing: false,
            speed: 60.0,
            texture: None,
            rendered_count: None,
        }
    }

    fn duration_ms(&self) -> u64 {
        self.analysis.duration_ms.max(1)
    }

    fn visible_count(&self) -> usize {
        self.analysis.placements.iter().filter(|p| p.time_ms <= self.current_ms).count()
    }

    /// Re-render the map texture if the set of visible buildings changed.
    fn refresh_map(&mut self, ctx: &egui::Context) {
        let count = self.visible_count();
        if self.rendered_count == Some(count) && self.texture.is_some() {
            return;
        }
        let img = self.renderer.render(&self.analysis.placements, self.current_ms, MAP_SIZE);
        let color = egui::ColorImage::from_rgba_unmultiplied(
            [img.width as usize, img.height as usize],
            &img.rgba,
        );
        match &mut self.texture {
            Some(tex) => tex.set(color, egui::TextureOptions::LINEAR),
            None => self.texture = Some(ctx.load_texture("map", color, egui::TextureOptions::LINEAR)),
        }
        self.rendered_count = Some(count);
    }
}

fn clock(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, (ms % 60_000) / 1000)
}

fn player_color(player_id: i8) -> egui::Color32 {
    usize::try_from(player_id - 1)
        .ok()
        .and_then(|i| PLAYER_UI_COLORS.get(i))
        .copied()
        .unwrap_or(egui::Color32::GRAY)
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Advance playback.
        if self.playing {
            let dt = ctx.input(|i| i.stable_dt).min(0.1);
            self.current_ms =
                (self.current_ms + (dt * 1000.0 * self.speed) as u64).min(self.duration_ms());
            if self.current_ms >= self.duration_ms() {
                self.playing = false;
            }
            ctx.request_repaint();
        }

        self.refresh_map(ctx);

        egui::TopBottomPanel::bottom("timeline").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button(if self.playing { "⏸ Pause" } else { "▶ Play" }).clicked() {
                    self.playing = !self.playing;
                    if self.current_ms >= self.duration_ms() {
                        self.current_ms = 0;
                    }
                }
                if ui.button("⟲ Reset").clicked() {
                    self.current_ms = 0;
                    self.playing = false;
                }
                ui.label(format!("{} / {}", clock(self.current_ms), clock(self.duration_ms())));
                ui.separator();
                ui.label("speed");
                ui.add(egui::Slider::new(&mut self.speed, 5.0..=300.0).suffix("×"));
            });
            let mut secs = self.current_ms as f64 / 1000.0;
            let max = self.duration_ms() as f64 / 1000.0;
            let resp = ui.add(
                egui::Slider::new(&mut secs, 0.0..=max)
                    .show_value(false)
                    .text("timeline"),
            );
            if resp.changed() {
                self.current_ms = (secs * 1000.0) as u64;
                self.playing = false;
            }
            ui.add_space(4.0);
        });

        egui::SidePanel::left("players").min_width(240.0).show(ctx, |ui| {
            ui.add_space(6.0);
            ui.heading("Players");
            ui.separator();
            let dur = self.duration_ms();
            for p in &self.analysis.players {
                if p.player_id < 1 {
                    continue; // skip Gaia
                }
                let color = player_color(p.player_id);
                ui.horizontal(|ui| {
                    ui.colored_label(color, "⬛");
                    ui.strong(format!("Player {}", p.player_id));
                    if let Some(r) = self.summary.postgame.as_ref().and_then(|pg| {
                        pg.rating_of(i32::from(p.player_id) - 1)
                    }) {
                        ui.label(format!("· {r}"));
                    }
                });
                ui.label(format!("APM {:.0}   eAPM {:.0}", p.apm(dur), p.eapm(dur)));
                let ages: Vec<String> = ["Feudal", "Castle", "Imperial"]
                    .iter()
                    .filter_map(|n| p.age_up_ms.get(*n).map(|ms| format!("{}: {}", n, clock(*ms))))
                    .collect();
                for a in ages {
                    // Grey out ages not yet reached at the current time.
                    ui.label(a);
                }
                if let Some(ms) = p.resigned_ms {
                    ui.colored_label(egui::Color32::LIGHT_RED, format!("resigned {}", clock(ms)));
                }
                ui.separator();
            }

            ui.add_space(4.0);
            ui.label(egui::RichText::new("Recent build order").strong());
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for e in self.analysis.events.iter().filter(|e| e.time_ms <= self.current_ms).rev() {
                    let desc = describe(&e.kind);
                    ui.horizontal(|ui| {
                        ui.colored_label(player_color(e.player_id), "⬛");
                        ui.monospace(clock(e.time_ms));
                        ui.label(desc);
                    });
                }
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(tex) = &self.texture {
                let avail = ui.available_size();
                let side = avail.x.min(avail.y);
                ui.centered_and_justified(|ui| {
                    ui.image((tex.id(), egui::vec2(side, side)));
                });
            }
        });
    }
}

fn describe(kind: &EventKind) -> String {
    match kind {
        EventKind::AgeUp(age) => format!("→ {} Age", age.name()),
        EventKind::Research { technology_id } => {
            format!("research {}", cade_rec::names::tech_label(*technology_id))
        }
        EventKind::Build { building_id } => {
            let name = i16::try_from(*building_id)
                .ok()
                .and_then(cade_rec::names::unit)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("building {building_id}"));
            format!("build {name}")
        }
        EventKind::Make { unit_id } => format!("make {}", cade_rec::names::unit_label(*unit_id)),
        EventKind::Queue { unit_id, amount } => {
            format!("queue {amount}× {}", cade_rec::names::unit_label(*unit_id))
        }
        EventKind::Resign => "resign".to_owned(),
    }
}
