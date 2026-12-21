//! Presentation identifiers carried by faction definitions.
//!
//! A faction names the palette and heraldic device its armies are drawn with.
//! These are opaque content IDs: no rule in the core reads them, and the
//! renderer resolves them against its own validated heraldry package. Nothing
//! about allegiance, diplomacy or combat is derived from them.

use std::{collections::BTreeSet, sync::OnceLock};

use serde::Deserialize;

use crate::{BattleSide, TacticalBattle};

const DEFAULT_PRESENTATION: &str = include_str!("../data/faction-presentation.json");

/// The presentation identifiers of one faction.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FactionPresentation {
    pub faction_id: String,
    /// Tinctures for cloth, shields and banners.
    pub palette_id: String,
    /// Heraldic device shown on shields, pennons and unit banners.
    pub heraldry_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FactionPresentationFile {
    schema_version: u32,
    factions: Vec<FactionPresentation>,
}

/// The packaged faction presentation table.
#[must_use]
pub fn faction_presentations() -> &'static [FactionPresentation] {
    static TABLE: OnceLock<Vec<FactionPresentation>> = OnceLock::new();
    TABLE.get_or_init(|| {
        parse_faction_presentations(DEFAULT_PRESENTATION)
            .expect("packaged faction presentation must be valid")
    })
}

/// The presentation identifiers of `faction_id`, if it has any.
#[must_use]
pub fn faction_presentation(faction_id: &str) -> Option<&'static FactionPresentation> {
    faction_presentations()
        .iter()
        .find(|presentation| presentation.faction_id == faction_id)
}

impl TacticalBattle {
    /// The campaign faction fighting on `side`; `None` outside a campaign battle.
    #[must_use]
    pub fn side_faction_id(&self, side: BattleSide) -> Option<&str> {
        self.campaign_seed().map(|seed| match side {
            BattleSide::Attacker => seed.attacker.faction_id.as_str(),
            BattleSide::Defender => seed.defender.faction_id.as_str(),
        })
    }
}

fn parse_faction_presentations(json: &str) -> Result<Vec<FactionPresentation>, String> {
    let file: FactionPresentationFile = serde_json::from_str(json)
        .map_err(|error| format!("invalid faction presentation: {error}"))?;
    if file.schema_version != 1 {
        return Err(format!(
            "unsupported faction presentation schema {}",
            file.schema_version
        ));
    }
    let mut factions = BTreeSet::new();
    let mut heraldry = BTreeSet::new();
    for entry in &file.factions {
        for id in [&entry.faction_id, &entry.palette_id, &entry.heraldry_id] {
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            {
                return Err(format!("invalid faction presentation id '{id}'"));
            }
        }
        if !factions.insert(entry.faction_id.as_str()) {
            return Err(format!(
                "duplicate faction presentation for {}",
                entry.faction_id
            ));
        }
        // Two factions may meet in battle; distinct devices keep them apart
        // without relying on hue alone.
        if !heraldry.insert(entry.heraldry_id.as_str()) {
            return Err(format!(
                "heraldry {} is shared by two factions",
                entry.heraldry_id
            ));
        }
    }
    Ok(file.factions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_starting_faction_has_presentation_ids() {
        for faction in crate::new_campaign().factions {
            let presentation = faction_presentation(&faction.id)
                .unwrap_or_else(|| panic!("{} has no presentation", faction.id));
            assert!(!presentation.palette_id.is_empty());
            assert!(!presentation.heraldry_id.is_empty());
        }
        assert!(faction_presentation("unknown").is_none());
    }

    #[test]
    fn invalid_presentation_tables_are_rejected() {
        let entry = |faction: &str, heraldry: &str| {
            format!(r#"{{"factionId":"{faction}","paletteId":"p","heraldryId":"{heraldry}"}}"#)
        };
        let table = |entries: &[String]| {
            format!(
                r#"{{"schemaVersion":1,"factions":[{}]}}"#,
                entries.join(",")
            )
        };
        assert!(parse_faction_presentations(&table(&[entry("a", "x"), entry("b", "y")])).is_ok());
        assert!(parse_faction_presentations(&table(&[entry("a", "x"), entry("a", "y")])).is_err());
        assert!(parse_faction_presentations(&table(&[entry("a", "x"), entry("b", "x")])).is_err());
        assert!(parse_faction_presentations(&table(&[entry("A", "x")])).is_err());
        assert!(parse_faction_presentations(r#"{"schemaVersion":2,"factions":[]}"#).is_err());
    }
}
