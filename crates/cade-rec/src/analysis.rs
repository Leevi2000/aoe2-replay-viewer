//! Per-player and timeline analysis, built on the command decoder.
//!
//! A single forward pass over the operation body maintains a running game clock
//! (summing sync increments) and decodes each action, bucketing commands per
//! player and recording the notable economic/military/tech events that make up
//! a build order. Times are in-game milliseconds, matching the game's own clock.

use std::collections::BTreeMap;

use crate::action::ActionType;
use crate::body::{Body, Operation};
use crate::command::{self, Age, Command};

/// Everything derived from the body in analysis form.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Analysis {
    /// Total in-game duration (ms), i.e. the final clock value.
    pub duration_ms: u64,
    /// Per-player stats, ascending by player id. Gaia (0) and spectators are
    /// included only if they issued commands (they normally do not).
    pub players: Vec<PlayerStats>,
    /// Build-order / tech events in chronological order, across all players.
    pub events: Vec<Event>,
    /// Building foundations placed, with map coordinates and time — the basis
    /// for the map view. Chronological.
    pub placements: Vec<Placement>,
}

/// A building placed on the map at a known position and time.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub time_ms: u64,
    pub player_id: i8,
    pub building_id: u32,
    /// Map coordinates (tiles) from the Build command.
    pub x: f32,
    pub y: f32,
}

/// Aggregate command stats for one player.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerStats {
    pub player_id: i8,
    /// Every command issued by this player.
    pub actions: u64,
    /// Commands that count as "effective" (see [`Command::is_effective`]).
    pub effective_actions: u64,
    /// `{Feudal,Castle,Imperial} → first time (ms)` the age-up was queued.
    pub age_up_ms: BTreeMap<&'static str, u64>,
    /// Whether this player resigned, and when (ms).
    pub resigned_ms: Option<u64>,
}

impl PlayerStats {
    fn new(player_id: i8) -> Self {
        Self {
            player_id,
            actions: 0,
            effective_actions: 0,
            age_up_ms: BTreeMap::new(),
            resigned_ms: None,
        }
    }

    /// Actions per minute over the given total duration.
    pub fn apm(&self, duration_ms: u64) -> f64 {
        per_minute(self.actions, duration_ms)
    }

    /// Effective actions per minute — deliberate decisions only.
    pub fn eapm(&self, duration_ms: u64) -> f64 {
        per_minute(self.effective_actions, duration_ms)
    }
}

/// A notable timeline event.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub time_ms: u64,
    pub player_id: i8,
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EventKind {
    /// Advanced (queued the age-up research) to a new age.
    AgeUp(Age),
    /// Researched a non-age technology.
    Research { technology_id: i16 },
    /// Placed a building foundation.
    Build { building_id: u32 },
    /// Trained a single unit.
    Make { unit_id: i16 },
    /// Queued a batch of units.
    Queue { unit_id: i16, amount: i16 },
    /// Resigned.
    Resign,
}

fn per_minute(count: u64, duration_ms: u64) -> f64 {
    let minutes = duration_ms as f64 / 60_000.0;
    if minutes > 0.0 { count as f64 / minutes } else { 0.0 }
}

/// Analyse a replay body. Returns `Err` only on a malformed operation stream;
/// unknown or short commands are handled gracefully and never abort the pass.
pub fn analyze(body_bytes: &[u8]) -> Result<Analysis, crate::body::Error> {
    let mut now_ms: u64 = 0;
    let mut players: BTreeMap<i8, PlayerStats> = BTreeMap::new();
    let mut events: Vec<Event> = Vec::new();
    let mut placements: Vec<Placement> = Vec::new();

    for op in Body::new(body_bytes) {
        let op = match op {
            Ok(op) => op,
            // An aborted-at-load game truncates inside its first operation
            // before any gameplay. Treat it as an empty analysis rather than an
            // error, mirroring `Replay::summary`. A mid-game truncation would
            // have advanced the clock or recorded players first, so this guard
            // does not mask real corruption.
            Err(crate::body::Error::Truncated { .. }) if now_ms == 0 && players.is_empty() => break,
            Err(e) => return Err(e),
        };
        match op {
            Operation::Sync { increment, .. } => now_ms += u64::from(increment),
            Operation::Action { action_id, data, .. } => {
                let action = ActionType::from_id(action_id);
                let cmd = command::decode(action_id, data);

                if let Some(pid) = cmd.player_id() {
                    let stats = players.entry(pid).or_insert_with(|| PlayerStats::new(pid));
                    stats.actions += 1;
                    if Command::is_effective(action) {
                        stats.effective_actions += 1;
                    }
                    record_event(&mut events, &mut players, now_ms, pid, &cmd);
                    if let Command::Build { building_id, x, y, .. } = cmd {
                        placements.push(Placement {
                            time_ms: now_ms,
                            player_id: pid,
                            building_id,
                            x,
                            y,
                        });
                    }
                }
            }
            Operation::Tail { .. } => break,
            Operation::Viewlock { .. } | Operation::Chat(_) | Operation::Start => {}
        }
    }

    Ok(Analysis {
        duration_ms: now_ms,
        players: players.into_values().collect(),
        events,
        placements,
    })
}

