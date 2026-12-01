//! Compose a top-down-isometric map view of a replay at a point in time.
//!
//! Buildings are the one thing we can place accurately without simulating the
//! game: each `Build` command carries real map tile coordinates, and buildings
//! don't move. This renders every building placed up to a given time, as its
//! decoded sprite, player-coloured, in the game's isometric projection.
//!
//! Units are intentionally absent — their positions between commands need
//! simulation. This is the honest, accurate subset.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use cade_assets::palette::Palette;
use cade_assets::sld::{Image, Sld};
use cade_rec::analysis::Placement;

/// Standard AoE2 player colours by player number (1-based). Player 4 is yellow
/// in-game; the DE palette set ships "brown" as the nearest file, used here.
const PLAYER_COLOR_FILES: [&str; 8] =
    ["blue", "red", "green", "brown", "teal", "purple", "grey", "orange"];

/// Isometric projection from map tile coordinates to pixel coordinates.
#[derive(Debug, Clone, Copy)]
struct Projection {
    scale: f32,
    off_x: f32,
    off_y: f32,
}

impl Projection {
    /// `screen = ((x - y), (x + y) / 2) * scale + offset`.
    fn project(&self, x: f32, y: f32) -> (f32, f32) {
        let ix = (x - y) * self.scale + self.off_x;
        let iy = (x + y) * 0.5 * self.scale + self.off_y;
        (ix, iy)
    }
}

/// Render settings.
pub struct Options<'a> {
    /// Directory holding the `.sld` sprites
    /// (`resources/_common/drs/graphics`).
    pub graphics_dir: &'a Path,
    /// Directory holding `playercolor_*.pal`.
    pub palettes_dir: &'a Path,
    /// Only render buildings placed at or before this time (ms). Use `u64::MAX`
    /// for the whole game.
    pub up_to_ms: u64,
    /// Target image width/height (square); the projection fits the map into it.
    pub size: u32,
}

/// A map renderer with a persistent sprite/palette cache, so repeated renders
/// (e.g. scrubbing a timeline) only decode each building once.
pub struct MapRenderer {
    cache: SpriteCache,
    /// Projection is fixed to the *full* set of placements so the map doesn't
    /// jump around as buildings appear while scrubbing.
    projection: Option<(Projection, u32)>,
}

impl MapRenderer {
    pub fn new(graphics_dir: &Path, palettes_dir: &Path) -> Self {
        Self { cache: SpriteCache::new(graphics_dir, palettes_dir), projection: None }
    }

    /// Fix the projection to the full placement set and image size. Call once
    /// up front (with every placement) so scrubbing keeps a stable camera.
    pub fn fit_to(&mut self, all_placements: &[Placement], size: u32) {
        let refs: Vec<&Placement> = all_placements.iter().collect();
        if !refs.is_empty() {
            self.projection = Some((fit_projection(&refs, size), size));
        }
    }

    /// Render the buildings placed at or before `up_to_ms`.
    pub fn render(&mut self, placements: &[Placement], up_to_ms: u64, size: u32) -> Image {
        let mut canvas = Image { width: size, height: size, rgba: background(size) };
        let projection = match self.projection {
            Some((p, s)) if s == size => p,
            _ => {
                let refs: Vec<&Placement> = placements.iter().collect();
                if refs.is_empty() {
                    return canvas;
                }
                let p = fit_projection(&refs, size);
                self.projection = Some((p, size));
                p
            }
        };

        let mut order: Vec<&Placement> =
            placements.iter().filter(|p| p.time_ms <= up_to_ms).collect();
        // Painter's order: farther (smaller projected y) first.
        order.sort_by(|a, b| {
            projection.project(a.x, a.y).1.total_cmp(&projection.project(b.x, b.y).1)
        });

        for p in order {
            let Some(sprite) = self.cache.get(p.building_id, p.player_id) else {
                continue;
            };
            let (sx, sy) = projection.project(p.x, p.y);
            let ox = sx - sprite.hotspot_x as f32;
            let oy = sy - sprite.hotspot_y as f32;
            blit_over(&mut canvas, &sprite.image, ox.round() as i32, oy.round() as i32);
        }
        canvas
    }
}

