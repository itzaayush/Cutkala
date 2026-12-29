//! The Whisper network (Radford et al. 2022) on quantised weights, several windows at a time.
//!
//! The encoder turns 30 seconds of log-mel spectrogram into 1500 steps. The decoder writes text one
//! token at a time for all windows of a batch together: every window starts with a prompt of the
//! same length, so they stay in step, and those that have ended are ignored.

use candle_core::quantized::QMatMul;
use candle_core::{Device, Module, Result, Tensor};
use candle_nn::{Conv1d, Conv1dConfig, LayerNorm};

use crate::weights::{Dims, Weights};

/// Run `f` on threads of this crate's own, a few fewer than there are cores: on the threads everybody
/// shares, the editor's picture would wait for the recogniser.
pub(crate) fn apart<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    let threads = candle_core::utils::get_num_threads().saturating_sub(2).max(1);
    let pool = POOL.get_or_init(|| rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("speech-{i}")).build().ok());
    match pool {
        Some(pool) => pool.install(f),
        None => f(),
    }
}

/// `a` × `b`; one row at a time is too little work to hand over.
fn product(a: &Tensor, b: &Tensor) -> Result<Tensor> {
    if a.device().is_cpu() && a.dim(2)? > 16 { apart(|| a.matmul(b)) } else { a.matmul(b) }
}

struct Linear {
    w: QMatMul,
    b: Option<Tensor>,
}

impl Linear {
    fn new(w: &mut Weights, name: &str, input: usize, out: usize, bias: bool) -> Result<Linear> {
        Ok(Linear { w: w.matrix(&format!("{name}.weight"), out, input)?, b: if bias { Some(w.plain(&format!("{name}.bias"), &[out])?) } else { None } })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let y = self.w.forward(x)?;
        match &self.b {
            Some(b) => y.broadcast_add(b),
            None => Ok(y),
        }
    }
}

fn norm(w: &mut Weights, name: &str, d: usize) -> Result<LayerNorm> {
    Ok(LayerNorm::new(w.plain(&format!("{name}.weight"), &[d])?, w.plain(&format!("{name}.bias"), &[d])?, 1e-5))
}

struct Attention {
    query: Linear,
    key: Linear,
    value: Linear,
    out: Linear,
    heads: usize,
}

impl Attention {
    fn new(w: &mut Weights, name: &str, d: usize, heads: usize) -> Result<Attention> {
        let mut linear = |part: &str, bias| Linear::new(w, &format!("{name}.{part}"), d, d, bias);
        Ok(Attention { query: linear("query", true)?, key: linear("key", false)?, value: linear("value", true)?, out: linear("out", true)?, heads })
    }

    /// (b, t, d) → (b, heads, t, d / heads)
    fn split(&self, x: &Tensor) -> Result<Tensor> {
        let (b, t, d) = x.dims3()?;
        x.reshape((b, t, self.heads, d / self.heads))?.transpose(1, 2)?.contiguous()
    }

    /// The keys, turned for the product with the queries, and the values of `x`.
    fn keys(&self, x: &Tensor) -> Result<(Tensor, Tensor)> {
        Ok((self.split(&self.key.forward(x)?)?.transpose(2, 3)?.contiguous()?, self.split(&self.value.forward(x)?)?))
    }

    fn join(&self, x: &Tensor) -> Result<Tensor> {
        let (b, h, t, dh) = x.dims4()?;
        self.out.forward(&x.transpose(1, 2)?.contiguous()?.reshape((b, t, h * dh))?)
    }

    /// What `x` gathers from the keys and values, and how much from each (before softmax).
    fn gather(&self, x: &Tensor, (k, v): &(Tensor, Tensor), mask: Option<&Tensor>) -> Result<(Tensor, Tensor)> {
        let q = self.split(&self.query.forward(x)?)?;
        let scale = (q.dim(3)? as f64).powf(-0.5);
        let mut qk = product(&(q * scale)?, k)?;
        if let Some(mask) = mask {
            qk = qk.broadcast_add(mask)?;
        }
        let o = product(&candle_nn::ops::softmax_last_dim(&qk)?, v)?;
        Ok((self.join(&o)?, qk))
    }
}

