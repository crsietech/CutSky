// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! OmniVoice: k2-fsa's massively multilingual zero-shot text-to-speech model
//! (600+ languages), run through ONNX Runtime using the bidirectional 4-bit
//! export from `Emerald7664/OmniVoice-Onnx-bidirectional` (Apache-2.0).
//!
//! Unlike autoregressive TTS models, OmniVoice is a **masked diffusion**
//! language model over 8 audio codebooks (25 frames/s, 24 kHz output via the
//! Higgs Audio V2 fp32 vocoder). Every unmasking step runs a full-sequence
//! bidirectional forward pass with a 4-D `bool` `attention_mask` over both a
//! conditional branch (prompt + ref + target) and an unconditional branch
//! (target only) for classifier-free guidance:
//!
//! - `components/audio_embeddings_encoder.onnx` — `[B, 8, S]` + `audio_mask [B, S]` -> `inputs_embeds [B, S, 1024]`
//! - `int4/llm_decoder.onnx` — `inputs_embeds [B, S, 1024]` + `attention_mask [B, 1, S, S]` (bool) -> `hidden_states [B, S, 1024]`
//! - `components/audio_heads_decoder.onnx` — `hidden_states [B, S, 1024]` -> `logits [B, 8, S, 1025]`
//! - `components/higgs_decoder.onnx` — `codes [8, 1, T]` -> `waveform_24k [1, 1, N]` (fp32, 24 kHz)
//!
//! Optional zero-shot voice cloning encodes a reference recording with the
//! three Higgs encoders:
//! - `components/acoustic_encoder.onnx` — `waveform_24k [1, 1, T24]` -> `acoustic_features [1, 256, Ta]`
//! - `components/semantic_encoder.onnx` — `waveform_16k [1, T16]` -> `semantic_features [1, 768, Ta]`
//! - `components/quantizer_encoder.onnx` — features -> `codes [8, 1, Ta]`

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use concat_core::Halt;
use concat_infer::{Model, Options};
use ort::value::Tensor;

use crate::DownloadProgress;
use crate::tts::ReadError;

/// The model bundle's id, as Settings and API requests name it.
pub const ID: &str = "omnivoice-int4";

/// Output and acoustic-encoder sample rate.
pub const SAMPLE_RATE: u32 = 24_000;
/// Semantic-encoder sample rate.
pub const SEMANTIC_RATE: u32 = 16_000;
/// Higgs Audio tokenizer stride at 24 kHz (24,000 Hz / 25 fps).
pub const HOP_LENGTH: usize = 960;

/// Number of residual/parallel audio codebooks.
const NUM_CODEBOOKS: usize = 8;
/// Codebook token vocabulary (1024 audio codes + 1 mask token).
const AUDIO_VOCAB: usize = 1025;
/// Token ID representing a masked audio slot.
const AUDIO_MASK_ID: i64 = 1024;
/// Codec frame rate (24,000 Hz / 960 stride = 25 frames per second).
const FRAME_RATE: f32 = 25.0;

/// Upstream generation defaults from `k2-fsa/OmniVoice`.
const NUM_STEPS: usize = 32;
const GUIDANCE_SCALE: f32 = 2.0;
const T_SHIFT: f32 = 0.1;
const LAYER_PENALTY_FACTOR: f32 = 5.0;
const POSITION_TEMPERATURE: f32 = 5.0;
const CLASS_TEMPERATURE: f32 = 0.0;
/// Split long scripts so each chunk targets about 15 s of audio.
const CHUNK_SECONDS: f32 = 15.0;
/// Maximum estimated target frames per chunk (safety cap).
const MAX_CHUNK_FRAMES: usize = 750;
/// Minimum estimated target frames per chunk.
const MIN_CHUNK_FRAMES: usize = 12;
/// Silence inserted between consecutive chunks.
const GAP_SECONDS: f32 = 0.15;

/// Non-verbal expression tags supported by OmniVoice, tokenized standalone so
/// their token IDs stay independent of surrounding language context.
const NONVERBAL_TAGS: &[&str] = &[
    "[laughter]",
    "[sigh]",
    "[confirmation-en]",
    "[question-en]",
    "[question-ah]",
    "[question-oh]",
    "[question-ei]",
    "[question-yi]",
    "[surprise-ah]",
    "[surprise-oh]",
    "[surprise-wa]",
    "[surprise-yo]",
    "[dissatisfaction-hnn]",
];

/// All supported model languages plus automatic detection.
pub use crate::tts::OMNIVOICE_CODES as LANGUAGES;

/// One file of the bundle, matching `models/manifest.toml` for
/// `scripts/models.py --check`.
struct KnownModel {
    id: &'static str,
    local: &'static str,
    upstream: &'static str,
    bytes: u64,
    sha256: &'static str,
}

