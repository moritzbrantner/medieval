use super::{material::*, world_instance::*, *};
use crate::{
    RenderViewState,
    soldier_motion::*,
    terrain::{
        TERRAIN_GRID_SIZE, terrain_cell_bounds_mm, terrain_cell_height_mm, terrain_height_mm,
    },
};
use medieval_core::{BattlePoint, BattleSide, Formation, TacticalBattle, TacticalUnit, UnitKind};

fn test_rigs() -> [SoldierRig; 3] {
    CharacterAssetPack::load().unwrap().rigs()
}

fn test_heraldry() -> HeraldryPackage {
    HeraldryPackage::packaged().unwrap()
}

fn test_vegetation(snapshot: &BattleRenderSnapshot) -> VegetationLayer {
    VegetationLayer::project(
        snapshot.terrain,
        snapshot.battlefield,
        &snapshot.forest_cells,
    )
}

fn test_instances(
    snapshot: &BattleRenderSnapshot,
    heraldry: &HeraldryPackage,
) -> GpuSceneInstances {
    let mut instances = GpuSceneInstances::default();
    gpu_instances(
        snapshot,
        &test_rigs(),
        heraldry,
        &test_vegetation(snapshot),
        DEFAULT_VIEWPORT_ASPECT,
        VfxBudget::FULL,
        &mut instances,
    );
    instances
}

fn vegetation_instance_count(snapshot: &BattleRenderSnapshot) -> usize {
    test_vegetation(snapshot)
        .stats(snapshot.camera, DEFAULT_VIEWPORT_ASPECT)
        .instances as usize
}

fn road_and_ford_instance_count(snapshot: &BattleRenderSnapshot) -> usize {
    let roads = snapshot
        .road_cells
        .iter()
        .filter(|cell| !snapshot.river_cells.contains(cell))
        .map(|cell| {
            GpuWorldInstance::road_cell(
                snapshot.terrain,
                *cell,
                snapshot.battlefield,
                &snapshot.road_cells,
            )
            .len()
        })
        .sum::<usize>();
    let stakes = snapshot
        .river_crossing_cells
        .iter()
        .map(|cell| {
            GpuWorldInstance::ford_markers(
                snapshot.terrain,
                *cell,
                snapshot.battlefield,
                &snapshot.river_crossing_cells,
            )
            .len()
        })
        .sum::<usize>();
    roads + stakes
}