/// Render the map in one shot (CLI convenience). For repeated renders, use
/// [`MapRenderer`].
pub fn render_map(placements: &[Placement], opts: &Options) -> Result<Image, String> {
    let mut r = MapRenderer::new(opts.graphics_dir, opts.palettes_dir);
    r.fit_to(placements, opts.size);
    Ok(r.render(placements, opts.up_to_ms, opts.size))
}

fn background(size: u32) -> Vec<u8> {
    // Dark olive, opaque — a neutral "unknown terrain" backdrop.
    let mut v = Vec::with_capacity((size * size * 4) as usize);
    for _ in 0..(size * size) {
        v.extend_from_slice(&[24, 26, 20, 255]);
    }
    v
}

/// Fit all placements' isometric extent (plus margin for sprite size) into the
/// target square.
fn fit_projection(placements: &[&Placement], size: u32) -> Projection {
    let (mut min_ix, mut max_ix, mut min_iy, mut max_iy) =
        (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for p in placements {
        let ix = p.x - p.y;
        let iy = (p.x + p.y) * 0.5;
        min_ix = min_ix.min(ix);
        max_ix = max_ix.max(ix);
        min_iy = min_iy.min(iy);
        max_iy = max_iy.max(iy);
    }
    let span_x = (max_ix - min_ix).max(1.0);
    let span_y = (max_iy - min_iy).max(1.0);

    // Leave a margin so sprites (which extend well beyond their anchor) fit.
    let margin = 0.18;
    let usable = size as f32 * (1.0 - 2.0 * margin);
    let scale = (usable / span_x).min(usable / span_y);

    // Centre the projected bounds in the image. `project` uses `(x-y)*scale`
    // horizontally and `(x+y)*0.5*scale` vertically, so centre each on the
    // midpoint of the respective span.
    let off_x = size as f32 / 2.0 - (min_ix + max_ix) / 2.0 * scale;
    let off_y = size as f32 / 2.0 - (min_iy + max_iy) / 2.0 * scale;
    Projection { scale, off_x, off_y }
}

/// Source-over alpha compositing of `src` onto `dst` at integer offset.
fn blit_over(dst: &mut Image, src: &Image, ox: i32, oy: i32) {
    for sy in 0..src.height as i32 {
        let dy = oy + sy;
        if dy < 0 || dy >= dst.height as i32 {
            continue;
        }
        for sx in 0..src.width as i32 {
            let dx = ox + sx;
            if dx < 0 || dx >= dst.width as i32 {
                continue;
            }
            let so = ((sy as u32 * src.width + sx as u32) * 4) as usize;
            let a = src.rgba[so + 3];
            if a == 0 {
                continue;
            }
            let do_ = ((dy as u32 * dst.width + dx as u32) * 4) as usize;
            if a == 255 {
                dst.rgba[do_..do_ + 4].copy_from_slice(&src.rgba[so..so + 4]);
            } else {
                let af = a as u16;
                let inv = 255 - af;
                for c in 0..3 {
                    dst.rgba[do_ + c] = ((src.rgba[so + c] as u16 * af
                        + dst.rgba[do_ + c] as u16 * inv)
                        / 255) as u8;
                }
                dst.rgba[do_ + 3] = 255;
            }
        }
    }
}

/// A decoded, placed building sprite.
struct DecodedSprite {
    image: Image,
    hotspot_x: i16,
    hotspot_y: i16,
}

/// Caches loaded `.sld` files, player palettes, and decoded per-(building,
/// player) sprites so a map with many of the same building stays cheap.
struct SpriteCache {
    graphics_dir: PathBuf,
    palettes_dir: PathBuf,
    sld: HashMap<u32, Option<(Vec<u8>, Sld)>>,
    palettes: HashMap<i8, Option<Palette>>,
    decoded: HashMap<(u32, i8), Option<DecodedSprite>>,
}

impl SpriteCache {
    fn new(graphics_dir: &Path, palettes_dir: &Path) -> Self {
        Self {
            graphics_dir: graphics_dir.to_path_buf(),
            palettes_dir: palettes_dir.to_path_buf(),
            sld: HashMap::new(),
            palettes: HashMap::new(),
            decoded: HashMap::new(),
        }
    }

    fn palette(&mut self, player_id: i8) -> Option<&Palette> {
        let dir = self.palettes_dir.clone();
        self.palettes
            .entry(player_id)
            .or_insert_with(|| {
                let idx = (player_id as usize).checked_sub(1)?;
                let name = PLAYER_COLOR_FILES.get(idx)?;
                let path = dir.join(format!("playercolor_{name}.pal"));
                let text = std::fs::read_to_string(path).ok()?;
                Palette::parse(&text).ok()
            })
            .as_ref()
    }

    fn sld(&mut self, building_id: u32) -> Option<&(Vec<u8>, Sld)> {
        let dir = self.graphics_dir.clone();
        self.sld
            .entry(building_id)
            .or_insert_with(|| {
                let base = cade_assets::sprites::unit_sprite(i16::try_from(building_id).ok()?)?;
                let path = dir.join(format!("{base}.sld"));
                let data = std::fs::read(path).ok()?;
                let sld = Sld::parse(&data).ok()?;
                Some((data, sld))
            })
            .as_ref()
    }

    fn get(&mut self, building_id: u32, player_id: i8) -> Option<&DecodedSprite> {
        if !self.decoded.contains_key(&(building_id, player_id)) {
            let decoded = self.decode(building_id, player_id);
            self.decoded.insert((building_id, player_id), decoded);
        }
        self.decoded.get(&(building_id, player_id)).and_then(|d| d.as_ref())
    }

    fn decode(&mut self, building_id: u32, player_id: i8) -> Option<DecodedSprite> {
        // Clone the palette out so we don't hold an immutable borrow of self
        // while also borrowing the sld.
        let palette = self.palette(player_id).cloned();
        let (data, sld) = self.sld(building_id)?;
        let frame = sld.frames.first()?;
        let (hx, hy) = (frame.hotspot_x, frame.hotspot_y);
        let image = match &palette {
            Some(pal) => sld.decode_frame_with_player(data, 0, pal).ok()?,
            None => sld.decode_frame(data, 0).ok()?,
        };
        Some(DecodedSprite { image, hotspot_x: hx, hotspot_y: hy })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_centres_and_fits() {
        let placements = [
            Placement { time_ms: 0, player_id: 1, building_id: 70, x: 20.0, y: 20.0 },
            Placement { time_ms: 0, player_id: 2, building_id: 70, x: 80.0, y: 80.0 },
        ];
        let refs: Vec<&Placement> = placements.iter().collect();
        let proj = fit_projection(&refs, 1000);
        // Both points should project inside the image, roughly centred.
        for p in &refs {
            let (sx, sy) = proj.project(p.x, p.y);
            assert!((0.0..=1000.0).contains(&sx), "sx={sx}");
            assert!((0.0..=1000.0).contains(&sy), "sy={sy}");
        }
        // The midpoint (50,50) projects near the image centre.
        let (mx, my) = proj.project(50.0, 50.0);
        assert!((mx - 500.0).abs() < 1.0, "mx={mx}");
        assert!((my - 500.0).abs() < 1.0, "my={my}");
    }

    #[test]
    fn blit_over_composites_alpha() {
        let mut dst = Image { width: 2, height: 1, rgba: vec![0, 0, 0, 255, 0, 0, 0, 255] };
        // Half-opaque white over black → grey.
        let src = Image { width: 1, height: 1, rgba: vec![255, 255, 255, 128] };
        blit_over(&mut dst, &src, 0, 0);
        assert!(dst.rgba[0] > 120 && dst.rgba[0] < 135, "got {}", dst.rgba[0]);
        // Second pixel untouched (black).
        assert_eq!(&dst.rgba[4..8], &[0, 0, 0, 255]);
    }

    #[test]
    fn empty_placements_give_background_only() {
        let opts = Options {
            graphics_dir: Path::new("/nonexistent"),
            palettes_dir: Path::new("/nonexistent"),
            up_to_ms: u64::MAX,
            size: 16,
        };
        let img = render_map(&[], &opts).expect("renders");
        assert_eq!(img.width, 16);
        // All background colour.
        assert_eq!(&img.rgba[0..4], &[24, 26, 20, 255]);
    }
}
