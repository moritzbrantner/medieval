//! The wgpu renderer for one battle: owns the device resources, uploads a
//! snapshot and draws it. What is drawn is decided in [`scene`].

use std::cell::{Cell, RefCell};

use bytemuck::{Pod, Zeroable};
use medieval_core::{FlatBattlefield, TacticalTerrain};
use wgpu::util::DeviceExt;

mod character;
pub(crate) mod material;
mod pipelines;
mod scene;
mod terrain_batch;
mod world_instance;

use crate::{
    AtmospherePackage, AtmosphereProfile, BattleRenderSnapshot, Camera3d, VegetationLayer,
    VegetationStats,
    character_assets::{CavalryPackage, CharacterAssetPack, CharacterMeshAsset},
    heraldry::HeraldryPackage,
    soldier_motion::{POSE_PALETTE_BLOCKS, SoldierRig},
    vegetation::DEFAULT_VIEWPORT_ASPECT,
    vfx::{VfxBudget, VfxStats},
};
use character::{CAVALRY_ARCHETYPE, CharacterGpuBatch};
use pipelines::{
    DEPTH_FORMAT, create_character_pipeline, create_sky_pipeline, create_terrain_pipeline,
    create_world_pipeline,
};
use scene::{GpuSceneInstances, gpu_instances};
use terrain_batch::TerrainGpuBatch;
use world_instance::create_world_instance_buffer;
pub(crate) use world_instance::{
    GpuWorldInstance, SIEGE_ENGINE_ARM_HEIGHT_MM, SIEGE_ENGINE_BODY_HEIGHT_MM,
    SIEGE_ENGINE_CREW_OFFSET_MM, SIEGE_TOWER_HEIGHT_MM, SIEGE_WALL_HEIGHT_MM,
};

const CUBE_VERTEX_COUNT: u32 = 36;
const INITIAL_INSTANCE_CAPACITY: usize = 256;
const SHADER_SOURCE: &str = include_str!("battlefield.wgsl");

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
struct CameraUniform {
    eye_near: [f32; 4],
    right_tan_half_fov: [f32; 4],
    up_aspect: [f32; 4],
    forward_far: [f32; 4],
}

impl CameraUniform {
    fn from_camera(
        camera: Camera3d,
        battlefield: FlatBattlefield,
        terrain: TacticalTerrain,
        viewport_width: u32,
        viewport_height: u32,
    ) -> Self {
        let projection = camera.projection_on_terrain(battlefield, terrain);
        let aspect = viewport_width.max(1) as f32 / viewport_height.max(1) as f32;
        Self {
            eye_near: [
                projection.eye_mm[0],
                projection.eye_mm[1],
                projection.eye_mm[2],
                projection.near_mm,
            ],
            right_tan_half_fov: [
                projection.right[0],
                projection.right[1],
                projection.right[2],
                projection.tan_half_fov_y,
            ],
            up_aspect: [projection.up[0], projection.up[1], projection.up[2], aspect],
            forward_far: [
                projection.forward[0],
                projection.forward[1],
                projection.forward[2],
                projection.far_mm,
            ],
        }
    }
}

struct DepthTarget {
    width: u32,
    height: u32,
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

pub struct GpuBattleRenderer {
    device: wgpu::Device,
    queue: Option<wgpu::Queue>,
    sky_pipeline: wgpu::RenderPipeline,
    pipeline: wgpu::RenderPipeline,
    character_pipeline: wgpu::RenderPipeline,
    terrain_pipeline: wgpu::RenderPipeline,
    terrain_batch: TerrainGpuBatch,
    camera_buffer: wgpu::Buffer,
    _palette_buffer: wgpu::Buffer,
    atmosphere_buffer: wgpu::Buffer,
    atmosphere: &'static AtmosphereProfile,
    camera_bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    world_instance_count: u32,
    character_batches: [CharacterGpuBatch; 3],
    rigs: [SoldierRig; 3],
    heraldry: HeraldryPackage,
    cavalry_package: CavalryPackage,
    instance_count: u32,
    camera: Camera3d,
    battlefield: FlatBattlefield,
    terrain: TacticalTerrain,
    depth_target: RefCell<Option<DepthTarget>>,
    vegetation: VegetationLayer,
    /// Instance buffers reused by every snapshot upload.
    instances: GpuSceneInstances,
    vegetation_stats: VegetationStats,
    vfx_budget: VfxBudget,
    vfx_stats: VfxStats,
    /// Width over height of the last rendered target; frustum culling of
    /// vegetation and VFX uses it on the next upload.
    viewport_aspect: Cell<f32>,
}

impl GpuBattleRenderer {
    /// Behind everything the battle draws; every surface clears to it.
    pub const CLEAR_COLOR: wgpu::Color = wgpu::Color {
        r: 0.055,
        g: 0.047,
        b: 0.035,
        a: 1.0,
    };

