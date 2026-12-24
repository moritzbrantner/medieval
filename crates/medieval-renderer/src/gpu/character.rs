//! Character instances and the GPU buffers of one character archetype.

use bytemuck::{Pod, Zeroable};
use medieval_core::BattleSide;
use wgpu::util::DeviceExt;

use super::INITIAL_INSTANCE_CAPACITY;
use crate::{
    character_assets::CharacterVertex,
    soldier_motion::{POSE_PALETTE_BLOCKS, PosePaletteUniform, SoldierPresentation},
};

/// Character batch drawing core `Knights`: horse and rider, or the fallback.
pub(super) const CAVALRY_ARCHETYPE: usize = 2;

pub(super) const fn flag(value: bool) -> f32 {
    if value { 1.0 } else { 0.0 }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct GpuCharacterInstance {
    pub(super) origin_side: [f32; 4],
    pub(super) visual: [f32; 4],
    /// Body basis X; `w` lifts the left sole.
    pub(super) axis_x_left_lift: [f32; 4],
    /// Body basis Y; `w` lifts the right sole.
    pub(super) axis_y_right_lift: [f32; 4],
    /// Body basis Z (front); `w` selects the pose palette entry.
    pub(super) axis_z_pose: [f32; 4],
}

impl GpuCharacterInstance {
    pub(super) fn new(
        presentation: SoldierPresentation,
        side: BattleSide,
        heraldry_code: u32,
        routed: bool,
        selected: bool,
        order_preview: bool,
    ) -> Self {
        let [axis_x, axis_y, axis_z] = presentation.axes;
        let [left_lift, right_lift] = presentation.foot_lift_mm;
        Self {
            origin_side: [
                presentation.origin[0],
                presentation.origin[1],
                presentation.origin[2],
                match side {
                    BattleSide::Attacker => 0.0,
                    BattleSide::Defender => 1.0,
                },
            ],
            visual: [
                flag(routed),
                flag(selected),
                flag(order_preview),
                heraldry_code as f32,
            ],
            axis_x_left_lift: [axis_x[0], axis_x[1], axis_x[2], left_lift],
            axis_y_right_lift: [axis_y[0], axis_y[1], axis_y[2], right_lift],
            axis_z_pose: [
                axis_z[0],
                axis_z[1],
                axis_z[2],
                presentation.pose_index as f32,
            ],
        }
    }
}

pub(super) struct CharacterGpuBatch {
    pub(super) vertex_buffer: wgpu::Buffer,
    pub(super) vertex_count: u32,
    pub(super) instance_buffer: wgpu::Buffer,
    pub(super) instance_capacity: usize,
    pub(super) instance_count: u32,
    _pose_buffers: [wgpu::Buffer; POSE_PALETTE_BLOCKS],
    pub(super) pose_bind_group: wgpu::BindGroup,
}

impl CharacterGpuBatch {
    pub(super) fn new(
        device: &wgpu::Device,
        label: &str,
        vertices: &[CharacterVertex],
        pose_palette: &[PosePaletteUniform; POSE_PALETTE_BLOCKS],
        pose_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::cast_slice(vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let pose_buffers = pose_palette.each_ref().map(|block| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Medieval character animation pose palette"),
                contents: bytemuck::bytes_of(block),
                usage: wgpu::BufferUsages::UNIFORM,
            })
        });
        let pose_entries: [wgpu::BindGroupEntry; POSE_PALETTE_BLOCKS] =
            std::array::from_fn(|block| wgpu::BindGroupEntry {
                binding: block as u32,
                resource: pose_buffers[block].as_entire_binding(),
            });
        let pose_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Medieval character animation pose bind group"),
            layout: pose_layout,
            entries: &pose_entries,
        });
        Self {
            _pose_buffers: pose_buffers,
            pose_bind_group,
            vertex_buffer,
            vertex_count: u32::try_from(vertices.len())
                .expect("character mesh vertex count fits in u32"),
            instance_buffer: create_character_instance_buffer(device, INITIAL_INSTANCE_CAPACITY),
            instance_capacity: INITIAL_INSTANCE_CAPACITY,
            instance_count: 0,
        }
    }

    pub(super) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        instances: &[GpuCharacterInstance],
    ) {
        if instances.len() > self.instance_capacity {
            self.instance_capacity = instances.len().next_power_of_two();
            self.instance_buffer = create_character_instance_buffer(device, self.instance_capacity);
        }
        if !instances.is_empty() {
            queue.write_buffer(&self.instance_buffer, 0, bytemuck::cast_slice(instances));
        }
        self.instance_count =
            u32::try_from(instances.len()).expect("character instance count fits in u32");
    }
}

fn create_character_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Medieval 3D tactical character instances"),
        size: (capacity.max(1) * std::mem::size_of::<GpuCharacterInstance>())
            as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