#[test]
fn battlefield_shader_validates_with_the_pose_palette_contract() {
    let module = wgpu::naga::front::wgsl::parse_str(SHADER_SOURCE).unwrap();
    wgpu::naga::valid::Validator::new(
        wgpu::naga::valid::ValidationFlags::all(),
        wgpu::naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .unwrap();
    assert!(SHADER_SOURCE.contains(&format!(
        "array<vec4<f32>, {}>",
        crate::soldier_motion::POSE_PALETTE_VEC4S
    )));
    assert!(SHADER_SOURCE.contains(&format!(
        "* {}u + joint",
        crate::soldier_motion::JOINT_COUNT
    )));
    // The second palette block continues where the first one ends.
    assert_eq!(crate::soldier_motion::POSE_PALETTE_BLOCKS, 2);
    assert!(SHADER_SOURCE.contains("@group(1) @binding(1)"));
    assert!(SHADER_SOURCE.contains(&format!(
        "index < {}u",
        crate::soldier_motion::POSE_PALETTE_VEC4S
    )));
}

fn character_states(
    instances: &GpuSceneInstances,
    side: f32,
) -> Vec<crate::soldier_motion::AnimationState> {
    use crate::soldier_motion::{AnimationState, POSE_PHASES, pose_index};
    instances.characters[0]
        .iter()
        .filter(|instance| instance.origin_side[3] == side)
        .map(|instance| {
            let pose = instance.axis_z_pose[3] as u32;
            *AnimationState::ALL
                .iter()
                .find(|state| {
                    (pose_index(**state, 0)..pose_index(**state, POSE_PHASES)).contains(&pose)
                })
                .unwrap()
        })
        .collect()
}

#[test]
fn engaged_units_present_combat_stances_and_core_deaths() {
    use crate::{RenderSoldierEvent, soldier_motion::AnimationState};
    let unit = |id, side, x| {
        TacticalUnit::new(
            id,
            side,
            12,
            BattlePoint::new(x, 50_000),
            Formation::Line { files: 6 },
            100,
        )
    };
    let engaged = |defender_x| {
        let mut battle = TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                unit("attacker", BattleSide::Attacker, 50_000),
                unit("defender", BattleSide::Defender, defender_x),
            ],
        )
        .unwrap()
        .start();
        battle
            .issue_engagement_order("attacker", "defender")
            .unwrap();
        BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()))
    };

    // In contact: the frontage fights, the rank behind waits ready.
    let snapshot = engaged(51_000);
    let instances = test_instances(&snapshot, &test_heraldry());
    let expected = |front| {
        let mut states = vec![front; 6];
        states.extend([AnimationState::Ready; 6]);
        states
    };
    assert_eq!(
        character_states(&instances, 0.0),
        expected(AnimationState::Attack)
    );
    assert_eq!(
        character_states(&instances, 1.0),
        expected(AnimationState::Defend)
    );

    // Still closing: the attacker marches and the defender is not yet engaged.
    let snapshot = engaged(80_000);
    let instances = test_instances(&snapshot, &test_heraldry());
    assert!(
        character_states(&instances, 0.0)
            .iter()
            .all(|state| *state == AnimationState::Walk)
    );
    assert!(
        character_states(&instances, 1.0)
            .iter()
            .all(|state| *state == AnimationState::Idle)
    );

    // A core-reported death adds one fallen body beside the living slots.
    let mut snapshot = engaged(51_000);
    snapshot.units[1].soldier_events = vec![RenderSoldierEvent::Death {
        tick: snapshot.tick,
        center_mm: [52_000.0, 900.0, 50_000.0],
    }];
    let defenders = character_states(&test_instances(&snapshot, &test_heraldry()), 1.0);
    assert_eq!(defenders.len(), 13);
    assert_eq!(defenders[12], AnimationState::Death);
}

#[test]
fn character_instances_carry_gait_pose_and_terrain_contact() {
    let unit = TacticalUnit::new(
        "attacker",
        BattleSide::Attacker,
        12,
        BattlePoint::new(25_000, 50_000),
        Formation::Line { files: 6 },
        100,
    );
    let mut battle = TacticalBattle::new(
        FlatBattlefield::new(100_000, 100_000),
        vec![
            unit,
            TacticalUnit::new(
                "defender",
                BattleSide::Defender,
                10,
                BattlePoint::new(95_000, 95_000),
                Formation::Line { files: 5 },
                100,
            ),
        ],
    )
    .unwrap()
    .start();
    battle
        .issue_move_order(medieval_core::MovementOrder {
            unit_id: "attacker".to_owned(),
            destination: BattlePoint::new(40_000, 50_000),
        })
        .unwrap();
    let snapshot =
        BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
    let characters: Vec<_> = test_instances(&snapshot, &test_heraldry()).characters[0]
        .iter()
        .copied()
        .filter(|instance| instance.origin_side[3] == 0.0)
        .collect();
    assert_eq!(characters.len(), 12);
    let walk = crate::soldier_motion::pose_index(crate::soldier_motion::AnimationState::Walk, 0);
    for instance in &characters {
        let pose = instance.axis_z_pose[3] as u32;
        assert!((walk..walk + crate::soldier_motion::POSE_PHASES as u32).contains(&pose));
        // Attackers march east: body front follows the core heading.
        assert!(instance.axis_z_pose[0] > 0.98);
    }
    // The formation straddles a mountain-pass terrace at x = 25 m.
    assert!(characters.iter().any(|instance| {
        instance.axis_x_left_lift[3] > 0.0
            || instance.axis_y_right_lift[3] > 0.0
            || instance.axis_y_right_lift[1] < 0.9999
    }));
}

