//! The wgpu renderer for one battle: owns the device resources, uploads a snapshot and draws it.
//! What is drawn is decided in [`scene`](self::scene), `scenery` and `marks`.

use std::cell::{Cell, RefCell};

use bytemuck::{Pod, Zeroable};
use medieval_core::{FlatBattlefield, TacticalTerrain};
use wgpu::util::DeviceExt;

mod ground;
pub(crate) mod material;
pub(crate) mod models;
mod pipelines;
mod scene;
mod shadow;
pub(crate) mod shapes;
mod soldiers;
mod world_instance;

use crate::{
    ArtPack, AtmospherePackage, AtmosphereProfile, BattleRenderSnapshot, Camera3d,
    camera::Frustum,
    crowd::{Crowd, SoldierBatches, View},
    figures::LEVELS,
    heraldry::HeraldryPackage,
    marks::{self, Marks},
    scenery::{self, Density, StillKey},
    terrain::Ground,
    vfx::{VfxBudget, VfxStats},
};
use ground::GroundBatch;
use models::{Batches, InstanceBatches, ModelLibrary};
use pipelines::{DEPTH_FORMAT, PipelineMaker, Pipelines};
use scene::{GpuSceneInstances, gpu_instances};
use shadow::{FrameUniform, ShadowMap, frame_uniform};
pub use soldiers::SoldierCost;
use soldiers::SoldierGpu;
pub(crate) use world_instance::GpuWorldInstance;
use world_instance::create_world_instance_buffer;

const INITIAL_INSTANCE_CAPACITY: usize = 256;
const BOX_VERTEX_COUNT: u32 = 36;
const PUFF_VERTEX_COUNT: u32 = 6;
/// Width over height before the first frame says what it is.
pub(crate) const DEFAULT_VIEWPORT_ASPECT: f32 = 16.0 / 9.0;
/// Seconds a gate takes to swing open.
const GATE_SWING_SECONDS: f32 = 2.4;

const COMMON_SHADER: &str = include_str!("shaders/common.wgsl");
const SKY_SHADER: &str = include_str!("shaders/sky.wgsl");
const GROUND_SHADER: &str = include_str!("shaders/ground.wgsl");
const MATERIAL_SHADER: &str = include_str!("shaders/material.wgsl");
const MODELS_SHADER: &str = include_str!("shaders/models.wgsl");
const SOLDIERS_SHADER: &str = include_str!("shaders/soldiers.wgsl");
const EFFECTS_SHADER: &str = include_str!("shaders/effects.wgsl");

/// A shader with what it builds on.
fn module(source: &str) -> String {
    let material = if source.contains("material_sampler") {
        MATERIAL_SHADER
    } else {
        ""
    };
    [COMMON_SHADER, material, source].concat()
}

/// What a device draws with, by what it can afford.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RenderQuality {
    /// Samples a pixel: 4 smooths edges, 1 does not.
    pub samples: u32,
    /// Texels along each side of the sun's shadow map; 0 draws no shadows.
    pub shadow_size: u32,
    /// One texture sample where others take many, and no relief.
    pub plain: bool,
    /// Plants and rocks beyond the battlefield.
    pub surroundings: u32,
    /// Soldiers at their coarsest, near or far.
    pub plain_soldiers: bool,
}

impl RenderQuality {
    pub const FULL: Self = Self {
        samples: 4,
        shadow_size: 4_096,
        plain: false,
        surroundings: 760,
        plain_soldiers: false,
    };
    /// For adapters that draw on the processor.
    pub const SOFTWARE: Self = Self {
        samples: 1,
        shadow_size: 0,
        plain: true,
        surroundings: 28,
        plain_soldiers: true,
    };

    #[must_use]
    pub fn for_adapter(info: &wgpu::AdapterInfo) -> Self {
        if info.device_type == wgpu::DeviceType::Cpu {
            Self::SOFTWARE
        } else {
            Self::FULL
        }
    }
}