/// Twelve files from `Emerald7664/OmniVoice-Onnx-bidirectional` pinned to
/// commit `8e7eecb11967356bf19676fd3ce9835fc0ca6f80` (Apache-2.0), ordered
/// smallest first so an interrupted download wastes as little as possible.
const FILES: &[KnownModel] = &[
    KnownModel {
        id: "omnivoice-int4-audio_embeddings_encoder.onnx",
        local: "components/audio_embeddings_encoder.onnx",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/components/audio_embeddings_encoder.onnx",
        bytes: 2_363,
        sha256: "f21daf4ee076c841d210b8941063a057c6e36d2bc04f4405daefa15b82c05563",
    },
    KnownModel {
        id: "omnivoice-int4-semantic_encoder.onnx",
        local: "components/semantic_encoder.onnx",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/components/semantic_encoder.onnx",
        bytes: 251_832,
        sha256: "dfa52ea565f5b8e91b99116dd2e01285f10b445a6af6ee07ae86ac27c7e41299",
    },
    KnownModel {
        id: "omnivoice-int4-acoustic_encoder.onnx",
        local: "components/acoustic_encoder.onnx",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/components/acoustic_encoder.onnx",
        bytes: 295_846,
        sha256: "498f0fc6980a3f1fd175bf13bbf88e470d67c700c11268674d99780f9abdffda",
    },
    KnownModel {
        id: "omnivoice-int4-llm_decoder.onnx",
        local: "int4/llm_decoder.onnx",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/int4/llm_decoder.onnx",
        bytes: 1_284_416,
        sha256: "0750ea1aaeac2a2659e8433e3b574d4193b0b9c1929f60f6aa766a52ea69f7a2",
    },
    KnownModel {
        id: "omnivoice-int4-audio_heads_decoder.onnx",
        local: "components/audio_heads_decoder.onnx",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/components/audio_heads_decoder.onnx",
        bytes: 4_462_676,
        sha256: "389f2133371f7f0bd678aba8cf1eac102ee4b227d3372f49bd181c591b890360",
    },
    KnownModel {
        id: "omnivoice-int4-quantizer_encoder.onnx",
        local: "components/quantizer_encoder.onnx",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/components/quantizer_encoder.onnx",
        bytes: 6_091_791,
        sha256: "e4ba2c2079127be1df367e11b03d3a4c1d53f37ec926e12409a36acbc6c6c1d5",
    },
    KnownModel {
        id: "omnivoice-int4-tokenizer.json",
        local: "tokenizer.json",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/tokenizer.json",
        bytes: 11_423_986,
        sha256: "408f669b7e2b045fdf54201d815bd364e6667dbd845115da81239c40bc6dcfd1",
    },
    KnownModel {
        id: "omnivoice-int4-higgs_decoder.onnx",
        local: "components/higgs_decoder.onnx",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/components/higgs_decoder.onnx",
        bytes: 86_517_911,
        sha256: "b92ccc5773bb1b84b7517cd9aebac58583d3c4295e75944623fd043736b389fd",
    },
    KnownModel {
        id: "omnivoice-int4-audio_embeddings_encoder.onnx.data",
        local: "components/audio_embeddings_encoder.onnx.data",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/components/audio_embeddings_encoder.onnx.data",
        bytes: 87_160_832,
        sha256: "f6ed8d313fa5f6d2d33f3ad0af077dd1ba6d607f2a573cb389f28eec53f84393",
    },
    KnownModel {
        id: "omnivoice-int4-acoustic_encoder.onnx.data",
        local: "components/acoustic_encoder.onnx.data",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/components/acoustic_encoder.onnx.data",
        bytes: 102_615_040,
        sha256: "eab4ff631dbd1346c23656c5b0b1dcc40f4608edd7f7f508e0a044950e233116",
    },
    KnownModel {
        id: "omnivoice-int4-semantic_encoder.onnx.data",
        local: "components/semantic_encoder.onnx.data",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/components/semantic_encoder.onnx.data",
        bytes: 218_309_632,
        sha256: "f86b23382c5b59ddb76a6ec7c1b42a084bacaaac0d328052966faa5ce75b714f",
    },
    KnownModel {
        id: "omnivoice-int4-llm_decoder.onnx.data",
        local: "int4/llm_decoder.onnx.data",
        upstream: "https://huggingface.co/Emerald7664/OmniVoice-Onnx-bidirectional/resolve/8e7eecb11967356bf19676fd3ce9835fc0ca6f80/int4/llm_decoder.onnx.data",
        bytes: 282_365_952,
        sha256: "875aa0f924c753ba46b9f6bceb72a482688dbcae6df04c00991f67250c02600c",
    },
];

/// Approximate total download size, for Settings.
pub const BYTES: u64 = 800_782_277;

/// Whether every file of the OmniVoice bundle is present in `dir`.
pub fn installed(dir: &Path) -> bool {
    FILES.iter().all(|file| {
        std::fs::metadata(dir.join(file.local)).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    })
}

