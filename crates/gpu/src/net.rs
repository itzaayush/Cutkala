//! Runs a small convolution network on the graphics chip: what finds the person in a picture where the
//! operating system has nothing for it ([`PERSON_FINDER`], a [`Matter`]).
//!
//! It reads the network from its ONNX file and knows the operations a portrait matting network of the MobileNet
//! kind is made of, no more; anything else is an error as the network is laid out. That is done once for a size
//! of picture: buffers, bindings and the order of the passes, which then run for each picture.

use std::collections::HashMap;
use std::path::Path;

use filmcraft_render::matte::{Maker, Mask, Matter};
use wgpu::util::DeviceExt;

mod onnx;
use onnx::{Model, Node, Values};

/// Width, height, channels.
type Shape = [usize; 3];

#[derive(Clone)]
struct Tensor {
    shape: Shape,
    buffer: usize,
}

fn groups(channels: usize) -> usize {
    channels.div_ceil(4)
}

fn length(s: Shape) -> usize {
    s[0] * s[1] * groups(s[2])
}

struct Pass {
    entry: &'static str,
    group: wgpu::BindGroup,
    count: [u32; 3],
}

/// A network laid out for one size of picture.
struct Net {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: HashMap<&'static str, wgpu::ComputePipeline>,
    bgl: wgpu::BindGroupLayout,
    passes: Vec<Pass>,
    buffers: Vec<wgpu::Buffer>,
    /// Buffers no later pass reads, by their length.
    free: Vec<(usize, usize)>,
    nothing: wgpu::Buffer,
    input: Tensor,
    output: Tensor,
    read: wgpu::Buffer,
}

/// What a pass is told, beside its buffers (`Op` in `net.wgsl`).
#[derive(Clone, Copy, Default)]
struct Told {
    k: [u32; 4],
    e: [u32; 4],
    f: [f32; 4],
}

impl Told {
    fn kind(kind: u32) -> Self {
        Self { e: [0, 0, kind, 0], ..Self::default() }
    }
}

const MOST: f32 = 3.0e38;

