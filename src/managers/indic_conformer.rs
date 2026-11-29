//! IndicConformer 120M — CPU-only CTC engine for Indian languages.
//!
//! Uses the public ONNX CTC exports of AI4Bharat's IndicConformer
//! (`sulabhkatiyar/indicconformer-120m-onnx`, CC-BY-4.0). Each model is
//! language-specific and expects NeMo-compatible 80-bin log-mel features.
//!
//! The preprocessing follows NeMo's `FilterbankFeatures` defaults:
//! preemphasis 0.97, symmetric Hann window (400 samples), 512-point STFT with
//! 160-sample hop and 256-sample center padding, Slaney mel filters, natural
//! log with a 2^-24 guard, then per-feature mean/std normalization.

use anyhow::{anyhow, bail, Result};
use ndarray::{Array1, Array3};
use ort::inputs;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::TensorRef;
use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

const SAMPLE_RATE: usize = 16_000;
const N_FFT: usize = 512;
const WIN_LENGTH: usize = 400;
const HOP_LENGTH: usize = 160;
const N_MELS: usize = 80;
const PREEMPH: f32 = 0.97;
const LOG_GUARD: f32 = 5.960_464_5e-8; // 2^-24
const STD_FLOOR: f32 = 1e-5;

pub struct IndicConformerEngine {
    session: Option<Session>,
    vocab: Vec<String>,
}

impl IndicConformerEngine {
    pub fn new() -> Self {
        Self {
            session: None,
            vocab: Vec::new(),
        }
    }

    pub fn load_model(&mut self, model_dir: &Path) -> Result<()> {
        self.unload_model();

        let model_path = model_dir.join("model.onnx");
        let vocab_path = model_dir.join("vocab.json");

        if !model_path.exists() {
            bail!("IndicConformer model not found at {}", model_path.display());
        }

        let vocab: Vec<String> = serde_json::from_reader(BufReader::new(
            File::open(&vocab_path)
                .map_err(|e| anyhow!("Failed to open {}: {}", vocab_path.display(), e))?,
        ))
        .map_err(|e| anyhow!("Failed to parse {}: {}", vocab_path.display(), e))?;

        if vocab.is_empty() {
            bail!("IndicConformer vocabulary is empty");
        }

        let threads = std::thread::available_parallelism()
            .map(|count| count.get().min(8))
            .unwrap_or(4);

        let session = Session::builder()?
            .with_optimization_level(GraphOptimizationLevel::Level3)?
            .with_intra_threads(threads)?
            .commit_from_file(&model_path)
            .map_err(|e| anyhow!("Failed to load IndicConformer ONNX model: {}", e))?;

        self.vocab = vocab;
        self.session = Some(session);
        Ok(())
    }

    pub fn unload_model(&mut self) {
        self.session = None;
        self.vocab.clear();
    }

    pub fn transcribe(&mut self, audio: Vec<f32>) -> Result<String> {
        if audio.is_empty() || self.vocab.is_empty() {
            return Ok(String::new());
        }

        let (mel, frames) = nemo_log_mel(&audio);
        let input = Array3::from_shape_vec((1, N_MELS, frames), mel)
            .map_err(|e| anyhow!("Failed to shape IndicConformer input: {}", e))?
            .into_dyn();
        let length = Array1::from_vec(vec![frames as i64]).into_dyn();

        // `Session::run` needs `&mut Session`; keep the borrowed outputs inside
        // this block and copy the logits out so the vocabulary can be read
        // afterwards without borrow conflicts.
        let logits = {
            let session = self
                .session
                .as_mut()
                .ok_or_else(|| anyhow!("IndicConformer model is not loaded"))?;
            let outputs = session.run(inputs![
                "audio_signal" => TensorRef::from_array_view(input.view())?,
                "length" => TensorRef::from_array_view(length.view())?,
            ])?;
            outputs
                .get("logprobs")
                .unwrap_or(&outputs[0])
                .try_extract_array::<f32>()?
                .to_owned()
        };

        let shape = logits.shape();
        if shape.len() != 3 {
            bail!("Unexpected IndicConformer output shape: {:?}", shape);
        }

        let output_frames = shape[1];
        let output_vocab = shape[2];
        if output_vocab != self.vocab.len() + 1 {
            bail!(
                "IndicConformer vocabulary mismatch: model outputs {}, vocab has {} (+ blank)",
                output_vocab,
                self.vocab.len()
            );
        }

        let data = logits
            .as_slice()
            .ok_or_else(|| anyhow!("IndicConformer output tensor is not contiguous"))?;

        Ok(ctc_decode(data, output_frames, output_vocab, &self.vocab))
    }
}