/// Downloads any missing OmniVoice files into `dir`, checking each SHA-256.
pub fn download(
    dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), Halt> {
    concat_vision::runtime::ready()?;
    let total: u64 = FILES.iter().map(|file| file.bytes).sum();
    let mut before: u64 = 0;
    for file in FILES {
        let target = dir.join(file.local);
        if std::fs::metadata(&target).is_ok_and(|meta| meta.is_file() && meta.len() > 0) {
            before += file.bytes;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        let partial = target.with_extension(match target.extension().and_then(|e| e.to_str()) {
            Some(ext) => format!("{ext}.part"),
            None => "part".to_owned(),
        });
        let so_far = before;
        crate::fetch_model(
            file.id,
            file.upstream,
            &partial,
            ID,
            file.bytes,
            file.sha256,
            cancel,
            &mut |report: DownloadProgress| {
                progress(DownloadProgress {
                    id: ID.to_owned(),
                    received: so_far + report.received.min(file.bytes),
                    total,
                    unpacking: false,
                    done: false,
                });
            },
        )?;
        std::fs::rename(&partial, &target)
            .map_err(|error| format!("could not move {}: {error}", target.display()))?;
        before += file.bytes;
    }
    progress(DownloadProgress {
        id: ID.to_owned(),
        received: total,
        total,
        unpacking: false,
        done: true,
    });
    Ok(())
}

/// Encoded Higgs reference audio tokens: `[NUM_CODEBOOKS, frames]`.
#[derive(Clone, Debug)]
pub struct RefCodes {
    /// Flattened codebook-major `[8, frames]`.
    pub codes: Vec<i64>,
    /// Number of codec frames.
    pub frames: usize,
    /// Original reference RMS measured before normalization (`0 < rms < 0.1`
    /// gets boosted to `0.1` for Higgs encoding, matching upstream OmniVoice).
    pub ref_rms: Option<f32>,
}

type Fed = (
    std::borrow::Cow<'static, str>,
    ort::session::SessionInputValue<'static>,
);

fn feed(name: impl Into<std::borrow::Cow<'static, str>>, value: ort::value::Value) -> Fed {
    (name.into(), value.into())
}

// Reference encoders and quantizer may use FP16 even with an FP32 decoder.
fn reference_tensor(
    session: &ort::session::Session,
    name: &str,
    dims: Vec<usize>,
    data: &[f32],
) -> Result<ort::value::Value, String> {
    let dtype = session.inputs().iter().find(|i| i.name() == name)
        .and_then(|i| i.dtype().tensor_type());
    match dtype {
        Some(ort::value::TensorElementType::Float16) => {
            let values: Vec<_> = data.iter().copied().map(half::f16::from_f32).collect();
            Tensor::from_array((dims, values))
                .map(|tensor| tensor.into_dyn())
                .map_err(|error| format!("omnivoice input {name}: {error}"))
        }
        Some(ort::value::TensorElementType::Float32) => tensor_f32(dims, data.to_vec()),
        _ => Err(format!("omnivoice: unexpected input {name} type {dtype:?}")),
    }
}

fn tensor_f32(dims: Vec<usize>, data: Vec<f32>) -> Result<ort::value::Value, String> {
    Tensor::from_array((dims, data))
        .map(|tensor| tensor.into_dyn())
        .map_err(|error| format!("omnivoice input: {error}"))
}

fn tensor_i64(dims: Vec<usize>, data: Vec<i64>) -> Result<ort::value::Value, String> {
    Tensor::from_array((dims, data))
        .map(|tensor| tensor.into_dyn())
        .map_err(|error| format!("omnivoice input: {error}"))
}

fn tensor_bool(dims: Vec<usize>, data: Vec<bool>) -> Result<ort::value::Value, String> {
    Tensor::from_array((dims, data))
        .map(|tensor| tensor.into_dyn())
        .map_err(|error| format!("omnivoice input: {error}"))
}

fn take_f32(
    outputs: &ort::session::SessionOutputs<'_>,
    name: &str,
) -> Result<(Vec<usize>, Vec<f32>), String> {
    let value = outputs
        .get(name)
        .ok_or_else(|| format!("omnivoice: missing output {name:?}"))?;
    if value.dtype().tensor_type() == Some(ort::value::TensorElementType::Float16) {
        let (shape, data) = value.try_extract_tensor::<half::f16>()
            .map_err(|error| format!("omnivoice output {name}: {error}"))?;
        return Ok((
            shape.iter().map(|d| *d as usize).collect(),
            data.iter().map(|v| v.to_f32()).collect(),
        ));
    }
    let (shape, data) = value
        .try_extract_tensor::<f32>()
        .map_err(|error| format!("omnivoice output {name}: {error}"))?;
    Ok((shape.iter().map(|d| *d as usize).collect(), data.to_vec()))
}

fn take_i64(
    outputs: &ort::session::SessionOutputs<'_>,
    name: &str,
) -> Result<(Vec<usize>, Vec<i64>), String> {
    let value = outputs
        .get(name)
        .ok_or_else(|| format!("omnivoice: missing output {name:?}"))?;
    let (shape, data) = value
        .try_extract_tensor::<i64>()
        .map_err(|error| format!("omnivoice output {name}: {error}"))?;
    Ok((shape.iter().map(|d| *d as usize).collect(), data.to_vec()))
}

/// Loaded OmniVoice ONNX models and tokenizer.
pub struct OmniVoice {
    tokenizer: tokenizers::Tokenizer,
    audio_embeddings: Mutex<Model>,
    llm_decoder: Mutex<Model>,
    audio_heads: Mutex<Model>,
    higgs_decoder: Mutex<Model>,
    acoustic_encoder: Mutex<Model>,
    semantic_encoder: Mutex<Model>,
    quantizer_encoder: Mutex<Model>,
}

impl OmniVoice {
    /// Opens every ONNX session in `dir` and loads `tokenizer.json`.
    pub fn open(dir: &Path) -> Result<Self, String> {
        let tok_path = dir.join("tokenizer.json");
        let tokenizer = tokenizers::Tokenizer::from_file(&tok_path)
            .map_err(|error| format!("omnivoice tokenizer: {error}"))?;
        let load = |rel: &str| -> Result<Model, String> {
            let path = dir.join(rel);
            Model::open(&path, Options::ACCELERATED)
                .map_err(|error| format!("omnivoice load {rel}: {error}"))
        };
        Ok(Self {
            tokenizer,
            audio_embeddings: Mutex::new(load("components/audio_embeddings_encoder.onnx")?),
            llm_decoder: Mutex::new(load("int4/llm_decoder.onnx")?),
            audio_heads: Mutex::new(load("components/audio_heads_decoder.onnx")?),
            higgs_decoder: Mutex::new(load("components/higgs_decoder.onnx")?),
            acoustic_encoder: Mutex::new(load("components/acoustic_encoder.onnx")?),
            semantic_encoder: Mutex::new(load("components/semantic_encoder.onnx")?),
            quantizer_encoder: Mutex::new(load("components/quantizer_encoder.onnx")?),
        })
    }

    /// Encodes a 24 kHz mono reference clip into Higgs codec codes for
    /// zero-shot voice cloning.
    pub fn encode_reference(&self, samples_24k: &[f32]) -> Result<RefCodes, String> {
        let usable = if samples_24k.len() >= HOP_LENGTH {
            let trimmed = samples_24k.len() - (samples_24k.len() % HOP_LENGTH);
            &samples_24k[..trimmed]
        } else {
            samples_24k
        };
        if usable.is_empty() {
            return Err("omnivoice: reference audio is empty".to_owned());
        }
        let raw_rms = rms_of(usable);
        let scaled;
        let ref_24k: &[f32] = if raw_rms > 0.0 && raw_rms < 0.1 {
            let gain = 0.1 / raw_rms;
            scaled = usable.iter().map(|s| s * gain).collect::<Vec<f32>>();
            &scaled
        } else {
            usable
        };
        let samples_16k = resample_linear(ref_24k, SAMPLE_RATE, SEMANTIC_RATE);
        let acoustic_out = {
            let mut model = self
                .acoustic_encoder
                .lock()
                .map_err(|_| "omnivoice: acoustic encoder poisoned")?;
            model.run(|sess| {
                let outputs = sess
                    .run(vec![feed(
                        "waveform_24k",
                        reference_tensor(sess, "waveform_24k", vec![1, 1, ref_24k.len()], ref_24k)?,
                    )])
                    .map_err(|error| format!("omnivoice acoustic encoder: {error}"))?;
                take_f32(&outputs, "acoustic_features")
            })?
        };
        let semantic_out = {
            let mut model = self
                .semantic_encoder
                .lock()
                .map_err(|_| "omnivoice: semantic encoder poisoned")?;
            model.run(|sess| {
                let outputs = sess
                    .run(vec![feed(
                        "waveform_16k",
                        reference_tensor(sess, "waveform_16k", vec![1, samples_16k.len()], &samples_16k)?,
                    )])
                    .map_err(|error| format!("omnivoice semantic encoder: {error}"))?;
                take_f32(&outputs, "semantic_features")
            })?
        };

        let (a_shape, a_data) = acoustic_out;
        let (s_shape, s_data) = semantic_out;
        let t_a = a_shape.get(2).copied().unwrap_or(0);
        let t_s = s_shape.get(2).copied().unwrap_or(0);
        let frames = t_a.min(t_s);
        if frames == 0 {
            return Err("omnivoice: reference audio produced no codec frames".to_owned());
        }
        let a_trimmed = trim_channel_time(&a_data, a_shape[1], t_a, frames);
        let s_trimmed = trim_channel_time(&s_data, s_shape[1], t_s, frames);

        let (c_shape, c_data) = {
            let mut model = self
                .quantizer_encoder
                .lock()
                .map_err(|_| "omnivoice: quantizer encoder poisoned")?;
            model.run(|sess| {
                let outputs = sess
                    .run(vec![
                        feed(
                            "acoustic_features",
                            reference_tensor(sess, "acoustic_features", vec![1, a_shape[1], frames], &a_trimmed)?,
                        ),
                        feed(
                            "semantic_features",
                            reference_tensor(sess, "semantic_features", vec![1, s_shape[1], frames], &s_trimmed)?,
                        ),
                    ])
                    .map_err(|error| format!("omnivoice quantizer encoder: {error}"))?;
                take_i64(&outputs, "codes")
            })?
        };

        let codebooks = c_shape.first().copied().unwrap_or(NUM_CODEBOOKS);
        let out_frames = c_shape.get(2).copied().unwrap_or(frames);
        if codebooks != NUM_CODEBOOKS || out_frames == 0 {
            return Err(format!("omnivoice: unexpected ref code shape {c_shape:?}"));
        }
        Ok(RefCodes {
            codes: c_data,
            frames: out_frames,
            ref_rms: (raw_rms > 0.0).then_some(raw_rms),
        })
    }

    /// Synthesizes `text` in `language` (`None` or `"auto"` auto-detects across
    /// 600+ languages), optionally cloning `reference` paired with its spoken
    /// transcript `ref_text`, at `speed` (`0.5..=2.0`). Returns 24 kHz mono PCM.
    #[allow(clippy::too_many_arguments)]
    pub fn speak(
        &self,
        text: &str,
        language: Option<&str>,
        reference: Option<&RefCodes>,
        ref_text: Option<&str>,
        speed: f32,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<f32>, ReadError> {
        let lang = match language {
            Some(code) if !code.is_empty() && code != "auto" => code,
            _ => "None",
        };
        let rate = if speed.is_finite() {
            speed.clamp(0.5, 2.0)
        } else {
            1.0
        };
        let chunk_chars = ((CHUNK_SECONDS * 14.0 * rate).round() as usize).clamp(60, 420);
        let parts = chunk_text(text, chunk_chars);
        if parts.is_empty() {
            return Ok(Vec::new());
        }

        let mut rng = Rng::seeded();
        let mut active_ref: Option<RefCodes> = reference.cloned();
        let mut active_ref_text: Option<String> = ref_text
            .map(prepare_ref_text)
            .filter(|cleaned| !cleaned.is_empty());
        let mut all_samples: Vec<f32> = Vec::new();
        let gap = (GAP_SECONDS * SAMPLE_RATE as f32).round() as usize;
        let total_parts = parts.len() as f32;

        for (index, part) in parts.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(ReadError::Cancelled);
            }
            let target_frames = estimate_target_frames(
                part,
                active_ref_text.as_deref(),
                active_ref.as_ref().map(|r| r.frames),
                rate,
            );
            let mut attempt = 0;
            let (codes, mut wav, target_frames) = loop {
                // A collapsed grid can decode to loud DC drift and faint hiss.
                // A fresh grid with more time can recover a rushed utterance.
                let frames = if attempt == 0 {
                    target_frames
                } else {
                    (target_frames + target_frames.div_ceil(6)).min(MAX_CHUNK_FRAMES)
                };
                let codes = self.generate_chunk(
                    part,
                    lang,
                    active_ref.as_ref(),
                    active_ref_text.as_deref(),
                    frames,
                    &mut rng,
                    cancel,
                    &mut |step_done| {
                        let fraction = if attempt == 0 { 0.9 * step_done } else { 0.9 + 0.09 * step_done };
                        progress((index as f32 + fraction) / total_parts as f32);
                    },
                )?;
                let mut wav = self.decode_codes(&codes, frames)?;
                if filter_usable_audio(&mut wav) {
                    break (codes, wav, frames);
                }
                if attempt != 0 {
                    return Err(ReadError::Runtime(format!(
                        "OmniVoice produced no usable speech in section {} after two attempts. Try a shorter sentence and select the spoken language.",
                        index + 1
                    )));
                }
                log::warn!("OmniVoice section {} failed the audio check, retrying", index + 1);
                attempt += 1;
            };
            progress((index + 1) as f32 / total_parts as f32);
            post_process_chunk(&mut wav, active_ref.as_ref().and_then(|r| r.ref_rms));
            if !all_samples.is_empty() {
                all_samples.resize(all_samples.len() + gap, 0.0);
            }
            all_samples.extend_from_slice(&wav);
            // Match upstream OmniVoice chunked generation: when no reference
            // audio was supplied, reuse BOTH chunk 0's codes AND chunk 0's text
            // so every paragraph keeps the same voice without swallowing words.
            if active_ref.is_none() && index == 0 && parts.len() > 1 {
                active_ref_text = Some(prepare_ref_text(part));
                active_ref = Some(RefCodes {
                    codes,
                    frames: target_frames,
                    ref_rms: None,
                });
            }
        }
        progress(1.0);
        Ok(all_samples)
    }

    fn encode_prompt(
        &self,
        text: &str,
        lang: &str,
        ref_text: Option<&str>,
        has_ref: bool,
    ) -> Result<Vec<i64>, ReadError> {
        let mut style = String::new();
        if has_ref {
            style.push_str("<|denoise|>");
        }
        style.push_str("<|lang_start|>");
        style.push_str(lang);
        style.push_str("<|lang_end|><|instruct_start|>None<|instruct_end|>");
        let mut ids = self.tokenize_plain(&style)?;
        let full_text = combine_text(text, ref_text);
        let wrapped = format!("<|text_start|>{full_text}<|text_end|>");
        ids.extend(self.tokenize_with_nonverbal(&wrapped)?);
        Ok(ids)
    }

    fn tokenize_plain(&self, text: &str) -> Result<Vec<i64>, ReadError> {
        let encoding = self
            .tokenizer
            .encode(text, false)
            .map_err(|error| ReadError::Other(format!("omnivoice tokenize: {error}")))?;
        Ok(encoding.get_ids().iter().map(|id| *id as i64).collect())
    }

    fn tokenize_with_nonverbal(&self, text: &str) -> Result<Vec<i64>, ReadError> {
        let mut ids = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let earliest = NONVERBAL_TAGS
                .iter()
                .filter_map(|tag| rest.find(tag).map(|pos| (pos, *tag)))
                .min_by_key(|(pos, _)| *pos);
            match earliest {
                Some((pos, tag)) => {
                    if pos > 0 {
                        ids.extend(self.tokenize_plain(&rest[..pos])?);
                    }
                    ids.extend(self.tokenize_plain(tag)?);
                    rest = &rest[pos + tag.len()..];
                }
                None => {
                    ids.extend(self.tokenize_plain(rest)?);
                    break;
                }
            }
        }
        Ok(ids)
    }

    /// Runs the 32-step bidirectional masked-diffusion loop with CFG for one
    /// chunk, returning `[NUM_CODEBOOKS, target_frames]`.
    #[allow(clippy::too_many_arguments)]
    fn generate_chunk(
        &self,
        text: &str,
        lang: &str,
        reference: Option<&RefCodes>,
        ref_text: Option<&str>,
        target_frames: usize,
        rng: &mut Rng,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<i64>, ReadError> {
        let prompt_ids = self.encode_prompt(text, lang, ref_text, reference.is_some())?;
        let t_ref = reference.map_or(0, |r| r.frames);
        let c_len = prompt_ids.len() + t_ref + target_frames;
        let u_len = target_frames;

        // Conditional input `[1, 8, c_len]`
        let mut cond_ids = vec![AUDIO_MASK_ID; NUM_CODEBOOKS * c_len];
        let mut cond_audio_mask = vec![false; c_len];
        for cb in 0..NUM_CODEBOOKS {
            let row = cb * c_len;
            for (pos, id) in prompt_ids.iter().enumerate() {
                cond_ids[row + pos] = *id;
            }
            if let Some(ref_codes) = reference {
                let src_row = cb * ref_codes.frames;
                let dst_start = row + prompt_ids.len();
                cond_ids[dst_start..dst_start + t_ref]
                    .copy_from_slice(&ref_codes.codes[src_row..src_row + t_ref]);
            }
        }
        let cond_audio_start = prompt_ids.len();
        for flag in &mut cond_audio_mask[cond_audio_start..] {
            *flag = true;
        }
        let cond_attn = vec![true; c_len * c_len];

        // Unconditional input `[1, 8, u_len]` (target grid only, no text)
        let mut uncond_ids = vec![AUDIO_MASK_ID; NUM_CODEBOOKS * u_len];
        let uncond_audio_mask = vec![true; u_len];
        let uncond_attn = vec![true; u_len * u_len];

        let mut tokens = vec![AUDIO_MASK_ID; NUM_CODEBOOKS * target_frames];
        let schedule = unmask_schedule(NUM_CODEBOOKS * target_frames, NUM_STEPS, T_SHIFT);

        let target_start = prompt_ids.len() + t_ref;
        for (step, &k) in schedule.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(ReadError::Cancelled);
            }
            if k == 0 {
                continue;
            }
            let c_logits_all = self.run_backbone_step(&cond_ids, &cond_audio_mask, &cond_attn, c_len)?;
            let u_logits_all =
                self.run_backbone_step(&uncond_ids, &uncond_audio_mask, &uncond_attn, u_len)?;

            // Extract target slices and score every masked `(cb, t)` slot.
            let mut candidates: Vec<(usize, i64, f32)> = Vec::with_capacity(NUM_CODEBOOKS * target_frames);
            for cb in 0..NUM_CODEBOOKS {
                for t in 0..target_frames {
                    let slot = cb * target_frames + t;
                    if tokens[slot] != AUDIO_MASK_ID {
                        continue;
                    }
                    let c_base = (cb * c_len + target_start + t) * AUDIO_VOCAB;
                    let u_base = (cb * u_len + t) * AUDIO_VOCAB;
                    let c_slice = &c_logits_all[c_base..c_base + AUDIO_VOCAB];
                    let u_slice = &u_logits_all[u_base..u_base + AUDIO_VOCAB];
                    let (pred, mut score) = predict_token_and_score(
                        c_slice,
                        u_slice,
                        GUIDANCE_SCALE,
                        CLASS_TEMPERATURE,
                        rng,
                    );
                    score -= cb as f32 * LAYER_PENALTY_FACTOR;
                    if POSITION_TEMPERATURE > 0.0 {
                        score = gumbel_noise(score, POSITION_TEMPERATURE, rng);
                    }
                    candidates.push((slot, pred, score));
                }
            }
            candidates.sort_by(|a, b| b.2.total_cmp(&a.2));
            for &(slot, pred, _) in candidates.iter().take(k) {
                let cb = slot / target_frames;
                let t = slot % target_frames;
                tokens[slot] = pred;
                cond_ids[cb * c_len + target_start + t] = pred;
                uncond_ids[cb * u_len + t] = pred;
            }
            progress((step + 1) as f32 / NUM_STEPS as f32);
        }
        Ok(tokens)
    }

    fn run_backbone_step(
        &self,
        input_ids: &[i64],
        audio_mask: &[bool],
        attention_mask: &[bool],
        seq_len: usize,
    ) -> Result<Vec<f32>, ReadError> {
        let embeds = {
            let mut model = self
                .audio_embeddings
                .lock()
                .map_err(|_| "omnivoice: embeddings poisoned")?;
            model
                .run(|sess| {
                    let outputs = sess
                        .run(vec![
                            feed(
                                "input_ids",
                                tensor_i64(vec![1, NUM_CODEBOOKS, seq_len], input_ids.to_vec())?,
                            ),
                            feed(
                                "audio_mask",
                                tensor_bool(vec![1, seq_len], audio_mask.to_vec())?,
                            ),
                        ])
                        .map_err(|error| format!("omnivoice embeddings: {error}"))?;
                    take_f32(&outputs, "inputs_embeds")
                })
                .map_err(ReadError::Runtime)?
        };
        let hidden = {
            let mut model = self
                .llm_decoder
                .lock()
                .map_err(|_| "omnivoice: decoder poisoned")?;
            model
                .run(|sess| {
                    let outputs = sess
                        .run(vec![
                            feed("inputs_embeds", tensor_f32(embeds.0.clone(), embeds.1.clone())?),
                            feed(
                                "attention_mask",
                                tensor_bool(vec![1, 1, seq_len, seq_len], attention_mask.to_vec())?,
                            ),
                        ])
                        .map_err(|error| format!("omnivoice llm decoder: {error}"))?;
                    take_f32(&outputs, "hidden_states")
                })
                .map_err(ReadError::Runtime)?
        };
        let logits = {
            let mut model = self
                .audio_heads
                .lock()
                .map_err(|_| "omnivoice: heads poisoned")?;
            model
                .run(|sess| {
                    let outputs = sess
                        .run(vec![feed(
                            "hidden_states",
                            tensor_f32(hidden.0.clone(), hidden.1.clone())?,
                        )])
                        .map_err(|error| format!("omnivoice heads: {error}"))?;
                    take_f32(&outputs, "logits")
                })
                .map_err(ReadError::Runtime)?
        };
        Ok(logits.1)
    }

    fn decode_codes(&self, tokens: &[i64], frames: usize) -> Result<Vec<f32>, ReadError> {
        let mut model = self
            .higgs_decoder
            .lock()
            .map_err(|_| "omnivoice: vocoder poisoned")?;
        let (_, samples) = model
            .run(|sess| {
                let outputs = sess
                    .run(vec![feed(
                        "codes",
                        tensor_i64(vec![NUM_CODEBOOKS, 1, frames], tokens.to_vec())?,
                    )])
                    .map_err(|error| format!("omnivoice vocoder: {error}"))?;
                take_f32(&outputs, "waveform_24k")
            })
            .map_err(ReadError::Runtime)?;
        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(ReadError::Runtime(
                "omnivoice vocoder produced non-finite samples".to_owned(),
            ));
        }
        Ok(samples)
    }
}

