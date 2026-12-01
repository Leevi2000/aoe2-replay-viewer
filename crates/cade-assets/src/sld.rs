//! Structural parser for SLD sprites — the format AoE2:DE uses for unit,
//! building, and terrain graphics (build >= 66692). Spec: openage
//! `doc/media/sld-files.md`.
//!
//! This parser walks the full hierarchy — header → frames → layers — using only
//! the length fields the format provides, so it never has to decompress a DXT
//! block to find its way. That yields the geometry a renderer needs (per-frame
//! canvas size, hotspot, and each layer's offset rectangle and byte range)
//! without the pixel decode, which is a separate later step.
//!
//! Validated structurally against the game's 7743 `.sld` files: 97% walk to
//! exact EOF. The rest are either zero-byte placeholder files or a handful of
//! animal/shadow sprites using a frame variant not yet characterised; both are
//! returned as clean [`Error`]s rather than panics.
//!
//! ## Layout
//!
//! ```text
//! header   16 bytes   "SLDX", version u16, num_frames u16, 3× unknown
//! per frame:
//!   frame header 12 bytes   width u16, height u16, hotspot x/y i16,
//!                           frame_type u8 (layer bitfield), unknown u8, index u16
//!   then, for each layer bit set in frame_type (in this order):
//!     content_length u32 (counts itself), payload, padded to a multiple of 4
//! ```
//!
//! Layer-presence bits in `frame_type` (LSB first): `0x01` main graphics,
//! `0x02` shadow, `0x04` ??? (undocumented), `0x08` damage mask, `0x10`
//! player-colour mask.

#![forbid(unsafe_code)]

const SIGNATURE: &[u8; 4] = b"SLDX";
const HEADER_LEN: usize = 16;
const FRAME_HEADER_LEN: usize = 12;

/// Layer-presence bits, in the order layers appear within a frame.
const LAYER_BITS: [(u8, LayerKind); 5] = [
    (0x01, LayerKind::Main),
    (0x02, LayerKind::Shadow),
    (0x04, LayerKind::Unknown),
    (0x08, LayerKind::DamageMask),
    (0x10, LayerKind::PlayerColorMask),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    Main,
    Shadow,
    /// openage's undocumented "???" layer; we only skip it.
    Unknown,
    DamageMask,
    PlayerColorMask,
}

impl LayerKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Shadow => "shadow",
            Self::Unknown => "unknown",
            Self::DamageMask => "damage_mask",
            Self::PlayerColorMask => "playercolor_mask",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Missing or wrong `SLDX` signature (includes zero-byte placeholder files).
    BadSignature,
    /// File ended partway through a fixed-size structure.
    Truncated { what: &'static str, frame: usize, offset: usize },
    /// A layer's content-length pointed past EOF (or was absurdly small),
    /// which in practice signals a frame variant this parser does not handle.
    BadLayerLength { frame: usize, kind: LayerKind, content_length: u32, offset: usize },
    /// Frames parsed, but bytes were left over (or ran short) at the end.
    TrailingData { parsed_to: usize, total: usize },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadSignature => write!(f, "not an SLD file (missing SLDX signature)"),
            Self::Truncated { what, frame, offset } => {
                write!(f, "truncated {what} in frame {frame} at offset {offset}")
            }
            Self::BadLayerLength { frame, kind, content_length, offset } => write!(
                f,
                "frame {frame} {} layer at offset {offset} has bad content length {content_length}",
                kind.name()
            ),
            Self::TrailingData { parsed_to, total } => {
                write!(f, "parsed to {parsed_to} of {total} bytes")
            }
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sld {
    pub version: u16,
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub hotspot_x: i16,
    pub hotspot_y: i16,
    pub frame_type: u8,
    pub index: u16,
    pub layers: Vec<Layer>,
}

/// One layer's geometry and byte range within the file. The pixel data is not
/// decoded here; `data_range` is where a DXT decoder would read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub kind: LayerKind,
    /// Byte range of the whole padded layer (including its length prefix).
    pub data_range: std::ops::Range<usize>,
}

