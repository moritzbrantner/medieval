// What a kit's surfaces are made of; shared by its pieces and its soldiers.

struct MaterialUniform {
    // Whether the normal map holds the mesh's own normals, whether alpha cuts out, how far the
    // wind moves it, and whether it has a normal map.
    flags: vec4<f32>,
    // Multiplies the colour; w: the colour's alpha says where a side's arms belong.
    tint: vec4<f32>,
};

@group(1) @binding(0) var color_map: texture_2d<f32>;
@group(1) @binding(1) var normal_map: texture_2d<f32>;
@group(1) @binding(2) var surface_map: texture_2d<f32>;
@group(1) @binding(3) var material_sampler: sampler;
@group(1) @binding(4) var<uniform> material: MaterialUniform;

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