    #[must_use]
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let assets = CharacterAssetPack::load()
            .expect("packaged Medieval character assets must satisfy their checked-in contract");
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Medieval 3D tactical battlefield shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER_SOURCE.into()),
        });
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Medieval 3D tactical camera layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    // Fragments read the eye for fog and the view basis for
                    // the sky.
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Medieval 3D tactical pipeline layout"),
            bind_group_layouts: &[Some(&camera_layout)],
            immediate_size: 0,
        });
        let battlefield = FlatBattlefield::new(1, 1);
        let terrain = TacticalTerrain::battlefield_foundation();
        let camera = Camera3d::fit(battlefield);
        let camera_uniform = CameraUniform::from_camera(camera, battlefield, terrain, 1, 1);
        let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Medieval 3D tactical camera uniform"),
            contents: bytemuck::bytes_of(&camera_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let palette_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Medieval character palette uniform"),
            contents: bytemuck::bytes_of(&assets.palette),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let atmosphere = AtmospherePackage::packaged().default_for(terrain.location());
        let atmosphere_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Medieval battlefield atmosphere uniform"),
            contents: bytemuck::bytes_of(&atmosphere.uniform()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Medieval 3D tactical camera, palette and atmosphere bind group"),
            layout: &camera_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: palette_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: atmosphere_buffer.as_entire_binding(),
                },
            ],
        });
        let instance_buffer = create_world_instance_buffer(device, INITIAL_INSTANCE_CAPACITY);
        let sky_pipeline = create_sky_pipeline(device, target_format, &pipeline_layout, &shader);
        let pipeline = create_world_pipeline(device, target_format, &pipeline_layout, &shader);
        let pose_layout_entries: [wgpu::BindGroupLayoutEntry; POSE_PALETTE_BLOCKS] =
            std::array::from_fn(|block| wgpu::BindGroupLayoutEntry {
                binding: block as u32,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            });
        let pose_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Medieval character animation pose layout"),
            entries: &pose_layout_entries,
        });
        let character_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Medieval character pipeline layout"),
                bind_group_layouts: &[Some(&camera_layout), Some(&pose_layout)],
                immediate_size: 0,
            });
        let character_pipeline =
            create_character_pipeline(device, target_format, &character_pipeline_layout, &shader);
        let terrain_pipeline =
            create_terrain_pipeline(device, target_format, &pipeline_layout, &shader);
        let character_batch = |label, mesh: &CharacterMeshAsset| {
            CharacterGpuBatch::new(
                device,
                label,
                &mesh.vertices,
                &mesh.rig.pose_palette(),
                &pose_layout,
            )
        };
        let character_batches = [
            character_batch("Medieval soldier mesh", &assets.soldier),
            character_batch("Medieval archer mesh", &assets.archer),
            character_batch("Medieval cavalry mesh", &assets.cavalry),
        ];
        let rigs = assets.rigs();
        Self {
            device: device.clone(),
            queue: None,
            sky_pipeline,
            pipeline,
            character_pipeline,
            terrain_pipeline,
            terrain_batch: TerrainGpuBatch::new(device),
            camera_buffer,
            _palette_buffer: palette_buffer,
            atmosphere_buffer,
            atmosphere,
            camera_bind_group,
            instance_buffer,
            instance_capacity: INITIAL_INSTANCE_CAPACITY,
            world_instance_count: 0,
            character_batches,
            rigs,
            heraldry: assets.heraldry.clone(),
            cavalry_package: assets.cavalry_package.clone(),
            instance_count: 0,
            camera,
            battlefield,
            terrain,
            depth_target: RefCell::new(None),
            vegetation: VegetationLayer::project(terrain, battlefield, &[]),
            instances: GpuSceneInstances::default(),
            vegetation_stats: VegetationStats::default(),
            vfx_budget: VfxBudget::default(),
            vfx_stats: VfxStats::default(),
            viewport_aspect: Cell::new(DEFAULT_VIEWPORT_ASPECT),
        }
    }

    pub fn upload_snapshot(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        snapshot: &BattleRenderSnapshot,
    ) {
        self.terrain_batch
            .upload(device, queue, snapshot.terrain, snapshot.battlefield);
        if !self.vegetation.matches(
            snapshot.terrain,
            snapshot.battlefield,
            &snapshot.forest_cells,
        ) {
            self.vegetation = VegetationLayer::project(
                snapshot.terrain,
                snapshot.battlefield,
                &snapshot.forest_cells,
            );
        }
        let mut instances = std::mem::take(&mut self.instances);
        gpu_instances(
            snapshot,
            &self.rigs,
            &self.heraldry,
            &self.vegetation,
            self.viewport_aspect.get(),
            self.vfx_budget,
            &mut instances,
        );
        self.vegetation_stats = instances.vegetation;
        self.vfx_stats = instances.vfx;
        if instances.world.len() > self.instance_capacity {
            self.instance_capacity = instances.world.len().next_power_of_two();
            self.instance_buffer = create_world_instance_buffer(device, self.instance_capacity);
        }
        if !instances.world.is_empty() {
            queue.write_buffer(
                &self.instance_buffer,
                0,
                bytemuck::cast_slice(&instances.world),
            );
        }
        self.world_instance_count = u32::try_from(instances.world.len())
            .expect("3D tactical world instance count fits in u32");
        for (batch, character_instances) in self
            .character_batches
            .iter_mut()
            .zip(instances.characters.iter())
        {
            batch.upload(device, queue, character_instances);
        }
        self.instances = instances;
        self.instance_count = self.world_instance_count
            + u32::from(self.terrain_batch.vertex_count > 0)
            + self
                .character_batches
                .iter()
                .map(|batch| batch.instance_count)
                .sum::<u32>();
        self.camera = snapshot.camera;
        self.battlefield = snapshot.battlefield;
        self.terrain = snapshot.terrain;
        if !std::ptr::eq(self.atmosphere, snapshot.atmosphere) {
            self.atmosphere = snapshot.atmosphere;
            queue.write_buffer(
                &self.atmosphere_buffer,
                0,
                bytemuck::bytes_of(&self.atmosphere.uniform()),
            );
        }
        self.queue = Some(queue.clone());
    }

    pub fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clear_color: wgpu::Color,
    ) {
        let texture = target.texture();
        let width = texture.width().max(1);
        let height = texture.height().max(1);
        self.viewport_aspect.set(width as f32 / height as f32);
        self.queue
            .as_ref()
            .expect("a tactical snapshot is uploaded before rendering")
            .write_buffer(
                &self.camera_buffer,
                0,
                bytemuck::bytes_of(&CameraUniform::from_camera(
                    self.camera,
                    self.battlefield,
                    self.terrain,
                    width,
                    height,
                )),
            );

        let mut depth_target = self.depth_target.borrow_mut();
        if depth_target
            .as_ref()
            .is_none_or(|depth| depth.width != width || depth.height != height)
        {
            *depth_target = Some(create_depth_target(&self.device, width, height));
        }
        let depth_view = &depth_target
            .as_ref()
            .expect("depth target exists before the render pass")
            .view;
        let color_attachments = [Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear_color),
                store: wgpu::StoreOp::Store,
            },
        })];
        let depth_stencil_attachment = Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth_view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Medieval 3D tactical render pass"),
            color_attachments: &color_attachments,
            depth_stencil_attachment,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.camera_bind_group, &[]);
        pass.set_pipeline(&self.sky_pipeline);
        pass.draw(0..3, 0..1);
        if self.terrain_batch.vertex_count > 0 {
            pass.set_pipeline(&self.terrain_pipeline);
            pass.set_vertex_buffer(0, self.terrain_batch.vertex_buffer.slice(..));
            pass.draw(0..self.terrain_batch.vertex_count, 0..1);
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
        pass.draw(0..CUBE_VERTEX_COUNT, 0..self.world_instance_count);

        pass.set_pipeline(&self.character_pipeline);
        for batch in &self.character_batches {
            if batch.instance_count == 0 {
                continue;
            }
            pass.set_vertex_buffer(0, batch.vertex_buffer.slice(..));
            pass.set_bind_group(1, &batch.pose_bind_group, &[]);
            pass.set_vertex_buffer(1, batch.instance_buffer.slice(..));
            pass.draw(0..batch.vertex_count, 0..batch.instance_count);
        }
    }

    #[must_use]
    pub const fn terrain_vertex_count(&self) -> u32 {
        self.terrain_batch.vertex_count
    }

    /// The package drawing core `Knights` units in this renderer.
    #[must_use]
    pub const fn cavalry_package(&self) -> &CavalryPackage {
        &self.cavalry_package
    }

    /// Mounted soldiers (living and fallen) in the last uploaded snapshot.
    #[must_use]
    pub const fn cavalry_instance_count(&self) -> u32 {
        self.character_batches[CAVALRY_ARCHETYPE].instance_count
    }

    /// Vegetation culling and level-of-detail work of the last upload.
    #[must_use]
    pub const fn vegetation_stats(&self) -> VegetationStats {
        self.vegetation_stats
    }

    /// Battle VFX selection of the last upload.
    #[must_use]
    pub const fn vfx_stats(&self) -> VfxStats {
        self.vfx_stats
    }

    /// Caps battle VFX instances from the next upload on; lower it to shed
    /// effects under performance pressure, `VfxBudget::OFF` to disable them.
    pub fn set_vfx_budget(&mut self, budget: VfxBudget) {
        self.vfx_budget = budget;
    }

    /// The atmosphere profile of the last uploaded snapshot.
    #[must_use]
    pub const fn atmosphere(&self) -> &'static AtmosphereProfile {
        self.atmosphere
    }

    #[must_use]
    pub const fn instance_count(&self) -> u32 {
        self.instance_count
    }
}

fn create_depth_target(device: &wgpu::Device, width: u32, height: u32) -> DepthTarget {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Medieval 3D tactical depth texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    DepthTarget {
        width,
        height,
        _texture: texture,
        view,
    }
}

#[cfg(test)]
mod tests;