/// Shifted timestep curve matching `_get_time_steps` in `k2-fsa/OmniVoice`.
fn unmask_schedule(total_mask: usize, num_steps: usize, t_shift: f32) -> Vec<usize> {
    if num_steps == 0 || total_mask == 0 {
        return Vec::new();
    }
    let steps: Vec<f32> = (0..=num_steps)
        .map(|i| {
            let t = i as f32 / num_steps as f32;
            t_shift * t / (1.0 + (t_shift - 1.0) * t)
        })
        .collect();
    let mut rem = total_mask;
    let mut out = Vec::with_capacity(num_steps);
    for step in 0..num_steps {
        let num = if step + 1 == num_steps {
            rem
        } else {
            let share = (total_mask as f32 * (steps[step + 1] - steps[step])).ceil() as usize;
            share.min(rem)
        };
        out.push(num);
        rem -= num;
    }
    out
}

fn log_softmax(logits: &[f32]) -> Vec<f32> {
    let max = logits
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, |acc, v| if v.is_finite() { acc.max(v) } else { acc });
    let sum: f32 = logits
        .iter()
        .map(|v| if v.is_finite() { (v - max).exp() } else { 0.0 })
        .sum();
    let log_sum = max + sum.max(1e-30).ln();
    logits
        .iter()
        .map(|v| if v.is_finite() { v - log_sum } else { f32::NEG_INFINITY })
        .collect()
}

