//! Lays the kit pieces of a battle out: castle, gate, siege engines, banners and plants. It reads
//! the render snapshot and decides nothing about the battle.

mod castle;
mod engines;
mod plants;

use std::hash::{Hash, Hasher};

use glam::{Mat4, Quat, Vec3};
use medieval_core::{BattlefieldLocation, FlatBattlefield, TacticalTerrain, TacticalTerrainCell};

use crate::{
    BattleRenderSnapshot, RenderSiegeSnapshot,
    art::ArtPack,
    gpu::{
        models::{Batches, Catalog, ModelInstance},
        shapes,
    },
    heraldry::side_index,
    terrain::{Ground, terrain_cell_bounds_mm},
};

pub(crate) use castle::{GATE_HEIGHT_MM, GateState, TOWER_HEIGHT_MM};
pub(crate) use engines::{CATAPULT_RELEASE_HEIGHT_MM, ENGINE_CREW_OFFSET_MM};

/// Deterministic value in `[0, 1)` for a place and a purpose.
pub(crate) fn chance(seed: u64, salt: u64) -> f32 {
    // SplitMix64.
    let mut value = seed ^ salt.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^= value >> 31;
    (value >> 40) as f32 / (1u64 << 24) as f32
}

/// A model's metres to world millimetres: scaled, turned about the vertical, moved.
pub(crate) fn placed(at_mm: Vec3, yaw: f32, scale: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(scale * 1_000.0, Quat::from_rotation_y(yaw), at_mm)
}

/// How much scenery a device draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Density {
    /// Plants and rocks beyond the battlefield.
    pub(crate) surroundings: u32,
}

/// What the still scenery depends on; it is laid out again only when this changes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StillKey {
    terrain: TacticalTerrain,
    battlefield: FlatBattlefield,
    forest: Vec<TacticalTerrainCell>,
    /// Fortifications and how the gate stands, without what only marks and engines show.
    siege: Option<(u64, GateState)>,
    pieces: usize,
}

impl StillKey {
    pub(crate) fn of(snapshot: &BattleRenderSnapshot, pieces: usize) -> Self {
        Self {
            terrain: snapshot.terrain,
            battlefield: snapshot.battlefield,
            forest: snapshot.forest_cells.clone(),
            siege: snapshot
                .siege
                .as_ref()
                .map(|siege| (layout_hash(siege), GateState::of(siege))),
            pieces,
        }
    }

    /// Whether the same battle goes on, only altered.
    pub(crate) fn same_battlefield(&self, other: &Self) -> bool {
        self.terrain == other.terrain
            && self.battlefield == other.battlefield
            && self.siege.is_some() == other.siege.is_some()
    }
}

fn layout_hash(siege: &RenderSiegeSnapshot) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    for area in siege
        .wall_segments
        .iter()
        .chain([&siege.gate])
        .chain(&siege.ladders)
    {
        [area.min_x_mm, area.max_x_mm, area.min_y_mm, area.max_y_mm].hash(&mut hasher);
    }
    for tower in &siege.towers {
        [tower.center.x_mm, tower.center.y_mm, tower.radius_mm].hash(&mut hasher);
    }
    siege.palisade.hash(&mut hasher);
    hasher.finish()
}

/// The packs a battle needs.
pub(crate) fn packs(snapshot: &BattleRenderSnapshot) -> Vec<ArtPack> {
    let mut packs = vec![ArtPack::Field, ArtPack::Army];
    if snapshot.siege.is_some() {
        packs.push(ArtPack::Castle);
    }
    packs
}

/// Everything that stands still.
pub(crate) fn lay_still(
    snapshot: &BattleRenderSnapshot,
    ground: &Ground,
    catalog: &Catalog,
    density: Density,
    out: &mut Batches,
) {
    let rocky = snapshot.terrain.location() == BattlefieldLocation::MountainPass;
    plants::forests(
        ground,
        snapshot.battlefield,
        &snapshot.forest_cells,
        rocky,
        catalog,
        out,
    );
    plants::surroundings(ground, rocky, density, catalog, out);
    ford_stakes(snapshot, ground, catalog, out);
    if let Some(siege) = &snapshot.siege {
        castle::fortifications(siege, ground, catalog, out);
    }
}

/// What moves with every frame: engines at work, the gate's leaves, banners.
pub(crate) fn lay_moving(
    snapshot: &BattleRenderSnapshot,
    ground: &Ground,
    catalog: &Catalog,
    heraldry: [u32; 2],
    gate_open: f32,
    out: &mut Batches,
) {
    if let Some(siege) = &snapshot.siege {
        castle::gate_leaves(siege, ground, catalog, gate_open, out);
        for objective in &siege.objectives {
            castle::objective_standard(objective, ground, catalog, heraldry, out);
        }
    }
    for engine in &snapshot.siege_engines {
        engines::engine(engine, snapshot, ground, catalog, out);
    }
    // Standards grow a little with the distance, so an army reads from above.
    let size = (snapshot.camera.distance_mm() / 60_000.0).clamp(1.0, 1.9);
    for unit in snapshot.units.iter().filter(|unit| !unit.routed) {
        let [x, _, z] = unit.interaction_anchor_mm();
        banner(
            Vec3::new(x, unit.terrain_elevation_mm, z),
            [4_200.0, size],
            Some(heraldry[side_index(unit.side)]),
            catalog,
            out,
        );
    }
}

