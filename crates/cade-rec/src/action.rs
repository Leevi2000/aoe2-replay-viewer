//! The action-type enumeration — the first byte of every ACTION operation.
//!
//! Ids and names mirror aoc-mgz's `Action` enum. Unknown ids are preserved via
//! [`ActionType::Unknown`] so the histogram and per-player accounting stay
//! complete even for commands we have not characterised.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionType {
    Order,
    Stop,
    Work,
    Move,
    Create,
    AddAttribute,
    GiveAttribute,
    AiOrder,
    Resign,
    Spectate,
    AddWaypoint,
    Stance,
    Guard,
    Follow,
    Patrol,
    Formation,
    Save,
    GroupMultiWaypoints,
    Chapter,
    DeAttackMove,
    DeRetreat,
    DeAutoscout,
    DeTransform,
    RathaAbility,
    DeMultiGatherpoint,
    AiCommand,
    Make,
    Research,
    Build,
    Game,
    Wall,
    Delete,
    AttackGround,
    Tribute,
    Repair,
    Ungarrison,
    Multiqueue,
    Gate,
    Flare,
    Special,
    Queue,
    GatherPoint,
    Sell,
    Buy,
    DropRelic,
    TownBell,
    BackToWork,
    DeQueue,
    DeTribute,
    Postgame,
    /// Any id not listed above; the raw byte is retained.
    Unknown(u8),
}

impl ActionType {
    pub fn from_id(id: u8) -> Self {
        match id {
            0 => Self::Order,
            1 => Self::Stop,
            2 => Self::Work,
            3 => Self::Move,
            4 => Self::Create,
            5 => Self::AddAttribute,
            6 => Self::GiveAttribute,
            10 => Self::AiOrder,
            11 => Self::Resign,
            15 => Self::Spectate,
            16 => Self::AddWaypoint,
            18 => Self::Stance,
            19 => Self::Guard,
            20 => Self::Follow,
            21 => Self::Patrol,
            23 => Self::Formation,
            27 => Self::Save,
            31 => Self::GroupMultiWaypoints,
            32 => Self::Chapter,
            33 => Self::DeAttackMove,
            35 => Self::DeRetreat,
            38 => Self::DeAutoscout,
            41 => Self::DeTransform,
            43 => Self::RathaAbility,
            45 => Self::DeMultiGatherpoint,
            53 => Self::AiCommand,
            100 => Self::Make,
            101 => Self::Research,
            102 => Self::Build,
            103 => Self::Game,
            105 => Self::Wall,
            106 => Self::Delete,
            107 => Self::AttackGround,
            108 => Self::Tribute,
            110 => Self::Repair,
            111 => Self::Ungarrison,
            112 => Self::Multiqueue,
            114 => Self::Gate,
            115 => Self::Flare,
            117 => Self::Special,
            119 => Self::Queue,
            120 => Self::GatherPoint,
            122 => Self::Sell,
            123 => Self::Buy,
            126 => Self::DropRelic,
            127 => Self::TownBell,
            128 => Self::BackToWork,
            129 => Self::DeQueue,
            196 => Self::DeTribute,
            255 => Self::Postgame,
            other => Self::Unknown(other),
        }
    }

    /// The raw id byte.
    pub fn id(self) -> u8 {
        match self {
            Self::Order => 0,
            Self::Stop => 1,
            Self::Work => 2,
            Self::Move => 3,
            Self::Create => 4,
            Self::AddAttribute => 5,
            Self::GiveAttribute => 6,
            Self::AiOrder => 10,
            Self::Resign => 11,
            Self::Spectate => 15,
            Self::AddWaypoint => 16,
            Self::Stance => 18,
            Self::Guard => 19,
            Self::Follow => 20,
            Self::Patrol => 21,
            Self::Formation => 23,
            Self::Save => 27,
            Self::GroupMultiWaypoints => 31,
            Self::Chapter => 32,
            Self::DeAttackMove => 33,
            Self::DeRetreat => 35,
            Self::DeAutoscout => 38,
            Self::DeTransform => 41,
            Self::RathaAbility => 43,
            Self::DeMultiGatherpoint => 45,
            Self::AiCommand => 53,
            Self::Make => 100,
            Self::Research => 101,
            Self::Build => 102,
            Self::Game => 103,
            Self::Wall => 105,
            Self::Delete => 106,
            Self::AttackGround => 107,
            Self::Tribute => 108,
            Self::Repair => 110,
            Self::Ungarrison => 111,
            Self::Multiqueue => 112,
            Self::Gate => 114,
            Self::Flare => 115,
            Self::Special => 117,
            Self::Queue => 119,
            Self::GatherPoint => 120,
            Self::Sell => 122,
            Self::Buy => 123,
            Self::DropRelic => 126,
            Self::TownBell => 127,
            Self::BackToWork => 128,
            Self::DeQueue => 129,
            Self::DeTribute => 196,
            Self::Postgame => 255,
            Self::Unknown(b) => b,
        }
    }

    /// A short lowercase label for display.
    pub fn name(self) -> &'static str {
        match self {
            Self::Order => "order",
            Self::Stop => "stop",
            Self::Work => "work",
            Self::Move => "move",
            Self::Create => "create",
            Self::AddAttribute => "add_attribute",
            Self::GiveAttribute => "give_attribute",
            Self::AiOrder => "ai_order",
            Self::Resign => "resign",
            Self::Spectate => "spectate",
            Self::AddWaypoint => "add_waypoint",
            Self::Stance => "stance",
            Self::Guard => "guard",
            Self::Follow => "follow",
            Self::Patrol => "patrol",
            Self::Formation => "formation",
            Self::Save => "save",
            Self::GroupMultiWaypoints => "group_multi_waypoints",
            Self::Chapter => "chapter",
            Self::DeAttackMove => "attack_move",
            Self::DeRetreat => "retreat",
            Self::DeAutoscout => "autoscout",
            Self::DeTransform => "transform",
            Self::RathaAbility => "ratha_ability",
            Self::DeMultiGatherpoint => "multi_gatherpoint",
            Self::AiCommand => "ai_command",
            Self::Make => "make",
            Self::Research => "research",
            Self::Build => "build",
            Self::Game => "game",
            Self::Wall => "wall",
            Self::Delete => "delete",
            Self::AttackGround => "attack_ground",
            Self::Tribute => "tribute",
            Self::Repair => "repair",
            Self::Ungarrison => "ungarrison",
            Self::Multiqueue => "multiqueue",
            Self::Gate => "gate",
            Self::Flare => "flare",
            Self::Special => "special",
            Self::Queue => "queue",
            Self::GatherPoint => "gather_point",
            Self::Sell => "sell",
            Self::Buy => "buy",
            Self::DropRelic => "drop_relic",
            Self::TownBell => "town_bell",
            Self::BackToWork => "back_to_work",
            Self::DeQueue => "de_queue",
            Self::DeTribute => "de_tribute",
            Self::Postgame => "postgame",
            Self::Unknown(_) => "unknown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_round_trips() {
        for id in 0u8..=255 {
            let a = ActionType::from_id(id);
            assert_eq!(a.id(), id, "id {id} did not round-trip (got {a:?})");
        }
    }

    #[test]
    fn known_ids_map_as_expected() {
        assert_eq!(ActionType::from_id(3), ActionType::Move);
        assert_eq!(ActionType::from_id(102), ActionType::Build);
        assert_eq!(ActionType::from_id(129), ActionType::DeQueue);
        assert!(matches!(ActionType::from_id(200), ActionType::Unknown(200)));
    }
}
