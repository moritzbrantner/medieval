mod art;
mod atmosphere;
mod camera;
mod crowd;
mod figures;
mod gpu;
mod heraldry;
mod marks;
mod scene;
mod scenery;
mod terrain;

pub use art::ArtPack;
pub use atmosphere::{AtmosphereFixture, AtmospherePackage, AtmosphereProfile, PrecipitationKind};
pub use camera::{Camera3d, ViewportRay};
pub use gpu::{GpuBattleRenderer, RenderQuality, SoldierCost, SoldierCount, wanted_features};
pub use scene::{
    BattleRenderSnapshot, RenderSiegeArea, RenderSiegeCapture, RenderSiegeEngine,
    RenderSiegeObjectives, RenderSiegeSnapshot, RenderSiegeTower, RenderUnitInstance,
    RenderViewState,
};

mod terrain_mesh;
pub use terrain_mesh::{TerrainMesh, TerrainVertex, WaterVertex};

mod vfx;
pub use vfx::{VfxBudget, VfxStats};

mod audio;
pub use audio::{AudioBudget, AudioCategory, AudioVoice, BattleAudioFrame, BattleSound};
