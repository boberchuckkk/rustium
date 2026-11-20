// Rustium GPU compositor (ADR-0010).
//
// One thread per canvas pixel blends that pixel's paint operations in
// document order with EXACTLY the software raster's integer math:
//
//   dst.rgb = (dst.rgb * (255 - a) + src.rgb * a) / 255   (u32, truncating)
//   dst.a   = max(dst.a, a)
//
// `a == 255` degenerates to an exact copy and `a == 0` to a no-op inside
// the same formula, so this single expression is byte-exact against
// `rustium_renderer::Raster::blend_pixel` for every alpha. Glyph coverage
// modulates the alpha as `a = cov * color.a / 255` (u32, truncating),
// identical to `Raster::draw_text`. The canvas starts white and opaque,
// matching `Raster::new`.

struct Instance {
    // Bounding box in screen pixels. x1/y1 are exclusive. For rects these
    // are the already-clipped fill bounds; for glyphs the coverage grid
    // maps 1:1 from (x0, y0).
    x0 : i32,
    y0 : i32,
    x1 : i32,
    y1 : i32,
    // Glyph atlas slot origin (rects leave both at 0).
    ax : u32,
    ay : u32,
    // Source color.
    r : u32,
    g : u32,
    b : u32,
    a : u32,
    // 0 = rect (a is the fill alpha), 1 = glyph (a modulated by coverage).
    kind : u32,
    // Keeps the struct at 12 x 4 = 48 bytes (alignment by construction).
    pad : u32,
}

@group(0) @binding(0) var canvas : texture_storage_2d<rgba8uint, write>;
@group(0) @binding(1) var atlas : texture_2d<u32>;
@group(0) @binding(2) var<storage, read> instances : array<Instance>;
@group(0) @binding(3) var<storage, read> row_items : array<u32>;
@group(0) @binding(4) var<storage, read> row_offsets : array<u32>;
@group(0) @binding(5) var image_atlas : texture_2d<u32>;

@compute @workgroup_size(16, 16)
fn composite(@builtin(global_invocation_id) gid : vec3<u32>) {
    let dims = textureDimensions(canvas);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let px = i32(gid.x);
    let py = i32(gid.y);

    // The canvas background (Raster::new): opaque white.
    var dst = vec4<u32>(255u, 255u, 255u, 255u);

    // Walk this row's document-ordered instance bucket.
    let pyu = u32(py);
    let last = row_offsets[pyu + 1u];
    var k = row_offsets[pyu];
    loop {
        if (k >= last) {
            break;
        }
        let inst = instances[row_items[k]];
        if (px >= inst.x0 && px < inst.x1) {
            var alpha : u32;
            var src = vec3<u32>(inst.r, inst.g, inst.b);
            if (inst.kind == 0u) {
                alpha = inst.a;
            } else if (inst.kind == 2u) {
                let column = u32(px - inst.x0);
                let row = u32(py - inst.y0);
                // Images are mapped by integer pixel from the clipped
                // instance origin (Raster::draw_image's `x - left`).
                if (column < inst.r && row < inst.g) {
                    let texel = textureLoad(image_atlas, vec2<i32>(i32(inst.ax + column), i32(inst.ay + row)), 0);
                    src = texel.rgb;
                    alpha = texel.a;
                } else {
                    alpha = 0u;
                }
            } else {
                let column = u32(px - inst.x0);
                let row = u32(py - inst.y0);
                let coords = vec2<i32>(i32(inst.ax + column), i32(inst.ay + row));
                let coverage = textureLoad(atlas, coords, 0).r;
                alpha = (coverage * inst.a) / 255u;
            }
            if (alpha != 0u) {
                let inv = 255u - alpha;
                dst.r = (dst.r * inv + src.r * alpha) / 255u;
                dst.g = (dst.g * inv + src.g * alpha) / 255u;
                dst.b = (dst.b * inv + src.b * alpha) / 255u;
                dst.a = max(dst.a, alpha);
            }
        }
        k = k + 1u;
    }

    textureStore(canvas, vec2<i32>(px, py), dst);
}