impl Net {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, model: &Model, (w, h): (usize, usize)) -> Result<Net, String> {
        let shader =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("net"), source: wgpu::ShaderSource::Wgsl(include_str!("net.wgsl").into()) });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let storage = |read_only| wgpu::BufferBindingType::Storage { read_only };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("net"),
            entries: &[entry(0, wgpu::BufferBindingType::Uniform), entry(1, storage(true)), entry(2, storage(true)), entry(3, storage(false))],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("net"), bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let pipelines = ["conv", "depthwise", "each", "channels", "resize", "rows", "columns"].map(|entry| {
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            });
            (entry, pipeline)
        });
        let nothing =
            device.create_buffer(&wgpu::BufferDescriptor { label: Some("net-nothing"), size: 16, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        let mut net = Net {
            device: device.clone(),
            queue: queue.clone(),
            pipelines: pipelines.into_iter().collect(),
            bgl,
            passes: Vec::new(),
            buffers: Vec::new(),
            free: Vec::new(),
            read: nothing.clone(),
            nothing,
            input: Tensor { shape: [w, h, 3], buffer: 0 },
            output: Tensor { shape: [w, h, 1], buffer: 0 },
        };
        net.input = net.tensor([w, h, 3]);
        net.output = net.lay_out(model)?;
        if net.output.shape != [w, h, 1] {
            return Err(format!("the network gives {:?}", net.output.shape));
        }
        net.read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("net-read"),
            size: (length(net.output.shape) * 16) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Ok(net)
    }

    /// Room for a tensor: that of one no longer needed where it fits.
    fn tensor(&mut self, shape: Shape) -> Tensor {
        let n = length(shape);
        let fits = self.free.iter().enumerate().filter(|(_, f)| f.0 >= n && f.0 <= n * 2).min_by_key(|(_, f)| f.0).map(|(i, _)| i);
        if let Some(i) = fits {
            return Tensor { shape, buffer: self.free.swap_remove(i).1 };
        }
        self.buffers.push(self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("net"),
            size: (n * 16) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        Tensor { shape, buffer: self.buffers.len() - 1 }
    }

    fn let_go(&mut self, t: &Tensor) {
        let whole = (self.buffers[t.buffer].size() / 16) as usize;
        self.free.push((whole, t.buffer));
    }

    fn numbers(&self, v: &[f32]) -> wgpu::Buffer {
        let contents = bytemuck::cast_slice(v);
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("net-weights"), contents, usage: wgpu::BufferUsages::STORAGE })
    }

    fn pass(&mut self, entry: &'static str, a: &Tensor, b: &wgpu::Buffer, out: &Tensor, told: Told) {
        let size = |s: Shape| [s[0], s[1], groups(s[2]), s[2]].map(|v| v as u32);
        let mut contents: Vec<u8> = [size(a.shape), size(out.shape), told.k, told.e].iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        contents.extend(told.f.iter().flat_map(|v| v.to_le_bytes()));
        let uniform =
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("net-op"), contents: &contents, usage: wgpu::BufferUsages::UNIFORM });
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(entry),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.buffers[a.buffer].as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: b.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: self.buffers[out.buffer].as_entire_binding() },
            ],
        });
        let [w, h, c, _] = size(if entry == "rows" || entry == "columns" { a.shape } else { out.shape });
        let count = match entry {
            "rows" => [1, h.div_ceil(16), c],
            "columns" => [1, 1, c.div_ceil(4)],
            _ => [w.div_ceil(8), h.div_ceil(8), c],
        };
        self.passes.push(Pass { entry, group, count });
    }

    /// The mean of each channel, or what `each` needs to bring them to a mean and variance of their own.
    fn measured(&mut self, a: &Tensor, normal: Option<(&wgpu::Buffer, f32)>) -> Tensor {
        let rows = self.tensor([2 * a.shape[1], 1, a.shape[2]]);
        let nothing = self.nothing.clone();
        self.pass("rows", a, &nothing, &rows, Told::default());
        let out = self.tensor([if normal.is_some() { 2 } else { 1 }, 1, a.shape[2]]);
        // (the pass is told the size of what was measured, and reads its rows)
        let measured = Tensor { shape: a.shape, buffer: rows.buffer };
        match normal {
            Some((b, epsilon)) => self.pass("columns", &measured, b, &out, Told { f: [epsilon, 0.0, 0.0, 0.0], ..Told::kind(1) }),
            None => self.pass("columns", &measured, &nothing, &out, Told::kind(0)),
        }
        self.let_go(&rows);
        out
    }

    fn convolved(&mut self, a: &Tensor, weights: &Values, bias: Option<&Values>, n: &Node) -> Result<Tensor, String> {
        let int = |name: &str, i: usize, or: usize| n.ints.get(name).and_then(|v| v.get(i)).map_or(or, |v| *v as usize);
        let [out, per, kh, kw] = weights.dims[..] else { return Err("weights of an unknown form".into()) };
        let (group, stride, apart) = (int("group", 0, 1), int("strides", 0, 1), int("dilations", 0, 1));
        let [top, left, low, right] = [0, 1, 2, 3].map(|i| int("pads", i, 0));
        let [w, h, c] = a.shape;
        let alone = group == c && per == 1 && out == c;
        if !alone && (group != 1 || per != c) || stride == 0 || kw * kh == 0 {
            return Err(format!("a convolution of {group} groups"));
        }
        let size = |n: usize, k: usize, pads: usize| (n + pads).checked_sub(apart * (k - 1) + 1).map(|v| v / stride + 1);
        let (Some(ow), Some(oh)) = (size(w, kw, left + right), size(h, kh, top + low)) else { return Err("a picture smaller than the kernel".into()) };
        let at = groups(out) * 4;
        let kernel = kw * kh;
        let mut b = vec![0.0; at + groups(out) * kernel * if alone { 4 } else { groups(per) * 16 }];
        if let Some(bias) = bias {
            b.iter_mut().take(at).zip(&bias.v).for_each(|(b, v)| *b = *v);
        }
        for (i, v) in weights.v.iter().enumerate() {
            let (o, c, k) = (i / (per * kernel), i / kernel % per, i % kernel);
            let place = if alone { (o / 4 * kernel + k) * 4 + o % 4 } else { ((o / 4 * groups(per) + c / 4) * kernel + k) * 16 + o % 4 * 4 + c % 4 };
            b[at + place] = *v;
        }
        let b = self.numbers(&b);
        let result = self.tensor([ow, oh, out]);
        let told = Told { k: [kw, kh, stride, apart].map(|v| v as u32), e: [left as u32, top as u32, 0, 0], ..Told::default() };
        self.pass(if alone { "depthwise" } else { "conv" }, a, &b, &result, told);
        Ok(result)
    }

    /// `a` with each channel scaled and moved; `own`: brought to a mean of 0 and a variance of 1 before.
    fn scaled(&mut self, a: &Tensor, scale: impl Iterator<Item = f32>, bias: impl Iterator<Item = f32>, own: Option<f32>) -> Tensor {
        let g = groups(a.shape[2]) * 4;
        let mut v = vec![0.0; 2 * g];
        v.iter_mut().take(g).zip(scale).for_each(|(v, s)| *v = s);
        v.iter_mut().skip(g).zip(bias).for_each(|(v, b)| *v = b);
        let v = self.numbers(&v);
        let normal = own.map(|epsilon| self.measured(a, Some((&v, epsilon))));
        let out = self.tensor(a.shape);
        let b = normal.as_ref().map_or(v, |n| self.buffers[n.buffer].clone());
        self.pass("each", a, &b, &out, Told::kind(4));
        if let Some(n) = normal {
            self.let_go(&n);
        }
        out
    }

    /// Some channels of each of `parts`, one after the other: the first and how many.
    fn gathered(&mut self, parts: &[(Tensor, usize, usize)]) -> Result<Tensor, String> {
        let [w, h, _] = parts.first().ok_or("no channels")?.0.shape;
        if parts.iter().any(|(p, from, n)| p.shape[..2] != [w, h] || *n == 0 || from + n > p.shape[2]) {
            return Err("pictures of different sizes".into());
        }
        let out = self.tensor([w, h, parts.iter().map(|p| p.2).sum()]);
        let nothing = self.nothing.clone();
        let mut to = 0;
        for (p, from, n) in parts {
            self.pass("channels", p, &nothing, &out, Told { k: [*from as u32, to as u32, *n as u32, 0], ..Told::default() });
            to += n;
        }
        Ok(out)
    }

    /// The passes of one operation. `known`: its inputs that are numbers, `made`: those that are pictures.
    fn operation(&mut self, n: &Node, known: &[Option<&Values>], made: &[Option<Tensor>]) -> Result<Tensor, String> {
        let a = made.first().cloned().flatten().ok_or_else(|| format!("{} without an input", n.kind))?;
        let known = |i: usize| known.get(i).copied().flatten().ok_or_else(|| format!("{} without its numbers", n.kind));
        let one = |i: usize| known(i).ok().and_then(|v| v.v.first().copied());
        let nothing = self.nothing.clone();
        let each = |net: &mut Self, b: &wgpu::Buffer, told: Told| {
            let out = net.tensor(a.shape);
            net.pass("each", &a, b, &out, told);
            Ok(out)
        };
        match n.kind.as_str() {
            "Conv" => self.convolved(&a, known(1)?, known(2).ok(), n),
            "MatMul" => {
                // every channel of one point with every other: a convolution of one point
                let m = known(1)?;
                let [from, to] = m.dims[..] else { return Err("a product of an unknown form".into()) };
                if a.shape != [1, 1, from] {
                    return Err("a product of pictures".into());
                }
                let v = (0..to * from).map(|i| m.v[i % from * to + i / from]).collect();
                self.convolved(&a, &Values { dims: vec![to, from, 1, 1], v }, None, &Node::default())
            }
            "Relu" => each(self, &nothing, Told { f: [0.0, MOST, 0.0, 0.0], ..Told::kind(0) }),
            "Clip" => each(self, &nothing, Told { f: [one(1).unwrap_or(-MOST), one(2).unwrap_or(MOST), 0.0, 0.0], ..Told::kind(0) }),
            "Sigmoid" => each(self, &nothing, Told::kind(1)),
            "Add" | "Mul" => {
                let b = made.get(1).cloned().flatten().ok_or("a sum with a number")?;
                let (a, b) = if a.shape[0] < b.shape[0] { (b, a) } else { (a, b) };
                let kind = if n.kind == "Add" { 2 } else { 3 };
                if b.shape != if kind == 2 { a.shape } else { [1, 1, a.shape[2]] } {
                    return Err(format!("{} of {:?} and {:?}", n.kind, a.shape, b.shape));
                }
                let out = self.tensor(a.shape);
                let b = self.buffers[b.buffer].clone();
                self.pass("each", &a, &b, &out, Told::kind(kind));
                Ok(out)
            }
            "BatchNormalization" => {
                let [scale, bias, mean, var] = [known(1)?, known(2)?, known(3)?, known(4)?];
                let s: Vec<f32> = scale.v.iter().zip(&var.v).map(|(s, v)| s / (v + n.epsilon).sqrt()).collect();
                let b: Vec<f32> = bias.v.iter().zip(&mean.v).zip(&s).map(|((b, m), s)| b - m * s).collect();
                Ok(self.scaled(&a, s.into_iter(), b.into_iter(), None))
            }
            "InstanceNormalization" => Ok(self.scaled(&a, known(1)?.v.iter().copied(), known(2)?.v.iter().copied(), Some(n.epsilon))),
            "GlobalAveragePool" => Ok(self.measured(&a, None)),
            "Slice" => {
                if one(3) != Some(1.0) || one(4).is_some_and(|s| s != 1.0) {
                    return Err("a part of a picture".into());
                }
                let from = one(1).unwrap_or(0.0).max(0.0) as usize;
                let to = (one(2).unwrap_or(0.0).max(0.0) as usize).min(a.shape[2]);
                self.gathered(&[(a, from, to.saturating_sub(from))])
            }
            "Concat" => {
                if n.ints.get("axis").is_none_or(|v| v != &[1]) {
                    return Err("pictures side by side".into());
                }
                let parts: Option<Vec<_>> = made.iter().map(|p| p.clone().map(|p| (p.clone(), 0, p.shape[2]))).collect();
                self.gathered(&parts.ok_or("a part is missing")?)
            }
            "Resize" => {
                let scales = &known(2)?.v;
                let size = |n: usize, i: usize| scales.get(i).map(|s| ((n as f32 * s).floor() as usize).max(1)).ok_or("a size that isn't known");
                let out = self.tensor([size(a.shape[0], 3)?, size(a.shape[1], 2)?, a.shape[2]]);
                self.pass("resize", &a, &nothing, &out, Told::default());
                Ok(out)
            }
            kind => Err(format!("the operation {kind}")),
        }
    }

    /// The passes of `model`, and what they leave the result in.
    fn lay_out(&mut self, model: &Model) -> Result<Tensor, String> {
        // the same picture by another name
        let mut same: HashMap<&str, &str> = HashMap::new();
        for n in &model.nodes {
            if matches!(n.kind.as_str(), "Cast" | "Reshape" | "Expand" | "Identity")
                && let Some(first) = n.inputs.first()
            {
                same.insert(&n.output, first);
            }
        }
        fn real<'a>(same: &HashMap<&'a str, &'a str>, mut name: &'a str) -> &'a str {
            for _ in 0..=same.len() {
                let Some(n) = same.get(name) else { break };
                name = n;
            }
            name
        }
        let mut last: HashMap<&str, usize> = HashMap::new();
        for (i, n) in model.nodes.iter().enumerate() {
            n.inputs.iter().for_each(|name| {
                last.insert(real(&same, name), i);
            });
        }
        let result = real(&same, &model.output);
        last.insert(result, usize::MAX);
        let mut made: HashMap<&str, Tensor> = HashMap::new();
        made.insert(&model.input, self.input.clone());
        for (at, n) in model.nodes.iter().enumerate() {
            let names: Vec<&str> = n.inputs.iter().map(|n| real(&same, n)).collect();
            let pictures: Vec<Option<Tensor>> = names.iter().map(|n| made.get(n).cloned()).collect();
            let known: Vec<Option<&Values>> = names.iter().map(|n| model.known.get(*n)).collect();
            // (sizes the file works out on the way are known here)
            let sizes = matches!(n.kind.as_str(), "Shape" | "Gather" | "Unsqueeze" | "Constant")
                || matches!(n.kind.as_str(), "Concat" | "Slice") && pictures.iter().all(Option::is_none);
            if same.contains_key(n.output.as_str()) || sizes {
                continue;
            }
            let out = self.operation(n, &known, &pictures)?;
            made.insert(&n.output, out);
            let done: Vec<&str> = made.keys().copied().filter(|k| last.get(k).is_none_or(|l| *l <= at)).collect();
            for t in done.into_iter().filter_map(|k| made.remove(k)).collect::<Vec<_>>() {
                self.let_go(&t);
            }
        }
        made.remove(result).ok_or_else(|| "the network has no result".into())
    }

    /// Run the network on `input` (three channels, then a filler, for each point).
    fn run(&self, input: &[f32]) -> Result<Vec<f32>, String> {
        self.queue.write_buffer(&self.buffers[self.input.buffer], 0, bytemuck::cast_slice(input));
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("net") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("net"), timestamp_writes: None });
            for p in &self.passes {
                let Some(pipeline) = self.pipelines.get(p.entry) else { continue };
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &p.group, &[]);
                pass.dispatch_workgroups(p.count[0], p.count[1], p.count[2]);
            }
        }
        enc.copy_buffer_to_buffer(&self.buffers[self.output.buffer], 0, &self.read, 0, self.read.size());
        let submission = self.queue.submit([enc.finish()]);
        let slice = self.read.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        crate::wait_submission_mapped(&self.device, Some(submission), &rx).ok_or("the graphics chip stopped")?;
        let out = {
            let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
            let mut bytes = Vec::new();
            crate::copy_mapped(&data, &mut bytes);
            bytes.as_chunks::<16>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
        };
        self.read.unmap();
        Ok(out)
    }
}

