// Soldiers and horsemen, posed by the table of joints their clips are baked into (figures.rs).

// A row for each pose, two texels for each joint: a turn (quaternion) and a place in metres that
// take the mesh at rest to the pose.
@group(2) @binding(0) var poses: texture_2d<f32>;

struct SoldierInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
    // Where the side's arms lie on cloth and shield.
    @location(3) arms: vec2<f32>,
    @location(4) joints: vec4<u32>,
    @location(5) weights: vec4<f32>,
    // World millimetres and the turn of the front from +z.
    @location(6) place: vec4<f32>,
    // The pose's row, the row of the one before, how much of that still shows, and the size.
    @location(7) pose: vec4<f32>,
    // Heraldry code, marks, and two numbers of the soldier's own.
    @location(8) look: vec4<f32>,
    // The ground's slope, and whether the pose lies between two rows.
    @location(9) lean: vec4<f32>,
};

struct SoldierOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) arms: vec2<f32>,
    @location(3) world_position: vec3<f32>,
    @location(4) @interpolate(flat) look: vec4<f32>,
};

struct Posed {
    point: vec3<f32>,
    normal: vec3<f32>,
};

fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn posed_at(input: SoldierInput, row: i32) -> Posed {
    var posed = Posed(vec3<f32>(0.0), vec3<f32>(0.0));
    for (var i = 0; i < 4; i += 1) {
        let weight = input.weights[i];
        if weight <= 0.0 {
            continue;
        }
        let texel = i32(input.joints[i]) * 2;
        let turn = textureLoad(poses, vec2<i32>(texel, row), 0);
        let place = textureLoad(poses, vec2<i32>(texel + 1, row), 0).xyz;
        posed.point += (quat_rotate(turn, input.position) + place) * weight;
        posed.normal += quat_rotate(turn, input.normal.xyz) * weight;
    }
    return posed;
}

fn blend(a: Posed, b: Posed, share: f32) -> Posed {
    return Posed(mix(a.point, b.point, share), mix(a.normal, b.normal, share));
}

fn stand(input: SoldierInput) -> Posed {
    let row = i32(input.pose.x);
    var posed = posed_at(input, row);
    let between = input.pose.x - f32(row);
    if input.lean.z > 0.5 && between > 0.01 {
        posed = blend(posed, posed_at(input, row + 1), between);
    }
    if input.pose.z > 0.01 {
        posed = blend(posed, posed_at(input, i32(input.pose.y)), input.pose.z);
    }
    // Upright, or along the ground under a horse and the fallen.
    let sine = sin(input.place.w);
    let cosine = cos(input.place.w);
    let up = normalize(vec3<f32>(input.lean.x, 1.0, input.lean.y));
    let aside = normalize(cross(up, vec3<f32>(sine, 0.0, cosine)));
    let ahead = cross(aside, up);
    let turned = mat3x3<f32>(aside, up, ahead);
    let size = input.pose.w * 1000.0;
    return Posed(input.place.xyz + turned * posed.point * size, turned * posed.normal);
}

@vertex
fn vs_soldier(input: SoldierInput) -> SoldierOutput {
    let posed = stand(input);
    var output: SoldierOutput;
    output.position = project_world(posed.point);
    output.world_position = posed.point;
    output.normal = posed.normal;
    output.uv = input.uv;
    output.arms = input.arms;
    output.look = input.look;
    return output;
}

@fragment
fn fs_soldier(input: SoldierOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let texel = textureSample(color_map, material_sampler, input.uv);
    let map = textureSample(normal_map, material_sampler, input.uv).xyz * 2.0 - vec3<f32>(1.0);
    let surface = textureSample(surface_map, material_sampler, input.uv);
    var normal = normalize(input.normal);
    if !plain {
        normal = bumped(input.world_position, normal, input.uv, map);
    }
    if !front {
        normal = -normal;
    }
    // No two wear quite the same cloth, ride quite the same horse, or kept it as clean.
    let shade_of = mix(0.72, 1.16, input.look.z);
    let warmth = (input.look.w - 0.5) * 0.24;
    var albedo = texel.rgb * shade_of * vec3<f32>(1.0 + warmth, 1.0, 1.0 - warmth);
    if material.tint.w > 0.5 {
        let code = u32(input.look.x + 0.5);
        let faded = mix(0.80, 1.0, input.look.w);
        let dyed = to_linear(heraldry_tincture(code, vec2<f32>(input.arms.x, 1.0 - input.arms.y)));
        albedo = mix(albedo, texel.rgb * dyed * faded, texel.a);
    } else {
        // Bays, blacks, chestnuts and a few greys.
        let grey = vec3<f32>(dot(texel.rgb, vec3<f32>(0.4, 0.5, 0.1)));
        let coat = input.look.w;
        if coat < 0.22 {
            albedo = mix(albedo, grey, 0.55) * 0.34;
        } else if coat < 0.36 {
            albedo = grey * vec3<f32>(2.3, 2.25, 2.1) + 0.05;
        } else if coat < 0.62 {
            albedo *= 0.62;
        }
    }
    let marks = u32(input.look.y + 0.5);
    if (marks & 4u) != 0u {
        // Broken men lose their colours.
        let grey = dot(albedo, vec3<f32>(0.3, 0.6, 0.1));
        albedo = mix(albedo, vec3<f32>(grey * 0.9 + 0.05), 0.65);
    }
    var glow = 0.0;
    if (marks & 1u) != 0u {
        albedo = mix(albedo, vec3<f32>(0.86, 0.58, 0.05), 0.24);
        glow = 0.055;
    }
    if (marks & 2u) != 0u {
        albedo = mix(albedo, vec3<f32>(0.75), 0.20);
        glow += 0.03;
    }
    let worn = Surface(albedo, normal, clamp(surface.g, 0.2, 1.0), surface.b, surface.r);
    let lit = light_with(worn, input.world_position, sunlit(input.world_position, normal));
    return vec4<f32>(output(fogged(display(lit + albedo * glow * 6.0), input.world_position)), 1.0);
}

@vertex
fn vs_soldier_shadow(input: SoldierInput) -> @builtin(position) vec4<f32> {
    let point = vec4<f32>(stand(input).point, 1.0);
    return vec4<f32>(
        dot(frame.shadow_u, point) * 2.0 - 1.0,
        1.0 - dot(frame.shadow_v, point) * 2.0,
        dot(frame.shadow_depth, point),
        1.0,
    );
}