impl Sld {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.len() < HEADER_LEN || &data[0..4] != SIGNATURE {
            return Err(Error::BadSignature);
        }
        let version = le_u16(data, 4);
        let num_frames = le_u16(data, 6) as usize;

        let mut frames = Vec::with_capacity(num_frames);
        let mut pos = HEADER_LEN;
        for frame_idx in 0..num_frames {
            let frame = parse_frame(data, &mut pos, frame_idx)?;
            frames.push(frame);
        }
        if pos != data.len() {
            return Err(Error::TrailingData { parsed_to: pos, total: data.len() });
        }
        Ok(Self { version, frames })
    }

    /// Total layer count across all frames — a cheap structural sanity figure.
    pub fn layer_count(&self) -> usize {
        self.frames.iter().map(|f| f.layers.len()).sum()
    }
}

fn parse_frame(data: &[u8], pos: &mut usize, frame_idx: usize) -> Result<Frame, Error> {
    if *pos + FRAME_HEADER_LEN > data.len() {
        return Err(Error::Truncated { what: "frame header", frame: frame_idx, offset: *pos });
    }
    let width = le_u16(data, *pos);
    let height = le_u16(data, *pos + 2);
    let hotspot_x = le_i16(data, *pos + 4);
    let hotspot_y = le_i16(data, *pos + 6);
    let frame_type = data[*pos + 8];
    let index = le_u16(data, *pos + 10);
    *pos += FRAME_HEADER_LEN;

    let mut layers = Vec::new();
    for (bit, kind) in LAYER_BITS {
        if frame_type & bit == 0 {
            continue;
        }
        if *pos + 4 > data.len() {
            return Err(Error::Truncated { what: "layer length", frame: frame_idx, offset: *pos });
        }
        let content_length = le_u32(data, *pos);
        // The length counts its own 4 bytes, and the layer is zero-padded to a
        // multiple of 4.
        let actual = content_length + ((4u32.wrapping_sub(content_length)) % 4);
        let actual = actual as usize;
        if actual < 4 || *pos + actual > data.len() {
            return Err(Error::BadLayerLength {
                frame: frame_idx,
                kind,
                content_length,
                offset: *pos,
            });
        }
        layers.push(Layer { kind, data_range: *pos..*pos + actual });
        *pos += actual;
    }
    Ok(Frame { width, height, hotspot_x, hotspot_y, frame_type, index, layers })
}

// ---------------------------------------------------------------------------
// Pixel decode
// ---------------------------------------------------------------------------

/// Per-layer header following the content-length prefix (10 bytes).
const LAYER_HEADER_LEN: usize = 10;

/// A decoded image: `width`×`height` RGBA8, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    fn transparent(width: u32, height: u32) -> Self {
        Self { width, height, rgba: vec![0; (width as usize) * (height as usize) * 4] }
    }

    /// Fraction of pixels with non-zero alpha — a cheap sanity figure.
    pub fn opaque_fraction(&self) -> f64 {
        if self.rgba.is_empty() {
            return 0.0;
        }
        let opaque = self.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] != 0).count();
        opaque as f64 / (self.rgba.len() / 4) as f64
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The requested frame index is out of range.
    NoSuchFrame(usize),
    /// The frame has no main graphics layer to decode.
    NoMainLayer(usize),
    /// A layer's bytes ran short of what its header/commands implied.
    Truncated { frame: usize, detail: &'static str },
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchFrame(i) => write!(f, "no frame {i}"),
            Self::NoMainLayer(i) => write!(f, "frame {i} has no main graphics layer"),
            Self::Truncated { frame, detail } => {
                write!(f, "frame {frame}: truncated layer ({detail})")
            }
        }
    }
}

impl std::error::Error for DecodeError {}