fn predict_token_and_score(
    c_logits: &[f32],
    u_logits: &[f32],
    guidance_scale: f32,
    class_temp: f32,
    rng: &mut Rng,
) -> (i64, f32) {
    let mut log_probs = if guidance_scale != 0.0 {
        let c = log_softmax(c_logits);
        let u = log_softmax(u_logits);
        let combined: Vec<f32> = c
            .iter()
            .zip(&u)
            .map(|(cl, ul)| cl + guidance_scale * (cl - ul))
            .collect();
        log_softmax(&combined)
    } else {
        log_softmax(c_logits)
    };
    if let Some(mask) = log_probs.get_mut(AUDIO_MASK_ID as usize) {
        *mask = f32::NEG_INFINITY;
    }

    let mut best_id = 0usize;
    let mut best_prob = f32::NEG_INFINITY;
    for (id, &lp) in log_probs.iter().enumerate() {
        if lp > best_prob {
            best_prob = lp;
            best_id = id;
        }
    }
    let pred = if class_temp > 0.0 {
        let k = (0.1 * log_probs.len() as f32).ceil() as usize;
        let mut ranked: Vec<(usize, f32)> = log_probs.iter().copied().enumerate().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        ranked
            .into_iter()
            .take(k.max(1))
            .map(|(id, lp)| (id, gumbel_noise(lp, class_temp, rng)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(best_id, |(id, _)| id)
    } else {
        best_id
    };
    (pred as i64, best_prob)
}

fn gumbel_noise(score: f32, temperature: f32, rng: &mut Rng) -> f32 {
    let u = rng.unit().clamp(1e-10, 1.0 - 1e-7);
    let noise = -(-u.ln()).ln();
    score / temperature + noise
}

fn trim_channel_time(data: &[f32], channels: usize, src_t: usize, dst_t: usize) -> Vec<f32> {
    if src_t == dst_t {
        return data.to_vec();
    }
    let mut out = Vec::with_capacity(channels * dst_t);
    for ch in 0..channels {
        let start = ch * src_t;
        out.extend_from_slice(&data[start..start + dst_t]);
    }
    out
}

/// Resamples mono PCM between sample rates (used for 24 kHz -> 16 kHz Higgs
/// semantic encoder input and Whisper reference alignment).
pub(crate) fn resample_linear(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if samples.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return samples.to_vec();
    }
    let out_len = ((samples.len() as u64 * u64::from(dst_rate)) / u64::from(src_rate)) as usize;
    let ratio = f64::from(src_rate) / f64::from(dst_rate);
    let last = samples.len() - 1;
    (0..out_len)
        .map(|i| {
            let pos = i as f64 * ratio;
            let lo = (pos.floor() as usize).min(last);
            let hi = (lo + 1).min(last);
            let frac = (pos - lo as f64) as f32;
            samples[lo] * (1.0 - frac) + samples[hi] * frac
        })
        .collect()
}

fn rms_of(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Suppress sub-bass drift with a one-pole 55 Hz high-pass filter.
/// Validate before normalizing so a tiny residual cannot become loud noise.
/// This rejects collapsed output, not pronunciation or word errors.
fn filter_usable_audio(wave: &mut [f32]) -> bool {
    let Some(&first) = wave.first() else { return false };
    let decay = (-std::f32::consts::TAU * 55.0 / SAMPLE_RATE as f32).exp();
    let mut baseline = first;
    let (mut raw, mut filtered) = (0.0_f64, 0.0_f64);
    for sample in wave.iter_mut() {
        raw += f64::from(*sample).powi(2);
        baseline += (1.0 - decay) * (*sample - baseline);
        *sample -= baseline;
        filtered += f64::from(*sample).powi(2);
    }
    filtered.is_finite() && filtered > 0.15 * raw && filtered > 1e-8 * wave.len() as f64
}

/// Normalizes quiet/loud vocoder output to comfortable narration headroom and
/// applies a brief edge fade to avoid clicks between concatenated chunks.
fn post_process_chunk(samples: &mut [f32], ref_rms: Option<f32>) {
    if samples.is_empty() {
        return;
    }
    let _ = ref_rms;
    let peak = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 1e-6 {
        let gain = if peak < 0.45 {
            (0.55 / peak).min(4.0)
        } else if peak > 0.90 {
            0.90 / peak
        } else {
            1.0
        };
        if (gain - 1.0).abs() > 1e-3 {
            for s in samples.iter_mut() {
                *s = (*s * gain).clamp(-0.98, 0.98);
            }
        }
    }
    let fade = (samples.len() / 2).min((0.012 * SAMPLE_RATE as f32) as usize);
    for (i, s) in samples.iter_mut().take(fade).enumerate() {
        *s *= (i + 1) as f32 / fade as f32;
    }
    let len = samples.len();
    for (i, s) in samples.iter_mut().skip(len - fade).enumerate() {
        *s *= (fade - i) as f32 / fade as f32;
    }
}

/// Ensures reference transcript ends with punctuation so OmniVoice cleanly
/// separates the reference utterance from the synthesized target text.
pub(crate) fn prepare_ref_text(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let last = trimmed.chars().last().unwrap_or('.');
    if matches!(
        last,
        '.' | '!' | '?' | ',' | ';' | ':' | '。' | '！' | '？' | '，' | '；' | '：' | '।'
    ) {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.")
    }
}

fn is_cjk_char(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF)
}

/// Matches `_combine_text` from `k2-fsa/OmniVoice`: concatenates `ref_text` and
/// `text`, normalizes newlines/spaces/fullwidth parens, and strips stray spaces
/// adjacent to CJK characters.
fn combine_text(text: &str, ref_text: Option<&str>) -> String {
    let mut full = match ref_text.map(str::trim).filter(|s| !s.is_empty()) {
        Some(rt) => format!("{rt} {}", text.trim()),
        None => text.trim().to_owned(),
    };
    full = full
        .replace(['\r', '\n'], " ")
        .replace('（', "(")
        .replace('）', ")");
    let collapsed: String = full.split([' ', '\t']).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = collapsed.chars().collect();
    let mut out = String::with_capacity(collapsed.len());
    for (i, &ch) in chars.iter().enumerate() {
        if ch == ' ' {
            let prev_cjk = i > 0 && is_cjk_char(chars[i - 1]);
            let next_cjk = i + 1 < chars.len() && is_cjk_char(chars[i + 1]);
            if prev_cjk || next_cjk {
                continue;
            }
        }
        out.push(ch);
    }
    out
}

/// Phonetic weight of one character, matching `RuleDurationEstimator` in
/// `k2-fsa/OmniVoice`.
fn phonetic_weight(ch: char) -> f32 {
    let code = ch as u32;
    if ch.is_ascii_alphabetic() {
        return 1.0;
    }
    if ch == ' ' || ch.is_whitespace() {
        return 0.2;
    }
    if code == 0x0640 {
        return 0.0;
    }
    // Combining marks (`Mn`/`Mc`/`Me` rough ranges across common scripts).
    if matches!(
        code,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05C7 | 0x064B..=0x065F | 0x0670 | 0xFE00..=0xFE0F
    ) {
        return 0.0;
    }
    if ch.is_ascii_punctuation() || matches!(code, 0x2000..=0x206F | 0x3000..=0x303F | 0xFF01..=0xFF0F) {
        return 0.5;
    }
    if ch.is_numeric() {
        return 3.5;
    }
    match code {
        0x00C0..=0x02AF | 0x1D00..=0x1DBF | 0x1E00..=0x1EFF | 0xA720..=0xA7FF | 0xAB30..=0xAB6F | 0xFF00..=0xFFEF => 1.0,
        0x0370..=0x052F | 0x0530..=0x058F | 0x10A0..=0x10FF => 1.0,
        0x0590..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => 1.5,
        0x0900..=0x0DFF | 0x0F00..=0x0FFF | 0x1900..=0x194F | 0x1980..=0x19DF | 0x1A00..=0x1CFF | 0xA800..=0xA82F | 0xA840..=0xA95F | 0xA980..=0xAA5F | 0xAA80..=0xAAFF | 0xABC0..=0xABFF => 1.8,
        0x0E00..=0x0EFF => 1.5,
        0x1000..=0x109F | 0x1780..=0x17FF | 0x19E0..=0x19FF | 0xAA60..=0xAA7F => 1.8,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7AF => 2.5,
        0x3040..=0x30FF => 2.2,
        0x3100..=0x312F | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x1200..=0x139F | 0xA000..=0xA4CF | 0xAB00..=0xAB2F => 3.0,
        _ if code > 0x20000 => 3.0,
        _ => 1.0,
    }
}

fn text_phonetic_weight(text: &str) -> f32 {
    text.chars().map(phonetic_weight).sum()
}

/// Estimates target codec frames from phonetic weights and (when cloning)
/// the reference speaker's measured frame-to-weight speaking pace, matching
/// `RuleDurationEstimator` in `k2-fsa/OmniVoice`.
fn estimate_target_frames(
    text: &str,
    ref_text: Option<&str>,
    ref_frames: Option<usize>,
    speed: f32,
) -> usize {
    let (r_text, r_frames) = match (ref_text.filter(|s| !s.is_empty()), ref_frames) {
        (Some(rt), Some(rf)) if rf > 0 => (rt, rf as f32),
        _ => ("Nice to meet you.", FRAME_RATE),
    };
    let ref_weight = text_phonetic_weight(r_text).max(1.0);
    let target_weight = text_phonetic_weight(text).max(1.0);
    let mut est = target_weight * (r_frames / ref_weight);
    // Gentle boost for short utterances matching `low_threshold=50, boost_strength=3`.
    let low_threshold = 50.0f32;
    if est < low_threshold && est > 0.0 {
        est = low_threshold * (est / low_threshold).powf(1.0 / 3.0);
    }
    let est = est / speed.max(0.5);
    (est.ceil() as usize).clamp(MIN_CHUNK_FRAMES, MAX_CHUNK_FRAMES)
}

/// Splits long scripts on sentence boundaries and whitespace.
fn chunk_text(text: &str, max_chars: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while rest.chars().count() > max_chars {
        let cut = rest
            .char_indices()
            .nth(max_chars)
            .map_or(rest.len(), |(idx, _)| idx);
        let window = &rest[..cut];
        let end = window
            .rfind(['.', '!', '?', '。', '！', '？', '।', '؛', '\n'])
            .map(|idx| idx + window[idx..].chars().next().map_or(1, char::len_utf8))
            .or_else(|| window.rfind(' '))
            .filter(|&end| end > 0)
            .unwrap_or(cut);
        let piece = rest[..end].trim();
        if !piece.is_empty() {
            out.push(piece.to_owned());
        }
        rest = rest[end..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest.to_owned());
    }
    out
}

/// Tiny xorshift64 PRNG (no extra crate dependency).
struct Rng(u64);

impl Rng {
    fn seeded() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        Self(if nanos == 0 { 0x9e37_79b9_7f4a_7c15 } else { nanos })
    }

    #[cfg(test)]
    fn from_seed(seed: u64) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn unit(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_gate_rejects_drift_before_gain() {
        let tone = |hz: f32| (0..SAMPLE_RATE).map(|n| {
            0.25 * (std::f32::consts::TAU * hz * n as f32 / SAMPLE_RATE as f32).sin()
        }).collect::<Vec<_>>();
        assert!(!filter_usable_audio(&mut [0.; 200]));
        assert!(!filter_usable_audio(&mut [f32::NAN; 200]));
        assert!(!filter_usable_audio(&mut tone(8.0)));
        assert!(filter_usable_audio(&mut tone(125.0)));
        assert_eq!(combine_text("Welcome\nback", None), "Welcome back");
    }

    // Tiny ONNX Identity graphs, opset 17, with equal input/output element
    // types. Exercise the same conversions as the acoustic encoder without
    // downloading weights or using anybody's voice.
    #[test]
    fn reference_waveform_uses_the_session_precision() {
        for graph in [
            include_bytes!("../tests/fixtures/waveform-fp16.onnx").as_slice(),
            include_bytes!("../tests/fixtures/waveform-fp32.onnx").as_slice(),
        ] {
            let mut session = ort::session::Session::builder()
                .unwrap()
                .commit_from_memory(graph)
                .unwrap();
            let waveform = [0.0, 0.5, -0.25, 1.0];
            let input = reference_tensor(&session, "waveform_24k", vec![1, 1, 4], &waveform)
                .unwrap();
            let outputs = session.run(vec![feed("waveform_24k", input)]).unwrap();
            let (shape, samples) = take_f32(&outputs, "acoustic_features").unwrap();
            assert_eq!(shape, [1, 1, 4]);
            assert_eq!(samples, waveform);
        }
    }

    #[test]
    fn files_match_total_bytes_and_empty_dir_is_not_installed() {
        let sum: u64 = FILES.iter().map(|f| f.bytes).sum();
        assert_eq!(sum, BYTES);
        let dir = std::env::temp_dir().join(format!("concat-omnivoice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!installed(&dir));
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("tokenizer.json"), b"{}").expect("write");
        assert!(!installed(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires OMNIVOICE_MODEL_DIR and ONNX Runtime"]
    fn encode_reference_with_installed_models() {
        let dir = std::env::var_os("OMNIVOICE_MODEL_DIR").unwrap();
        let model = OmniVoice::open(Path::new(&dir)).unwrap();
        let samples: Vec<_> = (0..48_000)
            .map(|i| 0.2 * (i as f32 * 0.06).sin())
            .collect();
        let reference = model.encode_reference(&samples).unwrap();
        assert!(reference.frames > 0);
        assert_eq!(reference.codes.len(), 8 * reference.frames);
    }

    #[test]
    fn schedule_covers_every_slot_and_front_loads_later_steps() {
        let sched = unmask_schedule(8 * 50, 32, 0.1);
        assert_eq!(sched.len(), 32);
        assert_eq!(sched.iter().sum::<usize>(), 400);
        assert!(sched[0] < sched[31], "{sched:?}");
    }

    #[test]
    fn cfg_prediction_never_picks_mask_token() {
        let mut c = vec![0.0f32; AUDIO_VOCAB];
        let u = vec![0.0f32; AUDIO_VOCAB];
        c[AUDIO_MASK_ID as usize] = 100.0;
        c[7] = 5.0;
        let mut rng = Rng::from_seed(1);
        let (pred, _) = predict_token_and_score(&c, &u, 2.0, 0.0, &mut rng);
        assert_eq!(pred, 7);
    }

    #[test]
    fn chunking_and_resampling_preserve_bounds() {
        let chunks = chunk_text("First sentence. Second sentence। Third sentence!", 24);
        assert!(chunks.len() >= 2, "{chunks:?}");
        let resampled = resample_linear(&[0.0; 240], 24_000, 16_000);
        assert_eq!(resampled.len(), 160);
        assert!(estimate_target_frames("你好世界", None, None, 1.0) >= MIN_CHUNK_FRAMES);
        assert!(
            estimate_target_frames("Hello world", None, None, 2.0)
                < estimate_target_frames("Hello world", None, None, 0.5)
        );
    }

    #[test]
    fn prompt_text_combines_reference_and_target_cleanly() {
        let rt = prepare_ref_text("You are having a wonderful day");
        assert_eq!(rt, "You are having a wonderful day.");
        let combined = combine_text("All videos are produced.", Some(&rt));
        assert_eq!(
            combined,
            "You are having a wonderful day. All videos are produced."
        );
        // Cloning scales target duration proportionally to the reference pace.
        let fast_ref = estimate_target_frames("All videos are produced.", Some(&rt), Some(100), 1.0);
        let slow_ref = estimate_target_frames("All videos are produced.", Some(&rt), Some(300), 1.0);
        assert!(slow_ref > fast_ref);
    }
}
