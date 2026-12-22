mod atmosphere;
mod camera;
mod character_assets;
mod gpu;
mod heraldry;
mod scene;
mod soldier_motion;
mod terrain;

pub use atmosphere::{AtmosphereFixture, AtmospherePackage, AtmosphereProfile, PrecipitationKind};
pub use camera::{Camera3d, ViewportRay};
pub use character_assets::CavalryPackage;
pub use gpu::GpuBattleRenderer;
pub use scene::{
    BattleRenderSnapshot, RenderSiegeArea, RenderSiegeCapture, RenderSiegeEngine,
    RenderSiegeObjectives, RenderSiegeSnapshot, RenderSiegeTower, RenderSoldierEvent,
    RenderUnitInstance, RenderViewState,
};

mod terrain_mesh;
pub use terrain_mesh::{TerrainMesh, TerrainVertex};

mod vegetation;
pub use vegetation::{VegetationLayer, VegetationLod, VegetationStats};

mod vfx;
pub use vfx::{VfxBudget, VfxStats};

mod audio;
pub use audio::{AudioBudget, AudioCategory, AudioVoice, BattleAudioFrame, BattleSound};

mod music;
pub use music::BattleMusic;