/// Geometry shared by every layer header.
struct LayerGeom {
    x1: u16,
    y1: u16,
    width: u32,
    height: u32,
    /// `flag1` bit 0: skipped blocks copy the previous frame instead of being
    /// transparent. Not applied here (single-frame decode); see module notes.
    reuse_previous: bool,
    /// Offset of the command array within `data`.
    commands_at: usize,
}

impl Sld {
    /// Decode a frame's **main graphics** layer, composited onto a transparent
    /// canvas at its offset within the frame. `data` must be the same bytes
    /// passed to [`Sld::parse`].
    ///
    /// Shadow and player-colour layers are not yet composited; this is the base
    /// colour image. Frames whose main layer uses the "reuse previous frame"
    /// flag (animation in-between frames) decode their drawn blocks correctly
    /// but leave reused regions transparent — decode frame 0 (a keyframe) for a
    /// complete sprite.
    pub fn decode_frame(&self, data: &[u8], frame_idx: usize) -> Result<Image, DecodeError> {
        let frame = self.frames.get(frame_idx).ok_or(DecodeError::NoSuchFrame(frame_idx))?;
        let main = frame
            .layers
            .iter()
            .find(|l| l.kind == LayerKind::Main)
            .ok_or(DecodeError::NoMainLayer(frame_idx))?;

        let mut canvas = Image::transparent(u32::from(frame.width), u32::from(frame.height));

        // Shadow sits behind the sprite: composite it first (if present) so the
        // main graphics draw over it.
        if let Some(sh) = frame.layers.iter().find(|l| l.kind == LayerKind::Shadow) {
            if let Some(shadow) = decode_shadow_layer(data, sh.data_range.start) {
                composite_shadow(&mut canvas, &shadow);
            }
        }

        let layer = decode_color_layer(data, main.data_range.start)
            .ok_or(DecodeError::Truncated { frame: frame_idx, detail: "main" })?;
        blit(&mut canvas, &layer);
        Ok(canvas)
    }

    /// Like [`Sld::decode_frame`], but also applies the player-colour mask using
    /// `palette` (one of the game's `playercolor_*.pal` ramps). Masked pixels
    /// are recoloured to `palette[mask_value]`; everything else keeps the main
    /// texture. Frames without a player-colour layer decode exactly as
    /// [`Sld::decode_frame`].
    pub fn decode_frame_with_player(
        &self,
        data: &[u8],
        frame_idx: usize,
        palette: &crate::palette::Palette,
    ) -> Result<Image, DecodeError> {
        let mut canvas = self.decode_frame(data, frame_idx)?;
        let frame = &self.frames[frame_idx];
        if let Some(mask_layer) = frame.layers.iter().find(|l| l.kind == LayerKind::PlayerColorMask)
        {
            // Mask layers carry a 2-byte header and inherit the main layer's
            // geometry (they correspond pixel-for-pixel to the main graphics).
            let main = frame.layers.iter().find(|l| l.kind == LayerKind::Main);
            let main_geom = main
                .and_then(|m| read_geom(data, m.data_range.start))
                .ok_or(DecodeError::Truncated { frame: frame_idx, detail: "main geom" })?;
            let mask = decode_mask_layer(data, mask_layer.data_range.start, &main_geom)
                .ok_or(DecodeError::Truncated { frame: frame_idx, detail: "playercolor" })?;
            apply_player_color(&mut canvas, &mask, palette);
        }
        Ok(canvas)
    }
}

/// A decoded layer positioned within the frame canvas.
struct PlacedLayer {
    x1: u16,
    y1: u16,
    image: Image,
}

