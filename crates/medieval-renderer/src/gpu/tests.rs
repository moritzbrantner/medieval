use super::*;
use crate::{RenderViewState, gpu::material::RAIN_MATERIAL};
use medieval_core::{BattlePoint, BattleSide, Formation, TacticalBattle, TacticalUnit, UnitKind};

/// Every module as its pipelines see it, so a typing slip fails here and not in a player's browser.
#[test]
fn every_shader_validates() {
    for (name, source) in [
        ("sky", SKY_SHADER),
        ("ground", GROUND_SHADER),
        ("models", MODELS_SHADER),
        ("characters", CHARACTERS_SHADER),
        ("effects", EFFECTS_SHADER),
    ] {
        let source = [COMMON_SHADER, source].concat();
        let module = wgpu::naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("{name}: {}", error.emit_to_string(&source)));
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{name}: {}", error.emit_to_string(&source)));
    }
}

fn test_heraldry() -> HeraldryPackage {
    HeraldryPackage::packaged().unwrap()
}

fn test_instances(
    snapshot: &BattleRenderSnapshot,
    heraldry: &HeraldryPackage,
) -> GpuSceneInstances {
    let mut instances = GpuSceneInstances::default();
    gpu_instances(
        snapshot,
        &Ground::new(snapshot.terrain, snapshot.battlefield),
        &CharacterAssetPack::load().unwrap().rigs(),
        heraldry.side_codes(&snapshot.side_presentation),
        DEFAULT_VIEWPORT_ASPECT,
        VfxBudget::FULL,
        &mut instances,
    );
    instances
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
    let clear_world = test_instances(&clear, &test_heraldry()).boxes;
    let rain_world = test_instances(&rain, &test_heraldry()).boxes;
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
