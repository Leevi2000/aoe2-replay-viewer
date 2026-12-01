//! The outer `.aoe2record` container.
//!
//! Layout (Definitive Edition, save version "VER 9.4"), verified against 167
//! real recorded games:
//!
//! ```text
//! offset 0  u32  header_len   — absolute offset where the operation body starts
//! offset 4  u32  (unused here; 0 in standalone recs, a chapter offset in saves)
//! offset 8  ...  raw DEFLATE stream (no zlib wrapper) → the game header
//! header_len .. EOF           — the operation body (see body.rs)
//! ```
//!
//! The decompressed header begins with an 8-byte save-version string such as
//! `VER 9.4\0`. We expose it but do not parse the rest of the header here — that
//! is a large, version-sensitive structure handled separately; the operation
//! body alone carries what the stats need.

use std::io::Read as _;

use flate2::read::DeflateDecoder;

/// Where the raw DEFLATE header stream begins.
const HEADER_STREAM_OFFSET: usize = 8;

/// Upper bound on a sane decompressed header, to turn a corrupt length into a
/// clean error instead of an allocation storm. Real headers are a few MB; a
/// 20-minute game decompressed to ~5 MB in testing.
const MAX_HEADER_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    /// Fewer than the 8 bytes needed to read the prefix.
    TooShort,
    /// `header_len` points outside the file.
    BadHeaderLen { header_len: u32, file_len: usize },
    /// DEFLATE decompression of the header failed.
    Inflate(std::io::Error),
    /// The decompressed header exceeded `MAX_HEADER_BYTES`.
    HeaderTooLarge,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooShort => write!(f, "file shorter than the 8-byte container prefix"),
            Self::BadHeaderLen { header_len, file_len } => {
                write!(f, "header_len {header_len} is outside the {file_len}-byte file")
            }
            Self::Inflate(e) => write!(f, "header decompression failed: {e}"),
            Self::HeaderTooLarge => write!(f, "decompressed header exceeded the size cap"),
        }
    }
}

impl std::error::Error for Error {}

/// A split `.aoe2record`: the decompressed header and the raw operation body.
#[derive(Debug)]
pub struct Container {
    /// Decompressed header bytes (starts with the "VER x.y" string).
    pub header: Vec<u8>,
    /// The operation body, from `header_len` to EOF — borrowed from the input.
    pub body_start: usize,
}

impl Container {
    /// Split `data` into header and body. Returns the decompressed header and
    /// the byte offset where the body begins; the caller keeps `data` alive to
    /// read the body (see [`crate::Replay`]).
    pub fn split(data: &[u8]) -> Result<Self, Error> {
        if data.len() < HEADER_STREAM_OFFSET {
            return Err(Error::TooShort);
        }
        let header_len = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        let body_start = header_len as usize;
        // The body must start at or after the DEFLATE stream and within the file.
        if body_start < HEADER_STREAM_OFFSET || body_start > data.len() {
            return Err(Error::BadHeaderLen { header_len, file_len: data.len() });
        }

        let compressed = &data[HEADER_STREAM_OFFSET..body_start];
        let header = inflate(compressed)?;
        Ok(Self { header, body_start })
    }

    /// The save-version string at the head of the decompressed header, e.g.
    /// `"VER 9.4"`. `None` if the header is too short or not UTF-8.
    pub fn version(&self) -> Option<&str> {
        let raw = self.header.get(..8)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        std::str::from_utf8(&raw[..end]).ok().map(str::trim)
    }
}

fn inflate(compressed: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    DeflateDecoder::new(compressed)
        .take(MAX_HEADER_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(Error::Inflate)?;
    if out.len() as u64 > MAX_HEADER_BYTES {
        return Err(Error::HeaderTooLarge);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write as _;

    fn build(header: &[u8], body: &[u8]) -> Vec<u8> {
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(header).unwrap();
        let compressed = enc.finish().unwrap();
        let header_len = (HEADER_STREAM_OFFSET + compressed.len()) as u32;

        let mut out = Vec::new();
        out.extend_from_slice(&header_len.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&compressed);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn round_trips_header_and_locates_body() {
        let data = build(b"VER 9.4\0rest-of-header", b"\x05\x00\x00\x00BODY");
        let c = Container::split(&data).expect("splits");
        assert_eq!(c.version(), Some("VER 9.4"));
        assert_eq!(&data[c.body_start..], b"\x05\x00\x00\x00BODY");
    }

    #[test]
    fn rejects_short_file() {
        assert!(matches!(Container::split(&[0, 1, 2]), Err(Error::TooShort)));
    }

    #[test]
    fn rejects_header_len_past_eof() {
        let mut data = build(b"VER 9.4\0", b"");
        // Corrupt header_len to point past the file.
        data[0..4].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
        assert!(matches!(Container::split(&data), Err(Error::BadHeaderLen { .. })));
    }

    #[test]
    fn rejects_corrupt_deflate() {
        let mut data = build(b"VER 9.4\0", b"");
        // Flip bytes inside the compressed region.
        for b in &mut data[HEADER_STREAM_OFFSET..] {
            *b ^= 0xff;
        }
        assert!(matches!(Container::split(&data), Err(Error::Inflate(_))));
    }
}
