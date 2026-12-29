//! Whisper's weights from a whisper.cpp file (quantised) or a Hugging Face safetensors file, the
//! latter quantised to 8 bits while it is read, so that one network runs both.

use std::borrow::Cow;
use std::collections::HashMap;

use candle_core::quantized::{GgmlDType, QMatMul, QStorage, QTensor};
use candle_core::{DType, Device, Result, Tensor, bail};

/// Whisper's dimensions, in whisper.cpp's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dims {
    pub vocab: usize,
    pub audio_ctx: usize,
    pub state: usize,
    pub audio_heads: usize,
    pub audio_layers: usize,
    pub text_ctx: usize,
    pub text_heads: usize,
    pub text_layers: usize,
    pub mels: usize,
}

impl Dims {
    /// Large v3 turbo and what was made from it.
    pub const TURBO: Dims =
        Dims { vocab: 51_866, audio_ctx: 1500, state: 1280, audio_heads: 20, audio_layers: 32, text_ctx: 448, text_heads: 20, text_layers: 4, mels: 128 };

    fn check(self) -> Result<Self> {
        let fits = |v: usize, most: usize| (1..=most).contains(&v);
        let ok = fits(self.vocab, 60_000)
            && self.audio_ctx == 1500
            && fits(self.state, 2048)
            && fits(self.audio_heads, 64)
            && fits(self.text_heads, 64)
            && self.state.is_multiple_of(self.audio_heads)
            && self.state.is_multiple_of(self.text_heads)
            && fits(self.audio_layers, 64)
            && fits(self.text_layers, 64)
            && fits(self.text_ctx, 1024)
            && matches!(self.mels, 80 | 128);
        if ok { Ok(self) } else { bail!("not a Whisper model: {self:?}") }
    }
}

/// The tensors of a model by whisper.cpp's names.
pub struct Weights {
    pub dims: Dims,
    pub device: Device,
    tensors: HashMap<String, QTensor>,
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|end| *end <= self.data.len());
        let Some(end) = end else { bail!("the model file ends early") };
        let part = &self.data[self.at..end];
        self.at = end;
        Ok(part)
    }

    fn int(&mut self) -> Result<usize> {
        let b = self.take(4)?;
        let v = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        usize::try_from(v).map_err(|_| candle_core::Error::Msg("a negative size in the model file".into()))
    }
}

fn storage(data: &[u8], dtype: GgmlDType, shape: &[usize], device: &Device) -> Result<QTensor> {
    let count: usize = shape.iter().product();
    if !count.is_multiple_of(dtype.block_size()) || data.len() != count / dtype.block_size() * dtype.type_size() {
        bail!("a tensor of the model file has the wrong size")
    }
    // whisper.cpp packs tensors without gaps, and numbers are read where numbers may stand
    let data = if data.as_ptr().addr().is_multiple_of(4) { Cow::Borrowed(data) } else { Cow::Owned(data.to_vec()) };
    QTensor::new(QStorage::from_data(data, device, dtype)?, shape)
}

impl Weights {
    /// A whisper.cpp `ggml-*.bin` file.
    pub fn ggml(data: &[u8], device: &Device) -> Result<Weights> {
        let mut r = Reader { data, at: 0 };
        if r.take(4)? != 0x6767_6d6c_u32.to_le_bytes() {
            bail!("not a whisper.cpp model file")
        }
        let mut h = [0usize; 11];
        for v in &mut h {
            *v = r.int()?;
        }
        let [vocab, audio_ctx, state, audio_heads, audio_layers, text_ctx, _, text_heads, text_layers, mels, _] = h;
        let dims = Dims { vocab, audio_ctx, state, audio_heads, audio_layers, text_ctx, text_heads, text_layers, mels }.check()?;
        let (rows, columns) = (r.int()?, r.int()?);
        r.take(rows.saturating_mul(columns).saturating_mul(4))?;
        for _ in 0..r.int()? {
            let n = r.int()?;
            r.take(n)?;
        }
        let mut tensors = HashMap::new();
        while r.at < data.len() {
            let (rank, name, kind) = (r.int()?, r.int()?, r.int()?);
            if !(1..=4).contains(&rank) {
                bail!("a tensor of the model file has {rank} dimensions")
            }
            let mut shape = Vec::new();
            for _ in 0..rank {
                shape.push(r.int()?);
            }
            shape.reverse();
            let name = String::from_utf8_lossy(r.take(name)?).into_owned();
            let dtype = match kind {
                0 => GgmlDType::F32,
                1 => GgmlDType::F16,
                2 => GgmlDType::Q4_0,
                3 => GgmlDType::Q4_1,
                6 => GgmlDType::Q5_0,
                7 => GgmlDType::Q5_1,
                8 => GgmlDType::Q8_0,
                other => bail!("the model file has a tensor of an unknown kind {other}"),
            };
            let bytes = shape.iter().try_fold(1usize, |a, b| a.checked_mul(*b)).map(|n| n / dtype.block_size() * dtype.type_size());
            let data = r.take(bytes.unwrap_or(usize::MAX))?;
            tensors.insert(name, storage(data, dtype, &shape, device)?);
        }
        Ok(Weights { dims, device: device.clone(), tensors })
    }

