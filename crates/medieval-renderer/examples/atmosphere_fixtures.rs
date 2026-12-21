//! Prints the deterministic atmosphere fixture metadata checked in at
//! `tests/fixtures/atmosphere-fixtures.json`. Regenerate after changing
//! `assets/atmosphere/atmosphere.json`:
//!
//! `cargo run -p medieval-renderer --example atmosphere_fixtures > crates/medieval-renderer/tests/fixtures/atmosphere-fixtures.json`
use medieval_renderer::AtmospherePackage;

fn main() {
    let fixtures = AtmospherePackage::packaged().fixtures();
    println!(
        "{}",
        serde_json::to_string_pretty(&fixtures).expect("fixtures serialise")
    );
}
