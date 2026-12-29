// Animation state × phase × joint rigid skin transforms: (rotation quat,
// translation). WebGL2 caps a uniform block at 16 KiB, so the palette spans
// two blocks: locomotion clips, then combat and reaction clips.
struct PosePalette {
    entries: array<vec4<f32>, 960>,
};

@group(1) @binding(0)
var<uniform> pose_palette: PosePalette;

@group(1) @binding(1)
var<uniform> action_pose_palette: PosePalette;

fn pose_entry(index: u32) -> vec4<f32> {
    if index < 960u {
        return pose_palette.entries[index];
    }
    return action_pose_palette.entries[index - 960u];
}

struct CharacterVertexInput {
    @location(3) position_role: vec4<f32>,
    @location(4) normal_padding: vec4<f32>,
    @location(5) origin_side: vec4<f32>,
    @location(6) visual: vec4<f32>,
    @location(9) skin: vec4<f32>,
    @location(10) axis_x_left_lift: vec4<f32>,
    @location(11) axis_y_right_lift: vec4<f32>,
    @location(12) axis_z_pose: vec4<f32>,
};

struct CharacterVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) material_role: f32,
    @location(2) side: f32,
    @location(3) routed: f32,
    @location(4) selected: f32,
    @location(5) order_preview: f32,
    @location(6) heraldry_uv: vec2<f32>,
    @location(7) heraldry: f32,
    @location(8) world_position: vec3<f32>,
};

fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn posed_character(input: CharacterVertexInput) -> CharacterVertexOutput {
    let joint = u32(input.skin.x + 0.5);
    // Terrain contact: lift a sole toward the hip before posing the leg.
    var bind_position = input.position_role.xyz;
    if joint == 2u {
        bind_position.y += input.axis_x_left_lift.w * input.skin.y;
    } else if joint == 3u {
        bind_position.y += input.axis_y_right_lift.w * input.skin.y;
    }
    let entry = (u32(input.axis_z_pose.w + 0.5) * 6u + joint) * 2u;
    let rotation = pose_entry(entry);
    let posed = quat_rotate(rotation, bind_position) + pose_entry(entry + 1u).xyz;
    let posed_normal = quat_rotate(rotation, input.normal_padding.xyz);
    let body = mat3x3<f32>(
        input.axis_x_left_lift.xyz,
        input.axis_y_right_lift.xyz,
        input.axis_z_pose.xyz,
    );
    let world_position = input.origin_side.xyz + body * posed;

    var output: CharacterVertexOutput;
    output.position = project_world(world_position);
    output.normal = body * posed_normal;
    output.material_role = input.position_role.w;
    output.side = input.origin_side.w;
    output.routed = input.visual.x;
    output.selected = input.visual.y;
    output.order_preview = input.visual.z;
    output.heraldry_uv = input.skin.zw;
    output.heraldry = input.visual.w;
    output.world_position = world_position;
    return output;
}

@fragment
fn fs_character(input: CharacterVertexOutput) -> @location(0) vec4<f32> {
    let role = u32(clamp(input.material_role + 0.5, 0.0, 6.0));
    let code = u32(input.heraldry + 0.5);
    var color = character_palette.colors[(code % 16u) * 7u + role].rgb;
    if input.heraldry_uv.x >= 0.0 {
        color = heraldry_tincture(code, input.heraldry_uv);
    }
    if input.routed > 0.5 {
        color = color * 0.42 + vec3<f32>(0.28, 0.28, 0.28);
    }
    if input.selected > 0.5 {
        color = color * 0.45 + vec3<f32>(0.95, 0.78, 0.18) * 0.55;
    }
    if input.order_preview > 0.5 {
        color = color * 0.72 + vec3<f32>(0.24, 0.24, 0.24);
    }
    return shade(matte(to_linear(color), input.normal), input.world_position);
}

@vertex
fn vs_character(input: CharacterVertexInput) -> CharacterVertexOutput {
    return posed_character(input);
}

@vertex
fn vs_character_shadow(input: CharacterVertexInput) -> @builtin(position) vec4<f32> {
    let point = vec4<f32>(posed_character(input).world_position, 1.0);
    return vec4<f32>(
        dot(frame.shadow_u, point) * 2.0 - 1.0,
        1.0 - dot(frame.shadow_v, point) * 2.0,
        dot(frame.shadow_depth, point),
        1.0,
    );
}