/// The device features the renderer uses where an adapter has them.
#[must_use]
pub fn wanted_features(adapter: wgpu::Features) -> wgpu::Features {
    adapter & wgpu::Features::TEXTURE_COMPRESSION_BC
}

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
        aspect: f32,
    ) -> Self {
        let projection = camera.projection_on_terrain(battlefield, terrain);
        let with = |[x, y, z]: [f32; 3], w: f32| [x, y, z, w];
        Self {
            eye_near: with(projection.eye_mm, projection.near_mm),
            right_tan_half_fov: with(projection.right, projection.tan_half_fov_y),
            up_aspect: with(projection.up, aspect),
            forward_far: with(projection.forward, projection.far_mm),
        }
    }
}

struct Targets {
    width: u32,
    height: u32,
    depth: wgpu::TextureView,
    /// Several samples a pixel, resolved into the frame.
    color: Option<wgpu::TextureView>,
}

/// A filled buffer, written through the queue: browsers refuse buffers that are mapped at creation
/// when memory is short, and art and battlefields change while a battle runs.
fn filled_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    contents: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: contents.len() as wgpu::BufferAddress,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&buffer, 0, contents);
    buffer
}

/// A vertex buffer that grows with what it holds.
struct Stream {
    label: &'static str,
    usage: wgpu::BufferUsages,
    buffer: wgpu::Buffer,
    capacity: usize,
}

impl Stream {
    fn new(device: &wgpu::Device, label: &'static str, usage: wgpu::BufferUsages) -> Self {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        Self {
            label,
            usage,
            buffer: Self::buffer(device, label, usage, 256),
            capacity: 256,
        }
    }

    fn buffer(
        device: &wgpu::Device,
        label: &str,
        usage: wgpu::BufferUsages,
        size: usize,
    ) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size as wgpu::BufferAddress,
            usage,
            mapped_at_creation: false,
        })
    }

    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) {
        if bytes.len() > self.capacity {
            self.capacity = bytes.len().next_power_of_two();
            self.buffer = Self::buffer(device, self.label, self.usage, self.capacity);
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.buffer, 0, bytes);
        }
    }
}

pub struct GpuBattleRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target_format: wgpu::TextureFormat,
    quality: RenderQuality,
    pipelines: Pipelines,
    globals: wgpu::BindGroup,
    caster_globals: wgpu::BindGroup,
    camera_buffer: wgpu::Buffer,
    atmosphere_buffer: wgpu::Buffer,
    frame_buffer: wgpu::Buffer,
    shadow_map: ShadowMap,
    targets: RefCell<Option<Targets>>,
    atmosphere: &'static AtmosphereProfile,

    library: ModelLibrary,
    loaded: Vec<ArtPack>,
    ground: GroundBatch,
    still_key: Option<StillKey>,
    still: InstanceBatches,
    moving_batches: Batches,
    moving: InstanceBatches,
    marks: Marks,
    mark_vertices: Stream,
    mark_indices: Stream,

    /// Boxes first, then puffs.
    effect_buffer: wgpu::Buffer,
    effect_capacity: usize,
    box_count: u32,
    puff_count: u32,
    pose_layout: wgpu::BindGroupLayout,
    /// The men and their meshes, once their pack is here.
    soldiers: Option<(Crowd, SoldierGpu)>,
    soldier_batches: SoldierBatches,
    heraldry: HeraldryPackage,
    /// Instance buffers reused by every snapshot upload.
    instances: GpuSceneInstances,
    instance_count: u32,

    snapshot: Option<Seen>,
    seconds: f32,
    /// How far the gate has swung, 0 to 1.
    gate_open: f32,
    vfx_budget: VfxBudget,
    vfx_stats: VfxStats,
    /// Width over height of the last rendered target, for the next upload.
    viewport_aspect: Cell<f32>,
}

