//! Vegetation culling and level-of-detail evidence for forest-heavy and mixed
//! battlefields. Run with
//! `cargo run --locked -p medieval-renderer --example vegetation_lod_matrix --release`.
use medieval_core::{
    BattlefieldLocation, FlatBattlefield, TACTICAL_TERRAIN_GRID_SIZE, TacticalTerrain,
    TacticalTerrainCell,
};
use medieval_renderer::{Camera3d, VegetationLayer};
use std::{hint::black_box, time::Instant};

const ASPECT: f32 = 16.0 / 9.0;
const SELECTIONS: u32 = 1_000;

fn view(field: FlatBattlefield, name: &str) -> Camera3d {
    let mut camera = Camera3d::fit(field);
    match name {
        "fit" => {}
        "close" => {
            camera.pan_ground(
                field,
                -(field.width_mm as f32) * 0.3,
                -(field.depth_mm as f32) * 0.3,
            );
            camera.dolly(field, 8.0);
        }
        "medium" => camera.dolly(field, 2.0),
        "zoomedOut" => camera.dolly(field, 0.2),
        _ => unreachable!(),
    }
    camera
}

fn main() {
    let field = FlatBattlefield::new(100_003, 80_005);
    let every_cell: Vec<_> = (0..TACTICAL_TERRAIN_GRID_SIZE)
        .flat_map(|cell_z| {
            (0..TACTICAL_TERRAIN_GRID_SIZE)
                .map(move |cell_x| TacticalTerrainCell { cell_x, cell_z })
        })
        .collect();
    let forest = TacticalTerrain::for_location(BattlefieldLocation::ForestClearing);
    let scenarios = [
        ("forestClearing", forest, forest.forest_cells().to_vec()),
        (
            "mountainPass",
            TacticalTerrain::for_location(BattlefieldLocation::MountainPass),
            TacticalTerrain::for_location(BattlefieldLocation::MountainPass)
                .forest_cells()
                .to_vec(),
        ),
        (
            "riverFord",
            TacticalTerrain::for_location(BattlefieldLocation::RiverFord),
            TacticalTerrain::for_location(BattlefieldLocation::RiverFord)
                .forest_cells()
                .to_vec(),
        ),
        // Stress case: every cell forested, beyond any shipped location.
        ("allForest", forest, every_cell),
    ];
    println!(
        "scenario,view,clusters,culled,near,mid,far,trees,drawn_trees,instances,unculled_instances,mean_select_us"
    );
    for (name, terrain, cells) in scenarios {
        let layer = VegetationLayer::project(terrain, field, &cells);
        assert_eq!(layer, VegetationLayer::project(terrain, field, &cells));
        for view_name in ["close", "medium", "fit", "zoomedOut"] {
            let camera = view(field, view_name);
            let stats = layer.stats(camera, ASPECT);
            let start = Instant::now();
            for _ in 0..SELECTIONS {
                black_box(layer.stats(black_box(camera), ASPECT));
            }
            let mean_us = start.elapsed().as_secs_f64() * 1e6 / f64::from(SELECTIONS);
            println!(
                "{name},{view_name},{},{},{},{},{},{},{},{},{},{mean_us:.2}",
                stats.clusters,
                stats.culled_clusters,
                stats.near_clusters,
                stats.mid_clusters,
                stats.far_clusters,
                stats.trees,
                stats.drawn_trees,
                stats.instances,
                stats.trees * 4,
            );
        }
    }
}
