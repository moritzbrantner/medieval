// Kit pieces: masonry, timber, engines, trees, rocks, and the cloth of banners.

struct MaterialUniform {
    // Whether the normal map holds the mesh's own normals, whether alpha cuts out, how far the
    // wind moves it, and whether it has a normal map.
    flags: vec4<f32>,
    // Multiplies the colour.
    tint: vec4<f32>,
};

@group(1) @binding(0) var color_map: texture_2d<f32>;
@group(1) @binding(1) var normal_map: texture_2d<f32>;
@group(1) @binding(2) var surface_map: texture_2d<f32>;
@group(1) @binding(3) var material_sampler: sampler;
@group(1) @binding(4) var<uniform> material: MaterialUniform;

struct ModelInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    // Rows from the model's metres to the world's millimetres.
    @location(4) row_x: vec4<f32>,
    @location(5) row_y: vec4<f32>,
    @location(6) row_z: vec4<f32>,
    @location(7) tint: vec4<f32>,
    // Heraldry code or -1, how much a cloth waves, a phase.
    @location(8) look: vec4<f32>,
};

struct ModelOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tint: vec3<f32>,
    @location(3) world_position: vec3<f32>,
    @location(4) @interpolate(flat) turn_x: vec3<f32>,
    @location(5) @interpolate(flat) turn_y: vec3<f32>,
    @location(6) @interpolate(flat) turn_z: vec3<f32>,
    @location(7) @interpolate(flat) heraldry: f32,
};

struct Placed {
    world: vec3<f32>,
    normal: vec3<f32>,
};

// A stretched piece's normals shrink where its faces grow.
fn turn_normal(row_x: vec3<f32>, row_y: vec3<f32>, row_z: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let even = normal / (row_x * row_x + row_y * row_y + row_z * row_z);
    return normalize(vec3<f32>(dot(row_x, even), dot(row_y, even), dot(row_z, even)));
}

fn place(input: ModelInput) -> Placed {
    var local = input.position;
    var normal = input.normal.xyz;
    let seconds = frame.params.x;
    if input.look.y > 0.0 {
        // Cloth: held at x = 0, ever freer towards its end, and sagging when the wind drops.
        let free = clamp(input.uv.x, 0.0, 1.0);
        let phase = input.look.z;
        let gust = 0.75 + 0.25 * sin(seconds * 0.7 + phase);
        let wave = free * 7.0 - seconds * 6.5 + phase;
        local.z += sin(wave) * 0.16 * free * input.look.y * gust;
        local.y += (sin(wave * 0.6 + 1.0) * 0.05 - 0.10 * (1.0 - gust)) * free * input.look.y;
        normal = normalize(vec3<f32>(-cos(wave) * 1.1 * free * gust, 0.0, 1.0));
    }
    let point = vec4<f32>(local, 1.0);
    var world = vec3<f32>(dot(input.row_x, point), dot(input.row_y, point), dot(input.row_z, point));
    if material.flags.z > 0.0 {
        // Leaves and branches: the whole plant leans a little, its ends flutter.
        let height = max(local.y, 0.0);
        let phase = input.row_x.w * 0.0004 + input.row_z.w * 0.0003;
        let lean = sin(seconds * 0.9 + phase) + 0.5 * sin(seconds * 2.1 + phase * 2.0);
        let flutter = sin(seconds * 4.3 + local.x * 3.0 + local.z * 2.0 + phase);
        world.x += (lean * height * 5.0 + flutter * 14.0) * material.flags.z;
        world.z += (lean * height * 2.0 + flutter * 11.0) * material.flags.z;
    }
    return Placed(world, turn_normal(input.row_x.xyz, input.row_y.xyz, input.row_z.xyz, normal));
}