/// How many the last upload has on the field, in view or not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SoldierCount {
    pub living: u32,
    /// Those of the living who ride.
    pub mounted: u32,
    /// Bodies that still lie there.
    pub fallen: u32,
}

/// What drawing needs of the last snapshot.
#[derive(Clone, Copy)]
struct Seen {
    camera: Camera3d,
    battlefield: FlatBattlefield,
    terrain: TacticalTerrain,
}

impl GpuBattleRenderer {
    /// Behind everything the battle draws; every surface clears to it.
    pub const CLEAR_COLOR: wgpu::Color = wgpu::Color {
        r: 0.055,
        g: 0.047,
        b: 0.035,
        a: 1.0,
    };

    /// A renderer without art: [`Self::load`] hands it the packs a battle needs.
    #[must_use]
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        quality: RenderQuality,
    ) -> Self {
        let heraldry = HeraldryPackage::packaged()
            .expect("packaged heraldry satisfies its checked-in contract");
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Medieval battle globals"),
            entries: &[
                uniform(0),
                uniform(1),
                uniform(2),
                uniform(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let caster_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Medieval shadow caster globals"),
            entries: &[uniform(0), uniform(3)],
        });
        let atmosphere = AtmospherePackage::packaged()
            .default_for(TacticalTerrain::battlefield_foundation().location());
        let buffer = |label, contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            })
        };
        let camera_buffer = buffer(
            "Medieval battle camera",
            bytemuck::bytes_of(&CameraUniform::zeroed()),
        );
        let palette_buffer = buffer(
            "Medieval heraldry palette",
            bytemuck::cast_slice(&heraldry.tinctures()),
        );
        let atmosphere_buffer = buffer(
            "Medieval battle atmosphere",
            bytemuck::bytes_of(&atmosphere.uniform()),
        );
        let frame_buffer = buffer(
            "Medieval battle frame",
            bytemuck::bytes_of(&FrameUniform::zeroed()),
        );
        let shadow_map = ShadowMap::new(device, quality.shadow_size.max(1));
        fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }
        }
        let globals = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Medieval battle globals"),
            layout: &globals_layout,
            entries: &[
                entry(0, &camera_buffer),
                entry(1, &palette_buffer),
                entry(2, &atmosphere_buffer),
                entry(3, &frame_buffer),
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&shadow_map.view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&shadow_map.sampler),
                },
            ],
        });
        let caster_globals = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Medieval shadow caster globals"),
            layout: &caster_layout,
            entries: &[entry(0, &camera_buffer), entry(3, &frame_buffer)],
        });
        let pose_layout = soldiers::pose_layout(device);
        let library = ModelLibrary::new(device, queue);
        let ground = GroundBatch::new(device);
        let pipelines = PipelineMaker {
            device,
            target_format,
            samples: quality.samples,
            plain: quality.plain,
            globals: &globals_layout,
            caster_globals: &caster_layout,
        }
        .make(library.layout(), ground.layout(), &pose_layout);
        Self {
            device: device.clone(),
            queue: queue.clone(),
            target_format,
            quality,
            pipelines,
            globals,
            caster_globals,
            camera_buffer,
            atmosphere_buffer,
            frame_buffer,
            shadow_map,
            targets: RefCell::new(None),
            atmosphere,
            library,
            loaded: Vec::new(),
            ground,
            still_key: None,
            still: InstanceBatches::new(device, "Medieval still scenery"),
            moving_batches: Batches::default(),
            moving: InstanceBatches::new(device, "Medieval moving pieces"),
            marks: Marks::default(),
            mark_vertices: Stream::new(device, "Medieval ground marks", wgpu::BufferUsages::VERTEX),
            mark_indices: Stream::new(
                device,
                "Medieval ground mark indices",
                wgpu::BufferUsages::INDEX,
            ),
            effect_buffer: create_world_instance_buffer(device, INITIAL_INSTANCE_CAPACITY),
            effect_capacity: INITIAL_INSTANCE_CAPACITY,
            box_count: 0,
            puff_count: 0,
            pose_layout,
            soldiers: None,
            soldier_batches: SoldierBatches::default(),
            heraldry,
            instances: GpuSceneInstances::default(),
            instance_count: 0,
            snapshot: None,
            seconds: 0.0,
            gate_open: 0.0,
            vfx_budget: VfxBudget::default(),
            vfx_stats: VfxStats::default(),
            viewport_aspect: Cell::new(DEFAULT_VIEWPORT_ASPECT),
        }
    }

    /// The packs `snapshot` needs that are not loaded yet.
    #[must_use]
    pub fn missing_art(&self, snapshot: &BattleRenderSnapshot) -> Vec<ArtPack> {
        scenery::packs(snapshot)
            .into_iter()
            .filter(|pack| !self.loaded.contains(pack))
            .collect()
    }

    /// Hands over a pack's bytes. A pack that is already there is left as it is.
    ///
    /// # Errors
    ///
    /// If the bytes are not that pack; the renderer keeps what it had.
    pub fn load(&mut self, pack: ArtPack, tar: &[u8]) -> Result<(), String> {
        if self.loaded.contains(&pack) {
            return Ok(());
        }
        let (device, queue) = (&self.device, &self.queue);
        let loaded = if pack == ArtPack::Army {
            self.library.load_army(device, queue, tar).map(|army| {
                self.soldiers = Some((
                    Crowd::new(army.clips.clone()),
                    SoldierGpu::new(device, queue, &self.pose_layout, &army),
                ));
            })
        } else {
            self.library
                .load(device, queue, tar)
                .and_then(|()| self.ground.dress(device, queue, self.library.art()))
        };
        loaded.map_err(|error| format!("{}: {error}", pack.path()))?;
        self.loaded.push(pack);
        self.still_key = None;
        Ok(())
    }

    /// Takes the battle as it is now. `seconds` is a clock for wind, water and other motion that
    /// goes on while the battle is paused; it only has to run forward.
    pub fn upload_snapshot(&mut self, snapshot: &BattleRenderSnapshot, seconds: f32) {
        let (device, queue) = (&self.device, &self.queue);
        let elapsed = (seconds - self.seconds).clamp(0.0, 0.25);
        self.seconds = seconds;
        let ground = Ground::new(snapshot.terrain, snapshot.battlefield);
        let aspect = self.viewport_aspect.get();
        self.ground
            .upload(device, queue, snapshot.terrain, snapshot.battlefield);

        let key = StillKey::of(snapshot, self.loaded.len());
        if self.still_key.as_ref() != Some(&key) {
            let mut batches = Batches::default();
            let density = Density {
                surroundings: self.quality.surroundings,
            };
            scenery::lay_still(
                snapshot,
                &ground,
                &self.library.catalog,
                density,
                &mut batches,
            );
            self.still.upload(device, queue, &batches);
            // Another battle begins with its gate as core has it.
            if self
                .still_key
                .as_ref()
                .is_none_or(|before| !before.same_battlefield(&key))
            {
                self.gate_open = f32::from(u8::from(gate_is_open(snapshot)));
            }
            self.still_key = Some(key);
        }
        let swing = elapsed / GATE_SWING_SECONDS;
        self.gate_open = if gate_is_open(snapshot) {
            (self.gate_open + swing).min(1.0)
        } else {
            (self.gate_open - swing).max(0.0)
        };
        let heraldry = self.heraldry.side_codes(&snapshot.side_presentation);
        self.moving_batches.clear();
        scenery::lay_moving(
            snapshot,
            &ground,
            &self.library.catalog,
            heraldry,
            self.gate_open,
            &mut self.moving_batches,
        );
        self.moving.upload(device, queue, &self.moving_batches);
        marks::paint(snapshot, &ground, &mut self.marks);
        self.mark_vertices
            .write(device, queue, bytemuck::cast_slice(&self.marks.vertices));
        self.mark_indices
            .write(device, queue, bytemuck::cast_slice(&self.marks.indices));

        let mut instances = std::mem::take(&mut self.instances);
        gpu_instances(snapshot, aspect, self.vfx_budget, &mut instances);
        self.vfx_stats = instances.vfx;
        let effects = instances.boxes.len() + instances.puffs.len();
        if effects > self.effect_capacity {
            self.effect_capacity = effects.next_power_of_two();
            self.effect_buffer = create_world_instance_buffer(device, self.effect_capacity);
        }
        let mut offset = 0;
        for part in [&instances.boxes, &instances.puffs] {
            let bytes: &[u8] = bytemuck::cast_slice(part);
            if !bytes.is_empty() {
                queue.write_buffer(&self.effect_buffer, offset, bytes);
            }
            offset += bytes.len() as wgpu::BufferAddress;
        }
        self.box_count = instances.boxes.len() as u32;
        self.puff_count = instances.puffs.len() as u32;
        if let Some((crowd, soldiers)) = &mut self.soldiers {
            crowd.advance(snapshot, seconds);
            let projection = snapshot
                .camera
                .projection_on_terrain(snapshot.battlefield, snapshot.terrain);
            let view = View {
                ground: &ground,
                tan_half_fov: projection.tan_half_fov_y,
                frustum: &Frustum::new(projection, aspect),
                heraldry,
                finest: if self.quality.plain_soldiers {
                    LEVELS - 1
                } else {
                    0
                },
            };
            crowd.draw(&view, &mut self.soldier_batches);
            soldiers.upload(device, queue, &self.soldier_batches);
        }
        self.instances = instances;
        self.instance_count = self.box_count
            + self.puff_count
            + self.moving_batches.len() as u32
            + self
                .soldiers
                .as_ref()
                .map_or(0, |(_, soldiers)| soldiers.drawn());
        self.snapshot = Some(Seen {
            camera: snapshot.camera,
            battlefield: snapshot.battlefield,
            terrain: snapshot.terrain,
        });
        if !std::ptr::eq(self.atmosphere, snapshot.atmosphere) {
            self.atmosphere = snapshot.atmosphere;
            queue.write_buffer(
                &self.atmosphere_buffer,
                0,
                bytemuck::bytes_of(&self.atmosphere.uniform()),
            );
        }
        let frame = frame_uniform(
            snapshot,
            &ground,
            aspect,
            seconds,
            self.shadow_map.size,
            self.target_format.is_srgb(),
            self.quality.samples > 1,
        );
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));
    }

    /// Draws the last uploaded snapshot into `target`.
    pub fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clear_color: wgpu::Color,
    ) {
        let texture = target.texture();
        let width = texture.width().max(1);
        let height = texture.height().max(1);
        let aspect = width as f32 / height as f32;
        self.viewport_aspect.set(aspect);
        let seen = self
            .snapshot
            .expect("a tactical snapshot is uploaded before rendering");
        self.queue.write_buffer(
            &self.camera_buffer,
            0,
            bytemuck::bytes_of(&CameraUniform::from_camera(
                seen.camera,
                seen.battlefield,
                seen.terrain,
                aspect,
            )),
        );
        if self.quality.shadow_size > 0 {
            self.draw_shadows(encoder);
        }

        let mut targets = self.targets.borrow_mut();
        if targets
            .as_ref()
            .is_none_or(|targets| targets.width != width || targets.height != height)
        {
            *targets = Some(self.create_targets(width, height));
        }
        let targets = targets.as_ref().expect("targets exist before the pass");
        let (view, resolve_target) = match &targets.color {
            Some(color) => (color, Some(target)),
            None => (target, None),
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Medieval battle"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: if resolve_target.is_some() {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &targets.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.globals, &[]);
        pass.set_pipeline(&self.pipelines.sky);
        pass.draw(0..3, 0..1);

        pass.set_pipeline(&self.pipelines.models);
        for batches in [&self.still, &self.moving] {
            batches.draw(&mut pass, &self.library, false, true);
        }
        if let Some((_, soldiers)) = &self.soldiers {
            pass.set_pipeline(&self.pipelines.soldiers);
            soldiers.draw(&mut pass, &self.library, 0);
        }
        if self.box_count > 0 {
            pass.set_pipeline(&self.pipelines.boxes);
            pass.set_vertex_buffer(0, self.effect_buffer.slice(..));
            pass.draw(0..BOX_VERTEX_COUNT, 0..self.box_count);
        }
        pass.set_pipeline(&self.pipelines.leaves);
        for batches in [&self.still, &self.moving] {
            batches.draw(&mut pass, &self.library, true, true);
        }
        pass.set_pipeline(&self.pipelines.land);
        self.ground.draw_land(&mut pass);
        pass.set_pipeline(&self.pipelines.water);
        self.ground.draw_water(&mut pass);
        if !self.marks.indices.is_empty() {
            pass.set_pipeline(&self.pipelines.marks);
            pass.set_vertex_buffer(0, self.mark_vertices.buffer.slice(..));
            pass.set_index_buffer(
                self.mark_indices.buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.marks.indices.len() as u32, 0, 0..1);
        }
        if self.puff_count > 0 {
            pass.set_pipeline(&self.pipelines.puffs);
            pass.set_vertex_buffer(0, self.effect_buffer.slice(..));
            pass.draw(
                0..PUFF_VERTEX_COUNT,
                self.box_count..self.box_count + self.puff_count,
            );
        }
    }

    fn draw_shadows(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Medieval sun shadows"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_map.view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.caster_globals, &[]);
        for (pipeline, cutout) in [
            (&self.pipelines.model_shadows, false),
            (&self.pipelines.leaf_shadows, true),
        ] {
            pass.set_pipeline(pipeline);
            for batches in [&self.still, &self.moving] {
                batches.draw(&mut pass, &self.library, cutout, true);
            }
        }
        if let Some((_, soldiers)) = &self.soldiers {
            pass.set_pipeline(&self.pipelines.soldier_shadows);
            soldiers.draw(&mut pass, &self.library, 1);
        }
    }

    fn create_targets(&self, width: u32, height: u32) -> Targets {
        let texture = |label, format, sample_count| {
            self.device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let samples = self.quality.samples;
        Targets {
            width,
            height,
            depth: texture("Medieval battle depth", DEPTH_FORMAT, samples),
            color: (samples > 1)
                .then(|| texture("Medieval battle samples", self.target_format, samples)),
        }
    }

    #[must_use]
    pub fn terrain_vertex_count(&self) -> u32 {
        self.ground.vertex_count()
    }

    /// The soldiers of the last upload; none before their pack is loaded.
    #[must_use]
    pub fn soldiers(&self) -> SoldierCount {
        let [living, mounted, fallen] = self
            .soldiers
            .as_ref()
            .map_or([0; 3], |(crowd, _)| crowd.count());
        SoldierCount {
            living,
            mounted,
            fallen,
        }
    }

    /// What drawing the soldiers of the last upload costs, for measurements.
    #[must_use]
    pub fn soldier_cost(&self) -> SoldierCost {
        self.soldiers
            .as_ref()
            .map_or_else(SoldierCost::default, |(_, soldiers)| SoldierCost {
                texture_bytes: self.library.texture_bytes("battle-army"),
                ..soldiers.cost()
            })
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

    /// What the last snapshot drew besides the still scenery.
    #[must_use]
    pub const fn instance_count(&self) -> u32 {
        self.instance_count
    }
}

fn gate_is_open(snapshot: &BattleRenderSnapshot) -> bool {
    snapshot
        .siege
        .as_ref()
        .is_some_and(|siege| siege.gate_traversable)
}

#[cfg(test)]
mod tests;
