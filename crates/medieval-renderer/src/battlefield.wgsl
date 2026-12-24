struct CameraUniform {
    eye_near: vec4<f32>,
    right_tan_half_fov: vec4<f32>,
    up_aspect: vec4<f32>,
    forward_far: vec4<f32>,
};

// Eight heraldry palette slots of seven material roles each.
struct CharacterPalette {
    colors: array<vec4<f32>, 56>,
};

// World material IDs. `gpu/material.rs` owns them; a test there compares the
// two lists. VFX instances (21 to 26) carry their opacity in `visual.z` (the
// `elevation` varying). IDs from the banner base up are flags; the offset is
// the heraldry code (palette slot + 16 * division).
const ATTACKER_ZONE_MATERIAL: f32 = 3.0;
const DEFENDER_ZONE_MATERIAL: f32 = 4.0;
const FOLIAGE_MATERIAL: f32 = 5.0;
const WATER_MATERIAL: f32 = 6.0;
const FORD_MATERIAL: f32 = 7.0;
const WALL_MATERIAL: f32 = 8.0;
const CLOSED_GATE_MATERIAL: f32 = 9.0;
const TIMBER_MATERIAL: f32 = 10.0;
const TOWER_MATERIAL: f32 = 11.0;
const NEUTRAL_OBJECTIVE_MATERIAL: f32 = 12.0;
const ATTACKER_OBJECTIVE_MATERIAL: f32 = 13.0;
const DEFENDER_OBJECTIVE_MATERIAL: f32 = 14.0;
const FACING_MATERIAL: f32 = 15.0;
const LANDSCAPE_MATERIAL: f32 = 16.0;
const WOOD_MATERIAL: f32 = 17.0;
const SHADOW_MATERIAL: f32 = 18.0;
const ROAD_MATERIAL: f32 = 19.0;
const RAIN_MATERIAL: f32 = 20.0;
const ARROW_MATERIAL: f32 = 21.0;
const DUST_MATERIAL: f32 = 22.0;
const SPARK_MATERIAL: f32 = 23.0;
const SMOKE_MATERIAL: f32 = 24.0;
const RUBBLE_MATERIAL: f32 = 25.0;
const SPLINTER_MATERIAL: f32 = 26.0;
const BANNER_MATERIAL_BASE: f32 = 32.0;

fn is_material(value: f32, material: f32) -> bool {
    return abs(value - material) < 0.5;
}

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

@group(0) @binding(1)
var<uniform> character_palette: CharacterPalette;

// Renderer-owned battlefield atmosphere profile (atmosphere.rs). Pure
// presentation: no gameplay rule reads it.
struct AtmosphereUniform {
    // xyz: unit vector towards the sun; w: sky sun-glow strength.
    sun_direction_glow: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_zenith: vec4<f32>,
    sky_horizon: vec4<f32>,
    // rgb: fog colour; w: density per millimetre.
    fog: vec4<f32>,
    precipitation: vec4<f32>,
};

@group(0) @binding(2)
var<uniform> atmosphere: AtmosphereUniform;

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

struct VertexInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) center_material: vec4<f32>,
    @location(1) half_extent_routed: vec4<f32>,
    @location(2) visual: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) material: f32,
    @location(2) routed: f32,
    @location(3) selected: f32,
    @location(4) order_preview: f32,
    @location(5) elevation: f32,
    @location(6) heraldry_uv: vec2<f32>,
    // Instance-local cube coordinate (-1..1) and world position, for
    // procedural water, ford, and road surfaces.
    @location(7) local: vec3<f32>,
    @location(8) world_position: vec3<f32>,
};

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