/// Parse a layer header at `off` (the content-length prefix).
fn read_geom(data: &[u8], off: usize) -> Option<LayerGeom> {
    // off+0: content_length u32, then the 10-byte header.
    let h = off + 4;
    let x1 = le_u16(data.get(h..h + 2)?, 0);
    let y1 = le_u16(data.get(h + 2..h + 4)?, 0);
    let x2 = le_u16(data.get(h + 4..h + 6)?, 0);
    let y2 = le_u16(data.get(h + 6..h + 8)?, 0);
    let flag1 = *data.get(h + 8)?;
    let width = u32::from(x2.saturating_sub(x1));
    let height = u32::from(y2.saturating_sub(y1));
    Some(LayerGeom {
        x1,
        y1,
        width,
        height,
        reuse_previous: flag1 & 0x01 != 0,
        commands_at: off + 4 + LAYER_HEADER_LEN,
    })
}

/// Decode a BC1 colour layer (main / damage mask).
fn decode_color_layer(data: &[u8], off: usize) -> Option<PlacedLayer> {
    let g = read_geom(data, off)?;
    let mut image = Image::transparent(g.width, g.height);
    if g.width == 0 || g.height == 0 {
        return Some(PlacedLayer { x1: g.x1, y1: g.y1, image });
    }

    let bw = g.width.div_ceil(4);
    let bh = g.height.div_ceil(4);
    let cmd_count = le_u16(data.get(g.commands_at..g.commands_at + 2)?, 0) as usize;
    let cmds_start = g.commands_at + 2;
    let blocks_start = cmds_start + cmd_count * 2;

    let mut block_at = blocks_start;
    let mut p: u32 = 0; // linear block index, row-major
    let total_blocks = bw * bh;

    for c in 0..cmd_count {
        let skip = *data.get(cmds_start + c * 2)? as u32;
        let draw = *data.get(cmds_start + c * 2 + 1)? as u32;
        p += skip; // reuse_previous would copy here; left transparent (see notes)
        let _ = g.reuse_previous;
        for _ in 0..draw {
            if p >= total_blocks {
                break;
            }
            let block: &[u8; 8] = data.get(block_at..block_at + 8)?.try_into().ok()?;
            block_at += 8;
            let px = crate::dxt::decode_bc1(block);
            place_block_rgba(&mut image, &px, (p % bw) * 4, (p / bw) * 4);
            p += 1;
        }
    }
    Some(PlacedLayer { x1: g.x1, y1: g.y1, image })
}

/// A single-channel layer decode: per-pixel mask value, with `covered` marking
/// which pixels were drawn (vs skipped/transparent).
struct ScalarLayer {
    x1: u16,
    y1: u16,
    width: u32,
    height: u32,
    value: Vec<u8>,
    covered: Vec<bool>,
}

/// Decode a BC4 mask layer (damage / player-colour). These carry only a 2-byte
/// header and reuse the main layer's geometry (`main`), so the command array
/// starts 2 bytes after the content-length prefix.
fn decode_mask_layer(data: &[u8], off: usize, main: &LayerGeom) -> Option<ScalarLayer> {
    // 2-byte header: flag1, unknown.
    let commands_at = off + 4 + 2;
    let (x1, y1, width, height) = (main.x1, main.y1, main.width, main.height);
    let n = (width as usize) * (height as usize);
    let mut layer = ScalarLayer {
        x1,
        y1,
        width,
        height,
        value: vec![0; n],
        covered: vec![false; n],
    };
    if width == 0 || height == 0 {
        return Some(layer);
    }

    let bw = width.div_ceil(4);
    let bh = height.div_ceil(4);
    let cmd_count = le_u16(data.get(commands_at..commands_at + 2)?, 0) as usize;
    let cmds_start = commands_at + 2;
    let blocks_start = cmds_start + cmd_count * 2;

    let mut block_at = blocks_start;
    let mut p: u32 = 0;
    let total_blocks = bw * bh;
    for c in 0..cmd_count {
        let skip = *data.get(cmds_start + c * 2)? as u32;
        let draw = *data.get(cmds_start + c * 2 + 1)? as u32;
        p += skip;
        for _ in 0..draw {
            if p >= total_blocks {
                break;
            }
            let block: &[u8; 8] = data.get(block_at..block_at + 8)?.try_into().ok()?;
            block_at += 8;
            let px = crate::dxt::decode_bc4(block);
            place_block_scalar(&mut layer, &px, (p % bw) * 4, (p / bw) * 4);
            p += 1;
        }
    }
    Some(layer)
}

