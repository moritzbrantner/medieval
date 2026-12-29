//! Render pipelines and the vertex layouts the shaders expect.

use super::{
    models::{GpuModelVertex, ModelInstance},
    shadow::SHADOW_FORMAT,
    soldiers::GpuFigureVertex,
    world_instance::GpuWorldInstance,
};
use crate::{TerrainVertex, WaterVertex, crowd::SoldierInstance, marks::MarkVertex};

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
const SOLDIER_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] = [
    layout::<GpuFigureVertex>(
        VERTEX,
        &wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Snorm8x4, 2 => Float32x2, 3 => Float32x2, 4 => Uint8x4,
            5 => Unorm8x4
        ],
    ),
    layout::<SoldierInstance>(
        INSTANCE,
        &wgpu::vertex_attr_array![6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x4],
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
    source: &'a str,
    entry_points: [&'a str; 2],
    buffers: &'a [Option<wgpu::VertexBufferLayout<'static>>],
    groups: &'a [&'a wgpu::BindGroupLayout],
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
    pub(super) soldiers: wgpu::RenderPipeline,
    pub(super) boxes: wgpu::RenderPipeline,
    pub(super) puffs: wgpu::RenderPipeline,
    pub(super) marks: wgpu::RenderPipeline,
    pub(super) model_shadows: wgpu::RenderPipeline,
    pub(super) leaf_shadows: wgpu::RenderPipeline,
    pub(super) soldier_shadows: wgpu::RenderPipeline,
}

impl PipelineMaker<'_> {
    pub(super) fn make(
        &self,
        models: &wgpu::BindGroupLayout,
        ground: &wgpu::BindGroupLayout,
        poses: &wgpu::BindGroupLayout,
    ) -> Pipelines {
        let less = wgpu::CompareFunction::LessEqual;
        let solid = |label, source, entry_points, buffers, groups| Draw {
            label,
            source,
            entry_points,
            buffers,
            groups,
            blend: false,
            depth: less,
            coverage: false,
        };
        let effects = super::EFFECTS_SHADER;
        let (ground, soldiers, models) = ([ground], [models, poses], [models]);
        Pipelines {
            sky: self.pipeline(&Draw {
                depth: wgpu::CompareFunction::Always,
                ..solid(
                    "Medieval sky",
                    super::SKY_SHADER,
                    ["vs_sky", "fs_sky"],
                    &[],
                    &[],
                )
            }),
            land: self.pipeline(&solid(
                "Medieval land",
                super::GROUND_SHADER,
                ["vs_ground", "fs_ground"],
                &LAND_BUFFERS,
                &ground,
            )),
            water: self.pipeline(&Draw {
                blend: true,
                ..solid(
                    "Medieval river",
                    super::GROUND_SHADER,
                    ["vs_water", "fs_water"],
                    &WATER_BUFFERS,
                    &ground,
                )
            }),
            models: self.pipeline(&solid(
                "Medieval kit pieces",
                super::MODELS_SHADER,
                ["vs_model", "fs_model"],
                &MODEL_BUFFERS,
                &models,
            )),
            leaves: self.pipeline(&Draw {
                coverage: self.samples > 1,
                ..solid(
                    "Medieval leaves",
                    super::MODELS_SHADER,
                    ["vs_model", "fs_model"],
                    &MODEL_BUFFERS,
                    &models,
                )
            }),
            soldiers: self.pipeline(&solid(
                "Medieval soldiers",
                super::SOLDIERS_SHADER,
                ["vs_soldier", "fs_soldier"],
                &SOLDIER_BUFFERS,
                &soldiers,
            )),
            boxes: self.pipeline(&solid(
                "Medieval effect boxes",
                effects,
                ["vs_box", "fs_box"],
                &BOX_BUFFERS,
                &[],
            )),
            puffs: self.pipeline(&Draw {
                blend: true,
                ..solid(
                    "Medieval dust and smoke",
                    effects,
                    ["vs_puff", "fs_puff"],
                    &BOX_BUFFERS,
                    &[],
                )
            }),
            marks: self.pipeline(&Draw {
                blend: true,
                ..solid(
                    "Medieval ground marks",
                    effects,
                    ["vs_mark", "fs_mark"],
                    &MARK_BUFFERS,
                    &[],
                )
            }),
            model_shadows: self.caster(
                "Medieval kit shadows",
                super::MODELS_SHADER,
                "vs_model_shadow",
                None,
                &MODEL_BUFFERS,
                &models,
            ),
            leaf_shadows: self.caster(
                "Medieval leaf shadows",
                super::MODELS_SHADER,
                "vs_model_shadow",
                Some("fs_model_shadow"),
                &MODEL_BUFFERS,
                &models,
            ),
            soldier_shadows: self.caster(
                "Medieval soldier shadows",
                super::SOLDIERS_SHADER,
                "vs_soldier_shadow",
                None,
                &SOLDIER_BUFFERS,
                &soldiers,
            ),
        }
    }

    fn shader(&self, label: &str, source: &str) -> wgpu::ShaderModule {
        self.device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(super::module(source).into()),
            })
    }

    fn pipeline_layout(
        &self,
        globals: &wgpu::BindGroupLayout,
        groups: &[&wgpu::BindGroupLayout],
    ) -> wgpu::PipelineLayout {
        let groups: Vec<_> = std::iter::once(globals)
            .chain(groups.iter().copied())
            .map(Some)
            .collect();
        self.device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Medieval battle pipeline layout"),
                bind_group_layouts: &groups,
                immediate_size: 0,
            })
    }

    fn pipeline(&self, draw: &Draw<'_>) -> wgpu::RenderPipeline {
        let shader = self.shader(draw.label, draw.source);
        let layout = self.pipeline_layout(self.globals, draw.groups);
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
        groups: &[&wgpu::BindGroupLayout],
    ) -> wgpu::RenderPipeline {
        let shader = self.shader(label, source);
        let layout = self.pipeline_layout(self.caster_globals, groups);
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