fn project_world(world_position: vec3<f32>) -> vec4<f32> {
    let relative = world_position - camera.eye_near.xyz;
    let view_x = dot(relative, camera.right_tan_half_fov.xyz);
    let view_y = dot(relative, camera.up_aspect.xyz);
    let view_z = dot(relative, camera.forward_far.xyz);
    let base_tan_half_fov = max(camera.right_tan_half_fov.w, 0.0001);
    let aspect = max(camera.up_aspect.w, 0.0001);
    let tan_half_x = base_tan_half_fov * max(aspect, 1.0);
    let tan_half_y = base_tan_half_fov / min(aspect, 1.0);
    let near = camera.eye_near.w;
    let far = camera.forward_far.w;
    let depth_a = far / (far - near);
    let depth_b = near * far / (far - near);
    return vec4<f32>(
        view_x / tan_half_x,
        view_y / tan_half_y,
        depth_a * view_z - depth_b,
        view_z,
    );
}

struct SkyOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) index: u32) -> SkyOutput {
    var point = vec2<f32>(-1.0, -1.0);
    if index == 1u {
        point = vec2<f32>(3.0, -1.0);
    } else if index == 2u {
        point = vec2<f32>(-1.0, 3.0);
    }
    var output: SkyOutput;
    output.position = vec4<f32>(point, 0.9999, 1.0);
    output.uv = point * 0.5 + vec2<f32>(0.5);
    return output;
}

@fragment
fn fs_sky(input: SkyOutput) -> @location(0) vec4<f32> {
    // Reconstruct the world view ray so the gradient and sun glow follow
    // the camera and the profile's sun.
    let ndc = input.uv * 2.0 - vec2<f32>(1.0);
    // Same horizontal/vertical fov split as `project_world`.
    let base_tan_half_fov = max(camera.right_tan_half_fov.w, 0.0001);
    let aspect = max(camera.up_aspect.w, 0.0001);
    let ray = normalize(
        camera.forward_far.xyz
            + camera.right_tan_half_fov.xyz * ndc.x * base_tan_half_fov * max(aspect, 1.0)
            + camera.up_aspect.xyz * ndc.y * base_tan_half_fov / min(aspect, 1.0),
    );
    let height = smoothstep(-0.05, 0.55, ray.y);
    let gradient = mix(atmosphere.sky_horizon.rgb, atmosphere.sky_zenith.rgb, height);
    let sun_alignment = max(dot(ray, atmosphere.sun_direction_glow.xyz), 0.0);
    let glow = (pow(sun_alignment, 24.0) + pow(sun_alignment, 600.0) * 2.0)
        * atmosphere.sun_direction_glow.w;
    return vec4<f32>(gradient + atmosphere.sun_color.rgb * glow, 1.0);
}

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var local = cube_vertex(input.vertex_index);
    var normal = cube_normal(input.vertex_index);
    // The same small instanced world mesh renders tapered, layered conifer
    // crowns. This is presentation geometry, independent of forest legality.
    if is_material(input.center_material.w, FOLIAGE_MATERIAL) {
        let taper = mix(1.0, 0.10, (local.y + 1.0) * 0.5);
        local.x *= taper;
        local.z *= taper;
        if abs(normal.y) < 0.5 {
            normal = normalize(vec3<f32>(normal.x, 0.72, normal.z));
        }
    }
    let world_position = input.center_material.xyz + local * input.half_extent_routed.xyz;

    var output: VertexOutput;
    output.position = project_world(world_position);
    output.normal = normal;
    output.material = input.center_material.w;
    output.routed = input.half_extent_routed.w;
    output.selected = input.visual.x;
    output.order_preview = input.visual.y;
    output.elevation = input.visual.z;
    output.heraldry_uv = vec2<f32>(-1.0);
    output.local = local;
    // Road strips run along their longer horizontal extent; normalise so
    // `local.z` is always across the road.
    if is_material(input.center_material.w, ROAD_MATERIAL)
        && input.half_extent_routed.z > input.half_extent_routed.x {
        output.local = local.zyx;
    }
    output.world_position = world_position;
    if input.center_material.w > BANNER_MATERIAL_BASE - 0.5 {
        // Flags lie along their longer horizontal extent.
        let along = select(local.z, local.x, input.half_extent_routed.x >= input.half_extent_routed.z);
        output.heraldry_uv = vec2<f32>(along, local.y) * 0.5 + vec2<f32>(0.5);
    }
    return output;
}

fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

@vertex
fn vs_character(input: CharacterVertexInput) -> CharacterVertexOutput {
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

// Lights a surface with the profile's sun and ambient term, then blends in
// distance fog from the camera eye.
fn shade(color: vec3<f32>, normal: vec3<f32>, world_position: vec3<f32>) -> vec4<f32> {
    let diffuse = max(dot(normalize(normal), atmosphere.sun_direction_glow.xyz), 0.0);
    let lit = color * (atmosphere.ambient_color.rgb + atmosphere.sun_color.rgb * diffuse);
    return vec4<f32>(fogged(lit, world_position), 1.0);
}

fn fogged(color: vec3<f32>, world_position: vec3<f32>) -> vec3<f32> {
    let view_distance = distance(world_position, camera.eye_near.xyz);
    let fog_amount = 1.0 - exp(-view_distance * atmosphere.fog.w);
    return mix(color, atmosphere.fog.rgb, fog_amount);
}

// Whether `uv` (0..1, v up) lies on the charge of a heraldic division.
// Divisions follow `DIVISIONS` in heraldry.rs; each one is a distinct shape,
// so opposing armies differ without relying on hue.
fn heraldic_charge(division: u32, uv: vec2<f32>) -> bool {
    let centered = uv - vec2<f32>(0.5);
    switch division {
        case 1u: { return uv.x > 0.5; }
        case 2u: { return uv.y < 0.5; }
        case 3u: { return abs(centered.x) < 0.11 || abs(centered.y) < 0.11; }
        case 4u: { return abs(centered.x - centered.y) < 0.13 || abs(centered.x + centered.y) < 0.13; }
        case 5u: {
            let peak = 0.78 - 1.1 * abs(centered.x);
            return uv.y < peak && uv.y > peak - 0.26;
        }
        case 6u: { return abs(centered.x + centered.y) < 0.15; }
        case 7u: { return (uv.x > 0.5) != (uv.y > 0.5); }
        case 8u: {
            let band = fract(uv.y * 3.0);
            return band > 0.32 && band < 0.68;
        }
        case 9u: {
            let cell = fract(uv * vec2<f32>(4.0, 4.0)) - vec2<f32>(0.5);
            return length(cell) < 0.24;
        }
        default: { return false; }
    }
}

// Field or charge tincture of a heraldry code at `uv`.
fn heraldry_tincture(code: u32, uv: vec2<f32>) -> vec3<f32> {
    let base = (code % 16u) * 7u;
    if heraldic_charge(code / 16u, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0))) {
        return character_palette.colors[base + 1u].rgb;
    }
    return character_palette.colors[base].rgb;
}

// Blocked river water: deep channel, lighter shallows and a foam line at both
// banks, and flow streaks along the river (+z). Presentation only.
fn water_color(local: vec3<f32>, world: vec3<f32>, top: bool) -> vec3<f32> {
    let deep = vec3<f32>(0.05, 0.20, 0.36);
    if !top {
        return deep;
    }
    let shallow = vec3<f32>(0.16, 0.38, 0.47);
    let bank = smoothstep(0.55, 0.97, abs(local.x));
    let streak = soil_noise(vec2<f32>(world.x / 700.0, world.z / 5200.0));
    let glint = smoothstep(0.70, 0.90, soil_noise(world.xz / vec2<f32>(450.0, 2600.0)));
    var color = mix(deep, shallow, bank) + vec3<f32>(0.03, 0.05, 0.05) * streak;
    color += vec3<f32>(0.16, 0.18, 0.16) * glint * (1.0 - bank);
    return mix(color, vec3<f32>(0.70, 0.74, 0.70), smoothstep(0.93, 0.99, abs(local.x)) * 0.6);
}