/// Finds people with a matting network (MODNet) on the graphics chip.
struct PersonFinder {
    device: wgpu::Device,
    queue: wgpu::Queue,
    model: Model,
    net: Option<((usize, usize), Net)>,
}

/// The longer side of the pictures the network sees; both are multiples of 32.
const SEEN: usize = 512;

impl PersonFinder {
    fn open(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("the model can't be read: {e}"))?;
        let model = Model::read(&bytes).ok_or("the model is damaged")?;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let wanted = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&wanted)).map_err(|_| "there is no graphics chip to run the model on")?;
        let wanted = wgpu::DeviceDescriptor { label: Some("net"), ..Default::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&wanted)).map_err(|e| format!("the graphics chip can't run the model: {e}"))?;
        Ok(Self { device, queue, model, net: None })
    }
}

impl Matter for PersonFinder {
    fn width(&self) -> u32 {
        SEEN as u32
    }

    fn mask(&mut self, w: usize, h: usize, rgba: &[u8]) -> Result<Mask, String> {
        if w == 0 || h == 0 || rgba.len() < w * h * 4 {
            return Err("an empty picture".into());
        }
        let k = SEEN as f64 / w.max(h) as f64;
        let side = |n: usize| (((n as f64 * k / 32.0).round() as usize) * 32).clamp(32, SEEN);
        let size = (side(w), side(h));
        if self.net.as_ref().is_none_or(|n| n.0 != size) {
            self.net = None;
            self.net = Some((size, Net::new(&self.device, &self.queue, &self.model, size)?));
        }
        let (_, net) = self.net.as_ref().ok_or("no network")?;
        let at = |i: usize, n: usize, of: usize| ((i as f32 + 0.5) * of as f32 / n as f32 - 0.5).clamp(0.0, of as f32 - 1.0);
        let mut input = Vec::with_capacity(size.0 * size.1 * 4);
        for y in 0..size.1 {
            for x in 0..size.0 {
                let (sx, sy) = (at(x, size.0, w), at(y, size.1, h));
                let (x0, y0, fx, fy) = (sx as usize, sy as usize, sx.fract(), sy.fract());
                let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
                for c in 0..3 {
                    let p = |x: usize, y: usize| f32::from(rgba[(y * w + x) * 4 + c]);
                    let (a, b) = (p(x0, y0) + (p(x1, y0) - p(x0, y0)) * fx, p(x0, y1) + (p(x1, y1) - p(x0, y1)) * fx);
                    input.push((a + (b - a) * fy) / 127.5 - 1.0);
                }
                input.push(0.0);
            }
        }
        let alpha = net.run(&input)?.into_iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        Ok(Mask { w: size.0, h: size.1, alpha })
    }
}

