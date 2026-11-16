// Rustium GPU presentation blit (ADR-0010).
//
// Presents the composited `rgba8uint` canvas on a `wgpu` surface:
// a fullscreen triangle reads the canvas by integer `textureLoad`
// (no filtering, so no interpolation artifacts) and converts the exact
// 0..255 values to the surface's float format. Texels beyond the canvas
// show the canvas background. This pass is presentation only - it is
// never part of the parity-tested paint path.

@group(0) @binding(0) var canvas : texture_2d<u32>;

@vertex
fn vs_main(@builtin(vertex_index) index : u32) -> @builtin(position) vec4<f32> {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(corners[index], 0.0, 1.0);
}

struct FragmentOut {
    @location(0) color : vec4<f32>,
}

@fragment
fn fs_main(@builtin(position) fragment : vec4<f32>) -> FragmentOut {
    let dims = textureDimensions(canvas);
    let texel = vec2<i32>(fragment.xy);
    var value = vec3<u32>(255u, 255u, 255u);
    if (texel.x >= 0 && texel.y >= 0 && u32(texel.x) < dims.x && u32(texel.y) < dims.y) {
        let loaded = textureLoad(canvas, texel, 0);
        value = vec3<u32>(loaded.r, loaded.g, loaded.b);
    }
    return FragmentOut(vec4<f32>(
        f32(value.r) / 255.0,
        f32(value.g) / 255.0,
        f32(value.b) / 255.0,
        1.0,
    ));
}
