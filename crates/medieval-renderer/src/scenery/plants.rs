//! Woods in the forest cells core names, and the country around the battlefield.
//!
//! Placement comes from a fixed hash, so the same battlefield always grows the same plants. They
//! carry no rule: cover and movement stay core's.

use std::f32::consts::TAU;

use glam::{Quat, Vec3};
use medieval_core::{FlatBattlefield, TacticalTerrainCell};

use super::{Density, chance, placed};
use crate::{
    gpu::models::{Batches, Catalog, ModelInstance},
    terrain::{Ground, terrain_cell_bounds_mm},
    terrain_mesh::surroundings_height,
};

const BROADLEAF: [&str; 5] = [
    "greyhaven-trees.kit.oak/lod1",
    "greyhaven-trees.kit.beech/lod1",
    "greyhaven-trees.kit.birch/lod1",
    "greyhaven-trees.kit.oak-2/lod1",
    "greyhaven-trees.kit.birch-2/lod1",
];
const PINES: [&str; 2] = [
    "greyhaven-pines.kit.scots-pine/lod1",
    "greyhaven-pines.kit.scots-pine-2/lod1",
];
const BUSHES: [&str; 3] = [
    "woodland-bushes.kit.hazel-1/lod2",
    "woodland-bushes.kit.hawthorn-1/lod2",
    "woodland-bushes.kit.bramble-1/lod2",
];
const ROCKS: [&str; 5] = [
    "limestone-rocks.kit.outcrop-1/lod3",
    "limestone-rocks.kit.outcrop-2/lod3",
    "limestone-rocks.kit.block-1/lod2",
    "limestone-rocks.kit.block-3/lod2",
    "limestone-rocks.kit.scree-2/lod2",
];

/// Places for trees along each side of a forest cell.
const SLOTS: u32 = 3;
/// The kits' trees are full grown; a wood that armies march through is younger.
const WOOD_SCALE: f32 = 0.56;

pub(super) fn forests(
    ground: &Ground,
    battlefield: FlatBattlefield,
    cells: &[TacticalTerrainCell],
    pines: bool,
    catalog: &Catalog,
    out: &mut Batches,
) {
    for cell in cells {
        let Some((x0, x1, z0, z1)) = terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z)
        else {
            continue;
        };
        let (width, depth) = ((x1 - x0) as f32, (z1 - z0) as f32);
        // Deep battlefields have deep cells: keep a wood as dense there.
        let rows = SLOTS * (depth / width.max(1.0)).round().clamp(1.0, 4.0) as u32;
        for slot in 0..SLOTS * rows {
            let seed =
                (u64::from(cell.cell_x) << 40) | (u64::from(cell.cell_z) << 20) | u64::from(slot);
            let spot = |salt: u64, spread: f32| {
                let across = (slot % SLOTS) as f32 + 0.5 + (chance(seed, salt) - 0.5) * spread;
                let along = (slot / SLOTS) as f32 + 0.5 + (chance(seed, salt + 1) - 0.5) * spread;
                let x = x0 as f32 + (across / SLOTS as f32).clamp(0.04, 0.96) * width;
                let z = z0 as f32 + (along / rows as f32).clamp(0.04, 0.96) * depth;
                Vec3::new(x, ground.at(x, z) - 60.0, z)
            };
            let room = (width / 12_500.0).min(1.0);
            let kinds: &[&str] = if pines && chance(seed, 2) < 0.7 {
                &PINES
            } else {
                &BROADLEAF
            };
            plant(kinds, spot(10, 0.8), seed, WOOD_SCALE * room, catalog, out);
            if chance(seed, 3) < 0.55 {
                plant(
                    &BUSHES,
                    spot(20, 1.0),
                    seed ^ 0xB5,
                    0.62 * room,
                    catalog,
                    out,
                );
            }
        }
    }
}

fn plant(kinds: &[&str], at: Vec3, seed: u64, scale: f32, catalog: &Catalog, out: &mut Batches) {
    let kind = kinds[(chance(seed, 30) * kinds.len() as f32) as usize % kinds.len()];
    if let Some(piece) = catalog.variant(kind, 0) {
        let size = scale * (0.78 + 0.44 * chance(seed, 31));
        let warm = 0.86 + 0.28 * chance(seed, 32);
        let light = 0.86 + 0.24 * chance(seed, 33);
        out.push(
            piece,
            ModelInstance::new(placed(at, chance(seed, 34) * TAU, Vec3::splat(size))).tinted([
                light * warm,
                light,
                light * 0.92,
            ]),
        );
    }
}

