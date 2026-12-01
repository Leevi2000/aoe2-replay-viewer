//! Decoding of individual action command bodies (Definitive Edition, build
//! >= 71094 — the format every "VER 9.4" rec in the corpus uses).
//!
//! [`body::Operation::Action`](crate::body::Operation::Action) hands us an
//! `action_id` and the command `data` (everything after that id byte). Every
//! DE action body begins with a common 3-byte header:
//!
//! ```text
//! data[0]    i8   player_id   (1..=8; 0 is Gaia)
//! data[1..3] i16  length      (the typed-payload length)
//! data[3..]       the type-specific payload, iff data.len() == length + 3
//! ```
//!
//! The `len == length + 3` test is how aoc-mgz distinguishes the modern DE
//! action layout from older ones; we gate on it too and fall back to
//! [`Command::Other`] (which still carries the player id) when it does not hold
//! or when a payload is shorter than its fields require. The field layouts
//! mirror aoc-mgz's `parse_action_71094`.

use crate::action::ActionType;

/// A decoded command. Only the fields useful for analysis are pulled out; the
/// rest of each payload is intentionally ignored. Unrecognised or
/// short-payload commands become [`Command::Other`] so a stream never fails to
/// decode — the player id is recovered whenever the 3-byte header is present.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Queue a technology at a building. `technology_id` indexes the dat file;
    /// the age-up techs have well-known ids (see [`age_of_tech`]).
    Research { player_id: i8, technology_id: i16 },
    /// Place a building foundation.
    Build { player_id: i8, building_id: u32, x: f32, y: f32 },
    /// Train a single unit at a building.
    Make { player_id: i8, building_id: u16, unit_id: i16 },
    /// Queue `amount` of a unit (the DE batch-train command).
    Queue { player_id: i8, unit_id: i16, amount: i16 },
    /// Market buy/sell.
    Trade { player_id: i8, kind: TradeKind, resource_id: i16, amount: i16 },
    /// Send resources to another player.
    Tribute { player_id: i8, target_player_id: i8, wood: f32, food: f32, gold: f32, stone: f32 },
    /// A player resigned.
    Resign { player_id: i8 },
    /// Any other command. `player_id` is `Some` when the standard header was
    /// present. Kept so APM and per-player accounting still work.
    Other { action: ActionType, player_id: Option<i8> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradeKind {
    Buy,
    Sell,
}

impl Command {
    /// The acting player's id, if known. `None` only for commands with no
    /// standard header (rare control messages).
    pub fn player_id(&self) -> Option<i8> {
        match self {
            Self::Research { player_id, .. }
            | Self::Build { player_id, .. }
            | Self::Make { player_id, .. }
            | Self::Queue { player_id, .. }
            | Self::Trade { player_id, .. }
            | Self::Tribute { player_id, .. }
            | Self::Resign { player_id } => Some(*player_id),
            Self::Other { player_id, .. } => *player_id,
        }
    }

    /// Whether this command counts toward "effective" APM — i.e. it is a
    /// deliberate economic/military/tech decision rather than movement or
    /// camera micro that players issue in bulk.
    ///
    /// This is a convention, not a game-defined quantity: we exclude raw
    /// movement and ordering (`MOVE`, `ORDER`, `STOP`, `GATHER_POINT`,
    /// waypoints, formations, stances, scouting). It is documented so the
    /// number is interpretable rather than magic.
    pub fn is_effective(action: ActionType) -> bool {
        !matches!(
            action,
            ActionType::Move
                | ActionType::Order
                | ActionType::Stop
                | ActionType::GatherPoint
                | ActionType::DeMultiGatherpoint
                | ActionType::AddWaypoint
                | ActionType::GroupMultiWaypoints
                | ActionType::Formation
                | ActionType::Stance
                | ActionType::Guard
                | ActionType::Follow
                | ActionType::Patrol
                | ActionType::AiOrder
                | ActionType::DeAutoscout
        )
    }
}

/// Decode one action body. Always returns a `Command`; malformed or unknown
/// payloads degrade to [`Command::Other`] rather than erroring, because a
/// recorded game legitimately contains action types we have not characterised,
/// and one such action must not abort analysis of the whole replay.
pub fn decode(action_id: u8, data: &[u8]) -> Command {
    let action = ActionType::from_id(action_id);
    let Some((player_id, payload)) = split_header(data) else {
        return Command::Other { action, player_id: None };
    };
    let p = player_id;

    // `r` reads sequentially from the typed payload; any short read falls
    // through to `Command::Other` via the `?`/`unwrap_or` below.
    decode_payload(action, p, payload).unwrap_or(Command::Other { action, player_id: Some(p) })
}

/// Split the common 3-byte header, validating the DE >= 71094 length gate.
fn split_header(data: &[u8]) -> Option<(i8, &[u8])> {
    let player_id = *data.first()? as i8;
    let length = i16::from_le_bytes([*data.get(1)?, *data.get(2)?]);
    // Modern DE layout: the declared length plus the 3-byte header equals the
    // whole body. If it does not, we still return the player id (header is
    // present) but with an empty payload, so callers get APM but not fields.
    if length >= 0 && data.len() == length as usize + 3 {
        Some((player_id, &data[3..]))
    } else {
        Some((player_id, &[]))
    }
}

fn decode_payload(action: ActionType, p: i8, payload: &[u8]) -> Option<Command> {
    let mut r = Reader::new(payload);
    Some(match action {
        ActionType::Research => {
            let _object_id = r.u32()?;
            let _selected = r.i16()?;
            let technology_id = r.i16()?;
            Command::Research { player_id: p, technology_id }
        }
        ActionType::Build => {
            let _selected = r.i16()?;
            r.skip(2)?;
            let x = r.f32()?;
            let y = r.f32()?;
            let building_id = r.u32()?;
            Command::Build { player_id: p, building_id, x, y }
        }
        ActionType::Make => {
            let building_id = r.u16()?;
            r.skip(6)?;
            let unit_id = r.i16()?;
            Command::Make { player_id: p, building_id, unit_id }
        }
        ActionType::DeQueue => {
            let _selected = r.i16()?;
            r.skip(4)?;
            let _building_type = r.i16()?;
            let unit_id = r.i16()?;
            let amount = r.i16()?;
            Command::Queue { player_id: p, unit_id, amount }
        }
        ActionType::Queue => {
            // Older-style queue, still seen: player handled in header; the
            // layout differs enough that we only surface unit/amount loosely.
            let _selected = r.i16()?;
            let unit_id = r.i16()?;
            let amount = r.i16()?;
            Command::Queue { player_id: p, unit_id, amount }
        }
        ActionType::Buy | ActionType::Sell => {
            let resource_id = r.i16()?;
            let amount = r.i16()?;
            let kind = if action == ActionType::Buy { TradeKind::Buy } else { TradeKind::Sell };
            Command::Trade { player_id: p, kind, resource_id, amount }
        }
        ActionType::DeTribute => {
            let wood = r.f32()?;
            let food = r.f32()?;
            let gold = r.f32()?;
            let stone = r.f32()?;
            r.skip(16 + 8)?; // cost[4] + attribute id[4]
            let target_player_id = r.i8()?;
            Command::Tribute { player_id: p, target_player_id, wood, food, gold, stone }
        }
        ActionType::Resign => Command::Resign { player_id: p },
        _ => return Some(Command::Other { action, player_id: Some(p) }),
    })
}

/// A little sequential reader over a byte slice; every method returns `None`
/// on underrun so a truncated payload degrades gracefully.
struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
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
    fn i8(&mut self) -> Option<i8> {
        self.take(1).map(|b| b[0] as i8)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn i16(&mut self) -> Option<i16> {
        self.take(2).map(|b| i16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&mut self) -> Option<f32> {
        self.take(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

/// The age a research command advances to, for the age-up tech ids. `None` for
/// any other technology. Values are the stable AoE2 tech ids.
pub fn age_of_tech(technology_id: i16) -> Option<Age> {
    match technology_id {
        101 => Some(Age::Feudal),
        102 => Some(Age::Castle),
        103 => Some(Age::Imperial),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Age {
    Feudal,
    Castle,
    Imperial,
}

impl Age {
    pub fn name(self) -> &'static str {
        match self {
            Self::Feudal => "Feudal",
            Self::Castle => "Castle",
            Self::Imperial => "Imperial",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Assemble an action body: header (player_id, length) + typed payload. The
    /// length is set so the DE >= 71094 gate passes.
    fn body(player_id: i8, payload: &[u8]) -> Vec<u8> {
        let mut v = vec![player_id as u8];
        v.extend_from_slice(&(payload.len() as i16).to_le_bytes());
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn decodes_research_and_age() {
        // object_id u32, selected i16, technology_id i16 = Castle Age (102)
        let mut payload = Vec::new();
        payload.extend_from_slice(&1234u32.to_le_bytes());
        payload.extend_from_slice(&0i16.to_le_bytes());
        payload.extend_from_slice(&102i16.to_le_bytes());
        let cmd = decode(ActionType::Research.id(), &body(2, &payload));
        assert_eq!(cmd, Command::Research { player_id: 2, technology_id: 102 });
        assert_eq!(age_of_tech(102), Some(Age::Castle));
    }

    #[test]
    fn decodes_build() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&1i16.to_le_bytes()); // selected
        payload.extend_from_slice(&0i16.to_le_bytes()); // 2x pad
        payload.extend_from_slice(&20.0f32.to_le_bytes()); // x
        payload.extend_from_slice(&30.0f32.to_le_bytes()); // y
        payload.extend_from_slice(&70u32.to_le_bytes()); // building_id (house=70)
        let cmd = decode(ActionType::Build.id(), &body(1, &payload));
        assert_eq!(cmd, Command::Build { player_id: 1, building_id: 70, x: 20.0, y: 30.0 });
    }

    #[test]
    fn decodes_queue() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&1i16.to_le_bytes()); // selected
        payload.extend_from_slice(&0u32.to_le_bytes()); // 4x pad
        payload.extend_from_slice(&0i16.to_le_bytes()); // building_type
        payload.extend_from_slice(&83i16.to_le_bytes()); // unit_id (villager=83)
        payload.extend_from_slice(&5i16.to_le_bytes()); // amount
        let cmd = decode(ActionType::DeQueue.id(), &body(3, &payload));
        assert_eq!(cmd, Command::Queue { player_id: 3, unit_id: 83, amount: 5 });
    }

    #[test]
    fn unknown_action_keeps_player_id() {
        // MOVE is not decoded into fields, but the header player id survives.
        let payload = [0u8; 16];
        let cmd = decode(ActionType::Move.id(), &body(4, &payload));
        assert_eq!(cmd, Command::Other { action: ActionType::Move, player_id: Some(4) });
        assert_eq!(cmd.player_id(), Some(4));
    }

    #[test]
    fn short_payload_degrades_to_other_with_player() {
        // Header present, but RESEARCH payload too short for its fields.
        let cmd = decode(ActionType::Research.id(), &body(5, &[0, 0]));
        assert!(matches!(cmd, Command::Other { player_id: Some(5), .. }));
    }

    #[test]
    fn missing_header_is_other_without_player() {
        let cmd = decode(ActionType::Move.id(), &[0x01]); // too short for header
        assert_eq!(cmd, Command::Other { action: ActionType::Move, player_id: None });
    }

    #[test]
    fn effective_apm_excludes_movement() {
        assert!(!Command::is_effective(ActionType::Move));
        assert!(!Command::is_effective(ActionType::Order));
        assert!(Command::is_effective(ActionType::Build));
        assert!(Command::is_effective(ActionType::Research));
    }
}
