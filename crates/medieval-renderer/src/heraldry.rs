//! The packaged heraldry presentation: faction tinctures and heraldic devices.
//!
//! Core faction definitions name a palette and a device by ID; this package
//! resolves those IDs to colors and a division pattern. Resolution is
//! presentation only: an unknown or missing ID falls back to the side's field
//! presentation, and nothing here reads allegiance, diplomacy or combat state.

use std::collections::BTreeSet;

use medieval_core::{BattleSide, FactionPresentation};
use serde::Deserialize;

const HERALDRY_JSON: &str = include_str!("../assets/heraldry/heraldry.json");

/// Palette slots in the tincture uniform.
pub(crate) const MAX_PALETTE_SLOTS: usize = 8;
/// A heraldry code is `palette slot + DIVISION_STRIDE * division`.
const DIVISION_STRIDE: u32 = 16;

/// Heraldic divisions the shader can draw, in shader index order.
const DIVISIONS: [&str; 10] = [
    "plain",
    "per-pale",
    "per-fess",
    "cross",
    "saltire",
    "chevron",
    "bend",
    "quarterly",
    "barry-three",
    "seme",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeraldryManifest {
    schema_version: u32,
    recipe_version: String,
    sides: SidesEntry,
    palettes: Vec<PaletteEntry>,
    devices: Vec<DeviceEntry>,
}

#[derive(Deserialize)]
struct SidesEntry {
    attacker: SideEntry,
    defender: SideEntry,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SideEntry {
    palette_id: String,
    heraldry_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PaletteEntry {
    id: String,
    field_srgb8: [u8; 3],
    charge_srgb8: [u8; 3],
}

#[derive(Deserialize)]
struct DeviceEntry {
    id: String,
    division: String,
}

/// One palette slot: the field (cloth-primary) and charge (cloth-secondary)
/// tinctures in sRGB.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HeraldryPalette {
    pub(crate) id: String,
    pub(crate) field_srgb8: [u8; 3],
    pub(crate) charge_srgb8: [u8; 3],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HeraldryPackage {
    /// Palettes in uniform slot order.
    pub(crate) palettes: Vec<HeraldryPalette>,
    devices: Vec<(String, u32)>,
    side_defaults: [u32; 2],
}

impl HeraldryPackage {
    pub(crate) fn packaged() -> Result<Self, String> {
        Self::parse(HERALDRY_JSON)
    }

    pub(crate) fn parse(json: &str) -> Result<Self, String> {
        let manifest: HeraldryManifest = serde_json::from_str(json)
            .map_err(|error| format!("invalid packaged heraldry manifest: {error}"))?;
        if manifest.schema_version != 1 || manifest.recipe_version != "1" {
            return Err("unsupported packaged heraldry contract".to_owned());
        }
        if manifest.palettes.is_empty() || manifest.palettes.len() > MAX_PALETTE_SLOTS {
            return Err(format!(
                "heraldry package needs 1 to {MAX_PALETTE_SLOTS} palettes, found {}",
                manifest.palettes.len()
            ));
        }
        let mut palette_ids = BTreeSet::new();
        for palette in &manifest.palettes {
            if !palette_ids.insert(palette.id.as_str()) {
                return Err(format!("duplicate heraldry palette {}", palette.id));
            }
        }
        let mut devices = Vec::new();
        for device in &manifest.devices {
            let division = DIVISIONS
                .iter()
                .position(|candidate| *candidate == device.division)
                .ok_or_else(|| {
                    format!(
                        "heraldry device {} uses unsupported division {}",
                        device.id, device.division
                    )
                })?;
            if devices.iter().any(|(id, _)| *id == device.id) {
                return Err(format!("duplicate heraldry device {}", device.id));
            }
            devices.push((device.id.clone(), division as u32));
        }
        let mut package = Self {
            palettes: manifest
                .palettes
                .into_iter()
                .map(|palette| HeraldryPalette {
                    id: palette.id,
                    field_srgb8: palette.field_srgb8,
                    charge_srgb8: palette.charge_srgb8,
                })
                .collect(),
            devices,
            side_defaults: [0; 2],
        };
        for (index, side) in [manifest.sides.attacker, manifest.sides.defender]
            .into_iter()
            .enumerate()
        {
            package.side_defaults[index] = package
                .code(&side.palette_id, &side.heraldry_id)
                .ok_or_else(|| {
                    format!(
                        "heraldry side default {}/{} is not packaged",
                        side.palette_id, side.heraldry_id
                    )
                })?;
        }
        if !distinct(package.side_defaults[0], package.side_defaults[1]) {
            return Err("heraldry side defaults must differ in palette and device".to_owned());
        }
        Ok(package)
    }

    /// Field and charge of every slot, as the shaders read them.
    pub(crate) fn tinctures(&self) -> [[f32; 4]; MAX_PALETTE_SLOTS * 2] {
        let mut colors = [[0.0, 0.0, 0.0, 1.0]; MAX_PALETTE_SLOTS * 2];
        for (slot, palette) in self.palettes.iter().enumerate() {
            for (part, srgb8) in [palette.field_srgb8, palette.charge_srgb8]
                .into_iter()
                .enumerate()
            {
                for (channel, value) in srgb8.into_iter().enumerate() {
                    colors[slot * 2 + part][channel] = f32::from(value) / 255.0;
                }
            }
        }
        colors
    }

    /// The heraldry code of a packaged palette and device.
    pub(crate) fn code(&self, palette_id: &str, heraldry_id: &str) -> Option<u32> {
        let slot = self
            .palettes
            .iter()
            .position(|palette| palette.id == palette_id)?;
        let (_, division) = self.devices.iter().find(|(id, _)| id == heraldry_id)?;
        Some(slot as u32 + DIVISION_STRIDE * division)
    }

    /// Heraldry codes for the attacker and defender. A side without a
    /// resolvable faction presentation uses its field default; when both sides
    /// would share a palette or device, the defender switches to a default
    /// that differs, so the armies never look alike.
    pub(crate) fn side_codes(&self, presentations: &[Option<FactionPresentation>; 2]) -> [u32; 2] {
        let resolve = |side: usize| {
            presentations[side]
                .as_ref()
                .and_then(|presentation| {
                    self.code(&presentation.palette_id, &presentation.heraldry_id)
                })
                .unwrap_or(self.side_defaults[side])
        };
        let attacker = resolve(0);
        let mut defender = resolve(1);
        if !distinct(attacker, defender) {
            defender = self
                .side_defaults
                .into_iter()
                .rev()
                .find(|candidate| distinct(attacker, *candidate))
                .unwrap_or(defender);
        }
        [attacker, defender]
    }
}

/// The side presentation index used by renderer instances.
pub(crate) const fn side_index(side: BattleSide) -> usize {
    match side {
        BattleSide::Attacker => 0,
        BattleSide::Defender => 1,
    }
}

const fn distinct(left: u32, right: u32) -> bool {
    left % DIVISION_STRIDE != right % DIVISION_STRIDE
        && left / DIVISION_STRIDE != right / DIVISION_STRIDE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presentation(faction: &str) -> Option<FactionPresentation> {
        medieval_core::faction_presentation(faction).cloned()
    }

    #[test]
    fn every_core_faction_presentation_resolves_in_the_package() {
        let package = HeraldryPackage::packaged().unwrap();
        for faction in medieval_core::faction_presentations() {
            assert!(
                package
                    .code(&faction.palette_id, &faction.heraldry_id)
                    .is_some(),
                "{} references unpackaged heraldry",
                faction.faction_id
            );
        }
    }

    #[test]
    fn opposing_sides_never_share_palette_or_device() {
        let package = HeraldryPackage::packaged().unwrap();
        let factions = medieval_core::faction_presentations();
        // Hue alone never separates two armies: every packaged faction pair,
        // and every faction facing a field army, differs in device too.
        let mut sides: Vec<Option<FactionPresentation>> =
            factions.iter().cloned().map(Some).collect();
        sides.push(None);
        for attacker in &sides {
            for defender in &sides {
                let [a, d] = package.side_codes(&[attacker.clone(), defender.clone()]);
                assert!(distinct(a, d), "{attacker:?} vs {defender:?}");
            }
        }
        // Campaign factions keep their own presentation.
        let [england, france] =
            package.side_codes(&[presentation("england"), presentation("france")]);
        assert_eq!(
            england,
            package
                .code("england-gules-or", "england-three-bars")
                .unwrap()
        );
        assert_eq!(
            france,
            package.code("france-azure-or", "france-seme").unwrap()
        );
    }

    #[test]
    fn unknown_presentation_falls_back_to_the_side_default() {
        let package = HeraldryPackage::packaged().unwrap();
        let unknown = FactionPresentation {
            faction_id: "unknown".to_owned(),
            palette_id: "missing".to_owned(),
            heraldry_id: "missing".to_owned(),
        };
        assert_eq!(
            package.side_codes(&[Some(unknown.clone()), Some(unknown)]),
            package.side_codes(&[None, None])
        );
    }

    #[test]
    fn invalid_packages_are_rejected() {
        let unknown_division = HERALDRY_JSON.replace("\"seme\"", "\"lion\"");
        assert!(
            HeraldryPackage::parse(&unknown_division)
                .unwrap_err()
                .contains("unsupported division lion")
        );
        let missing_default = HERALDRY_JSON.replace("\"field-chevron\",", "\"gone\",");
        assert!(HeraldryPackage::parse(&missing_default).is_err());
        assert!(HeraldryPackage::parse("{}").is_err());
    }
}
