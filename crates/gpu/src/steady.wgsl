// A frame drawn along the calmer path of its clip, straight from the source's picture to the working image:
// what `filmcraft_render::steady::draw` does on the CPU. Compiled after `composite.wgsl` and `planes.wgsl`.

struct Path {
    // shares of the working image to shares of the picture as it is stored
    across: vec4<f32>,
    down: vec4<f32>,
    // size of the working image; pixels of the picture for each drawn; whether to scale down with the sharp filter
    size: vec4<f32>,
};

@group(1) @binding(0) var<uniform> path: Path;

fn seen(p: vec2<f32>, sharp: bool) -> vec3<f32> {
    let q = vec3(p / path.size.xy, 1.0);
    let at = vec2(dot(path.across.xyz, q), dot(path.down.xyz, q));
    let size = vec2<i32>(u.src.xy);
    let kind = u32(u.p0.y);
    let whole = vec3(0, size.x, 0);
    if kind < 2u {
        return max(mixed(tex0, at, whole, size.y, sharp).rgb, vec3(0.0));
    }
    let csize = vec2<i32>(u.src.zw);
    let half = vec3(0, csize.x, 0);
    var chroma = mixed(tex1, at, half, csize.y, false).rg;
    if kind == 2u { chroma.y = mixed(tex2, at, half, csize.y, false).r; }
    return light(mixed(tex0, at, whole, size.y, sharp).r, chroma);
}

@fragment
fn fs_steady(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let footprint = path.size.z;
    let n = clamp(u32(ceil(footprint)), 1u, 4u);
    if path.size.w > 0.5 && footprint > 1.02 {
        // for a finished file: all that lies within two pixels, by a Catmull-Rom curve, as `sharp_color`
        var sum = vec3(0.0);
        var total = 0.0;
        for (var j = 0u; j < 4u * n; j++) {
            let dy = (f32(j) + 0.5) / f32(n) - 2.0;
            for (var i = 0u; i < 4u * n; i++) {
                let dx = (f32(i) + 0.5) / f32(n) - 2.0;
                let w = catmull_rom(dy) * catmull_rom(dx);
                if abs(w) < 0.01 { continue; }
                sum += w * seen(pos.xy + vec2(dx, dy), false);
                total += w;
            }
        }
        return vec4(max(sum / total, vec3(0.0)), 1.0);
    }
    if footprint <= 1.25 { return vec4(seen(pos.xy, true), 1.0); }
    var sum = vec3(0.0);
    for (var j = 0u; j < n; j++) {
        for (var i = 0u; i < n; i++) {
            sum += seen(pos.xy + (vec2(f32(i), f32(j)) + 0.5) / f32(n) - 0.5, n < 3u);
        }
    }
    return vec4(sum / f32(n * n), 1.0);
}
