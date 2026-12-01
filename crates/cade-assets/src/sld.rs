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
    fn detects_truncated_frame_header() {
        // Claim 2 frames but only supply one.
        let mut sld = build(4, &[(1, 1, 0, 0, 0x01, 0, &[(0x01, &[0; 4])])]);
        sld[6..8].copy_from_slice(&2u16.to_le_bytes());
        assert!(matches!(Sld::parse(&sld), Err(Error::Truncated { .. })));
    }
}