/// A pole with a cloth streaming in the wind; undyed without arms.
fn banner(
    foot: Vec3,
    [height, size]: [f32; 2],
    arms: Option<u32>,
    catalog: &Catalog,
    out: &mut Batches,
) {
    let (Some(pole), Some(cloth)) = (
        catalog.variant(shapes::POLE, 0),
        catalog.variant(shapes::CLOTH, 0),
    ) else {
        return;
    };
    let height = height * (0.75 + 0.25 * size);
    let thick = 0.07 * size;
    out.push(
        pole,
        ModelInstance::new(placed(foot, 0.0, Vec3::new(thick, height / 1_000.0, thick))),
    );
    // The wind blows across the view, so the arms are seen.
    let wide = 1.55 * size;
    let at = foot + Vec3::Y * (height - 0.33 * wide * 1_000.0 - 60.0);
    let hung = ModelInstance::new(placed(at, 0.22, Vec3::splat(wide)));
    let phase = (foot.x * 0.000_7 + foot.z * 0.000_5).rem_euclid(std::f32::consts::TAU);
    out.push(
        cloth,
        match arms {
            Some(code) => hung.cloth(code, 1.0, phase),
            None => {
                let mut plain = hung.tinted([0.72, 0.66, 0.52]);
                plain.look = [-1.0, 1.0, phase, 0.0];
                plain
            }
        },
    );
}

