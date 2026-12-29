use medieval_core::{BattlePoint, BattlefieldLocation, FlatBattlefield, TacticalTerrain};
use medieval_renderer::TerrainMesh;

#[test]
fn representative_geometry_is_deterministic_and_has_a_fixed_budget() {
    let field = FlatBattlefield::new(100_003, 80_005);
    for location in BattlefieldLocation::ALL {
        let terrain = TacticalTerrain::for_location(location);
        let mesh = TerrainMesh::prepare(terrain, field);
        assert_eq!(mesh, TerrainMesh::prepare(terrain, field));
        assert!(!mesh.vertices.is_empty());
        assert!(
            mesh.vertices.len() <= 16_384,
            "{location:?} exceeds terrain geometry budget"
        );
        assert!(std::mem::size_of_val(mesh.vertices.as_slice()) <= 768 * 1024);
        for vertex in &mesh.vertices {
            assert!(
                vertex
                    .position
                    .iter()
                    .chain(vertex.normal.iter())
                    .all(|value| value.is_finite())
            );
            let length = vertex
                .normal
                .iter()
                .map(|component| component * component)
                .sum::<f32>();
            assert!((length - 1.0).abs() < 0.0001);
        }
        assert!(
            mesh.indices
                .iter()
                .all(|index| (*index as usize) < mesh.vertices.len())
        );
    }
}

/// The land rises and falls between cells, but in the middle of every dry cell it has the height
/// core rules with, and it never leaves the range of the cells around it.
#[test]
fn the_land_has_the_core_height_in_the_middle_of_its_cells() {
    // Two metres a square: the middle of a 12.5 m cell is never far from a vertex.
    let field = FlatBattlefield::new(100_000, 100_000);
    for location in BattlefieldLocation::ALL {
        let terrain = TacticalTerrain::for_location(location);
        let mesh = TerrainMesh::prepare(terrain, field);
        let mut seen = 0;
        for vertex in &mesh.vertices {
            let [x, y, z] = vertex.position;
            if !(0.0..=100_000.0).contains(&x) || !(0.0..=100_000.0).contains(&z) {
                continue;
            }
            let from_middle = |value: f32| ((value / 12_500.0).fract() - 0.5).abs() * 12_500.0;
            let cell = |value: f32| ((value / 12_500.0) as u32).min(7);
            let river = terrain
                .river_cells()
                .iter()
                .any(|river| river.cell_x == cell(x));
            if river || from_middle(x) > 1_500.0 || from_middle(z) > 1_500.0 {
                continue;
            }
            let core = terrain.height_mm(field, BattlePoint::new(x as u32, z as u32)) as f32;
            assert_eq!(y, core, "{location:?} at {x}, {z}");
            seen += 1;
        }
        assert!(seen > 200, "{location:?}");
    }
}

#[test]
fn the_river_has_water_above_its_bed_and_none_beside_it() {
    let field = FlatBattlefield::new(100_000, 100_000);
    let water =
        |location| TerrainMesh::prepare(TacticalTerrain::for_location(location), field).water;
    assert!(water(BattlefieldLocation::ForestClearing).is_empty());
    let river = water(BattlefieldLocation::RiverFord);
    assert!(river.iter().any(|vertex| vertex.depth > 1_000.0));
    let bank = river
        .iter()
        .map(|vertex| vertex.position[0])
        .fold(f32::INFINITY, f32::min);
    assert!(
        river
            .iter()
            .filter(|vertex| vertex.position[0] == bank)
            .all(|vertex| vertex.depth <= 0.0)
    );
}

#[test]
fn tiny_battlefields_do_not_generate_nonfinite_geometry() {
    for field in [FlatBattlefield::new(1, 1), FlatBattlefield::new(7, 5)] {
        let mesh = TerrainMesh::prepare(
            TacticalTerrain::for_location(BattlefieldLocation::RiverFord),
            field,
        );
        assert!(!mesh.vertices.is_empty());
        assert!(mesh.vertices.iter().all(|vertex| {
            vertex
                .normal
                .iter()
                .chain(vertex.position.iter())
                .all(|value| value.is_finite())
        }));
    }
}