struct Mlp {
    norm: LayerNorm,
    up: Linear,
    down: Linear,
}

impl Mlp {
    fn new(w: &mut Weights, name: &str, d: usize) -> Result<Mlp> {
        Ok(Mlp {
            norm: norm(w, &format!("{name}.mlp_ln"), d)?,
            up: Linear::new(w, &format!("{name}.mlp.0"), d, 4 * d, true)?,
            down: Linear::new(w, &format!("{name}.mlp.2"), 4 * d, d, true)?,
        })
    }

    fn add(&self, x: &Tensor) -> Result<Tensor> {
        x + self.down.forward(&self.up.forward(&self.norm.forward(x)?)?.gelu_erf()?)?
    }
}

struct EncoderBlock {
    norm: LayerNorm,
    attention: Attention,
    mlp: Mlp,
}

struct DecoderBlock {
    norm: LayerNorm,
    attention: Attention,
    cross_norm: LayerNorm,
    cross: Attention,
    mlp: Mlp,
}

/// What the decoder keeps while it writes: the keys and values of the sound and of the text so far.
pub struct Memory {
    cross: Vec<(Tensor, Tensor)>,
    own: Vec<Option<(Tensor, Tensor)>>,
    written: usize,
}

impl Memory {
    /// The memory of window `i` alone, with nothing written.
    pub fn window(&self, i: usize) -> Result<Memory> {
        let cross = self.cross.iter().map(|(k, v)| Ok((k.narrow(0, i, 1)?.contiguous()?, v.narrow(0, i, 1)?.contiguous()?))).collect::<Result<_>>()?;
        Ok(Memory { cross, own: vec![None; self.own.len()], written: 0 })
    }
}

pub struct Net {
    pub dims: Dims,
    pub device: Device,
    /// The encoder's attention in one step of the graphics chip.
    fused: bool,
    conv1: Conv1d,
    conv2: Conv1d,
    audio_positions: Tensor,
    encoder: Vec<EncoderBlock>,
    encoder_norm: LayerNorm,
    tokens: QMatMul,
    text_positions: Tensor,
    decoder: Vec<DecoderBlock>,
    decoder_norm: LayerNorm,
}