@vertex
fn vs_model(input: ModelInput) -> ModelOutput {
    let placed = place(input);
    var output: ModelOutput;
    output.position = project_world(placed.world);
    output.world_position = placed.world;
    output.normal = placed.normal;
    output.uv = input.uv;
    output.tint = input.tint.rgb * input.color.rgb;
    output.turn_x = input.row_x.xyz;
    output.turn_y = input.row_y.xyz;
    output.turn_z = input.row_z.xyz;
    output.heraldry = input.look.x;
    return output;
}

// A tangent frame from how the position and the coordinates change across the screen.
fn bumped(world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, map: vec3<f32>) -> vec3<f32> {
    let dpx = dpdx(world);
    let dpy = dpdy(world);
    let dux = dpdx(uv);
    let duy = dpdy(uv);
    let across = cross(dpy, normal);
    let along = cross(normal, dpx);
    let tangent = across * dux.x + along * duy.x;
    let bitangent = across * dux.y + along * duy.y;
    let size = max(dot(tangent, tangent), dot(bitangent, bitangent));
    if size <= 0.0 {
        return normal;
    }
    let scale = inverseSqrt(size);
    // Texture v runs down, the map's green up.
    return normalize(tangent * scale * map.x - bitangent * scale * map.y + normal * map.z);
}

@fragment
fn fs_model(input: ModelOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let texel = textureSample(color_map, material_sampler, input.uv);
    let map = textureSample(normal_map, material_sampler, input.uv).xyz * 2.0 - vec3<f32>(1.0);
    let surface = textureSample(surface_map, material_sampler, input.uv);
    var alpha = 1.0;
    if material.flags.y > 0.5 {
        // Coverage as sharp as the pixel, whatever the mip level blurred.
        let width = max(fwidth(texel.a), 0.25);
        alpha = clamp((texel.a - 0.45) / width + 0.5, 0.0, 1.0);
        if alpha < 0.05 || (frame.params.w < 0.5 && alpha < 0.5) {
            discard;
        }
    }
    var albedo = texel.rgb * input.tint * material.tint.rgb;
    var normal = normalize(input.normal);
    if material.flags.w > 0.5 && !plain {
        if material.flags.x > 0.5 {
            normal = turn_normal(input.turn_x, input.turn_y, input.turn_z, map);
        } else {
            normal = bumped(input.world_position, normal, input.uv, map);
        }
    }
    if material.flags.y < 0.5 && !front && input.heraldry >= 0.0 {
        normal = -normal;
    }
    if input.heraldry >= 0.0 {
        let code = u32(input.heraldry + 0.5);
        let weave = 0.94 + 0.12 * soil_noise(input.uv * 60.0);
        albedo = to_linear(heraldry_tincture(code, vec2<f32>(input.uv.x, 1.0 - input.uv.y))) * weave;
    }
    if material.flags.y > 0.5 {
        // Light through the leaves; a crown is lit as one body, so both sides of a card agree.
        let shadow = sunlit(input.world_position, normal);
        let through = max(-dot(normal, atmosphere.sun_direction_glow.xyz), 0.0) * 0.45 + 0.12;
        let lit = light_with(matte(albedo, normal), input.world_position, shadow)
            + albedo * vec3<f32>(1.0, 1.1, 0.5) * atmosphere.sun_color.rgb * 3.0 * through * shadow;
        return vec4<f32>(output(fogged(display(lit), input.world_position)), alpha);
    }
    let worn = Surface(albedo, normal, clamp(surface.g, 0.15, 1.0), surface.b, surface.r);
    return shade(worn, input.world_position);
}

struct ShadowOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_model_shadow(input: ModelInput) -> ShadowOutput {
    let point = vec4<f32>(place(input).world, 1.0);
    var output: ShadowOutput;
    output.position = vec4<f32>(
        dot(frame.shadow_u, point) * 2.0 - 1.0,
        1.0 - dot(frame.shadow_v, point) * 2.0,
        dot(frame.shadow_depth, point),
        1.0,
    );
    output.uv = input.uv;
    return output;
}

@fragment
fn fs_model_shadow(input: ShadowOutput) {
    if textureSample(color_map, material_sampler, input.uv).a < 0.4 {
        discard;
    }
}
