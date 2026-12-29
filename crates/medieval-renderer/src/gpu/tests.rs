use super::*;
use crate::{RenderViewState, gpu::material::RAIN_MATERIAL};
use medieval_core::{BattlePoint, BattleSide, Formation, TacticalBattle, TacticalUnit};

/// Every module as its pipelines see it, so a typing slip fails here and not in a player's browser.
#[test]
fn every_shader_validates() {
    for (name, source) in [
        ("sky", SKY_SHADER),
        ("ground", GROUND_SHADER),
        ("models", MODELS_SHADER),
        ("soldiers", SOLDIERS_SHADER),
        ("effects", EFFECTS_SHADER),
    ] {
        let source = module(source);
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

fn test_instances(snapshot: &BattleRenderSnapshot) -> GpuSceneInstances {
    let mut instances = GpuSceneInstances::default();
    gpu_instances(
        snapshot,
        DEFAULT_VIEWPORT_ASPECT,
        VfxBudget::FULL,
        &mut instances,
    );
    instances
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
    let clear_world = test_instances(&clear).boxes;
    let rain_world = test_instances(&rain).boxes;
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
