// The battlefield's land and its river.

// Grass, forest floor, trodden earth, rock and gravel; alpha is each scan's height.
const GRASS: i32 = 0;
const LITTER: i32 = 1;
const EARTH: i32 = 2;
const ROCK: i32 = 3;
const GRAVEL: i32 = 4;

@group(1) @binding(0) var ground_colors: texture_2d_array<f32>;
@group(1) @binding(1) var ground_normals: texture_2d_array<f32>;
@group(1) @binding(2) var ground_sampler: sampler;
// Over the battlefield: road, forest floor, river bed, wheel ruts.
@group(1) @binding(3) var cover_map: texture_2d<f32>;
@group(1) @binding(4) var cover_sampler: sampler;

struct GroundInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

struct GroundOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

@vertex
fn vs_ground(input: GroundInput) -> GroundOutput {
    var output: GroundOutput;
    output.position = project_world(input.position);
    output.world_position = input.position;
    output.normal = input.normal;
    return output;
}

struct Layer {
    color: vec3<f32>,
    height: f32,
    normal: vec2<f32>,
};

// Where a pixel samples the land, and how far that moves to the next pixels.
struct Spot {
    metres: vec2<f32>,
    dx: vec2<f32>,
    dy: vec2<f32>,
    far: f32,
};

// Two scales of a scan, one turned, so its repeat does not show from above.
fn layer(index: i32, spot: Spot, tile: f32) -> Layer {
    let turn = mat2x2<f32>(0.83, -0.56, 0.56, 0.83) * (1.0 / (tile * 3.7));
    let near_dx = spot.dx / tile;
    let near_dy = spot.dy / tile;
    let near_uv = spot.metres / tile;
    let near = textureSampleGrad(ground_colors, ground_sampler, near_uv, index, near_dx, near_dy);
    if plain {
        return Layer(near.rgb, near.a, vec2<f32>(0.0));
    }
    let wide = textureSampleGrad(ground_colors, ground_sampler, turn * spot.metres, index, turn * spot.dx, turn * spot.dy);
    let bump = textureSampleGrad(ground_normals, ground_sampler, near_uv, index, near_dx, near_dy).xy * 2.0 - vec2<f32>(1.0);
    let mixed = mix(near, wide, 0.35 + 0.35 * spot.far);
    return Layer(mixed.rgb, mixed.a, bump * (1.0 - 0.6 * spot.far));
}