#[test]
fn facing_markers_project_core_direction() {
    for facing in [medieval_core::Facing::east(), medieval_core::Facing::west()] {
        let unit = TacticalUnit::new(
            "a",
            BattleSide::Attacker,
            2,
            BattlePoint::new(20_000, 20_000),
            Formation::Line { files: 2 },
            100,
        )
        .with_facing(facing);
        let battle =
            TacticalBattle::new(FlatBattlefield::new(100_000, 100_000), vec![unit]).unwrap();
        let snapshot =
            BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
        let anchor = snapshot.units[0].interaction_anchor_mm();
        let batch = test_instances(&snapshot, &test_heraldry());
        let markers: Vec<_> = batch
            .world
            .iter()
            .filter(|marker| marker.center_material[3] == FACING_MATERIAL)
            .collect();
        assert_eq!(markers.len(), 3);
        for (marker, distance) in markers.iter().zip([1_800.0, 2_400.0, 3_000.0]) {
            assert_eq!(
                marker.center_material[0],
                anchor[0] + facing.direction()[0] as f32 * distance
            );
            assert_eq!(marker.center_material[2], anchor[2]);
        }
        assert_eq!(battle.units()[0].facing(), Some(facing));
    }
}

#[test]
fn campaign_factions_project_their_heraldry_onto_soldiers_and_banners() {
    use medieval_core::{TacticalBattleSeed, TacticalForceSeed, TacticalUnitSeed};
    let force = |faction: &str| TacticalForceSeed {
        faction_id: faction.to_owned(),
        source_army_ids: vec![format!("{faction}-main")],
        source_armies: None,
        units: vec![TacticalUnitSeed {
            kind: UnitKind::Spearmen,
            soldiers: 24,
        }],
    };
    let seed = TacticalBattleSeed {
        turn: 1,
        attacker_army_id: "england-main".to_owned(),
        from_province: "normandy".to_owned(),
        target_province: "paris".to_owned(),
        battlefield_profile: Default::default(),
        attacker: force("england"),
        defender: force("france"),
    };
    let battle =
        TacticalBattle::from_campaign_seed(FlatBattlefield::new(120_000, 80_000), seed).unwrap();
    let snapshot =
        BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
    let heraldry = test_heraldry();
    let england = heraldry
        .code("england-gules-or", "england-three-bars")
        .unwrap() as f32;
    let france = heraldry.code("france-azure-or", "france-seme").unwrap() as f32;
    let instances = test_instances(&snapshot, &heraldry);
    for character in &instances.characters[0] {
        let expected = if character.origin_side[3] == 0.0 {
            england
        } else {
            france
        };
        assert_eq!(character.visual[3], expected);
    }
    let flags: Vec<f32> = instances
        .world
        .iter()
        .map(|instance| instance.center_material[3])
        .filter(|material| *material >= BANNER_MATERIAL_BASE)
        .collect();
    assert_eq!(flags.len(), snapshot.units.len());
    assert!(flags.contains(&(BANNER_MATERIAL_BASE + england)));
    assert!(flags.contains(&(BANNER_MATERIAL_BASE + france)));

    // A sandbox battle has no factions: both sides use the field defaults.
    let sandbox = BattleRenderSnapshot {
        side_presentation: [None, None],
        ..snapshot
    };
    let codes = heraldry.side_codes(&sandbox.side_presentation);
    assert!(
        test_instances(&sandbox, &heraldry).characters[0]
            .iter()
            .all(|character| codes.contains(&(character.visual[3] as u32)))
    );
}

#[test]
fn routed_units_lower_their_banner() {
    let unit = |routed| {
        let battle = TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![TacticalUnit::new(
                "attacker",
                BattleSide::Attacker,
                4,
                BattlePoint::new(30_000, 50_000),
                Formation::Line { files: 2 },
                1_000,
            )],
        )
        .unwrap();
        let mut snapshot =
            BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
        snapshot.units[0].routed = routed;
        test_instances(&snapshot, &test_heraldry())
            .world
            .iter()
            .filter(|instance| instance.center_material[3] >= BANNER_MATERIAL_BASE)
            .count()
    };
    assert_eq!(unit(false), 1);
    assert_eq!(unit(true), 0);
}