    /// A Hugging Face safetensors file of a model with dimensions `dims`.
    pub fn safetensors(data: &[u8], dims: Dims, device: &Device) -> Result<Weights> {
        use rayon::prelude::*;
        let file = candle_core::safetensors::SliceSafetensors::new(data)?;
        let names: Vec<String> = file.tensors().into_iter().map(|(name, _)| name).collect();
        let read = || {
            names
                .par_iter()
                .filter_map(|name| Some((name, own_name(name)?)))
                .map(|(name, own)| {
                    let t = file.load(name, &Device::Cpu)?.to_dtype(DType::F32)?;
                    // whisper.cpp quantises the same tensors: every matrix but the positions and the filters
                    let matrix = t.rank() == 2 && !own.contains("positional") && t.dim(1)?.is_multiple_of(GgmlDType::Q8_0.block_size());
                    let dtype = if matrix { GgmlDType::Q8_0 } else { GgmlDType::F32 };
                    let q = QTensor::quantize(&t, dtype)?;
                    let q = if device.is_cpu() { q } else { storage(&q.data()?, dtype, t.dims(), device)? };
                    Ok((own, q))
                })
                .collect::<Result<HashMap<_, _>>>()
        };
        let tensors = crate::net::apart(read)?;
        Ok(Weights { dims: dims.check()?, device: device.clone(), tensors })
    }

    fn get(&mut self, name: &str) -> Result<QTensor> {
        self.tensors.remove(name).ok_or_else(|| candle_core::Error::Msg(format!("the model file has no `{name}`")))
    }

    /// An ordinary tensor with `dims`.
    pub fn plain(&mut self, name: &str, dims: &[usize]) -> Result<Tensor> {
        let device = self.device.clone();
        let t = self.get(name)?.dequantize(&device)?.to_dtype(DType::F32)?;
        // whisper.cpp stores the bias of a convolution as a matrix
        if t.elem_count() != dims.iter().product::<usize>() {
            bail!("`{name}` of the model file has the shape {:?}, not {dims:?}", t.dims())
        }
        t.reshape(dims)
    }

    /// A matrix to multiply by, `out` × `input`.
    pub fn matrix(&mut self, name: &str, out: usize, input: usize) -> Result<QMatMul> {
        let q = self.get(name)?;
        if q.shape().dims() != [out, input] {
            bail!("`{name}` of the model file has the shape {:?}, not {out} × {input}", q.shape())
        }
        QMatMul::from_qtensor(q)
    }
}

/// whisper.cpp's name of a Hugging Face tensor.
fn own_name(name: &str) -> Option<String> {
    let name = name.strip_prefix("model.")?;
    let (side, rest) = name.split_once('.')?;
    let fixed = match rest {
        "embed_positions.weight" => Some("positional_embedding".to_string()),
        "embed_tokens.weight" => Some("token_embedding.weight".to_string()),
        "layer_norm.weight" | "layer_norm.bias" => {
            let ln = if side == "encoder" { "ln_post" } else { "ln" };
            Some(rest.replace("layer_norm", ln))
        }
        _ if rest.starts_with("conv") => Some(rest.to_string()),
        _ => None,
    };
    if let Some(fixed) = fixed {
        return Some(format!("{side}.{fixed}"));
    }
    let (layer, rest) = rest.strip_prefix("layers.")?.split_once('.')?;
    let (part, end) = rest.rsplit_once('.')?;
    let part = match part {
        "self_attn_layer_norm" => "attn_ln".to_string(),
        "encoder_attn_layer_norm" => "cross_attn_ln".to_string(),
        "final_layer_norm" => "mlp_ln".to_string(),
        "fc1" => "mlp.0".to_string(),
        "fc2" => "mlp.2".to_string(),
        _ => {
            let (attention, projection) = part.split_once('.')?;
            let attention = if attention == "self_attn" { "attn" } else { "cross_attn" };
            let projection = match projection {
                "q_proj" => "query",
                "k_proj" => "key",
                "v_proj" => "value",
                _ => "out",
            };
            format!("{attention}.{projection}")
        }
    };
    Some(format!("{side}.blocks.{layer}.{part}.{end}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hugging_face_names_become_whisper_cpp_names() {
        for (theirs, ours) in [
            ("model.encoder.layers.3.self_attn.q_proj.weight", "encoder.blocks.3.attn.query.weight"),
            ("model.decoder.layers.0.encoder_attn.out_proj.bias", "decoder.blocks.0.cross_attn.out.bias"),
            ("model.decoder.layers.1.encoder_attn_layer_norm.weight", "decoder.blocks.1.cross_attn_ln.weight"),
            ("model.encoder.layers.2.fc2.bias", "encoder.blocks.2.mlp.2.bias"),
            ("model.encoder.layer_norm.bias", "encoder.ln_post.bias"),
            ("model.decoder.layer_norm.weight", "decoder.ln.weight"),
            ("model.encoder.conv1.weight", "encoder.conv1.weight"),
            ("model.decoder.embed_tokens.weight", "decoder.token_embedding.weight"),
        ] {
            assert_eq!(own_name(theirs).as_deref(), Some(ours));
        }
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        assert!(Weights::ggml(b"", &Device::Cpu).is_err());
        assert!(Weights::ggml(b"lmgg\x01\x00\x00\x00", &Device::Cpu).is_err());
        let mut huge = b"lmgg".to_vec();
        huge.extend([0xffu8; 200]);
        assert!(Weights::ggml(&huge, &Device::Cpu).is_err());
    }
}