/// Woods, thickets and rocks beyond the battlefield's edge, where no soldier ever goes.
pub(super) fn surroundings(
    ground: &Ground,
    rocky: bool,
    density: Density,
    catalog: &Catalog,
    out: &mut Batches,
) {
    /// Every so many plants stand together in one grove.
    const GROVE: u32 = 14;
    let [width, depth] = ground.span();
    let mut number = 0;
    // Candidates may fall where nothing should grow, so it takes more of them than are drawn.
    for candidate in 0..density.surroundings * 2 {
        if number >= density.surroundings {
            break;
        }
        let seed = 0x5EED_0000 + u64::from(candidate);
        let grove = 0x6E0E_0000 + u64::from(candidate / GROVE);
        // Denser near the field, thinning out into the distance.
        let away = 14_000.0 + chance(grove, 1).powf(1.6) * 260_000.0;
        let (x, z) = around(width, depth, away, chance(grove, 2));
        let wide = 9_000.0 + 22_000.0 * chance(grove, 3);
        let turn = chance(seed, 1) * TAU;
        let out_from_middle = wide * chance(seed, 2).sqrt();
        let (x, z) = (
            x + turn.cos() * out_from_middle,
            z + turn.sin() * out_from_middle,
        );
        let clear = 4_500.0;
        let on_field =
            (-clear..=width + clear).contains(&x) && (-clear..=depth + clear).contains(&z);
        if on_field || ground.river_aside(x) < 5_000.0 {
            continue;
        }
        number += 1;
        let at = Vec3::new(x, surroundings_height(ground, x, z) - 150.0, z);
        let pick = chance(seed, 4);
        if pick < if rocky { 0.22 } else { 0.05 } {
            let kind = ROCKS[(chance(seed, 5) * ROCKS.len() as f32) as usize % ROCKS.len()];
            if let Some(rock) = catalog.variant(kind, 0) {
                let size = 0.5 + 0.7 * chance(seed, 6);
                let lean = Quat::from_rotation_y(chance(seed, 7) * TAU)
                    * Quat::from_rotation_x((chance(seed, 8) - 0.5) * 0.2);
                out.push(
                    rock,
                    ModelInstance::new(glam::Mat4::from_scale_rotation_translation(
                        Vec3::splat(size * 1_000.0),
                        lean,
                        at,
                    )),
                );
            }
        } else if pick < 0.4 {
            plant(&BUSHES, at, seed, 0.9, catalog, out);
        } else {
            // A grove is mostly of one kind.
            let pines =
                chance(grove, 9) * 0.8 + chance(seed, 9) * 0.2 < if rocky { 0.7 } else { 0.25 };
            let kinds: &[&str] = if pines { &PINES } else { &BROADLEAF };
            plant(kinds, at, seed, 0.86, catalog, out);
        }
    }
}

/// The point `away` from the edge of the field, `share` of the way around it.
fn around(width: f32, depth: f32, away: f32, share: f32) -> (f32, f32) {
    let (wide, deep) = (width + 2.0 * away, depth + 2.0 * away);
    let mut left = share * 2.0 * (wide + deep);
    if left < wide {
        return (left - away, -away);
    }
    left -= wide;
    if left < deep {
        return (width + away, left - away);
    }
    left -= deep;
    if left < wide {
        return (left - away, depth + away);
    }
    (-away, left - wide - away)
}

#[cfg(test)]
mod tests {
    use super::*;
    use medieval_core::{BattlefieldLocation, TacticalTerrain};

    #[test]
    fn a_wood_stays_in_its_core_cells_and_grows_the_same_again() {
        let field = FlatBattlefield::new(100_000, 80_000);
        let terrain = TacticalTerrain::for_location(BattlefieldLocation::ForestClearing);
        let ground = Ground::new(terrain, field);
        let names: Vec<_> = BROADLEAF
            .iter()
            .chain(&PINES)
            .chain(&BUSHES)
            .map(|name| (*name, 1))
            .collect();
        let catalog = Catalog::of_names(&names);
        let grow = || {
            let mut out = Batches::default();
            forests(
                &ground,
                field,
                terrain.forest_cells(),
                false,
                &catalog,
                &mut out,
            );
            out
        };
        let wood = grow();
        assert!(wood.len() >= terrain.forest_cells().len() * 9);
        for (name, _) in names {
            let piece = catalog.variant(name, 0).unwrap();
            assert_eq!(wood.of(piece), grow().of(piece));
            for plant in wood.of(piece) {
                let (x, z) = (plant.rows[0][3], plant.rows[2][3]);
                assert!(terrain.forest_cells().iter().any(|cell| {
                    let (x0, x1, z0, z1) =
                        terrain_cell_bounds_mm(field, cell.cell_x, cell.cell_z).unwrap();
                    (x0 as f32..=x1 as f32).contains(&x) && (z0 as f32..=z1 as f32).contains(&z)
                }));
            }
        }
    }

    #[test]
    fn the_country_stays_off_the_battlefield() {
        for number in 0..500 {
            let share = number as f32 / 500.0;
            let (x, z) = around(100_000.0, 80_000.0, 7_000.0, share);
            let inside = (0.0..=100_000.0).contains(&x) && (0.0..=80_000.0).contains(&z);
            assert!(!inside, "{x}, {z}");
        }
    }
}