#[test]
fn character_selection_projects_kind_instead_of_ids_or_combat_values() {
    let kinds = [
        Some(UnitKind::Levy),
        Some(UnitKind::Spearmen),
        Some(UnitKind::Archers),
        Some(UnitKind::Knights),
        None,
    ];
    let units = kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| {
            let mut unit = TacticalUnit::new(
                format!("misleading-knight-{index}"),
                BattleSide::Attacker,
                2,
                BattlePoint::new(10_000 + index as u32 * 3_000, 10_000),
                Formation::Line { files: 2 },
                100,
            )
            .with_attack_range_mm(25_000);
            if let Some(kind) = kind {
                unit = unit.with_unit_kind(kind);
            }
            unit
        })
        .collect();
    let battle = TacticalBattle::new(FlatBattlefield::new(100_000, 100_000), units).unwrap();
    let snapshot =
        BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
    for (unit, kind) in snapshot.units.iter().zip(kinds) {
        assert_eq!(unit.unit_kind, kind);
    }
    let batch = test_instances(&snapshot, &test_heraldry());
    assert_eq!(batch.characters.map(|instances| instances.len()), [6, 2, 2]);
}

#[test]
fn gpu_batch_contains_terrain_cells_river_and_individual_soldiers() {
    let battle = TacticalBattle::new(
        FlatBattlefield::new(100_000, 100_000),
        vec![TacticalUnit::new(
            "attacker",
            BattleSide::Attacker,
            80,
            BattlePoint::new(30_000, 50_000),
            Formation::Line { files: 20 },
            1_000,
        )],
    )
    .unwrap();
    let snapshot =
        BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
    assert_eq!(
        test_instances(&snapshot, &test_heraldry()).world.len(),
        1 + (2 * TERRAIN_GRID_SIZE) as usize
            + vegetation_instance_count(&snapshot)
            + snapshot.river_cells.len()
            // One straight road strip per dry road cell.
            + 7
            // Stakes at both open ends of the two-cell ford.
            + 4
            + 80
            // The unit standard: pole and flag.
            + 2
    );
    assert_eq!(
        test_instances(&snapshot, &test_heraldry()).characters[0].len(),
        80
    );
    assert_eq!(
        test_instances(&snapshot, &test_heraldry())
            .world
            .iter()
            .filter(|instance| instance.center_material[3] == SHADOW_MATERIAL)
            .count(),
        80
    );
}

#[test]
fn siege_batch_adds_core_projected_walls_gate_towers_and_capture_marker() {
    let battlefield = FlatBattlefield::new(100_000, 100_000);
    let mut battle = TacticalBattle::deploy_siege(
        battlefield,
        vec![
            TacticalUnit::new(
                "attacker",
                BattleSide::Attacker,
                1,
                BattlePoint::new(20_000, 50_000),
                Formation::Line { files: 1 },
                1_000,
            ),
            TacticalUnit::new(
                "defender",
                BattleSide::Defender,
                1,
                BattlePoint::new(80_000, 50_000),
                Formation::Line { files: 1 },
                1_000,
            ),
        ],
    )
    .unwrap();
    let view = RenderViewState::fit(battlefield);
    let snapshot = BattleRenderSnapshot::capture(&battle, &view);
    let base_world_count = 1
        + (2 * TERRAIN_GRID_SIZE) as usize
        + vegetation_instance_count(&snapshot)
        + snapshot.river_cells.len()
        + road_and_ford_instance_count(&snapshot)
        + 2
        // One standard (pole and flag) per unit.
        + 2 * 2;
    let siege = snapshot.siege.clone().expect("siege snapshot");
    let expected_wall_count = siege
        .wall_segments
        .into_iter()
        .map(|wall| {
            GpuWorldInstance::siege_area_segments(
                snapshot.terrain,
                wall,
                battlefield,
                SIEGE_WALL_HEIGHT_MM,
                WALL_MATERIAL,
            )
            .len()
        })
        .sum::<usize>();
    let expected_gate_count = GpuWorldInstance::siege_area_segments(
        snapshot.terrain,
        siege.gate,
        battlefield,
        SIEGE_WALL_HEIGHT_MM,
        CLOSED_GATE_MATERIAL,
    )
    .len();
    let instances = test_instances(&snapshot, &test_heraldry());
    assert!(expected_wall_count > siege.wall_segments.len());
    assert!(expected_gate_count > 1);
    assert_eq!(
        instances.world.len(),
        base_world_count + expected_wall_count + expected_gate_count + siege.towers.len() + 1
    );
    assert_eq!(
        instances
            .world
            .iter()
            .filter(|instance| instance.center_material[3] == WALL_MATERIAL)
            .count(),
        expected_wall_count
    );
    assert_eq!(
        instances
            .world
            .iter()
            .filter(|instance| instance.center_material[3] == CLOSED_GATE_MATERIAL)
            .count(),
        expected_gate_count
    );
    for instance in instances.world.iter().filter(|instance| {
        matches!(
            instance.center_material[3],
            WALL_MATERIAL | CLOSED_GATE_MATERIAL
        )
    }) {
        let center = BattlePoint::new(
            instance.center_material[0] as u32,
            instance.center_material[2] as u32,
        );
        assert_eq!(
            instance.center_material[1] - instance.half_extent_routed[1],
            terrain_height_mm(snapshot.terrain, battlefield, center) as f32
        );
    }
    assert_eq!(
        instances
            .world
            .iter()
            .filter(|instance| instance.center_material[3] == TOWER_MATERIAL)
            .count(),
        4
    );
    assert_eq!(
        instances
            .world
            .iter()
            .filter(|instance| instance.center_material[3] == NEUTRAL_OBJECTIVE_MATERIAL)
            .count(),
        1
    );

    battle.open_siege_gate().unwrap();
    let open = BattleRenderSnapshot::capture(&battle, &view);
    assert_eq!(
        test_instances(&open, &test_heraldry())
            .world
            .iter()
            .filter(|instance| instance.center_material[3] == TIMBER_MATERIAL)
            .count(),
        expected_gate_count
    );
}

