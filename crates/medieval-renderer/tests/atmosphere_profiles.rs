//! Atmosphere profiles are renderer presentation: checked-in fixture metadata
//! stays deterministic, battlefield locations select their default profile,
//! and scenarios may override it without touching anything else.

use medieval_core::{
    BattlePoint, BattleSide, BattlefieldLocation, FlatBattlefield, Formation, TacticalBattle,
    TacticalUnit,
};
use medieval_renderer::{
    AtmosphereFixture, AtmospherePackage, BattleRenderSnapshot, RenderViewState,
};

const FIXTURES_JSON: &str = include_str!("fixtures/atmosphere-fixtures.json");

fn battle(location: BattlefieldLocation) -> TacticalBattle {
    let battlefield = FlatBattlefield::new(90_000, 60_000);
    TacticalBattle::deploy_at_location(
        battlefield,
        vec![
            TacticalUnit::new(
                "attacker",
                BattleSide::Attacker,
                40,
                BattlePoint::new(10_000, 10_000),
                Formation::Line { files: 10 },
                1_000,
            ),
            TacticalUnit::new(
                "defender",
                BattleSide::Defender,
                40,
                BattlePoint::new(80_000, 10_000),
                Formation::Line { files: 10 },
                1_000,
            ),
        ],
        location,
    )
    .expect("sample battle deploys")
}

#[test]
fn fixture_metadata_matches_the_checked_in_fixtures() {
    let expected: Vec<AtmosphereFixture> =
        serde_json::from_str(FIXTURES_JSON).expect("checked-in fixtures parse");
    assert_eq!(AtmospherePackage::packaged().fixtures(), expected);
}

#[test]
fn snapshots_use_the_battlefield_default_unless_a_scenario_overrides_it() {
    let package = AtmospherePackage::packaged();
    for location in BattlefieldLocation::ALL {
        let battle = battle(location);
        let view = RenderViewState::fit(battle.battlefield());
        let snapshot = BattleRenderSnapshot::capture(&battle, &view);
        assert_eq!(snapshot.atmosphere, package.default_for(location));

        let rain = package.profile("rain").unwrap();
        let overridden = BattleRenderSnapshot::capture(&battle, &view.with_atmosphere(rain));
        assert_eq!(overridden.atmosphere.id, "rain");
        assert_eq!(
            BattleRenderSnapshot {
                atmosphere: snapshot.atmosphere,
                ..overridden
            },
            snapshot,
            "only the atmosphere differs"
        );
    }
}
