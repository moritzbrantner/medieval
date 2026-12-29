//! Render pipelines and the vertex layouts the shaders expect.

use super::{
    character::GpuCharacterInstance,
    models::{GpuModelVertex, ModelInstance},
    shadow::SHADOW_FORMAT,
    world_instance::GpuWorldInstance,
};
use crate::{TerrainVertex, WaterVertex, character_assets::CharacterVertex, marks::MarkVertex};

pub(super) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;

const fn layout<T>(
    step_mode: wgpu::VertexStepMode,
    attributes: &'static [wgpu::VertexAttribute],
) -> Option<wgpu::VertexBufferLayout<'static>> {
    Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<T>() as wgpu::BufferAddress,
        step_mode,
        attributes,
    })
}

const VERTEX: wgpu::VertexStepMode = wgpu::VertexStepMode::Vertex;
const INSTANCE: wgpu::VertexStepMode = wgpu::VertexStepMode::Instance;

const BOX_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [layout::<GpuWorldInstance>(
    INSTANCE,
    &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
)];
const MARK_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [layout::<MarkVertex>(
    VERTEX,
    &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
)];
const LAND_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [layout::<TerrainVertex>(
    VERTEX,
    &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
)];
const WATER_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [layout::<WaterVertex>(
    VERTEX,
    &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32],
)];
const MODEL_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] = [
    layout::<GpuModelVertex>(
        VERTEX,
        &wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm8x4, 2 => Float32x2, 3 => Unorm8x4],
    ),
    layout::<ModelInstance>(
        INSTANCE,
        &wgpu::vertex_attr_array![
            4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4
        ],
    ),
];
const CHARACTER_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] = [
    layout::<CharacterVertex>(
        VERTEX,
        &wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 9 => Float32x4],
    ),
    layout::<GpuCharacterInstance>(
        INSTANCE,
        &wgpu::vertex_attr_array![
            5 => Float32x4, 6 => Float32x4, 10 => Float32x4, 11 => Float32x4, 12 => Float32x4
        ],
    ),
];

/// What the pipelines share.
pub(super) struct PipelineMaker<'a> {
    pub(super) device: &'a wgpu::Device,
    pub(super) target_format: wgpu::TextureFormat,
    pub(super) samples: u32,
    pub(super) plain: bool,
    /// Camera, light, frame and shadow map.
    pub(super) globals: &'a wgpu::BindGroupLayout,
    /// The same without the shadow map, for drawing it.
    pub(super) caster_globals: &'a wgpu::BindGroupLayout,
}

struct Draw<'a> {
    label: &'a str,
    source: [&'a str; 2],
    entry_points: [&'a str; 2],
    buffers: &'a [Option<wgpu::VertexBufferLayout<'static>>],
    group: Option<&'a wgpu::BindGroupLayout>,
    blend: bool,
    depth: wgpu::CompareFunction,
    coverage: bool,
}

pub(super) struct Pipelines {
    pub(super) sky: wgpu::RenderPipeline,
    pub(super) land: wgpu::RenderPipeline,
    pub(super) water: wgpu::RenderPipeline,
    pub(super) models: wgpu::RenderPipeline,
    pub(super) leaves: wgpu::RenderPipeline,
    pub(super) characters: wgpu::RenderPipeline,
    pub(super) boxes: wgpu::RenderPipeline,
    pub(super) puffs: wgpu::RenderPipeline,
    pub(super) marks: wgpu::RenderPipeline,
    pub(super) model_shadows: wgpu::RenderPipeline,
    pub(super) leaf_shadows: wgpu::RenderPipeline,
    pub(super) character_shadows: wgpu::RenderPipeline,
}

