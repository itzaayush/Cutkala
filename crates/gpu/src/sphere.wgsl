// The 360° view of a frame, straight from the source's picture to the working image: what
// `filmcraft_render::sphere::draw` does on the CPU. Compiled after `composite.wgsl` (the layer's
// uniforms and planes), `planes.wgsl` (sampling them) and `filmcraft_sphere`'s `lens.wgsl`,
// whose `sphere` is binding 1.
//
// For each pixel: its direction in the view, that direction in the camera body, and what both lenses
// (or the equirect picture) show there, mixed in linear light. Signals are sampled with a Catmull-Rom
// curve, four by four texels, and several times for each pixel where the source has more detail than the
// view shows.

struct View {
    // view axes to body axes, by rows; w: what turns a distance from the middle into the view's r / f, the
    // lens curve, the seam's softness
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    // size of the working image; near and far; 0 both lenses in one picture, 1 in two, 2 equirect
    size: vec4<f32>,
    // source pixels for a radian (at a lens's axis), whether to scale down with the sharp filter
    source: vec4<f32>,
};

@group(1) @binding(0) var<uniform> view: View;
// The front lens's planes, when it has a picture of its own.
@group(1) @binding(2) var front0: texture_2d<f32>;
@group(1) @binding(3) var front1: texture_2d<f32>;
@group(1) @binding(4) var front2: texture_2d<f32>;

// The columns of a plane `width` wide for picture `lens` (0 back, 1 front, 2 the whole sphere).
fn part_of(lens: u32, width: i32) -> vec3<i32> {
    if lens == 2u { return vec3(0, width, 1); }
    if view.size.w > 0.5 { return vec3(0, width, 0); }
    return vec3(i32(lens) * (width / 2), width / 2, 0);
}

// Linear light at a point of a picture, in shares of it.
fn picture(lens: u32, at: vec2<f32>, sharp: bool) -> vec3<f32> {
    let kind = u32(u.p0.y);
    let size = vec2<i32>(u.src.xy);
    let whole = part_of(lens, size.x);
    let own = lens == 1u && view.size.w > 0.5;
    if kind < 2u {
        return max(mixed(tex0, at, whole, size.y, sharp).rgb, vec3(0.0));
    }
    let csize = vec2<i32>(u.src.zw);
    let half = part_of(lens, csize.x);
    var luma = 0.0;
    var chroma = vec2(0.0);
    if own {
        luma = mixed(front0, at, whole, size.y, sharp).r;
        chroma = mixed(front1, at, half, csize.y, false).rg;
        if kind == 2u { chroma.y = mixed(front2, at, half, csize.y, false).r; }
    } else {
        luma = mixed(tex0, at, whole, size.y, sharp).r;
        chroma = mixed(tex1, at, half, csize.y, false).rg;
        if kind == 2u { chroma.y = mixed(tex2, at, half, csize.y, false).r; }
    }
    return light(luma, chroma);
}

// The direction of the body that the view shows at a point of the working image.
fn direction(p: vec2<f32>) -> vec3<f32> {
    let q = vec2(p.x - view.size.x * 0.5, view.size.y * 0.5 - p.y);
    let r = length(q);
    var ray = vec3(0.0, 1.0, 0.0);
    if r > 1e-6 {
        let k = r * view.row0.w;
        let theta = atan(k) + asin(clamp(k * view.row1.w / sqrt(1.0 + k * k), -1.0, 1.0));
        ray = vec3(q.x / r * sin(theta), cos(theta), q.y / r * sin(theta));
    }
    return vec3(dot(view.row0.xyz, ray), dot(view.row1.xyz, ray), dot(view.row2.xyz, ray));
}

// What a direction of the body shows.
fn seen(d: vec3<f32>, sharp: bool) -> vec3<f32> {
    if view.size.w > 1.5 {
        var turn = 0.0;
        if abs(d.x) + abs(d.y) > 1e-7 { turn = atan2(d.x, d.y); }
        return picture(2u, vec2(turn / 6.2831853 + 0.5, 0.5 - asin(clamp(d.z, -1.0, 1.0)) / 3.14159265), sharp);
    }
    let parts = lens_parts(normalize(d), view.row2.w, view.size.z);
    var c = vec3(0.0);
    if parts.share.x > 0.0 { c += picture(0u, parts.back_at, sharp) * parts.back_gain * parts.share.x; }
    if parts.share.y > 0.0 { c += picture(1u, parts.front_at, sharp) * parts.front_gain * parts.share.y; }
    return c;
}

@fragment
fn fs_view(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let middle = direction(pos.xy);
    let step = max(length(direction(pos.xy + vec2(1.0, 0.0)) - middle), length(direction(pos.xy + vec2(0.0, 1.0)) - middle));
    var footprint = step * view.source.x;
    if view.size.w < 1.5 {
        let theta = acos(min(abs(middle.y), 1.0));
        if theta > 1e-3 { footprint *= theta / sin(theta); }
    }
    if view.source.y > 0.5 && footprint > 1.02 {
        // for a finished file: all that lies within two pixels, by a Catmull-Rom curve, as `sharp_color`
        let n = clamp(u32(ceil(footprint)), 2u, 4u);
        var sum = vec3(0.0);
        var total = 0.0;
        for (var j = 0u; j < 4u * n; j++) {
            let dy = (f32(j) + 0.5) / f32(n) - 2.0;
            for (var i = 0u; i < 4u * n; i++) {
                let dx = (f32(i) + 0.5) / f32(n) - 2.0;
                let w = catmull_rom(dy) * catmull_rom(dx);
                if abs(w) < 0.01 { continue; }
                sum += w * seen(direction(pos.xy + vec2(dx, dy)), false);
                total += w;
            }
        }
        return vec4(max(sum / total, vec3(0.0)), 1.0);
    }
    if footprint <= 1.25 { return vec4(seen(middle, true), 1.0); }
    let n = clamp(u32(ceil(footprint)), 1u, 4u);
    var sum = vec3(0.0);
    for (var j = 0u; j < n; j++) {
        for (var i = 0u; i < n; i++) {
            sum += seen(direction(pos.xy + (vec2(f32(i), f32(j)) + 0.5) / f32(n) - 0.5), n < 3u);
        }
    }
    return vec4(sum / f32(n * n), 1.0);
}