impl Net {
    pub fn new(mut w: Weights, fused: bool) -> Result<Net> {
        let dims = w.dims;
        let d = dims.state;
        let w = &mut w;
        let mut conv = |name: &str, input: usize, stride: usize| -> Result<Conv1d> {
            let config = Conv1dConfig { padding: 1, stride, ..Default::default() };
            Ok(Conv1d::new(w.plain(&format!("{name}.weight"), &[d, input, 3])?, Some(w.plain(&format!("{name}.bias"), &[d])?), config))
        };
        let (conv1, conv2) = (conv("encoder.conv1", dims.mels, 1)?, conv("encoder.conv2", d, 2)?);
        let encoder = (0..dims.audio_layers)
            .map(|i| {
                let name = format!("encoder.blocks.{i}");
                Ok(EncoderBlock {
                    norm: norm(w, &format!("{name}.attn_ln"), d)?,
                    attention: Attention::new(w, &format!("{name}.attn"), d, dims.audio_heads)?,
                    mlp: Mlp::new(w, &name, d)?,
                })
            })
            .collect::<Result<_>>()?;
        let decoder = (0..dims.text_layers)
            .map(|i| {
                let name = format!("decoder.blocks.{i}");
                Ok(DecoderBlock {
                    norm: norm(w, &format!("{name}.attn_ln"), d)?,
                    attention: Attention::new(w, &format!("{name}.attn"), d, dims.text_heads)?,
                    cross_norm: norm(w, &format!("{name}.cross_attn_ln"), d)?,
                    cross: Attention::new(w, &format!("{name}.cross_attn"), d, dims.text_heads)?,
                    mlp: Mlp::new(w, &name, d)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Net {
            dims,
            device: w.device.clone(),
            fused,
            conv1,
            conv2,
            audio_positions: w.plain("encoder.positional_embedding", &[dims.audio_ctx, d])?,
            encoder,
            encoder_norm: norm(w, "encoder.ln_post", d)?,
            tokens: w.matrix("decoder.token_embedding.weight", dims.vocab, d)?,
            text_positions: w.plain("decoder.positional_embedding", &[dims.text_ctx, d])?,
            decoder,
            decoder_norm: norm(w, "decoder.ln", d)?,
        })
    }

    /// `mel`, 3000 frames of `dims.mels` bands row by row → (1, 1500, d). `go` is asked between the
    /// layers whether to continue, with the share that is done.
    pub fn encode(&self, mel: Vec<f32>, go: &mut dyn FnMut(f32) -> bool) -> Result<Option<Tensor>> {
        let frames = mel.len() / self.dims.mels;
        let x = Tensor::from_vec(mel, (1, self.dims.mels, frames), &self.device)?;
        let x = self.conv2.forward(&self.conv1.forward(&x)?.gelu_erf()?)?.gelu_erf()?;
        let mut x = x.transpose(1, 2)?.contiguous()?.broadcast_add(&self.audio_positions.narrow(0, 0, frames / 2)?)?;
        for (i, b) in self.encoder.iter().enumerate() {
            if !go(i as f32 / self.encoder.len() as f32) {
                return Ok(None);
            }
            let y = b.norm.forward(&x)?;
            let y = if self.fused {
                let a = &b.attention;
                let (q, k, v) = (a.split(&a.query.forward(&y)?)?, a.split(&a.key.forward(&y)?)?, a.split(&a.value.forward(&y)?)?);
                let scale = (q.dim(3)? as f32).powf(-0.5);
                a.join(&candle_nn::ops::sdpa(&q, &k, &v, None, false, scale, 1.0)?)?
            } else {
                b.attention.gather(&y, &b.attention.keys(&y)?, None)?.0
            };
            x = b.mlp.add(&(x + y)?)?;
            // work on a graphics chip is handed over layer by layer, so that the picture of the
            // editor gets its turn in between
            if !self.device.is_cpu() {
                self.device.synchronize()?;
            }
        }
        self.encoder_norm.forward(&x).map(Some)
    }

    /// Listen to (b, 1500, d).
    pub fn listen(&self, sound: &Tensor) -> Result<Memory> {
        let cross = self.decoder.iter().map(|b| b.cross.keys(sound)).collect::<Result<_>>()?;
        Ok(Memory { cross, own: vec![None; self.decoder.len()], written: 0 })
    }

    /// Write `ids`, `t` for each of the windows, and give the hidden state (b, t, d). `watch` gets
    /// where every layer of the decoder looked in the sound: (b, heads, t, 1500).
    pub fn write(&self, ids: &[u32], windows: usize, m: &mut Memory, watch: &mut dyn FnMut(usize, &Tensor) -> Result<()>) -> Result<Tensor> {
        let t = ids.len() / windows;
        let ids = Tensor::from_slice(ids, (windows, t), &self.device)?;
        let mut x = self.tokens.embedding(&ids)?.broadcast_add(&self.text_positions.narrow(0, m.written, t)?)?;
        let mask = if t > 1 {
            let past = m.written;
            let ahead: Vec<f32> = (0..t).flat_map(|i| (0..past + t).map(move |j| if j > past + i { f32::NEG_INFINITY } else { 0.0 })).collect();
            Some(Tensor::from_vec(ahead, (t, past + t), &self.device)?)
        } else {
            None
        };
        for (i, b) in self.decoder.iter().enumerate() {
            let y = b.norm.forward(&x)?;
            let (k, v) = b.attention.keys(&y)?;
            let kv = match m.own[i].take() {
                Some((pk, pv)) => (Tensor::cat(&[&pk, &k], 3)?, Tensor::cat(&[&pv, &v], 2)?),
                None => (k, v),
            };
            x = (x + b.attention.gather(&y, &kv, mask.as_ref())?.0)?;
            m.own[i] = Some(kv);
            let (heard, looked) = b.cross.gather(&b.cross_norm.forward(&x)?, &m.cross[i], None)?;
            watch(i, &looked)?;
            x = b.mlp.add(&(x + heard)?)?;
        }
        m.written += t;
        self.decoder_norm.forward(&x)
    }

    /// The scores of every token after position `at` of a hidden state: `windows` rows.
    pub fn scores(&self, hidden: &Tensor, at: usize) -> Result<Vec<Vec<f32>>> {
        self.tokens.forward(&hidden.narrow(1, at, 1)?.contiguous()?)?.squeeze(1)?.to_vec2()
    }
}

/// Whether the graphics chip `device` multiplies and gathers like the processor does: the kernels
/// this network needs, on small inputs. `None`: it doesn't; `Some(false)`: without the fused
/// attention.
pub fn trust(device: &Device) -> Option<bool> {
    use candle_core::quantized::{GgmlDType, QTensor};
    let wave = |shape: &[usize], step: f32| -> Result<Tensor> {
        let n: usize = shape.iter().product();
        Tensor::from_vec((0..n).map(|i| (i as f32 * step).sin()).collect::<Vec<f32>>(), shape, &Device::Cpu)
    };
    let close = |a: &Tensor, b: &Tensor| -> Result<bool> {
        let far = (a.to_device(&Device::Cpu)? - b)?.abs()?.flatten_all()?.max(0)?.to_scalar::<f32>()?;
        Ok(far.is_finite() && far < 2e-2)
    };
    let basics = || -> Result<bool> {
        let w = (wave(&[96, 128], 0.37)? * 0.1)?;
        let x = wave(&[2, 40, 128], 0.11)?;
        let on = QTensor::quantize(&w, GgmlDType::Q8_0)?;
        let there = QMatMul::from_qtensor(storage_on(&on, device)?)?;
        let here = QMatMul::from_qtensor(on)?;
        let one = x.narrow(1, 3, 1)?.contiguous()?;
        let ids = Tensor::new(&[[3u32, 95, 0]], &Device::Cpu)?;
        let gd = |t: &Tensor| t.to_device(device);
        Ok(close(&there.forward(&gd(&x)?)?, &here.forward(&x)?)?
            && close(&there.forward(&gd(&one)?)?, &here.forward(&one)?)?
            && close(&there.embedding(&gd(&ids)?)?, &here.embedding(&ids)?)?
            && close(&gd(&x)?.gelu_erf()?, &x.gelu_erf()?)?
            && close(&candle_nn::ops::softmax_last_dim(&gd(&x)?)?, &candle_nn::ops::softmax_last_dim(&x)?)?)
    };
    match basics() {
        Ok(true) => {}
        _ => return None,
    }
    let fused = || -> Result<bool> {
        let (q, k, v) = (wave(&[1, 2, 50, 64], 0.13)?, wave(&[1, 2, 50, 64], 0.29)?, wave(&[1, 2, 50, 64], 0.41)?);
        let there = candle_nn::ops::sdpa(&q.to_device(device)?, &k.to_device(device)?, &v.to_device(device)?, None, false, 0.125, 1.0)?;
        let here = candle_nn::ops::softmax_last_dim(&(q * 0.125)?.matmul(&k.transpose(2, 3)?.contiguous()?)?)?.matmul(&v)?;
        close(&there, &here)
    };
    Some(fused().unwrap_or(false))
}

fn storage_on(q: &candle_core::quantized::QTensor, device: &Device) -> Result<candle_core::quantized::QTensor> {
    use candle_core::quantized::{QStorage, QTensor};
    QTensor::new(QStorage::from_data(q.data()?, device, q.dtype())?, q.shape().clone())
}
