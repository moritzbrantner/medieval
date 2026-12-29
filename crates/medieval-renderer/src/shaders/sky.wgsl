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
    return vec4<f32>(output(gradient + atmosphere.sun_color.rgb * glow), 1.0);
}

