// World material IDs. `gpu/material.rs` owns them; a test there compares the two lists.
const RAIN_MATERIAL: f32 = 0.0;
const ARROW_MATERIAL: f32 = 1.0;
const RUBBLE_MATERIAL: f32 = 2.0;
const SPLINTER_MATERIAL: f32 = 3.0;
const DUST_MATERIAL: f32 = 4.0;
const SMOKE_MATERIAL: f32 = 5.0;
const SPARK_MATERIAL: f32 = 6.0;

fn is_material(value: f32, material: f32) -> bool {
    return abs(value - material) < 0.5;
}

struct BoxInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) center_material: vec4<f32>,
    // Half extents and opacity.
    @location(1) half_extent: vec4<f32>,
    // Turn about the vertical, then about the box's own Z; a seed.
    @location(2) turn: vec4<f32>,
};

struct BoxOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) material: f32,
    @location(2) world_position: vec3<f32>,
};

fn cube_vertex(index: u32) -> vec3<f32> {
    let triangle = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let uv = triangle[index % 6u];
    switch index / 6u {
        case 0u: { return vec3<f32>(uv.x, uv.y, 1.0); }
        case 1u: { return vec3<f32>(-uv.x, uv.y, -1.0); }
        case 2u: { return vec3<f32>(-1.0, uv.y, -uv.x); }
        case 3u: { return vec3<f32>(1.0, uv.y, uv.x); }
        case 4u: { return vec3<f32>(uv.x, 1.0, -uv.y); }
        default: { return vec3<f32>(uv.x, -1.0, uv.y); }
    }
}

fn cube_normal(index: u32) -> vec3<f32> {
    switch index / 6u {
        case 0u: { return vec3<f32>(0.0, 0.0, 1.0); }
        case 1u: { return vec3<f32>(0.0, 0.0, -1.0); }
        case 2u: { return vec3<f32>(-1.0, 0.0, 0.0); }
        case 3u: { return vec3<f32>(1.0, 0.0, 0.0); }
        case 4u: { return vec3<f32>(0.0, 1.0, 0.0); }
        default: { return vec3<f32>(0.0, -1.0, 0.0); }
    }
}


fn turned(point: vec3<f32>, turn: vec2<f32>) -> vec3<f32> {
    let c = cos(turn);
    let s = sin(turn);
    let raised = vec3<f32>(point.x * c.y - point.y * s.y, point.x * s.y + point.y * c.y, point.z);
    return vec3<f32>(raised.x * c.x - raised.z * s.x, raised.y, raised.x * s.x + raised.z * c.x);
}

@vertex
fn vs_box(input: BoxInput) -> BoxOutput {
    let local = cube_vertex(input.vertex_index) * input.half_extent.xyz;
    var output: BoxOutput;
    output.world_position = input.center_material.xyz + turned(local, input.turn.xy);
    output.position = project_world(output.world_position);
    output.normal = turned(cube_normal(input.vertex_index), input.turn.xy);
    output.material = input.center_material.w;
    return output;
}

@fragment
fn fs_box(input: BoxOutput) -> @location(0) vec4<f32> {
    if is_material(input.material, RAIN_MATERIAL) {
        // Streaks catch ambient light only; fog keeps distant rain soft.
        let streak = atmosphere.precipitation.rgb * (atmosphere.ambient_color.rgb + vec3<f32>(0.25));
        return vec4<f32>(output(fogged(streak, input.world_position)), 1.0);
    }
    var color = vec3<f32>(0.42, 0.40, 0.36);
    if is_material(input.material, ARROW_MATERIAL) {
        color = vec3<f32>(0.55, 0.45, 0.30);
    } else if is_material(input.material, SPLINTER_MATERIAL) {
        color = vec3<f32>(0.55, 0.40, 0.24);
    }
    return shade(matte(to_linear(color), input.normal), input.world_position);
}

// Dust, smoke and sparks: soft puffs that face the camera.
struct PuffOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) material_opacity_seed: vec3<f32>,
    @location(2) world_position: vec3<f32>,
};

@vertex
fn vs_puff(input: BoxInput) -> PuffOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let local = corners[input.vertex_index];
    let radius = max(input.half_extent.x, input.half_extent.y) * 1.7;
    var output: PuffOutput;
    output.world_position = input.center_material.xyz
        + (camera.right_tan_half_fov.xyz * local.x + camera.up_aspect.xyz * local.y) * radius;
    output.position = project_world(output.world_position);
    output.local = local;
    output.material_opacity_seed = vec3<f32>(input.center_material.w, input.half_extent.w, input.turn.w);
    return output;
}

@fragment
fn fs_puff(input: PuffOutput) -> @location(0) vec4<f32> {
    let material = input.material_opacity_seed.x;
    let opacity = clamp(input.material_opacity_seed.y, 0.0, 1.0);
    let radius = length(input.local);
    if is_material(material, SPARK_MATERIAL) {
        let glow = pow(max(1.0 - radius, 0.0), 2.2);
        return vec4<f32>(output(vec3<f32>(1.0, 0.86, 0.48)), glow * opacity);
    }
    let billow = soil_noise(input.local * 2.3 + vec2<f32>(input.material_opacity_seed.z * 37.0, frame.params.x * 0.35));
    let body = smoothstep(1.0, 0.25, radius + (billow - 0.5) * 0.7);
    var base = vec3<f32>(0.62, 0.54, 0.41);
    if is_material(material, SMOKE_MATERIAL) {
        base = vec3<f32>(0.24, 0.23, 0.22);
    }
    let lit = base * (atmosphere.ambient_color.rgb * 0.75 + atmosphere.sun_color.rgb * 0.75);
    return vec4<f32>(output(fogged(lit, input.world_position)), body * opacity * 0.8);
}

// Marks on the ground: zones, objectives, selection, facing.
struct MarkInput {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct MarkOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_mark(input: MarkInput) -> MarkOutput {
    var output: MarkOutput;
    // Slightly towards the eye, so the ground they lie on never covers them.
    let toward = normalize(camera.eye_near.xyz - input.position);
    output.position = project_world(input.position + toward * (60.0 + distance(camera.eye_near.xyz, input.position) * 0.002));
    output.color = input.color;
    return output;
}

@fragment
fn fs_mark(input: MarkOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(output(input.color.rgb), input.color.a);
}
