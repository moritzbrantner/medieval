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

// Set for adapters that draw on the processor: the same scene with one sample where others take
// many (`RenderQuality::plain`).
override plain: bool = false;

// Renderer-owned battlefield atmosphere profile (atmosphere.rs). Pure presentation: no gameplay
// rule reads it.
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

// What changes with every frame besides the camera (gpu/shadow.rs).
struct FrameUniform {
    // Rows that take a world point to the shadow map: u, v and depth.
    shadow_u: vec4<f32>,
    shadow_v: vec4<f32>,
    shadow_depth: vec4<f32>,
    // Seconds, the shadow map's texel, whether the target stores sRGB itself, and whether alpha
    // may become coverage.
    params: vec4<f32>,
    // Battlefield width and depth, and the dryness and rockiness of its land.
    field: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(1) var<uniform> character_palette: CharacterPalette;
@group(0) @binding(2) var<uniform> atmosphere: AtmosphereUniform;
@group(0) @binding(3) var<uniform> frame: FrameUniform;
@group(0) @binding(4) var shadow_map: texture_depth_2d;
@group(0) @binding(5) var shadow_sampler: sampler_comparison;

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

// The same for a lattice point wherever it is asked from; a sine's low bits are not.
fn lattice(cell: vec2<i32>) -> f32 {
    var bits = vec2<u32>(cell) * vec2<u32>(1597334673u, 3812015801u);
    bits.x = (bits.x ^ bits.y) * 1597334673u;
    bits.x ^= bits.x >> 15u;
    return f32((bits.x * 2246822519u) >> 8u) / 16777216.0;
}

fn soil_noise(point: vec2<f32>) -> f32 {
    let cell = vec2<i32>(floor(point));
    let share = fract(point);
    let eased = share * share * share * (share * (share * 6.0 - vec2<f32>(15.0)) + vec2<f32>(10.0));
    let near = mix(lattice(cell), lattice(cell + vec2<i32>(1, 0)), eased.x);
    let far = mix(lattice(cell + vec2<i32>(0, 1)), lattice(cell + vec2<i32>(1, 1)), eased.x);
    return mix(near, far, eased.y);
}

// Octaves of the noise, each turned, so neither its lattice nor its squares show.
fn rough_noise(point: vec2<f32>) -> f32 {
    if plain {
        return soil_noise(point);
    }
    let turn = mat2x2<f32>(0.80, 0.60, -0.60, 0.80);
    let second = turn * point * 2.03 + vec2<f32>(17.3, 4.1);
    let third = turn * second * 2.11 + vec2<f32>(3.7, 29.9);
    return soil_noise(turn * point) * 0.52 + soil_noise(second) * 0.30 + soil_noise(third) * 0.18;
}

struct Surface {
    // Linear light.
    albedo: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    metalness: f32,
    occlusion: f32,
};

fn matte(albedo: vec3<f32>, normal: vec3<f32>) -> Surface {
    return Surface(albedo, normalize(normal), 0.9, 0.0, 1.0);
}

fn to_linear(color: vec3<f32>) -> vec3<f32> {
    return pow(max(color, vec3<f32>(0.0)), vec3<f32>(2.2));
}

// Display colours are what the profiles and marks are chosen in.
fn output(color: vec3<f32>) -> vec3<f32> {
    if frame.params.z > 0.5 {
        return to_linear(color);
    }
    return color;
}

// Share of the sun that reaches a point.
fn sunlit(world: vec3<f32>, normal: vec3<f32>) -> f32 {
    if plain {
        return 1.0;
    }
    let bias = normal * 60.0;
    let point = vec4<f32>(world + bias, 1.0);
    let uv = vec2<f32>(dot(frame.shadow_u, point), dot(frame.shadow_v, point));
    let depth = dot(frame.shadow_depth, point);
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || depth > 1.0 {
        return 1.0;
    }
    let texel = frame.params.y;
    var lit = textureSampleCompareLevel(shadow_map, shadow_sampler, uv, depth) * 2.0;
    lit += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-0.8, -1.3) * texel, depth);
    lit += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(1.3, -0.8) * texel, depth);
    lit += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(0.8, 1.3) * texel, depth);
    lit += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-1.3, 0.8) * texel, depth);
    let edge = min(min(uv.x, uv.y), min(1.0 - uv.x, 1.0 - uv.y));
    return mix(1.0, lit / 6.0, smoothstep(0.0, 0.03, edge));
}

fn light_with(surface: Surface, world: vec3<f32>, shadow: f32) -> vec3<f32> {
    let n = surface.normal;
    let l = atmosphere.sun_direction_glow.xyz;
    if plain {
        let sky = atmosphere.ambient_color.rgb * mix(0.3, 0.75, n.y * 0.5 + 0.5) * surface.occlusion;
        return surface.albedo * (sky + atmosphere.sun_color.rgb * 2.7 * max(dot(n, l), 0.0));
    }
    let v = normalize(camera.eye_near.xyz - world);
    let h = normalize(l + v);
    let facing = max(dot(n, l), 0.0) * shadow;
    let sun = atmosphere.sun_color.rgb * 2.7;
    // Sky from above, the ground's own light from below.
    let sky = atmosphere.ambient_color.rgb * mix(vec3<f32>(0.62, 0.72, 0.92), atmosphere.sky_zenith.rgb * 1.6, 0.35);
    let bounce = atmosphere.ambient_color.rgb * vec3<f32>(0.34, 0.31, 0.22);
    let ambient = mix(bounce, sky, n.y * 0.5 + 0.5) * surface.occlusion;
    let diffuse = surface.albedo * (1.0 - surface.metalness) * (ambient + sun * facing);
    let f0 = mix(vec3<f32>(0.035), surface.albedo, surface.metalness);
    let alpha = max(surface.roughness * surface.roughness, 0.03);
    let nh = max(dot(n, h), 0.0);
    let spread = nh * nh * (alpha * alpha - 1.0) + 1.0;
    let highlight = alpha * alpha / (spread * spread * 4.0 * max(alpha + 0.4 * max(dot(n, v), 0.0), 0.1));
    let grazing = pow(1.0 - max(dot(n, v), 0.0), 5.0) * (1.0 - surface.roughness);
    let mirrored = ambient * (f0 + grazing * 0.4) * mix(0.35, 1.2, surface.metalness);
    return diffuse + sun * facing * f0 * highlight + mirrored;
}

// Light to what a screen shows (a filmic curve and the sRGB transfer).
fn display(light: vec3<f32>) -> vec3<f32> {
    let x = light * 0.82;
    let film = clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
    return pow(film, vec3<f32>(1.0 / 2.2));
}

fn fogged(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let view_distance = distance(world, camera.eye_near.xyz);
    let fog_amount = 1.0 - exp(-view_distance * atmosphere.fog.w);
    return mix(color, atmosphere.fog.rgb, fog_amount);
}

fn shade(surface: Surface, world: vec3<f32>) -> vec4<f32> {
    let lit = light_with(surface, world, sunlit(world, surface.normal));
    return vec4<f32>(output(fogged(display(lit), world)), 1.0);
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

