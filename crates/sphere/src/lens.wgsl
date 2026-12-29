// What a direction of the camera body shows in the two lenses' pictures, back first:
// `lens_samples_packed` in sample.rs, line by line. The including shader declares
// `sphere: array<vec4<f32>>`, laid out as `gpu_params` says.

struct LensParts {
    // points in each lens's square picture, as shares of its side
    back_at: vec2<f32>,
    front_at: vec2<f32>,
    // back, front
    share: vec2<f32>,
    // for linear colour
    back_gain: vec3<f32>,
    front_gain: vec3<f32>,
}

struct LensPart {
    at: vec2<f32>,
    edge: f32,
    gain: vec3<f32>,
}

fn lens_smooth(v: f32) -> f32 {
    let x = clamp(v, 0.0, 1.0);
    return x * x * (3.0 - 2.0 * x);
}

fn lens_part(l: u32, d: vec3<f32>, inside: f32, shift: f32, gain: vec3<f32>) -> LensPart {
    let p = vec3<f32>(dot(sphere[l].xyz, d), dot(sphere[l + 1u].xyz, d), dot(sphere[l + 2u].xyz, d));
    let middle = vec2<f32>(sphere[l].w, sphere[l + 1u].w);
    let limit = sphere[l + 2u].w;
    let across = max(sqrt(p.x * p.x + p.y * p.y), 1e-7);
    let theta = max(atan2(across, p.z) + shift * (1.0 - lens_smooth(inside / 0.43633231)), 0.0);
    let t2 = theta * theta;
    let k = sphere[l + 3u];
    let m = sphere[l + 4u];
    let r = theta * (1.0 + t2 * (k.z + t2 * (k.w + t2 * (m.x + t2 * (m.y + t2 * m.z))))) / across;
    let s2 = t2 / (limit * limit);
    let f = sphere[l + 5u];
    let lost = max(1.0 + s2 * (f.x + s2 * (f.y + s2 * f.z)), 0.2);
    let near = 1.0 - lens_smooth(inside / 1.3089969);
    var out: LensPart;
    let v = r * p.xy;
    let q = dot(v, v);
    let askew = vec2<f32>(2.0 * m.w * v.x * v.y + f.w * (q + 2.0 * v.x * v.x), m.w * (q + 2.0 * v.y * v.y) + 2.0 * f.w * v.x * v.y);
    out.at = middle + k.xy * (v + askew);
    out.edge = lens_smooth((limit - theta) / 0.026179939);
    out.gain = (vec3<f32>(1.0) + (gain - vec3<f32>(1.0)) * near) / lost;
    return out;
}

// `d` has unit length; `softness` is 0 to 1, `distance` -1 to 1.
fn lens_parts(d: vec3<f32>, softness: f32, distance: f32) -> LensParts {
    var around = 0.0;
    if abs(d.x) + abs(d.z) > 1e-7 {
        around = atan2(d.z, d.x);
    }
    let place = around / 6.2831853 * 512.0 + 511.5;
    let left = floor(place);
    let u = place - left;
    let i0 = 12u + 2u * (u32(left) % 512u);
    let i1 = 12u + 2u * ((u32(left) + 1u) % 512u);
    let c0 = mix(sphere[i0], sphere[i1], u);
    let c1 = mix(sphere[i0 + 1u], sphere[i1 + 1u], u);
    let ahead = asin(clamp(d.y, -1.0, 1.0)) - c0.y;
    let half_width = 0.0034906585 + 0.06981317 * clamp(softness, 0.0, 1.0);
    let front = lens_smooth(ahead / half_width * 0.5 + 0.5);
    let shift = c0.x + clamp(distance, -1.0, 1.0) * 0.017453292;
    let b = lens_part(0u, d, -ahead, shift, vec3<f32>(c0.z, c0.w, c1.x));
    let f = lens_part(6u, d, ahead, shift, vec3<f32>(c1.y, c1.z, c1.w));
    let edges = vec2<f32>(b.edge, f.edge);
    var share = vec2<f32>(1.0 - front, front) * edges;
    if share.x + share.y < 1e-4 {
        share = edges;
    }
    share = share / max(share.x + share.y, 1e-9);
    return LensParts(b.at, f.at, share, b.gain, f.gain);
}