#[test]
fn deployment_boundaries_are_projected_from_core_zones() {
    let battlefield = FlatBattlefield::new(100_000, 100_000);
    let zones = medieval_core::standard_deployment_zones(battlefield);
    let terrain = TacticalTerrain::battlefield_foundation();
    let attacker =
        GpuWorldInstance::deployment_boundary_segment(terrain, zones[0], battlefield, 0).unwrap();
    let defender =
        GpuWorldInstance::deployment_boundary_segment(terrain, zones[1], battlefield, 0).unwrap();
    assert_eq!(attacker.center_material[0], zones[0].max_x_mm as f32);
    assert_eq!(defender.center_material[0], zones[1].min_x_mm as f32);
    assert_eq!(attacker.center_material[3], ATTACKER_ZONE_MATERIAL);
    assert_eq!(defender.center_material[3], DEFENDER_ZONE_MATERIAL);
}

#[test]
fn forest_instances_are_projected_from_core_cells() {
    let battlefield = FlatBattlefield::new(100_000, 100_000);
    let battle = TacticalBattle::new(
        battlefield,
        vec![TacticalUnit::new(
            "attacker",
            BattleSide::Attacker,
            1,
            BattlePoint::new(10_000, 10_000),
            Formation::Line { files: 1 },
            1_000,
        )],
    )
    .unwrap();
    let snapshot = BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battlefield));
    assert!(!snapshot.forest_cells.is_empty());
    let instances = test_instances(&snapshot, &test_heraldry());
    // Vegetation follows the landscape apron and river cells.
    let start = 1 + snapshot.river_cells.len();
    let trees = &instances.world[start..start + instances.vegetation.instances as usize];
    assert!(instances.vegetation.drawn_trees > 0);
    assert_eq!(
        instances
            .world
            .iter()
            .filter(|instance| instance.center_material[3] == FOLIAGE_MATERIAL)
            .count(),
        trees
            .iter()
            .filter(|part| part.center_material[3] == FOLIAGE_MATERIAL)
            .count()
    );
    for part in trees {
        assert!(matches!(
            part.center_material[3],
            FOLIAGE_MATERIAL | WOOD_MATERIAL
        ));
        let in_forest = snapshot.forest_cells.iter().any(|cell| {
            let (x0, x1, z0, z1) =
                terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z).unwrap();
            (x0 as f32..=x1 as f32).contains(&part.center_material[0])
                && (z0 as f32..=z1 as f32).contains(&part.center_material[2])
        });
        assert!(in_forest, "vegetation only decorates core forest cells");
        assert!(part.half_extent_routed[1] > 0.0);
    }
}

