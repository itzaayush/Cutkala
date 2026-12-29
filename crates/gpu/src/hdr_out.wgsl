// Linear light in BT.2020 (1.0 = 203 cd/m2) to PQ or HLG in 10-bit 4:2:0, see hdr_out.rs.

struct P {
    // light to the curve's scale, (1 - gamma) / gamma of the HLG display, 1 for HLG and 0 for PQ
    curve: vec4<f32>,
    // BT.2020 luminance
    luma: vec4<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> p: P;

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    return vec4(x, y, 0.0, 1.0);
}

fn encoded(at: vec2<i32>) -> vec3<f32> {
    let light = clamp(textureLoad(picture, at, 0).rgb * p.curve.x, vec3(0.0), vec3(1.0));
    if p.curve.z < 0.5 {
        let y = pow(light, vec3(0.1593017578125));
        return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), vec3(78.84375));
    }
    let y = dot(p.luma.xyz, light);
    if y <= 0.0 {
        return vec3(0.0);
    }
    let scene = clamp(light * pow(y, p.curve.y), vec3(0.0), vec3(1.0));
    let high = 0.17883277 * log(max(12.0 * scene - 0.28466892, vec3(1e-6))) + 0.55991073;
    return clamp(select(high, sqrt(3.0 * scene), scene <= vec3(1.0 / 12.0)), vec3(0.0), vec3(1.0));
}

fn luma_of(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2627, 0.6780, 0.0593));
}

@fragment
fn fs_luma(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let code = 64.5 + 876.0 * luma_of(encoded(vec2<i32>(pos.xy)));
    return vec4(u32(code) << 6u, 0u, 0u, 1u);
}

@fragment
fn fs_chroma(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let at = vec2<i32>(pos.xy) * 2;
    let c = (encoded(at) + encoded(at + vec2(1, 0)) + encoded(at + vec2(0, 1)) + encoded(at + vec2(1, 1))) * 0.25;
    let y = luma_of(c);
    let code = 512.5 + 896.0 * vec2((c.b - y) / 1.8814, (c.r - y) / 1.4746);
    return vec4(vec2<u32>(code) << vec2(6u, 6u), 0u, 1u);
}