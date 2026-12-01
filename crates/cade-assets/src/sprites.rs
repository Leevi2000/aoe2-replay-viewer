//! Unit/building id → sprite file mapping.
//!
//! Maps a game unit id (as used in replay commands, e.g. 83 = Villager) to the
//! base name of its standing-graphic `.sld` sprite. Generated from the genie
//! data: `Unit.StandingGraphic` → `Graphic.FileName`, filtered to graphics that
//! exist as `.sld` files. See `data/README.md`.
//!
//! The value is a base name; append `.sld` (and look under
//! `resources/_common/drs/graphics/`). Both `_x1` (standard) and `_x2`
//! (high-res) variants exist on disk — the table stores the name as the dat
//! records it (normally `_x1`).

use std::collections::HashMap;
use std::sync::OnceLock;

const UNIT_SPRITES_TSV: &str = include_str!("../data/unit_sprites.tsv");

fn table() -> &'static HashMap<u32, &'static str> {
    static M: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    M.get_or_init(|| {
        UNIT_SPRITES_TSV
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .filter_map(|l| {
                let (id, file) = l.split_once('\t')?;
                Some((id.trim().parse().ok()?, file))
            })
            .collect()
    })
}

/// The standing-graphic sprite base name for a unit/building id, or `None` if
/// the unit has no drawable standing sprite (projectiles, abstract units, …).
pub fn unit_sprite(id: i16) -> Option<&'static str> {
    u32::try_from(id).ok().and_then(|id| table().get(&id).copied())
}

/// The sprite file name (`<base>.sld`) for a unit id.
pub fn unit_sprite_file(id: i16) -> Option<String> {
    unit_sprite(id).map(|base| format!("{base}.sld"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_units_map_to_expected_sprites() {
        assert_eq!(unit_sprite(83), Some("u_vil_male_villager_idleA_x1"));
        assert_eq!(unit_sprite(70), Some("b_dark_house_age1_x1"));
        assert_eq!(unit_sprite(12), Some("b_dark_barracks_age1_x1"));
        assert_eq!(unit_sprite_file(83).as_deref(), Some("u_vil_male_villager_idleA_x1.sld"));
    }

    #[test]
    fn units_without_sprites_are_none() {
        assert_eq!(unit_sprite(-1), None);
        assert_eq!(unit_sprite(30000), None);
    }

    #[test]
    fn table_is_substantial() {
        assert!(table().len() > 2000, "table: {}", table().len());
    }
}