/// Decode a BC4 shadow layer. Unlike the masks, shadow carries a full 10-byte
/// header with its own geometry (like the main/shadow layers).
fn decode_shadow_layer(data: &[u8], off: usize) -> Option<ScalarLayer> {
    let g = read_geom(data, off)?;
    let n = (g.width as usize) * (g.height as usize);
    let mut layer = ScalarLayer {
        x1: g.x1,
        y1: g.y1,
        width: g.width,
        height: g.height,
        value: vec![0; n],
        covered: vec![false; n],
    };
    if g.width == 0 || g.height == 0 {
        return Some(layer);
    }
    let bw = g.width.div_ceil(4);
    let bh = g.height.div_ceil(4);
    let cmd_count = le_u16(data.get(g.commands_at..g.commands_at + 2)?, 0) as usize;
    let cmds_start = g.commands_at + 2;
    let blocks_start = cmds_start + cmd_count * 2;
    let mut block_at = blocks_start;
    let mut p: u32 = 0;
    let total_blocks = bw * bh;
    for c in 0..cmd_count {
        let skip = *data.get(cmds_start + c * 2)? as u32;
        let draw = *data.get(cmds_start + c * 2 + 1)? as u32;
        p += skip;
        for _ in 0..draw {
            if p >= total_blocks {
                break;
            }
            let block: &[u8; 8] = data.get(block_at..block_at + 8)?.try_into().ok()?;
            block_at += 8;
            let px = crate::dxt::decode_bc4(block);
            place_block_scalar(&mut layer, &px, (p % bw) * 4, (p / bw) * 4);
            p += 1;
        }
    }
    Some(layer)
}

/// Composite a shadow onto the (so far transparent) canvas as semi-transparent
/// black, using the BC4 value as the shadow's alpha.
fn composite_shadow(canvas: &mut Image, shadow: &ScalarLayer) {
    for y in 0..shadow.height {
        for x in 0..shadow.width {
            let so = (y * shadow.width + x) as usize;
            if !shadow.covered[so] || shadow.value[so] == 0 {
                continue;
            }
            let cx = u32::from(shadow.x1) + x;
            let cy = u32::from(shadow.y1) + y;
            if cx >= canvas.width || cy >= canvas.height {
                continue;
            }
            let co = ((cy * canvas.width + cx) * 4) as usize;
            // Only where nothing has been drawn yet; shadow is the backmost layer.
            if canvas.rgba[co + 3] == 0 {
                canvas.rgba[co..co + 4].copy_from_slice(&[0, 0, 0, shadow.value[so]]);
            }
        }
    }
}

fn place_block_scalar(layer: &mut ScalarLayer, block: &crate::dxt::ScalarBlock, bx: u32, by: u32) {
    for (i, &v) in block.iter().enumerate() {
        let x = bx + (i as u32 % 4);
        let y = by + (i as u32 / 4);
        if x >= layer.width || y >= layer.height {
            continue;
        }
        let o = (y * layer.width + x) as usize;
        layer.value[o] = v;
        layer.covered[o] = true;
    }
}

/// Recolour the canvas pixels covered by the player-colour mask to the ramp
/// colour at each pixel's mask value, keeping the main layer's alpha.
fn apply_player_color(canvas: &mut Image, mask: &ScalarLayer, palette: &crate::palette::Palette) {
    for y in 0..mask.height {
        for x in 0..mask.width {
            let mo = (y * mask.width + x) as usize;
            if !mask.covered[mo] {
                continue;
            }
            let cx = u32::from(mask.x1) + x;
            let cy = u32::from(mask.y1) + y;
            if cx >= canvas.width || cy >= canvas.height {
                continue;
            }
            let co = ((cy * canvas.width + cx) * 4) as usize;
            // Only recolour where the sprite is actually drawn.
            if canvas.rgba[co + 3] == 0 {
                continue;
            }
            let rgb = palette.get(mask.value[mo]);
            canvas.rgba[co] = rgb[0];
            canvas.rgba[co + 1] = rgb[1];
            canvas.rgba[co + 2] = rgb[2];
        }
    }
}