impl Default for IndicConformerEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for IndicConformerEngine {
    fn drop(&mut self) {
        self.unload_model();
    }
}

/// NeMo-compatible log-mel features. Returns `(mel, frames)` with the data
/// laid out as `[N_MELS][frames]` (row-major for the `[1,80,T]` model input).
fn nemo_log_mel(audio: &[f32]) -> (Vec<f32>, usize) {
    let mut signal = Vec::with_capacity(audio.len());
    if let Some(first) = audio.first() {
        signal.push(*first);
        for index in 1..audio.len() {
            signal.push(audio[index] - PREEMPH * audio[index - 1]);
        }
    }

    // center=True with pad_mode="constant" pads N_FFT/2 zeros on each side.
    let frame_count = 1 + signal.len() / HOP_LENGTH;
    let window = symmetric_hann(WIN_LENGTH);
    let filterbank = mel_filterbank();
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N_FFT);
    let mut buffer = vec![Complex32::new(0.0, 0.0); N_FFT];
    let mut mel = vec![0.0f32; N_MELS * frame_count];

    let window_offset = (N_FFT - WIN_LENGTH) / 2;
    let pad = N_FFT / 2;

    for frame in 0..frame_count {
        for value in buffer.iter_mut() {
            *value = Complex32::new(0.0, 0.0);
        }

        let frame_start = frame * HOP_LENGTH;
        for (index, weight) in window.iter().enumerate() {
            let padded_index = frame_start + window_offset + index;
            let sample_index = padded_index as isize - pad as isize;
            if sample_index >= 0 && (sample_index as usize) < signal.len() {
                buffer[window_offset + index].re = signal[sample_index as usize] * weight;
            }
        }

        fft.process(&mut buffer);

        for (filter_index, filter) in filterbank.iter().enumerate() {
            let mut energy = 0.0f32;
            for (bin, weight) in filter.iter().enumerate() {
                energy += weight * buffer[bin].norm_sqr();
            }
            mel[filter_index * frame_count + frame] = (energy + LOG_GUARD).ln();
        }
    }

    // NeMo per_feature normalization: unbiased std over the valid frames.
    for filter_index in 0..N_MELS {
        let row = &mut mel[filter_index * frame_count..(filter_index + 1) * frame_count];
        let mean = row.iter().sum::<f32>() / frame_count as f32;
        let variance = if frame_count > 1 {
            row.iter()
                .map(|value| (value - mean) * (value - mean))
                .sum::<f32>()
                / (frame_count - 1) as f32
        } else {
            0.0
        };
        let std = variance.sqrt() + STD_FLOOR;
        for value in row.iter_mut() {
            *value = (*value - mean) / std;
        }
    }

    (mel, frame_count)
}

/// Symmetric Hann window (`torch.hann_window(..., periodic=False)`), which is
/// what NeMo uses by default.
fn symmetric_hann(length: usize) -> Vec<f32> {
    if length <= 1 {
        return vec![1.0];
    }
    let denominator = (length - 1) as f32;
    (0..length)
        .map(|index| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * index as f32 / denominator).cos())
        .collect()
}

/// Slaney mel scale (`librosa.filters.mel(..., htk=False, norm="slaney")`).
fn hz_to_mel(hz: f32) -> f32 {
    const F_SP: f32 = 200.0 / 3.0;
    const MIN_LOG_HZ: f32 = 1000.0;
    const MIN_LOG_MEL: f32 = 15.0;
    let logstep = 6.4f32.ln() / 27.0;
    if hz >= MIN_LOG_HZ {
        MIN_LOG_MEL + (hz / MIN_LOG_HZ).ln() / logstep
    } else {
        hz / F_SP
    }
}

fn mel_to_hz(mel: f32) -> f32 {
    const F_SP: f32 = 200.0 / 3.0;
    const MIN_LOG_HZ: f32 = 1000.0;
    const MIN_LOG_MEL: f32 = 15.0;
    let logstep = 6.4f32.ln() / 27.0;
    if mel >= MIN_LOG_MEL {
        MIN_LOG_HZ * ((mel - MIN_LOG_MEL) * logstep).exp()
    } else {
        mel * F_SP
    }
}

