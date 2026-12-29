//! As much of an ONNX file as [`super`] needs: the operations in order, and the numbers they work with.

use std::collections::HashMap;

/// The fields of a protocol buffer message.
struct Fields<'a>(&'a [u8]);

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn varint(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..10 {
        let (first, rest) = b.split_first()?;
        *b = rest;
        v |= u64::from(first & 0x7f) << (7 * i);
        if first & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u64, Field<'a>);
    fn next(&mut self) -> Option<Self::Item> {
        let key = varint(&mut self.0)?;
        let n = match key & 7 {
            0 => return Some((key >> 3, Field::Number(varint(&mut self.0)?))),
            1 => 8,
            2 => usize::try_from(varint(&mut self.0)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (field, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some((key >> 3, Field::Bytes(field)))
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Whole numbers written one after the other.
fn varints(mut b: &[u8]) -> Option<Vec<i64>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        out.push(varint(&mut b)? as i64);
    }
    Some(out)
}

/// Numbers known before the network runs.
#[derive(Clone, Debug, Default)]
pub(super) struct Values {
    pub(super) dims: Vec<usize>,
    pub(super) v: Vec<f32>,
}

pub(super) fn half(h: u16) -> f32 {
    let (sign, e, m) = (if h & 0x8000 == 0 { 1.0 } else { -1.0 }, i32::from((h >> 10) & 0x1f), f32::from(h & 0x3ff));
    match e {
        0 => sign * m * 2f32.powi(-24),
        31 => sign * f32::INFINITY,
        _ => sign * (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

fn values(b: &[u8]) -> Option<(String, Values)> {
    let (mut name, mut out, mut kind, mut raw) = (String::new(), Values::default(), 0, &[][..]);
    for (id, f) in Fields(b) {
        match (id, f) {
            (1, Field::Number(n)) => out.dims.push(usize::try_from(n).ok()?),
            (1, Field::Bytes(b)) => out.dims.extend(varints(b)?.into_iter().map(|v| v as usize)),
            (2, Field::Number(n)) => kind = n,
            (4, Field::Bytes(b)) => out.v.extend(b.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b))),
            (7, Field::Number(n)) => out.v.push(n as i64 as f32),
            (7, Field::Bytes(b)) => out.v.extend(varints(b)?.into_iter().map(|v| v as f32)),
            (8, Field::Bytes(b)) => name = text(b),
            (9, Field::Bytes(b)) => raw = b,
            _ => {}
        }
    }
    match kind {
        1 => out.v.extend(raw.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b))),
        6 => out.v.extend(raw.as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b) as f32)),
        7 => out.v.extend(raw.as_chunks::<8>().0.iter().map(|b| i64::from_le_bytes(*b) as f32)),
        10 => out.v.extend(raw.as_chunks::<2>().0.iter().map(|b| half(u16::from_le_bytes(*b)))),
        _ => return None,
    }
    (out.dims.iter().try_fold(1usize, |a, d| a.checked_mul(*d))? == out.v.len()).then_some((name, out))
}

#[derive(Clone, Debug, Default)]
pub(super) struct Node {
    pub(super) kind: String,
    pub(super) inputs: Vec<String>,
    pub(super) output: String,
    pub(super) ints: HashMap<String, Vec<i64>>,
    pub(super) epsilon: f32,
    value: Option<Values>,
}

fn node(b: &[u8]) -> Option<Node> {
    let mut n = Node { epsilon: 1e-5, ..Node::default() };
    for (id, f) in Fields(b) {
        let Field::Bytes(b) = f else { continue };
        match id {
            1 => n.inputs.push(text(b)),
            2 if n.output.is_empty() => n.output = text(b),
            4 => n.kind = text(b),
            5 => {
                let (mut name, mut ints, mut float) = (String::new(), Vec::new(), None);
                for (id, f) in Fields(b) {
                    match (id, f) {
                        (1, Field::Bytes(b)) => name = text(b),
                        (2, Field::Bytes(b)) => float = b.try_into().ok().map(f32::from_le_bytes),
                        (3 | 8, Field::Number(v)) => ints.push(v as i64),
                        (8, Field::Bytes(b)) => ints.extend(varints(b)?),
                        (5, Field::Bytes(b)) => n.value = Some(values(b)?.1),
                        _ => {}
                    }
                }
                if name == "epsilon" {
                    n.epsilon = float.unwrap_or(1e-5);
                }
                n.ints.insert(name, ints);
            }
            _ => {}
        }
    }
    Some(n)
}

/// A network as its file has it.
pub(super) struct Model {
    pub(super) nodes: Vec<Node>,
    pub(super) known: HashMap<String, Values>,
    pub(super) input: String,
    pub(super) output: String,
}

impl Model {
    pub(super) fn read(bytes: &[u8]) -> Option<Model> {
        let graph = Fields(bytes).find_map(|f| if let (7, Field::Bytes(b)) = f { Some(b) } else { None })?;
        let mut m = Model { nodes: Vec::new(), known: HashMap::new(), input: String::new(), output: String::new() };
        let named = |b| Fields(b).find_map(|f| if let (1, Field::Bytes(b)) = f { Some(text(b)) } else { None });
        for (id, f) in Fields(graph) {
            let Field::Bytes(b) = f else { continue };
            match id {
                1 => m.nodes.push(node(b)?),
                5 => {
                    let (name, v) = values(b)?;
                    m.known.insert(name, v);
                }
                11 if m.input.is_empty() => m.input = named(b)?,
                12 if m.output.is_empty() => m.output = named(b)?,
                _ => {}
            }
        }
        for n in &mut m.nodes {
            if let Some(v) = n.value.take() {
                m.known.insert(n.output.clone(), v);
            }
        }
        (!m.nodes.is_empty()).then_some(m)
    }
}