fn record_event(
    events: &mut Vec<Event>,
    players: &mut BTreeMap<i8, PlayerStats>,
    now_ms: u64,
    pid: i8,
    cmd: &Command,
) {
    let kind = match cmd {
        Command::Research { technology_id, .. } => match command::age_of_tech(*technology_id) {
            Some(age) => {
                // Record the first time this player queued each age-up.
                if let Some(stats) = players.get_mut(&pid) {
                    stats.age_up_ms.entry(age.name()).or_insert(now_ms);
                }
                EventKind::AgeUp(age)
            }
            None => EventKind::Research { technology_id: *technology_id },
        },
        Command::Build { building_id, .. } => EventKind::Build { building_id: *building_id },
        Command::Make { unit_id, .. } => EventKind::Make { unit_id: *unit_id },
        Command::Queue { unit_id, amount, .. } => {
            EventKind::Queue { unit_id: *unit_id, amount: *amount }
        }
        Command::Resign { .. } => {
            if let Some(stats) = players.get_mut(&pid) {
                stats.resigned_ms.get_or_insert(now_ms);
            }
            EventKind::Resign
        }
        // Trade, Tribute, and Other are counted in APM but are not build-order
        // events, so they produce no timeline entry.
        _ => return,
    };
    events.push(Event { time_ms: now_ms, player_id: pid, kind });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal body builder: interleave syncs (advancing the clock) and actions.
    #[derive(Default)]
    struct B {
        buf: Vec<u8>,
    }
    impl B {
        fn sync(&mut self, inc: u32) -> &mut Self {
            // op=2, increment; marker is the following op id.
            self.buf.extend_from_slice(&2u32.to_le_bytes());
            self.buf.extend_from_slice(&inc.to_le_bytes());
            self
        }
        fn action(&mut self, action: ActionType, player_id: i8, payload: &[u8]) -> &mut Self {
            // ACTION op: op=1, len, action_id, [player_id, len16, payload], seq
            let mut data = vec![player_id as u8];
            data.extend_from_slice(&(payload.len() as i16).to_le_bytes());
            data.extend_from_slice(payload);
            let len = (data.len() + 1) as u32; // +1 for the action id byte
            self.buf.extend_from_slice(&1u32.to_le_bytes());
            self.buf.extend_from_slice(&len.to_le_bytes());
            self.buf.push(action.id());
            self.buf.extend_from_slice(&data);
            self.buf.extend_from_slice(&0u32.to_le_bytes()); // sequence
            self
        }
        fn tail(&mut self) -> &mut Self {
            self.buf.extend_from_slice(&6u32.to_le_bytes());
            self.buf.extend_from_slice(&[0u8; 4]);
            self
        }
    }

    fn research_payload(tech: i16) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_le_bytes()); // object_id
        p.extend_from_slice(&0i16.to_le_bytes()); // selected
        p.extend_from_slice(&tech.to_le_bytes()); // technology_id
        p
    }

    #[test]
    fn per_player_apm_and_timeline() {
        let mut b = B::default();
        // 1 minute passes, then player 1 moves twice and ages up to Feudal,
        // player 2 moves once.
        b.sync(60_000)
            .action(ActionType::Move, 1, &[0; 16])
            .action(ActionType::Move, 1, &[0; 16])
            .action(ActionType::Research, 1, &research_payload(101)) // Feudal
            .action(ActionType::Move, 2, &[0; 16])
            .tail();

        let a = analyze(&b.buf).expect("analyzes");
        assert_eq!(a.duration_ms, 60_000);
        assert_eq!(a.players.len(), 2);

        let p1 = &a.players[0];
        assert_eq!(p1.player_id, 1);
        assert_eq!(p1.actions, 3);
        assert_eq!(p1.effective_actions, 1); // only the research counts
        assert!((p1.apm(a.duration_ms) - 3.0).abs() < 1e-9);
        assert!((p1.eapm(a.duration_ms) - 1.0).abs() < 1e-9);
        assert_eq!(p1.age_up_ms.get("Feudal"), Some(&60_000));

        // One timeline event: the Feudal age-up at 60s.
        assert_eq!(a.events.len(), 1);
        assert_eq!(a.events[0], Event {
            time_ms: 60_000,
            player_id: 1,
            kind: EventKind::AgeUp(Age::Feudal),
        });
    }

    #[test]
    fn records_resign_time() {
        let mut b = B::default();
        b.sync(120_000).action(ActionType::Resign, 2, &[0]).tail();
        let a = analyze(&b.buf).expect("analyzes");
        let p2 = a.players.iter().find(|p| p.player_id == 2).unwrap();
        assert_eq!(p2.resigned_ms, Some(120_000));
    }

    #[test]
    fn events_are_chronological() {
        let mut b = B::default();
        b.sync(10_000)
            .action(ActionType::Build, 1, &{
                let mut p = Vec::new();
                p.extend_from_slice(&1i16.to_le_bytes());
                p.extend_from_slice(&0i16.to_le_bytes());
                p.extend_from_slice(&5.0f32.to_le_bytes());
                p.extend_from_slice(&6.0f32.to_le_bytes());
                p.extend_from_slice(&70u32.to_le_bytes());
                p
            })
            .sync(10_000)
            .action(ActionType::Research, 1, &research_payload(101))
            .tail();
        let a = analyze(&b.buf).expect("analyzes");
        assert_eq!(a.events.len(), 2);
        assert!(a.events[0].time_ms <= a.events[1].time_ms);
        assert!(matches!(a.events[0].kind, EventKind::Build { building_id: 70 }));
        assert!(matches!(a.events[1].kind, EventKind::AgeUp(Age::Feudal)));
    }
}
