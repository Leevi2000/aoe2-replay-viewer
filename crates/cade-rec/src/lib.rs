//! Parser for Age of Empires II: Definitive Edition recorded games
//! (`.aoe2record`).
//!
//! A rec is a DEFLATE-compressed header (initial game state) followed by a flat
//! stream of operations (every player command, time sync, chat line, and camera
//! move). This crate splits the container ([`container`]) and iterates the
//! operation body ([`body`]); [`Replay`] ties them together and derives a
//! [`Summary`].
//!
//! Scope: the operation body is fully parsed and validated against a 167-file
//! corpus. The header's internal structure (player names, civs, map) is a large
//! version-sensitive format not yet decoded — [`Replay::version`] exposes its
//! version string, and the rest is left as raw bytes for a later pass.

#![forbid(unsafe_code)]

pub mod action;
pub mod analysis;
pub mod body;
pub mod command;
pub mod container;
pub mod names;
pub mod postgame;

use body::{Body, Operation};
use container::Container;

#[derive(Debug)]
pub enum Error {
    Container(container::Error),
    Body(body::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Container(e) => write!(f, "container: {e}"),
            Self::Body(e) => write!(f, "body: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<container::Error> for Error {
    fn from(e: container::Error) -> Self {
        Self::Container(e)
    }
}

/// A parsed recorded game. Holds the decompressed header and a summary of the
/// operation body. Borrows nothing — safe to keep after the input is dropped.
#[derive(Debug)]
pub struct Replay {
    header: Vec<u8>,
    body: Vec<u8>,
    summary: Summary,
}

/// Derived facts about a replay, all sourced from the operation body.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Game duration in milliseconds, summed from sync increments. This is
    /// in-game time, which matches the clock the game itself shows.
    pub duration_ms: u64,
    /// Total player/AI commands.
    pub action_count: u64,
    /// Time-sync operations (the simulation tick count).
    pub sync_count: u64,
    /// Periodic checksum syncs (a subset of `sync_count`).
    pub checksum_count: u64,
    /// Camera-move operations.
    pub viewlock_count: u64,
    /// Chat lines, decoded lossily to strings (usually small JSON objects).
    pub chat: Vec<String>,
    /// Count of each action id seen, sorted by id. The meaning of each id is a
    /// job for a higher layer; this is the raw command-type histogram.
    pub action_histogram: Vec<(u8, u64)>,
    /// The op id that began the postgame/saved-chapter tail, if the body had one.
    pub tail_op: Option<u32>,
    /// Parsed postgame block (duration, leaderboard ratings), when the tail was
    /// a postgame block (op 6) and decoded.
    pub postgame: Option<postgame::Postgame>,
    /// True when the body ended before any gameplay was recorded — an aborted
    /// game (dropped at the load screen). The header is still valid; there is
    /// simply nothing to analyse.
    pub aborted: bool,
}

impl Summary {
    pub fn duration_secs(&self) -> f64 {
        self.duration_ms as f64 / 1000.0
    }

    /// Overall actions per minute across all players.
    ///
    /// This is not per-player APM — splitting by player needs command-body
    /// decoding, which is a later pass. It is still a useful aggregate and is
    /// honest about what it measures.
    pub fn actions_per_minute(&self) -> f64 {
        let minutes = self.duration_ms as f64 / 60_000.0;
        if minutes > 0.0 { self.action_count as f64 / minutes } else { 0.0 }
    }
}

impl Replay {
    /// Parse a whole `.aoe2record` from memory.
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let container = Container::split(data)?;
        let body = data[container.body_start..].to_vec();
        let summary = summarise(&body).map_err(Error::Body)?;
        Ok(Self { header: container.header, body, summary })
    }

    /// Run the per-player / timeline analysis over the operation body.
    ///
    /// Separate from [`Replay::summary`] because it is heavier (it decodes every
    /// command body) and not every caller needs it.
    pub fn analyze(&self) -> Result<analysis::Analysis, body::Error> {
        analysis::analyze(&self.body)
    }

    /// The raw operation body (from `header_len` to EOF).
    pub fn body_bytes(&self) -> &[u8] {
        &self.body
    }

    /// The save-version string, e.g. `"VER 9.4"`.
    pub fn version(&self) -> Option<&str> {
        let raw = self.header.get(..8)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        std::str::from_utf8(&raw[..end]).ok().map(str::trim)
    }

    /// The decompressed header bytes (version string, then the undecoded game
    /// setup). Exposed so a later header-parsing pass can build on it.
    pub fn header_bytes(&self) -> &[u8] {
        &self.header
    }

    pub fn summary(&self) -> &Summary {
        &self.summary
    }
}