@fragment
fn fs_ground(input: GroundOutput) -> @location(0) vec4<f32> {
    let world = input.world_position;
    let metres = world.xz / 1000.0;
    let far = smoothstep(30000.0, 140000.0, distance(world, camera.eye_near.xyz));
    let spot = Spot(metres, dpdx(metres), dpdy(metres), far);
    let broad = rough_noise(metres / 23.0);
    let patches = rough_noise(metres / 5.1 + vec2<f32>(31.0, 7.0));
    var ragged = 0.0;
    if !plain {
        ragged = rough_noise(metres / 0.9) - 0.5;
    }
    // The cover map's cells have straight edges; the land has not.
    var strayed = metres;
    if !plain {
        strayed += (vec2<f32>(patches, rough_noise(metres / 4.3 + vec2<f32>(5.0, 53.0))) - vec2<f32>(0.5)) * 5.0;
    }
    let inside = world.xz / frame.field.xy;
    let on_field = step(0.0, inside.x) * step(inside.x, 1.0) * step(0.0, inside.y) * step(inside.y, 1.0);
    let grown = textureSample(cover_map, cover_sampler, strayed * 1000.0 / frame.field.xy).g;
    // Road and river run on beyond the battlefield as they leave it.
    var cover = textureSample(cover_map, cover_sampler, inside);
    cover.g = grown * on_field;
    let steep = 1.0 - normalize(input.normal).y;

    let dryness = frame.field.z;
    let rockiness = frame.field.w;

    let grass = layer(GRASS, spot, 2.6);
    if plain {
        // One scan, coloured by what covers it.
        var tone = mix(vec3<f32>(0.50, 0.63, 0.27), vec3<f32>(0.92, 0.80, 0.47), clamp(dryness * 1.15 + (broad - 0.5) * 1.5, 0.0, 1.0));
        tone = mix(tone, vec3<f32>(0.62, 0.50, 0.34), smoothstep(0.25, 0.65, cover.g));
        tone = mix(tone, vec3<f32>(0.62, 0.55, 0.46), smoothstep(0.2, 0.6, cover.b));
        tone = mix(tone, vec3<f32>(1.15, 0.94, 0.68) * (1.0 - 0.3 * cover.a), smoothstep(0.3, 0.62, cover.r));
        tone = mix(tone, vec3<f32>(0.9, 0.88, 0.84), smoothstep(0.055, 0.12, steep) * rockiness);
        return shade(matte(grass.color * tone * (0.72 + 0.42 * broad), input.normal), world);
    }
    let earth = layer(EARTH, spot, 2.4);
    let rock = layer(ROCK, spot, 3.4);

    // Meadow: green and straw in broad patches.
    let straw = clamp(dryness * 1.15 + (broad - 0.5) * 1.5 + (patches - 0.5) * 0.6, 0.0, 1.0);
    let green = mix(vec3<f32>(0.50, 0.63, 0.27), vec3<f32>(0.92, 0.80, 0.47), straw);
    var color = grass.color * green * (0.92 + 0.35 * ragged);
    var bump = grass.normal;
    var height = grass.height;

    // Bare earth shows where the grass is thin.
    let bare = smoothstep(0.56, 0.74, patches * 0.7 + (1.0 - broad) * 0.3 + ragged * 0.22 + (dryness - 0.4) * 0.12) * 0.7;
    color = mix(color, earth.color * vec3<f32>(0.74, 0.66, 0.54), bare);
    bump = mix(bump, earth.normal, bare);

    let litter_share = smoothstep(0.25, 0.65, cover.g + ragged * 0.35);
    if litter_share > 0.0 {
        let litter = layer(LITTER, spot, 3.0);
        color = mix(color, litter.color * vec3<f32>(0.60, 0.62, 0.50), litter_share);
        bump = mix(bump, litter.normal, litter_share);
    }
    let gravel_share = smoothstep(0.2, 0.6, cover.b + ragged * 0.3);
    if gravel_share > 0.0 {
        let gravel = layer(GRAVEL, spot, 2.2);
        color = mix(color, gravel.color * vec3<f32>(0.95, 0.9, 0.8), gravel_share);
        bump = mix(bump, gravel.normal, gravel_share);
    }
    let road = smoothstep(0.3, 0.62, cover.r + ragged * 0.28);
    let ruts = cover.a * road;
    color = mix(color, earth.color * vec3<f32>(1.0, 0.89, 0.73) * (1.0 - 0.32 * ruts), road);
    bump = mix(bump, earth.normal, road);

    let rocky = smoothstep(0.055, 0.12, steep + (patches - 0.5) * 0.05 + (rockiness - 0.5) * 0.05) * rockiness * (1.0 - road);
    color = mix(color, rock.color * 0.95, rocky);
    bump = mix(bump, rock.normal, rocky);

    // Wet along the river.
    let wet = smoothstep(0.05, 0.7, cover.b);
    color *= 1.0 - 0.35 * wet;
    // Weather over the land, so a wide field is never one tone.
    color *= 0.72 + 0.42 * broad + 0.22 * (patches - 0.5);

    let n = normalize(input.normal);
    let normal = normalize(n + vec3<f32>(bump.x, 0.0, -bump.y) * (0.75 - 0.35 * far));
    return shade(Surface(color, normal, mix(0.95, 0.55, wet), 0.0, 0.75 + 0.25 * height), world);
}

struct WaterInput {
    @location(0) position: vec3<f32>,
    // Depth below, in millimetres.
    @location(1) depth: f32,
};

struct WaterOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) depth: f32,
};

