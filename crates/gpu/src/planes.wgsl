// Sampling the planes of a layer's frame at any point, for what draws a frame bent or moved. Compiled after
// `composite.wgsl`.

// The columns of a plane that hold a picture: the first, how many, and 1 where it goes on at the other side.
fn texel(t: texture_2d<f32>, p: vec2<i32>, part: vec3<i32>, height: i32) -> vec4<f32> {
    var x = clamp(p.x, 0, part.y - 1);
    if part.z == 1 { x = ((p.x % part.y) + part.y) % part.y; }
    return textureLoad(t, vec2(part.x + x, clamp(p.y, 0, height - 1)), 0);
}

fn cubic(f: f32) -> vec4<f32> {
    let f2 = f * f;
    let f3 = f2 * f;
    return vec4(-0.5 * f3 + f2 - 0.5 * f, 1.5 * f3 - 2.5 * f2 + 1.0, -1.5 * f3 + 2.0 * f2 + 0.5 * f, 0.5 * f3 - 0.5 * f2);
}

// The mix of texels around `at`, a point in shares of the part.
fn mixed(t: texture_2d<f32>, at: vec2<f32>, part: vec3<i32>, height: i32, sharp: bool) -> vec4<f32> {
    let q = at * vec2(f32(part.y), f32(height)) - 0.5;
    let i = vec2<i32>(floor(q));
    let f = q - floor(q);
    if !sharp {
        let a = mix(texel(t, i, part, height), texel(t, i + vec2(1, 0), part, height), f.x);
        let b = mix(texel(t, i + vec2(0, 1), part, height), texel(t, i + vec2(1, 1), part, height), f.x);
        return mix(a, b, f.y);
    }
    let wx = cubic(f.x);
    let wy = cubic(f.y);
    var sum = vec4(0.0);
    for (var j = 0; j < 4; j++) {
        var row = vec4(0.0);
        for (var k = 0; k < 4; k++) {
            row += wx[k] * texel(t, i + vec2(k - 1, j - 1), part, height);
        }
        sum += wy[j] * row;
    }
    return sum;
}

// What the samples of a Y'CbCr frame are in linear light.
fn light(luma: f32, chroma: vec2<f32>) -> vec3<f32> {
    let y = (luma * u.p2.z - u.p1.x) / u.p1.y;
    let c = (chroma * u.p2.z - u.p1.z) / u.p1.w;
    let kr = u.p2.x;
    let kb = u.p2.y;
    let r = y + 2.0 * (1.0 - kr) * c.y;
    let b = y + 2.0 * (1.0 - kb) * c.x;
    let rgb = vec3(r, (y - kr * r - kb * b) / (1.0 - kr - kb), b);
    if u.q0.x > 0.5 { return managed(rgb); }
    return to_linear(rgb);
}