/// Write a decoded 4×4 RGBA block into `image` at pixel (`bx`,`by`), clipping to
/// the image bounds (edge blocks may be partial).
fn place_block_rgba(image: &mut Image, block: &crate::dxt::RgbaBlock, bx: u32, by: u32) {
    for (i, px) in block.iter().enumerate() {
        let x = bx + (i as u32 % 4);
        let y = by + (i as u32 / 4);
        if x >= image.width || y >= image.height {
            continue;
        }
        let o = ((y * image.width + x) * 4) as usize;
        image.rgba[o..o + 4].copy_from_slice(px);
    }
}

/// Composite a placed layer onto the canvas (source-over is unnecessary here —
/// the main layer is the base — so this is a straight copy of opaque pixels).
fn blit(canvas: &mut Image, layer: &PlacedLayer) {
    for y in 0..layer.image.height {
        for x in 0..layer.image.width {
            let cx = u32::from(layer.x1) + x;
            let cy = u32::from(layer.y1) + y;
            if cx >= canvas.width || cy >= canvas.height {
                continue;
            }
            let so = ((y * layer.image.width + x) * 4) as usize;
            if layer.image.rgba[so + 3] == 0 {
                continue;
            }
            let co = ((cy * canvas.width + cx) * 4) as usize;
            canvas.rgba[co..co + 4].copy_from_slice(&layer.image.rgba[so..so + 4]);
        }
    }
}

