//! Human-readable names for unit/building and technology ids.
//!
//! The tables in `data/*.tsv` are generated from the game's genie data
//! (`empires2_x2_p1_TO_MODIFY.dat`, VER 8.9) by resolving each entry's
//! `LanguageDLLName` string id against the localised strings file
//! (`key-value-strings-utf8.txt`). See `data/README.md` for the exact
//! procedure. They are embedded at build time, so lookups need no game files
//! at runtime.
//!
//! Build-specificity: ids are stable across AoE2:DE patches in practice, but
//! the tables reflect the build they were generated from. Regenerate on a game
//! update if a new unit/tech is missing.
//!
//! Note on ages: the genie *internal* names for the age-up researches are
//! legacy and shifted by one age (tech 101's internal name is "Middle Age"),
//! but the `LanguageDLLName` strings used here are correct — tech 101 resolves
//! to "Feudal Age", 102 to "Castle Age", 103 to "Imperial Age", matching the
//! timing-derived mapping in [`crate::command::age_of_tech`].

use std::collections::HashMap;
use std::sync::OnceLock;

const UNIT_TSV: &str = include_str!("../data/unit_names.tsv");
const TECH_TSV: &str = include_str!("../data/tech_names.tsv");

fn parse(tsv: &'static str) -> HashMap<u32, &'static str> {
    tsv.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .filter_map(|l| {
            let (id, name) = l.split_once('\t')?;
            Some((id.trim().parse().ok()?, name))
        })
        .collect()
}

fn units() -> &'static HashMap<u32, &'static str> {
    static M: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    M.get_or_init(|| parse(UNIT_TSV))
}

fn techs() -> &'static HashMap<u32, &'static str> {
    static M: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    M.get_or_init(|| parse(TECH_TSV))
}

/// Display name for a unit/building id, or `None` if unknown.
pub fn unit(id: i16) -> Option<&'static str> {
    u32::try_from(id).ok().and_then(|id| units().get(&id).copied())
}

/// Display name for a technology (research) id, or `None` if unknown.
pub fn tech(id: i16) -> Option<&'static str> {
    u32::try_from(id).ok().and_then(|id| techs().get(&id).copied())
}

/// A unit name with the numeric id appended when known, else `unit N`. Handy
/// for display where the id is still worth keeping visible.
pub fn unit_label(id: i16) -> String {
    match unit(id) {
        Some(name) => format!("{name} ({id})"),
        None => format!("unit {id}"),
    }
}

/// A technology name with the numeric id appended, else `tech N`.
pub fn tech_label(id: i16) -> String {
    match tech(id) {
        Some(name) => format!("{name} ({id})"),
        None => format!("tech {id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_units_resolve() {
        assert_eq!(unit(83), Some("Villager (Male)"));
        assert_eq!(unit(70), Some("House"));
        assert_eq!(unit(109), Some("Town Center"));
        assert_eq!(unit(562), Some("Lumber Camp"));
    }

    #[test]
    fn known_techs_resolve_with_correct_ages() {
        assert_eq!(tech(22), Some("Loom"));
        // The ages: string-resolved names, not the shifted internal names.
        assert_eq!(tech(101), Some("Feudal Age"));
        assert_eq!(tech(102), Some("Castle Age"));
        assert_eq!(tech(103), Some("Imperial Age"));
    }

    #[test]
    fn unknown_ids_are_none_and_labels_fall_back() {
        assert_eq!(unit(-1), None);
        assert_eq!(tech(30000), None);
        assert_eq!(unit_label(-1), "unit -1");
        assert_eq!(tech_label(30000), "tech 30000");
    }

    #[test]
    fn labels_include_name_and_id() {
        assert_eq!(unit_label(83), "Villager (Male) (83)");
        assert_eq!(tech_label(101), "Feudal Age (101)");
    }

    #[test]
    fn tables_are_substantial() {
        // Guard against an empty/garbled embed.
        assert!(units().len() > 2000, "units: {}", units().len());
        assert!(techs().len() > 1000, "techs: {}", techs().len());
    }
}