@vertex
fn vs_water(input: WaterInput) -> WaterOutput {
    var output: WaterOutput;
    output.position = project_world(input.position);
    output.world_position = input.position;
    output.depth = input.depth;
    return output;
}

fn ripples(metres: vec2<f32>, seconds: f32, shallow: f32) -> f32 {
    let run = vec2<f32>(metres.x, metres.y - seconds * mix(0.9, 1.8, shallow));
    return rough_noise(run * vec2<f32>(1.7, 0.9)) * 0.65
        + rough_noise(run * vec2<f32>(5.3, 3.1) + vec2<f32>(seconds * 0.4, 9.0)) * 0.35;
}

@fragment
fn fs_water(input: WaterOutput) -> @location(0) vec4<f32> {
    let world = input.world_position;
    let metres = world.xz / 1000.0;
    let seconds = frame.params.x;
    let depth = max(input.depth, 0.0) / 1000.0;
    let shallow = 1.0 - smoothstep(0.15, 0.7, depth);
    if plain {
        let calm = soil_noise(vec2<f32>(metres.x * 1.7, metres.y * 0.9 - seconds));
        let tone = mix(vec3<f32>(0.17, 0.33, 0.38), vec3<f32>(0.42, 0.50, 0.48), shallow) + 0.14 * calm;
        return vec4<f32>(output(fogged(tone, world)), smoothstep(0.0, 0.07, depth) * mix(0.9, 0.6, shallow));
    }
    let here = ripples(metres, seconds, shallow);
    let reach = 0.18;
    let slope = vec2<f32>(
        ripples(metres + vec2<f32>(reach, 0.0), seconds, shallow) - here,
        ripples(metres + vec2<f32>(0.0, reach), seconds, shallow) - here,
    ) / reach;
    let distance_mm = distance(world, camera.eye_near.xyz);
    let calm = 1.0 - 0.6 * smoothstep(40000.0, 160000.0, distance_mm);
    let normal = normalize(vec3<f32>(-slope.x * 0.42 * calm, 1.0, -slope.y * 0.42 * calm));
    let v = normalize(camera.eye_near.xyz - world);
    let l = atmosphere.sun_direction_glow.xyz;
    let shadow = sunlit(world, vec3<f32>(0.0, 1.0, 0.0));

    let fresnel = 0.03 + 0.97 * pow(1.0 - max(dot(normal, v), 0.0), 5.0);
    let reflected = reflect(-v, normal);
    let sky = mix(atmosphere.sky_horizon.rgb, atmosphere.sky_zenith.rgb, smoothstep(0.0, 0.7, reflected.y));
    let body = mix(vec3<f32>(0.13, 0.15, 0.10), vec3<f32>(0.035, 0.075, 0.07), smoothstep(0.1, 1.1, depth));
    let light = atmosphere.ambient_color.rgb * 0.8 + atmosphere.sun_color.rgb * 1.5 * mix(0.45, 1.0, shadow);
    var color = body * light * (0.85 + 0.3 * here);
    color = mix(color, to_linear(sky) * 1.6, clamp(fresnel * 2.0 + 0.10, 0.0, 0.85));
    let glint = pow(max(dot(normalize(l + v), normal), 0.0), 420.0) * 9.0 * shadow;
    color += atmosphere.sun_color.rgb * glint;
    // Broken water over the ford's stones and along the banks.
    let foam = smoothstep(0.60, 0.74, here + shallow * 0.05) * shallow
        + smoothstep(0.10, 0.02, depth) * smoothstep(0.42, 0.62, here) * 0.45;
    color = mix(color, vec3<f32>(0.62, 0.66, 0.62) * light, clamp(foam, 0.0, 1.0) * 0.65);
    let alpha = clamp(smoothstep(0.0, 0.07, depth) * mix(0.60, 0.97, smoothstep(0.05, 0.8, depth)) + foam * 0.3, 0.0, 1.0);
    return vec4<f32>(output(fogged(display(color), world)), alpha);
}