// Legal ford: pale gravel bars breaking through shallow water, clearly
// distinct from the blocked channel. Presentation only.
fn ford_color(world: vec3<f32>, top: bool) -> vec3<f32> {
    let gravel = vec3<f32>(0.58, 0.52, 0.41) * (0.85 + 0.30 * soil_noise(world.xz / 120.0));
    if !top {
        return gravel * 0.75;
    }
    let shallow = vec3<f32>(0.22, 0.42, 0.48);
    let stones = soil_noise(world.xz / 420.0);
    return mix(shallow, gravel, smoothstep(0.42, 0.58, stones));
}

// Packed-dirt cart track with two wheel ruts and grassy verges; `local.z`
// runs across the road. Presentation only.
fn road_color(local: vec3<f32>, world: vec3<f32>, top: bool) -> vec3<f32> {
    let dirt = vec3<f32>(0.47, 0.38, 0.25) * (0.88 + 0.24 * soil_noise(world.xz / 300.0));
    if !top {
        return dirt * 0.8;
    }
    let lateral = abs(local.z);
    let rut = 1.0 - smoothstep(0.07, 0.15, abs(lateral - 0.5));
    let verge = smoothstep(0.80, 1.0, lateral);
    let color = mix(dirt, dirt * 0.70, rut * 0.8);
    return mix(color, vec3<f32>(0.30, 0.36, 0.18), verge * 0.7);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    if input.material > BANNER_MATERIAL_BASE - 0.5 {
        let code = u32(input.material - BANNER_MATERIAL_BASE + 0.5);
        return shade(heraldry_tincture(code, input.heraldry_uv), input.normal, input.world_position);
    }
    if is_material(input.material, SHADOW_MATERIAL) {
        return vec4<f32>(0.04, 0.08, 0.04, 0.30);
    }
    if is_material(input.material, RAIN_MATERIAL) {
        // Weather streaks catch ambient light only; fog keeps distant rain
        // soft instead of a wall of lines.
        let streak = atmosphere.precipitation.rgb * (atmosphere.ambient_color.rgb + vec3<f32>(0.25));
        return vec4<f32>(fogged(streak, input.world_position), 1.0);
    }
    if is_material(input.material, DUST_MATERIAL) || is_material(input.material, SMOKE_MATERIAL) {
        // Translucent puffs lit by ambient light only, so they read as
        // airborne rather than solid blocks.
        let base = select(vec3<f32>(0.62, 0.54, 0.40), vec3<f32>(0.30, 0.29, 0.28),
            is_material(input.material, SMOKE_MATERIAL));
        let lit = base * (atmosphere.ambient_color.rgb + vec3<f32>(0.45));
        return vec4<f32>(fogged(lit, input.world_position), clamp(input.elevation, 0.0, 1.0));
    }
    if is_material(input.material, SPARK_MATERIAL) {
        return vec4<f32>(fogged(vec3<f32>(1.0, 0.86, 0.48), input.world_position), 1.0);
    }
    if is_material(input.material, ARROW_MATERIAL) {
        return shade(vec3<f32>(0.20, 0.14, 0.08), input.normal, input.world_position);
    }
    if is_material(input.material, RUBBLE_MATERIAL) {
        return shade(vec3<f32>(0.46, 0.43, 0.39), input.normal, input.world_position);
    }
    if is_material(input.material, SPLINTER_MATERIAL) {
        return shade(vec3<f32>(0.55, 0.40, 0.24), input.normal, input.world_position);
    }
    let top = input.normal.y > 0.5;
    var color = vec3<f32>(0.69, 0.18, 0.12);
    if input.material > ROAD_MATERIAL - 0.5 {
        color = road_color(input.local, input.world_position, top);
    } else if input.material > WOOD_MATERIAL - 0.5 {
        color = vec3<f32>(0.26, 0.18, 0.10);
    } else if input.material > LANDSCAPE_MATERIAL - 0.5 {
        color = vec3<f32>(0.25, 0.34, 0.18);
    } else if input.material > FACING_MATERIAL - 0.5 {
        color = vec3<f32>(0.95, 0.85, 0.35);
    } else if input.material > DEFENDER_OBJECTIVE_MATERIAL - 0.5 {
        color = vec3<f32>(0.18, 0.45, 0.92);
    } else if input.material > ATTACKER_OBJECTIVE_MATERIAL - 0.5 {
        color = vec3<f32>(0.86, 0.22, 0.15);
    } else if input.material > NEUTRAL_OBJECTIVE_MATERIAL - 0.5 {
        color = vec3<f32>(0.82, 0.68, 0.24);
    } else if input.material > TOWER_MATERIAL - 0.5 {
        color = vec3<f32>(0.35, 0.32, 0.28);
    } else if input.material > TIMBER_MATERIAL - 0.5 {
        color = vec3<f32>(0.42, 0.30, 0.18);
    } else if input.material > CLOSED_GATE_MATERIAL - 0.5 {
        color = vec3<f32>(0.25, 0.20, 0.15);
    } else if input.material > WALL_MATERIAL - 0.5 {
        color = vec3<f32>(0.48, 0.45, 0.40);
    } else if input.material > FORD_MATERIAL - 0.5 {
        color = ford_color(input.world_position, top);
    } else if input.material > WATER_MATERIAL - 0.5 {
        color = water_color(input.local, input.world_position, top);
    } else if input.material > FOLIAGE_MATERIAL - 0.5 {
        color = mix(vec3<f32>(0.12, 0.29, 0.15), vec3<f32>(0.22, 0.37, 0.17), input.elevation);
    } else if input.material > DEFENDER_ZONE_MATERIAL - 0.5 {
        color = vec3<f32>(0.18, 0.45, 0.92);
    } else if input.material > ATTACKER_ZONE_MATERIAL - 0.5 {
        color = vec3<f32>(0.88, 0.24, 0.16);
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
    return shade(color, input.normal, input.world_position);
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
    return shade(color, input.normal, input.world_position);
}

struct TerrainInput {
    @location(7) position: vec4<f32>,
    @location(8) normal: vec4<f32>,
    @location(9) color: vec4<f32>,
};
struct TerrainOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
};
@vertex
fn vs_terrain(input: TerrainInput) -> TerrainOutput {
    var output: TerrainOutput;
    output.position = project_world(input.position.xyz);
    output.world_position = input.position.xyz;
    output.normal = input.normal.xyz;
    output.color = input.color.rgb;
    return output;
}
fn soil_noise(point: vec2<f32>) -> f32 {
    let cell = floor(point);
    let fraction = fract(point);
    let smooth_fraction = fraction * fraction * (vec2<f32>(3.0) - 2.0 * fraction);
    let hashes = vec4<f32>(
        dot(cell, vec2<f32>(127.1, 311.7)),
        dot(cell + vec2<f32>(1.0, 0.0), vec2<f32>(127.1, 311.7)),
        dot(cell + vec2<f32>(0.0, 1.0), vec2<f32>(127.1, 311.7)),
        dot(cell + vec2<f32>(1.0, 1.0), vec2<f32>(127.1, 311.7)),
    );
    let values = fract(sin(hashes) * 43758.5453);
    return mix(mix(values.x, values.y, smooth_fraction.x), mix(values.z, values.w, smooth_fraction.x), smooth_fraction.y);
}
@fragment
fn fs_terrain(input: TerrainOutput) -> @location(0) vec4<f32> {
    let broad = soil_noise(input.world_position.xz / 6500.0);
    let grain = soil_noise(input.world_position.xz / 650.0);
    let top = input.normal.y > 0.9;
    let variation = select(0.80 + grain * 0.25, 0.78 + broad * 0.30 + grain * 0.10, top);
    return shade(input.color * variation, input.normal, input.world_position);
}