fn summarise(body_bytes: &[u8]) -> Result<Summary, body::Error> {
    let mut s = Summary::default();
    let mut hist = [0u64; 256];

    for op in Body::new(body_bytes) {
        let op = match op {
            Ok(op) => op,
            Err(body::Error::Truncated { .. }) if s.sync_count == 0 && s.action_count == 0 => {
                // The body ran out inside its very first operation before any
                // gameplay — an aborted game. Report it as empty, not an error;
                // the alternative (a mid-game truncation) would have parsed many
                // syncs/actions first and so falls through to the `?` below.
                s.aborted = true;
                break;
            }
            Err(e) => return Err(e),
        };
        match op {
            Operation::Sync { increment, checksum } => {
                s.duration_ms += u64::from(increment);
                s.sync_count += 1;
                if checksum.is_some() {
                    s.checksum_count += 1;
                }
            }
            Operation::Action { action_id, .. } => {
                s.action_count += 1;
                hist[action_id as usize] += 1;
            }
            Operation::Viewlock { .. } => s.viewlock_count += 1,
            Operation::Chat(msg) => s.chat.push(String::from_utf8_lossy(msg).into_owned()),
            Operation::Start => {}
            Operation::Tail { op_id, rest } => {
                s.tail_op = Some(op_id);
                // op 6 is the postgame block; `rest` starts with the op id, so
                // the block proper begins 4 bytes in.
                if op_id == 6 {
                    s.postgame = rest.get(4..).and_then(postgame::parse);
                }
                break;
            }
        }
    }

    s.action_histogram = hist
        .iter()
        .enumerate()
        .filter(|&(_, &n)| n > 0)
        .map(|(id, &n)| (id as u8, n))
        .collect();
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write as _;

    /// Assemble a minimal but structurally valid rec.
    fn make_rec(body: &[u8]) -> Vec<u8> {
        let header = b"VER 9.4\0dummy header payload";
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(header).unwrap();
        let compressed = enc.finish().unwrap();
        let header_len = (8 + compressed.len()) as u32;

        let mut out = Vec::new();
        out.extend_from_slice(&header_len.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&compressed);
        out.extend_from_slice(body);
        out
    }

    fn body_with(ops: &[Op]) -> Vec<u8> {
        let mut v = Vec::new();
        for op in ops {
            match op {
                Op::SyncPlain(inc) => {
                    // op + increment only; the following op's id serves as the
                    // non-zero marker the parser peeks.
                    v.extend_from_slice(&2u32.to_le_bytes());
                    v.extend_from_slice(&inc.to_le_bytes());
                }
                Op::Action(id) => {
                    v.extend_from_slice(&1u32.to_le_bytes());
                    v.extend_from_slice(&1u32.to_le_bytes()); // len = 1 (just the id)
                    v.push(*id);
                    v.extend_from_slice(&0u32.to_le_bytes()); // sequence
                }
                Op::Tail => {
                    v.extend_from_slice(&6u32.to_le_bytes());
                    v.extend_from_slice(&[0u8; 8]);
                }
            }
        }
        v
    }

    enum Op {
        SyncPlain(u32),
        Action(u8),
        Tail,
    }

    #[test]
    fn parses_version_and_summary() {
        let body = body_with(&[
            Op::SyncPlain(1000), // next op = action
            Op::Action(0x67),
            Op::SyncPlain(2000),
            Op::Action(0x67),
            Op::Action(0x2b),
            Op::Tail,
        ]);
        let rec = make_rec(&body);
        let r = Replay::parse(&rec).expect("parses");

        assert_eq!(r.version(), Some("VER 9.4"));
        let s = r.summary();
        assert_eq!(s.duration_ms, 3000);
        assert_eq!(s.action_count, 3);
        assert_eq!(s.sync_count, 2);
        assert_eq!(s.tail_op, Some(6));
        assert_eq!(s.action_histogram, vec![(0x2b, 1), (0x67, 2)]);
    }

    #[test]
    fn apm_uses_in_game_duration() {
        // 2 actions over 60_000 ms = 2.0 APM.
        let body = body_with(&[
            Op::SyncPlain(60_000),
            Op::Action(1),
            Op::Action(1),
            Op::Tail,
        ]);
        let r = Replay::parse(&make_rec(&body)).expect("parses");
        assert!((r.summary().actions_per_minute() - 2.0).abs() < 1e-9);
        assert!((r.summary().duration_secs() - 60.0).abs() < 1e-9);
    }

    #[test]
    fn aborted_game_parses_as_empty_not_error() {
        // A body holding only a truncated START (op 5 + a few bytes, no more) —
        // the game was dropped at the load screen.
        let mut body = Vec::new();
        body.extend_from_slice(&5u32.to_le_bytes());
        body.extend_from_slice(&[0u8; 12]); // fewer than START's 36 payload bytes
        let r = Replay::parse(&make_rec(&body)).expect("parses despite abort");
        let s = r.summary();
        assert!(s.aborted);
        assert_eq!(s.action_count, 0);
        assert_eq!(s.duration_ms, 0);
    }

    #[test]
    fn mid_game_truncation_still_errors() {
        // Real gameplay (a sync) followed by a truncated action must error, not
        // be mistaken for an abort.
        let mut body = Vec::new();
        body.extend_from_slice(&2u32.to_le_bytes()); // sync
        body.extend_from_slice(&100u32.to_le_bytes()); // increment
        body.extend_from_slice(&1u32.to_le_bytes()); // marker = action op id (next)
        body.extend_from_slice(&1u32.to_le_bytes()); // action op id
        body.extend_from_slice(&50u32.to_le_bytes()); // claims 50 bytes, absent
        assert!(Replay::parse(&make_rec(&body)).is_err());
    }

    #[test]
    fn apm_is_zero_for_zero_duration() {
        let body = body_with(&[Op::Action(1), Op::Tail]);
        let r = Replay::parse(&make_rec(&body)).expect("parses");
        assert_eq!(r.summary().actions_per_minute(), 0.0);
    }
}