impl PipelineMaker<'_> {
    pub(super) fn make(
        &self,
        models: &wgpu::BindGroupLayout,
        ground: &wgpu::BindGroupLayout,
        poses: &wgpu::BindGroupLayout,
    ) -> Pipelines {
        const COMMON: &str = super::COMMON_SHADER;
        let less = wgpu::CompareFunction::LessEqual;
        let solid = |label, source, entry_points, buffers, group| Draw {
            label,
            source: [COMMON, source],
            entry_points,
            buffers,
            group,
            blend: false,
            depth: less,
            coverage: false,
        };
        let effects = super::EFFECTS_SHADER;
        Pipelines {
            sky: self.pipeline(&Draw {
                depth: wgpu::CompareFunction::Always,
                ..solid(
                    "Medieval sky",
                    super::SKY_SHADER,
                    ["vs_sky", "fs_sky"],
                    &[],
                    None,
                )
            }),
            land: self.pipeline(&solid(
                "Medieval land",
                super::GROUND_SHADER,
                ["vs_ground", "fs_ground"],
                &LAND_BUFFERS,
                Some(ground),
            )),
            water: self.pipeline(&Draw {
                blend: true,
                ..solid(
                    "Medieval river",
                    super::GROUND_SHADER,
                    ["vs_water", "fs_water"],
                    &WATER_BUFFERS,
                    Some(ground),
                )
            }),
            models: self.pipeline(&solid(
                "Medieval kit pieces",
                super::MODELS_SHADER,
                ["vs_model", "fs_model"],
                &MODEL_BUFFERS,
                Some(models),
            )),
            leaves: self.pipeline(&Draw {
                coverage: self.samples > 1,
                ..solid(
                    "Medieval leaves",
                    super::MODELS_SHADER,
                    ["vs_model", "fs_model"],
                    &MODEL_BUFFERS,
                    Some(models),
                )
            }),
            characters: self.pipeline(&solid(
                "Medieval characters",
                super::CHARACTERS_SHADER,
                ["vs_character", "fs_character"],
                &CHARACTER_BUFFERS,
                Some(poses),
            )),
            boxes: self.pipeline(&solid(
                "Medieval effect boxes",
                effects,
                ["vs_box", "fs_box"],
                &BOX_BUFFERS,
                None,
            )),
            puffs: self.pipeline(&Draw {
                blend: true,
                ..solid(
                    "Medieval dust and smoke",
                    effects,
                    ["vs_puff", "fs_puff"],
                    &BOX_BUFFERS,
                    None,
                )
            }),
            marks: self.pipeline(&Draw {
                blend: true,
                ..solid(
                    "Medieval ground marks",
                    effects,
                    ["vs_mark", "fs_mark"],
                    &MARK_BUFFERS,
                    None,
                )
            }),
            model_shadows: self.caster(
                "Medieval kit shadows",
                super::MODELS_SHADER,
                "vs_model_shadow",
                None,
                &MODEL_BUFFERS,
                models,
            ),
            leaf_shadows: self.caster(
                "Medieval leaf shadows",
                super::MODELS_SHADER,
                "vs_model_shadow",
                Some("fs_model_shadow"),
                &MODEL_BUFFERS,
                models,
            ),
            character_shadows: self.caster(
                "Medieval character shadows",
                super::CHARACTERS_SHADER,
                "vs_character_shadow",
                None,
                &CHARACTER_BUFFERS,
                poses,
            ),
        }
    }

    fn shader(&self, label: &str, source: [&str; 2]) -> wgpu::ShaderModule {
        self.device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.concat().into()),
            })
    }

    fn pipeline_layout(&self, groups: &[Option<&wgpu::BindGroupLayout>]) -> wgpu::PipelineLayout {
        self.device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Medieval battle pipeline layout"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
    }

    fn pipeline(&self, draw: &Draw<'_>) -> wgpu::RenderPipeline {
        let shader = self.shader(draw.label, draw.source);
        let layout = match draw.group {
            Some(group) => self.pipeline_layout(&[Some(self.globals), Some(group)]),
            None => self.pipeline_layout(&[Some(self.globals)]),
        };
        let constants = [("plain", f64::from(u8::from(self.plain)))];
        let options = wgpu::PipelineCompilationOptions {
            constants: &constants,
            ..Default::default()
        };
        let background = draw.depth == wgpu::CompareFunction::Always;
        self.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(draw.label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(draw.entry_points[0]),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: draw.buffers,
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(!draw.blend && !background),
                    depth_compare: Some(draw.depth),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: self.samples,
                    alpha_to_coverage_enabled: draw.coverage,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(draw.entry_points[1]),
                    compilation_options: options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format: self.target_format,
                        blend: draw.blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
    }

    fn caster(
        &self,
        label: &str,
        source: &str,
        vertex: &str,
        fragment: Option<&str>,
        buffers: &[Option<wgpu::VertexBufferLayout<'static>>],
        group: &wgpu::BindGroupLayout,
    ) -> wgpu::RenderPipeline {
        let shader = self.shader(label, [super::COMMON_SHADER, source]);
        let layout = self.pipeline_layout(&[Some(self.caster_globals), Some(group)]);
        self.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: SHADOW_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState {
                        constant: 2,
                        slope_scale: 2.0,
                        clamp: 0.0,
                    },
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: fragment.map(|entry_point| wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry_point),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            })
    }
}