fn le_u16(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}
fn le_i16(d: &[u8], at: usize) -> i16 {
    i16::from_le_bytes([d[at], d[at + 1]])
}
fn le_u32(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layer spec: (presence bit, raw content payload).
    type LayerSpec<'a> = (u8, &'a [u8]);
    /// A frame spec: width, height, hotspot x/y, frame_type, index, layers.
    type FrameSpec<'a> = (u16, u16, i16, i16, u8, u16, &'a [LayerSpec<'a>]);

    /// Build an SLD with the given frames; each layer payload is given as raw
    /// content bytes (the length prefix and padding are added here).
    fn build(version: u16, frames: &[FrameSpec<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(SIGNATURE);
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&(frames.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0u8; 8]); // three unknown fields

        for (w, h, hx, hy, ftype, idx, layers) in frames {
            out.extend_from_slice(&w.to_le_bytes());
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&hx.to_le_bytes());
            out.extend_from_slice(&hy.to_le_bytes());
            out.push(*ftype);
            out.push(0); // unknown
            out.extend_from_slice(&idx.to_le_bytes());
            for (_bit, payload) in *layers {
                // content_length counts the 4-byte prefix plus payload.
                let content_length = 4 + payload.len() as u32;
                out.extend_from_slice(&content_length.to_le_bytes());
                out.extend_from_slice(payload);
                // pad to a multiple of 4
                let pad = (4 - (content_length as usize % 4)) % 4;
                out.extend(std::iter::repeat_n(0u8, pad));
            }
        }
        out
    }

    #[test]
    fn parses_header_and_frame_geometry() {
        // One frame, type 0x03 = main + shadow.
        let sld = build(4, &[(200, 200, 100, 100, 0x03, 5, &[(0x01, &[1, 2, 3]), (0x02, &[9, 9])])]);
        let parsed = Sld::parse(&sld).expect("parses");
        assert_eq!(parsed.version, 4);
        assert_eq!(parsed.frames.len(), 1);
        let f = &parsed.frames[0];
        assert_eq!((f.width, f.height), (200, 200));
        assert_eq!((f.hotspot_x, f.hotspot_y), (100, 100));
        assert_eq!(f.index, 5);
        assert_eq!(f.layers.len(), 2);
        assert_eq!(f.layers[0].kind, LayerKind::Main);
        assert_eq!(f.layers[1].kind, LayerKind::Shadow);
    }

    #[test]
    fn layer_ranges_are_padded_to_multiple_of_four() {
        // 3-byte payload → content_length 7 → padded to 8.
        let sld = build(4, &[(1, 1, 0, 0, 0x01, 0, &[(0x01, &[1, 2, 3])])]);
        let parsed = Sld::parse(&sld).expect("parses");
        let r = &parsed.frames[0].layers[0].data_range;
        assert_eq!(r.len(), 8);
    }

    #[test]
    fn empty_frame_has_no_layers() {
        let sld = build(4, &[(10, 10, 0, 0, 0x00, 0, &[])]);
        let parsed = Sld::parse(&sld).expect("parses");
        assert_eq!(parsed.frames[0].layers.len(), 0);
    }

    #[test]
    fn all_five_layers() {
        let sld = build(4, &[(1, 1, 0, 0, 0x1f, 0, &[
            (0x01, &[0; 4]),
            (0x02, &[0; 4]),
            (0x04, &[0; 4]),
            (0x08, &[0; 4]),
            (0x10, &[0; 4]),
        ])]);
        let parsed = Sld::parse(&sld).expect("parses");
        let kinds: Vec<_> = parsed.frames[0].layers.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, vec![
            LayerKind::Main,
            LayerKind::Shadow,
            LayerKind::Unknown,
            LayerKind::DamageMask,
            LayerKind::PlayerColorMask,
        ]);
    }

    #[test]
    fn rejects_bad_signature() {
        assert_eq!(Sld::parse(b"NOPE............").unwrap_err(), Error::BadSignature);
        assert_eq!(Sld::parse(&[]).unwrap_err(), Error::BadSignature);
    }

    #[test]
    fn rejects_trailing_data() {
        let mut sld = build(4, &[(1, 1, 0, 0, 0x01, 0, &[(0x01, &[0; 4])])]);
        sld.extend_from_slice(&[0xff; 4]);
        assert!(matches!(Sld::parse(&sld), Err(Error::TrailingData { .. })));
    }

    #[test]
    fn decodes_a_main_layer_into_canvas() {
        // Build a 1-frame, 4×4 canvas with a single main layer containing one
        // opaque BC1 block (color0 > color1 → fully opaque).
        let bc1 = [0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]; // white, all index 0
        let mut layer_payload = Vec::new();
        // layer header: x1,y1,x2,y2,flag1,unknown
        layer_payload.extend_from_slice(&0u16.to_le_bytes()); // x1
        layer_payload.extend_from_slice(&0u16.to_le_bytes()); // y1
        layer_payload.extend_from_slice(&4u16.to_le_bytes()); // x2
        layer_payload.extend_from_slice(&4u16.to_le_bytes()); // y2
        layer_payload.push(0); // flag1
        layer_payload.push(0); // unknown
        layer_payload.extend_from_slice(&1u16.to_le_bytes()); // command_array_length = 1
        layer_payload.push(0); // skip 0
        layer_payload.push(1); // draw 1
        layer_payload.extend_from_slice(&bc1); // the block

        let sld = build(4, &[(4, 4, 0, 0, 0x01, 0, &[(0x01, &layer_payload)])]);
        let parsed = Sld::parse(&sld).expect("parses");
        let img = parsed.decode_frame(&sld, 0).expect("decodes");
        assert_eq!((img.width, img.height), (4, 4));
        // Every pixel should be opaque white (index 0 = color0 = 0xFFFF).
        assert!((img.opaque_fraction() - 1.0).abs() < 1e-9);
        assert_eq!(&img.rgba[0..4], &[255, 255, 255, 255]);
    }

    #[test]
    fn skip_leaves_transparent_blocks() {
        // 8×4 canvas (2×1 blocks); skip 1, draw 1 → left block transparent,
        // right block opaque.
        let bc1 = [0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
        let mut p = Vec::new();
        p.extend_from_slice(&0u16.to_le_bytes());
        p.extend_from_slice(&0u16.to_le_bytes());
        p.extend_from_slice(&8u16.to_le_bytes()); // x2 = 8
        p.extend_from_slice(&4u16.to_le_bytes()); // y2 = 4
        p.push(0);
        p.push(0);
        p.extend_from_slice(&1u16.to_le_bytes()); // 1 command
        p.push(1); // skip 1
        p.push(1); // draw 1
        p.extend_from_slice(&bc1);

        let sld = build(4, &[(8, 4, 0, 0, 0x01, 0, &[(0x01, &p)])]);
        let parsed = Sld::parse(&sld).expect("parses");
        let img = parsed.decode_frame(&sld, 0).expect("decodes");
        // Left 4×4 transparent, right 4×4 opaque → half opaque.
        assert!((img.opaque_fraction() - 0.5).abs() < 1e-9);
        assert_eq!(&img.rgba[0..4], &[0, 0, 0, 0]); // top-left transparent
        assert_eq!(&img.rgba[16..20], &[255, 255, 255, 255]); // pixel (4,0) opaque
    }

    #[test]
    fn player_color_mask_recolors_main_pixels() {
        use crate::palette::Palette;

        // Main layer: 4×4, one opaque white BC1 block.
        let bc1 = [0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
        let mut main = Vec::new();
        for v in [0u16, 0, 4, 4] {
            main.extend_from_slice(&v.to_le_bytes()); // x1,y1,x2,y2
        }
        main.push(0); // flag1
        main.push(0); // unknown
        main.extend_from_slice(&1u16.to_le_bytes()); // 1 command
        main.push(0); // skip
        main.push(1); // draw
        main.extend_from_slice(&bc1);

        // Player-colour mask: 2-byte header, one BC4 block of constant value 100.
        let bc4 = [100u8, 100, 0, 0, 0, 0, 0, 0]; // all indices 0 → value 100
        let mut mask = Vec::new();
        mask.push(0); // flag1
        mask.push(0); // unknown
        mask.extend_from_slice(&1u16.to_le_bytes()); // 1 command
        mask.push(0); // skip
        mask.push(1); // draw
        mask.extend_from_slice(&bc4);

        // frame_type 0x11 = main (0x01) + playercolor (0x10).
        let sld = build(4, &[(4, 4, 0, 0, 0x11, 0, &[(0x01, &main), (0x10, &mask)])]);
        let parsed = Sld::parse(&sld).expect("parses");

        // Palette where index 100 is a distinctive colour.
        let mut pal_text = String::from("JASC-PAL\n0100\n256\n");
        for i in 0..256 {
            if i == 100 {
                pal_text.push_str("10 20 30\n");
            } else {
                pal_text.push_str("0 0 0\n");
            }
        }
        let palette = Palette::parse(&pal_text).expect("palette");

        let img = parsed.decode_frame_with_player(&sld, 0, &palette).expect("decodes");
        // The white main pixels under the mask become the palette colour.
        assert_eq!(&img.rgba[0..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn frame_without_main_layer_errors() {
        let sld = build(4, &[(4, 4, 0, 0, 0x02, 0, &[(0x02, &[0u8; 4])])]); // shadow only
        let parsed = Sld::parse(&sld).expect("parses");
        assert!(matches!(parsed.decode_frame(&sld, 0), Err(DecodeError::NoMainLayer(0))));
    }

    #[test]
    fn detects_truncated_frame_header() {
        // Claim 2 frames but only supply one.
        let mut sld = build(4, &[(1, 1, 0, 0, 0x01, 0, &[(0x01, &[0; 4])])]);
        sld[6..8].copy_from_slice(&2u16.to_le_bytes());
        assert!(matches!(Sld::parse(&sld), Err(Error::Truncated { .. })));
    }
}