fn mel_filterbank() -> Vec<Vec<f32>> {
    let bins = N_FFT / 2 + 1;
    let max_mel = hz_to_mel(SAMPLE_RATE as f32 / 2.0);

    let mel_points: Vec<f32> = (0..=N_MELS + 1)
        .map(|index| max_mel * index as f32 / (N_MELS + 1) as f32)
        .collect();
    let hz_points: Vec<f32> = mel_points.iter().map(|mel| mel_to_hz(*mel)).collect();
    let fft_freqs: Vec<f32> = (0..bins)
        .map(|index| index as f32 * (SAMPLE_RATE as f32 / 2.0) / (bins - 1) as f32)
        .collect();

    let mut filters = vec![vec![0.0f32; bins]; N_MELS];
    for filter_index in 0..N_MELS {
        let lower_hz = hz_points[filter_index];
        let center_hz = hz_points[filter_index + 1];
        let upper_hz = hz_points[filter_index + 2];
        let lower_diff = (center_hz - lower_hz).max(f32::EPSILON);
        let upper_diff = (upper_hz - center_hz).max(f32::EPSILON);
        let enorm = 2.0 / (upper_hz - lower_hz).max(f32::EPSILON);

        for (bin, frequency) in fft_freqs.iter().enumerate() {
            let lower = (frequency - lower_hz) / lower_diff;
            let upper = (upper_hz - frequency) / upper_diff;
            filters[filter_index][bin] = lower.min(upper).max(0.0) * enorm;
        }
    }
    filters
}

/// CTC greedy decode: collapse consecutive duplicates, then remove blanks.
fn ctc_decode(logits: &[f32], frames: usize, vocab_size: usize, vocab: &[String]) -> String {
    if frames == 0 || vocab_size == 0 {
        return String::new();
    }

    let blank = vocab.len();
    let mut previous = usize::MAX;
    let mut text = String::new();

    for frame in 0..frames {
        let row = &logits[frame * vocab_size..(frame + 1) * vocab_size];
        let mut best = 0;
        let mut best_score = row[0];
        for (index, score) in row.iter().enumerate().skip(1) {
            if *score > best_score {
                best_score = *score;
                best = index;
            }
        }

        if best != previous && best != blank {
            if let Some(token) = vocab.get(best) {
                text.push_str(token);
            }
        }
        previous = best;
    }

    text.replace('\u{2581}', " ").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hann_window_is_symmetric_and_zero_ended() {
        let window = symmetric_hann(WIN_LENGTH);
        assert_eq!(window.len(), WIN_LENGTH);
        assert!(window[0].abs() < 1e-6);
        assert!(window[WIN_LENGTH - 1].abs() < 1e-6);
        assert!((window[WIN_LENGTH / 2] - 1.0).abs() < 1e-3);
        assert!((window[10] - window[WIN_LENGTH - 11]).abs() < 1e-6);
    }

    #[test]
    fn mel_filterbank_has_expected_shape() {
        let filters = mel_filterbank();
        assert_eq!(filters.len(), N_MELS);
        assert_eq!(filters[0].len(), N_FFT / 2 + 1);
        assert!(filters.iter().flatten().all(|value| *value >= 0.0));
        assert!(filters.iter().flatten().any(|value| *value > 0.0));
    }

    #[test]
    fn mel_features_are_finite() {
        let audio = vec![0.01f32; SAMPLE_RATE];
        let (mel, frames) = nemo_log_mel(&audio);
        assert_eq!(frames, 1 + SAMPLE_RATE / HOP_LENGTH);
        assert_eq!(mel.len(), N_MELS * frames);
        assert!(mel.iter().all(|value| value.is_finite()));
    }

    #[test]
    fn ctc_collapses_duplicates_and_blanks() {
        let vocab = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let blank = vocab.len();
        let logits = vec![
            0.0, 1.0, 0.0, 0.0, // frame 0 -> b
            0.0, 1.0, 0.0, 0.0, // frame 1 -> b (duplicate)
            0.0, 0.0, 0.0, 1.0, // frame 2 -> blank
            0.0, 0.0, 1.0, 0.0, // frame 3 -> c
        ];
        assert_eq!(ctc_decode(&logits, 4, blank + 1, &vocab), "bc");
    }
}
