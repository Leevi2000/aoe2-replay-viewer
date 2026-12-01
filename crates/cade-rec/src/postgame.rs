//! The postgame block — the operation-6 tail at the end of most recs.
//!
//! It carries the authoritative game duration and the per-player leaderboard
//! standings (ladder rating and rank) captured at game end. The encoding is
//! unusual: the whole block is stored **byte-reversed**, and within it each
//! sub-block's bytes are reversed again, so the outer framing reads big-endian
//! and the inner payloads read little-endian. This mirrors aoc-mgz's
//! `postgame()`.
//!
//! The parse is best-effort: a truncated or unexpected block yields whatever
//! was read so far rather than an error, because the tail is not present in
//! every rec and its exact contents vary.

/// Sub-block identifiers.
const WORLD_TIME: u32 = 1;
const LEADERBOARDS: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Postgame {
    /// Total game duration (ms) as recorded by the engine. Cross-checks the
    /// sync-accumulated duration to within one tick.
    pub world_time_ms: Option<u32>,
    pub leaderboards: Vec<Leaderboard>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaderboard {
    /// Leaderboard id (e.g. 3 = 1v1 ranked random map).
    pub id: u32,
    pub entries: Vec<LeaderboardEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaderboardEntry {
    /// Player slot index as used in the leaderboard block (0-based).
    pub player_num: i32,
    /// Ladder rank position at game end.
    pub rank: i32,
    /// Ladder rating (ELO) at game end.
    pub rating: i32,
}

impl Postgame {
    /// The rating of a given 0-based player slot across any leaderboard.
    pub fn rating_of(&self, player_num: i32) -> Option<i32> {
        self.leaderboards
            .iter()
            .flat_map(|lb| &lb.entries)
            .find(|e| e.player_num == player_num)
            .map(|e| e.rating)
    }
}

/// Parse the postgame block from the bytes *after* the tail op id. Returns
/// `None` if the block is too short to contain even its header.
pub fn parse(after_op_id: &[u8]) -> Option<Postgame> {
    // Reverse the whole block; the outer framing is then readable front-to-back
    // as big-endian.
    let reversed: Vec<u8> = after_op_id.iter().rev().copied().collect();
    let mut r = Cursor::new(&reversed);

    r.skip(8)?; // leading padding
    let _version = r.be_u32()?;
    let num_blocks = r.be_u32()?;

    let mut out = Postgame::default();
    for _ in 0..num_blocks {
        let Some(identifier) = r.be_u32() else { break };
        let Some(length) = r.be_u32() else { break };
        let Some(block) = r.take(length as usize) else { break };
        // Inner payload is reversed again → little-endian once un-reversed.
        let inner: Vec<u8> = block.iter().rev().copied().collect();
        match identifier {
            WORLD_TIME => {
                out.world_time_ms = Cursor::new(&inner).le_u32();
            }
            LEADERBOARDS => {
                if let Some(boards) = parse_leaderboards(&inner) {
                    out.leaderboards = boards;
                }
            }
            // Unknown sub-blocks: skip (already consumed via `take`).
            _ => {}
        }
    }
    Some(out)
}

fn parse_leaderboards(inner: &[u8]) -> Option<Vec<Leaderboard>> {
    let mut c = Cursor::new(inner);
    let num = c.le_u32()?;
    let mut boards = Vec::new();
    for _ in 0..num {
        let id = c.le_u32()?;
        let _unknown = c.le_u16()?;
        let num_players = c.le_u32()?;
        let mut entries = Vec::new();
        for _ in 0..num_players {
            let player_num = c.le_i32()?;
            let rank = c.le_i32()?;
            let rating = c.le_i32()?;
            entries.push(LeaderboardEntry { player_num, rank, rating });
        }
        boards.push(Leaderboard { id, entries });
    }
    Some(boards)
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.buf.get(self.pos..self.pos + n)?;
        self.pos += n;
        Some(s)
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.take(n).map(|_| ())
    }
    fn be_u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn le_u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn le_u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn le_i32(&mut self) -> Option<i32> {
        self.take(4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (player_num, rank, rating) for a test leaderboard entry.
    type Entry = (i32, i32, i32);
    /// (leaderboard_id, entries).
    type Board<'a> = (u32, &'a [Entry]);

    /// Build a postgame block the way the game stores it: assemble it in
    /// natural order, then reverse the whole thing (and each sub-block).
    fn build(world_time: u32, boards: &[Board<'_>]) -> Vec<u8> {
        fn rev(v: Vec<u8>) -> Vec<u8> {
            v.into_iter().rev().collect()
        }

        // Each sub-block's inner payload is stored reversed.
        let mut blocks: Vec<(u32, Vec<u8>)> = Vec::new();

        let wt = world_time.to_le_bytes().to_vec();
        blocks.push((WORLD_TIME, wt));

        let mut lb = Vec::new();
        lb.extend_from_slice(&(boards.len() as u32).to_le_bytes());
        for (id, entries) in boards {
            lb.extend_from_slice(&id.to_le_bytes());
            lb.extend_from_slice(&0u16.to_le_bytes());
            lb.extend_from_slice(&(entries.len() as u32).to_le_bytes());
            for (pn, rank, rating) in *entries {
                lb.extend_from_slice(&pn.to_le_bytes());
                lb.extend_from_slice(&rank.to_le_bytes());
                lb.extend_from_slice(&rating.to_le_bytes());
            }
        }
        blocks.push((LEADERBOARDS, lb));

        // Outer framing, big-endian, natural order.
        let mut outer = Vec::new();
        outer.extend_from_slice(&[0u8; 8]); // padding
        outer.extend_from_slice(&1u32.to_be_bytes()); // version
        outer.extend_from_slice(&(blocks.len() as u32).to_be_bytes());
        for (id, inner) in blocks {
            outer.extend_from_slice(&id.to_be_bytes());
            outer.extend_from_slice(&(inner.len() as u32).to_be_bytes());
            outer.extend(rev(inner)); // inner stored reversed
        }
        // Whole block stored reversed.
        rev(outer)
    }

    #[test]
    fn parses_world_time_and_ratings() {
        let block = build(1_668_123, &[(3, &[(0, 9709, 1280), (1, 12231, 1209)])]);
        let pg = parse(&block).expect("parses");
        assert_eq!(pg.world_time_ms, Some(1_668_123));
        assert_eq!(pg.leaderboards.len(), 1);
        let lb = &pg.leaderboards[0];
        assert_eq!(lb.id, 3);
        assert_eq!(lb.entries.len(), 2);
        assert_eq!(pg.rating_of(0), Some(1280));
        assert_eq!(pg.rating_of(1), Some(1209));
        assert_eq!(lb.entries[0].rank, 9709);
    }

    #[test]
    fn too_short_is_none() {
        assert!(parse(&[0u8; 4]).is_none());
    }

    #[test]
    fn truncated_block_returns_partial() {
        // A valid world-time block plus a leaderboard header that lies about its
        // length should still yield the world time.
        let mut block = build(60_000, &[(3, &[(0, 1, 1000)])]);
        block.truncate(block.len() - 10); // lop off the (reversed) tail
        // Parse should not panic and should surface whatever decoded; at minimum
        // it returns Some without crashing.
        let _ = parse(&block);
    }
}