fn open(path: Option<&Path>) -> Option<Result<Box<dyn Matter>, String>> {
    let finder = path.ok_or_else(|| "no model".to_string()).and_then(PersonFinder::open);
    Some(finder.map(|f| Box::new(f) as Box<dyn Matter>))
}

/// The network as a way of finding people, for a downloaded model.
pub const PERSON_FINDER: Maker = Maker { id: "modnet", model: true, open };

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_not_a_network() {
        assert!(Model::read(b"").is_none());
        assert!(Model::read(&[0x3a, 0x05, 0x0a, 0x7f, 1, 2, 3]).is_none());
        assert_eq!([0x3c00, 0xc000, 0x3800, 0x0001].map(onnx::half), [1.0, -2.0, 0.5, 2f32.powi(-24)]);
    }

    /// `CUTKALA_MODNET`: the model; `CUTKALA_PERSON`: a picture, raw RGBA of 512 x 288. The mask goes beside it.
    #[test]
    #[ignore = "needs the model"]
    fn finds_a_person() {
        let (model, picture) = (std::env::var("CUTKALA_MODNET").unwrap(), std::env::var("CUTKALA_PERSON").unwrap());
        let mut finder = PersonFinder::open(Path::new(&model)).unwrap();
        let rgba = std::fs::read(&picture).unwrap();
        let mask = finder.mask(512, 288, &rgba).unwrap();
        let t = std::time::Instant::now();
        (0..60).for_each(|_| assert_eq!(finder.mask(512, 288, &rgba).unwrap(), mask));
        let net = &finder.net.as_ref().unwrap().1;
        let bytes: u64 = net.buffers.iter().map(wgpu::Buffer::size).sum();
        println!("{:.1} ms a picture, {} passes, {} MB", t.elapsed().as_secs_f64() * 1000.0 / 60.0, net.passes.len(), bytes >> 20);
        std::fs::write(format!("{picture}.mask"), &mask.alpha).unwrap();
    }
}