#[test]
fn river_instances_distinguish_blocked_water_from_crossings() {
    let battlefield = FlatBattlefield::new(100_000, 100_000);
    let battle = TacticalBattle::new(
        battlefield,
        vec![TacticalUnit::new(
            "attacker",
            BattleSide::Attacker,
            1,
            BattlePoint::new(10_000, 10_000),
            Formation::Line { files: 1 },
            1_000,
        )],
    )
    .unwrap();
    let snapshot = BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battlefield));
    let blocked = snapshot
        .river_cells
        .iter()
        .copied()
        .find(|cell| !snapshot.river_crossing_cells.contains(cell))
        .unwrap();
    let crossing = snapshot.river_crossing_cells[0];
    assert_eq!(
        GpuWorldInstance::river_cell(snapshot.terrain, blocked, battlefield, false)
            .unwrap()
            .center_material[3],
        WATER_MATERIAL
    );
    assert_eq!(
        GpuWorldInstance::river_cell(snapshot.terrain, crossing, battlefield, true)
            .unwrap()
            .center_material[3],
        FORD_MATERIAL
    );
}

#[test]
fn rain_profile_adds_presentation_streaks_only() {
    let battlefield = FlatBattlefield::new(100_000, 100_000);
    let battle = TacticalBattle::new(
        battlefield,
        vec![TacticalUnit::new(
            "attacker",
            BattleSide::Attacker,
            1,
            BattlePoint::new(10_000, 10_000),
            Formation::Line { files: 1 },
            1_000,
        )],
    )
    .unwrap();
    let view = RenderViewState::fit(battlefield);
    let clear = BattleRenderSnapshot::capture(
        &battle,
        &view
            .clone()
            .with_atmosphere(AtmospherePackage::packaged().profile("clear").unwrap()),
    );
    let rain_profile = AtmospherePackage::packaged().profile("rain").unwrap();
    let rain = BattleRenderSnapshot::capture(&battle, &view.with_atmosphere(rain_profile));
    let heraldry = test_heraldry();
    let clear_world = test_instances(&clear, &heraldry).world;
    let rain_world = test_instances(&rain, &heraldry).world;
    let streaks = rain_world
        .iter()
        .filter(|instance| instance.center_material[3] == RAIN_MATERIAL)
        .count();
    assert_eq!(streaks, rain_profile.precipitation_streaks() as usize);
    assert!(
        !clear_world
            .iter()
            .any(|instance| instance.center_material[3] == RAIN_MATERIAL)
    );
    // Everything else is identical: weather adds particles, nothing more.
    assert_eq!(&rain_world[..clear_world.len()], clear_world.as_slice());
}