/// Stakes at the open ends of a legal ford, so the crossing reads from any camera angle. The
/// crossing itself is core data.
fn ford_stakes(
    snapshot: &BattleRenderSnapshot,
    ground: &Ground,
    catalog: &Catalog,
    out: &mut Batches,
) {
    let Some(stake) = catalog.variant(shapes::STAKE, 0) else {
        return;
    };
    let crossings = &snapshot.river_crossing_cells;
    for cell in crossings {
        let Some((x0, x1, z0, z1)) =
            terrain_cell_bounds_mm(snapshot.battlefield, cell.cell_x, cell.cell_z)
        else {
            continue;
        };
        let continues = |cell_z: Option<u32>| {
            cell_z.is_some_and(|cell_z| {
                crossings.contains(&TacticalTerrainCell {
                    cell_x: cell.cell_x,
                    cell_z,
                })
            })
        };
        let inset = 350.0;
        let ends = [
            (!continues(cell.cell_z.checked_sub(1))).then_some(z0 as f32 + inset),
            (!continues(cell.cell_z.checked_add(1))).then_some(z1 as f32 - inset),
        ];
        for z in ends.into_iter().flatten() {
            for x in [x0 as f32 + inset, x1 as f32 - inset] {
                let at = Vec3::new(x, ground.at(x, z) - 300.0, z);
                out.push(
                    stake,
                    ModelInstance::new(placed(at, x, Vec3::new(0.2, 2.1, 0.2)))
                        .tinted([1.7, 1.6, 1.4]),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RenderViewState, gpu::models::Catalog};
    use medieval_core::{BattlePoint, BattleSide, Formation, TacticalBattle, TacticalUnit};

    pub(super) fn catalog() -> Catalog {
        let one = |name| (name, 1);
        Catalog::of_names(&[
            (castle::STRETCHER, 16),
            (castle::STRETCHER_PLINTH, 1),
            (castle::STRETCHER_STRING, 1),
            (castle::HEADER, 16),
            (castle::MERLON, 2),
            (castle::FRAGMENT, 3),
            (castle::VOUSSOIR, 8),
            (castle::VOUSSOIR_PLINTH, 1),
            (castle::VOUSSOIR_STRING, 1),
            (castle::DOOR, 2),
            one(castle::DOOR_SPLIT),
            one(castle::DOOR_BROKEN),
            one(castle::BEAM),
            one(castle::DECK),
            (castle::SPLINTER, 3),
            one(shapes::CLOTH),
            one(shapes::POLE),
            (shapes::STAKE, 2),
            one(shapes::LADDER),
        ])
    }

    fn unit(id: &str, side: BattleSide, x: u32) -> TacticalUnit {
        TacticalUnit::new(
            id,
            side,
            20,
            BattlePoint::new(x, 50_000),
            Formation::Line { files: 10 },
            1_000,
        )
    }

    fn siege() -> TacticalBattle {
        TacticalBattle::deploy_siege(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                unit("attacker", BattleSide::Attacker, 20_000),
                unit("defender", BattleSide::Defender, 80_000),
            ],
        )
        .unwrap()
    }

    fn capture(battle: &TacticalBattle) -> BattleRenderSnapshot {
        BattleRenderSnapshot::capture(battle, &RenderViewState::fit(battle.battlefield()))
    }

    fn still(snapshot: &BattleRenderSnapshot) -> (Catalog, Batches) {
        let catalog = catalog();
        let mut out = Batches::default();
        let ground = Ground::new(snapshot.terrain, snapshot.battlefield);
        lay_still(
            snapshot,
            &ground,
            &catalog,
            Density { surroundings: 0 },
            &mut out,
        );
        (catalog, out)
    }

    fn at(instance: &ModelInstance) -> [f32; 3] {
        instance.rows.map(|row| row[3])
    }

    #[test]
    fn walls_stand_on_their_core_segments_and_leave_the_gate_open() {
        let snapshot = capture(&siege());
        let layout = snapshot.siege.clone().unwrap();
        let (catalog, out) = still(&snapshot);
        let mut blocks = 0;
        for piece in catalog.variants(castle::STRETCHER) {
            for block in out.of(*piece) {
                let [x, _, z] = at(block);
                // Beyond the battlefield the wall runs on for the eye only.
                if !(-700.0..=100_700.0).contains(&z) {
                    continue;
                }
                assert!(
                    layout.wall_segments.iter().any(|wall| {
                        (wall.min_x_mm as f32 - 1.0..=wall.max_x_mm as f32 + 1.0).contains(&x)
                            && (wall.min_y_mm as f32 - 700.0..=wall.max_y_mm as f32 + 700.0)
                                .contains(&z)
                    }),
                    "a block at {x}, {z}"
                );
                blocks += 1;
            }
        }
        assert!(blocks > 500);
    }

    #[test]
    fn four_towers_stand_at_the_core_centers() {
        let snapshot = capture(&siege());
        let (catalog, out) = still(&snapshot);
        let towers = &snapshot.siege.as_ref().unwrap().towers;
        let mut near = [0; 4];
        for piece in catalog.variants(castle::VOUSSOIR) {
            for stone in out.of(*piece) {
                let [x, _, z] = at(stone);
                if !(0.0..=100_000.0).contains(&z) {
                    continue;
                }
                let tower = towers
                    .iter()
                    .position(|tower| {
                        (tower.center.x_mm as f32 - x).hypot(tower.center.y_mm as f32 - z) < 3_000.0
                    })
                    .expect("a stone belongs to a tower");
                near[tower] += 1;
            }
        }
        assert!(near.iter().all(|stones| *stones > 100), "{near:?}");
    }

    #[test]
    fn the_gate_shows_its_core_state() {
        let mut battle = siege();
        let count = |battle: &TacticalBattle, name: &str, open| {
            let snapshot = capture(battle);
            let catalog = catalog();
            let mut out = Batches::default();
            let ground = Ground::new(snapshot.terrain, snapshot.battlefield);
            lay_moving(&snapshot, &ground, &catalog, [0, 17], open, &mut out);
            catalog
                .variants(name)
                .iter()
                .map(|piece| out.of(*piece).len())
                .sum::<usize>()
        };
        let whole = count(&battle, castle::DOOR, 0.0);
        assert!(whole > 0);
        assert_eq!(count(&battle, castle::DOOR_BROKEN, 0.0), 0);
        battle.open_siege_gate().unwrap();
        assert_eq!(count(&battle, castle::DOOR, 1.0), whole);
        let mut battle = siege();
        battle.destroy_siege_gate().unwrap();
        assert_eq!(count(&battle, castle::DOOR, 1.0), 0);
        let (catalog, out) = still(&capture(&battle));
        assert!(
            catalog
                .variants(castle::SPLINTER)
                .iter()
                .any(|piece| !out.of(*piece).is_empty()),
            "a destroyed gate leaves its timber"
        );
    }

    #[test]
    fn routed_units_lower_their_banner() {
        let mut snapshot = capture(&siege());
        let catalog = catalog();
        let ground = Ground::new(snapshot.terrain, snapshot.battlefield);
        let arms = |snapshot: &BattleRenderSnapshot| {
            let mut out = Batches::default();
            lay_moving(snapshot, &ground, &catalog, [2, 19], 0.0, &mut out);
            out.of(catalog.variant(shapes::CLOTH, 0).unwrap())
                .iter()
                .map(|cloth| cloth.look[0])
                .filter(|code| *code >= 0.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(arms(&snapshot), [2.0, 19.0]);
        snapshot.units[0].routed = true;
        assert_eq!(arms(&snapshot), [19.0]);
    }

    #[test]
    fn the_still_scenery_is_laid_again_only_when_it_changes() {
        let mut battle = siege().start();
        let before = StillKey::of(&capture(&battle), 9);
        battle.advance_ticks(30);
        assert_eq!(StillKey::of(&capture(&battle), 9), before);
        battle.destroy_siege_gate().unwrap();
        assert_ne!(StillKey::of(&capture(&battle), 9), before);
    }
}
