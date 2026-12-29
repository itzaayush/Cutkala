// Small convolution networks (`net.rs`). A tensor is an array of four channels at a time: channel c of the
// point (x, y) is element [((c / 4) * h + y) * w + x][c % 4].

struct Op {
    // width, height, groups of four channels, channels
    a: vec4<u32>,
    out: vec4<u32>,
    // kernel width, height, stride, dilation; or first channel read, first written, how many
    k: vec4<u32>,
    // empty columns and rows before the input, kind
    e: vec4<u32>,
    // limits of the result
    f: vec4<f32>,
};

@group(0) @binding(0) var<uniform> op: Op;
@group(0) @binding(1) var<storage, read> a: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> b: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> result: array<vec4<f32>>;

fn place(s: vec4<u32>, x: u32, y: u32, c: u32) -> u32 {
    return (c * s.y + y) * s.x + x;
}

fn outside(p: vec3<u32>) -> bool {
    return p.x >= op.out.x || p.y >= op.out.y || p.z >= op.out.z;
}

// b: the biases, then for each output group and input group and place in the kernel four rows
@compute @workgroup_size(8, 8, 1)
fn conv(@builtin(global_invocation_id) p: vec3<u32>) {
    if outside(p) { return; }
    var sum = b[p.z];
    let kernel = op.k.x * op.k.y;
    let first = op.out.z + p.z * op.a.z * kernel * 4u;
    let corner = vec2<i32>(p.xy * op.k.z) - vec2<i32>(op.e.xy);
    for (var j = 0u; j < op.k.y; j++) {
        let y = corner.y + i32(j * op.k.w);
        if y < 0 || y >= i32(op.a.y) { continue; }
        for (var i = 0u; i < op.k.x; i++) {
            let x = corner.x + i32(i * op.k.w);
            if x < 0 || x >= i32(op.a.x) { continue; }
            var own = u32(y) * op.a.x + u32(x);
            var at = first + (j * op.k.x + i) * 4u;
            for (var s = 0u; s < op.a.z; s++) {
                let v = a[own];
                sum += vec4(dot(b[at], v), dot(b[at + 1u], v), dot(b[at + 2u], v), dot(b[at + 3u], v));
                own += op.a.x * op.a.y;
                at += kernel * 4u;
            }
        }
    }
    result[place(op.out, p.x, p.y, p.z)] = sum;
}

// each channel by itself. b: the biases, then for each group the kernel
@compute @workgroup_size(8, 8, 1)
fn depthwise(@builtin(global_invocation_id) p: vec3<u32>) {
    if outside(p) { return; }
    var sum = b[p.z];
    let first = op.out.z + p.z * op.k.x * op.k.y;
    let corner = vec2<i32>(p.xy * op.k.z) - vec2<i32>(op.e.xy);
    for (var j = 0u; j < op.k.y; j++) {
        for (var i = 0u; i < op.k.x; i++) {
            let q = corner + vec2<i32>(vec2(i, j) * op.k.w);
            if any(q < vec2(0)) || any(q >= vec2<i32>(op.a.xy)) { continue; }
            sum += b[first + j * op.k.x + i] * a[place(op.a, u32(q.x), u32(q.y), p.z)];
        }
    }
    result[place(op.out, p.x, p.y, p.z)] = sum;
}

// kind 0 limits, 1 sigmoid, 2 a + b, 3 a * b (b one point), 4 a * b.x + b.y for each channel
@compute @workgroup_size(8, 8, 1)
fn each(@builtin(global_invocation_id) p: vec3<u32>) {
    if outside(p) { return; }
    let i = place(op.out, p.x, p.y, p.z);
    var v = a[i];
    switch op.e.z {
        case 1u: { v = 1.0 / (1.0 + exp(-v)); }
        case 2u: { v += b[i]; }
        case 3u: { v *= b[p.z]; }
        case 4u: { v = v * b[p.z] + b[op.out.z + p.z]; }
        default: { v = clamp(v, vec4(op.f.x), vec4(op.f.y)); }
    }
    result[i] = v;
}

// channels k.x.. of `a` to channels k.y.. of the result
@compute @workgroup_size(8, 8, 1)
fn channels(@builtin(global_invocation_id) p: vec3<u32>) {
    if outside(p) { return; }
    let i = place(op.out, p.x, p.y, p.z);
    var v = result[i];
    for (var c = 0u; c < 4u; c++) {
        let to = p.z * 4u + c;
        if to < op.k.y || to >= op.k.y + op.k.z { continue; }
        let s = to - op.k.y + op.k.x;
        v[c] = a[place(op.a, p.x, p.y, s / 4u)][s % 4u];
    }
    result[i] = v;
}

@compute @workgroup_size(8, 8, 1)
fn resize(@builtin(global_invocation_id) p: vec3<u32>) {
    if outside(p) { return; }
    let q = (vec2<f32>(p.xy) + 0.5) * vec2<f32>(op.a.xy) / vec2<f32>(op.out.xy) - 0.5;
    let q0 = floor(q);
    let f = q - q0;
    let top = vec2<i32>(op.a.xy) - 1;
    let i = vec2<u32>(clamp(vec2<i32>(q0), vec2(0), top));
    let j = vec2<u32>(clamp(vec2<i32>(q0) + 1, vec2(0), top));
    let upper = mix(a[place(op.a, i.x, i.y, p.z)], a[place(op.a, j.x, i.y, p.z)], f.x);
    let lower = mix(a[place(op.a, i.x, j.y, p.z)], a[place(op.a, j.x, j.y, p.z)], f.x);
    result[place(op.out, p.x, p.y, p.z)] = mix(upper, lower, f.y);
}

// the sum of each row and of its squares, for each group
@compute @workgroup_size(1, 16, 1)
fn rows(@builtin(global_invocation_id) p: vec3<u32>) {
    if p.y >= op.a.y || p.z >= op.a.z { return; }
    var sum = vec4(0.0);
    var squares = vec4(0.0);
    for (var x = 0u; x < op.a.x; x++) {
        let v = a[place(op.a, x, p.y, p.z)];
        sum += v;
        squares += v * v;
    }
    result[(p.z * op.a.y + p.y) * 2u] = sum;
    result[(p.z * op.a.y + p.y) * 2u + 1u] = squares;
}

// from `rows` of a tensor `a` large: its mean (kind 0), or what `each` kind 4 needs to give it mean 0 and
// variance 1, then the scales and biases in b (kind 1)
@compute @workgroup_size(1, 1, 4)
fn columns(@builtin(global_invocation_id) p: vec3<u32>) {
    if p.z >= op.a.z { return; }
    var sum = vec4(0.0);
    var squares = vec4(0.0);
    for (var y = 0u; y < op.a.y; y++) {
        sum += a[(p.z * op.a.y + y) * 2u];
        squares += a[(p.z * op.a.y + y) * 2u + 1u];
    }
    let n = f32(op.a.x * op.a.y);
    let mean = sum / n;
    if op.e.z == 0u {
        result[p.z] = mean;
        return;
    }
    let scale = b[p.z] / sqrt(max(squares / n - mean * mean, vec4(0.0)) + op.f.x);
    result[p.z] = scale;
    result[op.a.z + p.z] = b[op.a.z + p.z] - mean * scale;
}