#[test]
fn roads_and_ford_stakes_project_core_profile_data_without_changing_picking() {
    let battlefield = FlatBattlefield::new(100_000, 100_000);
    let battle = TacticalBattle::new(
        battlefield,
        vec![TacticalUnit::new(
            "attacker",
            BattleSide::Attacker,
            1,
            BattlePoint::new(10_000, 10_000),
            Formation::Line { files: 1 },
            1_000,
        )],
    )
    .unwrap();
    let snapshot = BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battlefield));
    let terrain = snapshot.terrain;
    assert!(!snapshot.road_cells.is_empty());
    let instances = test_instances(&snapshot, &test_heraldry());

    let roads: Vec<_> = instances
        .world
        .iter()
        .filter(|instance| instance.center_material[3] == ROAD_MATERIAL)
        .collect();
    let dry_roads = snapshot
        .road_cells
        .iter()
        .filter(|cell| !snapshot.river_cells.contains(cell))
        .count();
    assert_eq!(roads.len(), dry_roads);
    for road in &roads {
        let point = BattlePoint::new(
            road.center_material[0] as u32,
            road.center_material[2] as u32,
        );
        // Every strip lies over a core road cell, on top of that cell,
        // and never on water.
        let cell = snapshot
            .road_cells
            .iter()
            .find(|cell| {
                let (x0, x1, z0, z1) =
                    terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z).unwrap();
                (x0..x1).contains(&point.x_mm) && (z0..z1).contains(&point.y_mm)
            })
            .expect("road strip decorates a core road cell");
        assert!(!snapshot.river_cells.contains(cell));
        let ground = terrain_cell_height_mm(terrain, battlefield, cell.cell_x, cell.cell_z);
        assert_eq!(
            road.center_material[1] - road.half_extent_routed[1],
            ground as f32
        );
    }
    // Straight rows join cell to cell into one continuous road.
    let covered: f32 = roads
        .iter()
        .map(|road| road.half_extent_routed[0] * 2.0)
        .sum();
    let river_width = (100_000 / TERRAIN_GRID_SIZE) as f32;
    assert_eq!(covered, 100_000.0 - river_width);

    let stakes: Vec<_> = instances
        .world
        .iter()
        .filter(|instance| {
            instance.center_material[3] == WOOD_MATERIAL
                && instance.half_extent_routed[0] == FORD_MARKER_HALF_WIDTH_MM
        })
        .collect();
    assert_eq!(stakes.len(), 4, "two stakes at each end of the ford");
    let (_, _, ford_z0, _) = terrain_cell_bounds_mm(
        battlefield,
        snapshot.river_crossing_cells[0].cell_x,
        snapshot.river_crossing_cells[0].cell_z,
    )
    .unwrap();
    let (_, _, _, ford_z1) = terrain_cell_bounds_mm(
        battlefield,
        snapshot.river_crossing_cells[1].cell_x,
        snapshot.river_crossing_cells[1].cell_z,
    )
    .unwrap();
    for stake in &stakes {
        let z = stake.center_material[2];
        assert!(
            z == ford_z0 as f32 + FORD_MARKER_INSET_MM
                || z == ford_z1 as f32 - FORD_MARKER_INSET_MM
        );
    }

    // Picking still resolves against core cell tops: a pick over the
    // road, the blocked river, and the ford lands in that cell with the
    // core legality of that cell.
    let camera = snapshot.camera;
    let (width, height) = (1_280.0, 720.0);
    let road = snapshot
        .road_cells
        .iter()
        .find(|cell| !snapshot.river_cells.contains(cell))
        .unwrap();
    let blocked = snapshot
        .river_cells
        .iter()
        .find(|cell| !snapshot.river_crossing_cells.contains(cell))
        .unwrap();
    for cell in [road, blocked, &snapshot.river_crossing_cells[0]] {
        let (x0, x1, z0, z1) =
            terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z).unwrap();
        let target = BattlePoint::new(x0 + (x1 - x0) / 2, z0 + (z1 - z0) / 2);
        let [px, py] = camera
            .project_ground_point_on_terrain(battlefield, terrain, target, width, height)
            .unwrap();
        let picked = camera
            .ground_point_from_viewport_on_terrain(battlefield, terrain, px, py, width, height)
            .unwrap();
        assert!(picked.x_mm.abs_diff(target.x_mm) < 50);
        assert!(picked.y_mm.abs_diff(target.y_mm) < 50);
        assert_eq!(
            terrain.is_passable_at(battlefield, picked),
            terrain.cell_is_passable(cell.cell_x, cell.cell_z)
        );
    }
}

#[test]
fn shader_consumes_world_geometry_and_perspective_camera_basis() {
    assert!(SHADER_SOURCE.contains("vertex_index"));
    assert!(SHADER_SOURCE.contains("world_position"));
    assert!(SHADER_SOURCE.contains("cube_normal"));
    assert!(SHADER_SOURCE.contains("vs_character"));
    assert!(SHADER_SOURCE.contains("character_palette"));
    assert!(SHADER_SOURCE.contains("vs_sky"));
    assert!(SHADER_SOURCE.contains("fs_sky"));
    assert!(SHADER_SOURCE.contains("view_z"));
    assert!(SHADER_SOURCE.contains("eye_near"));
    assert!(!SHADER_SOURCE.contains("center_zoom_elevation"));
}
