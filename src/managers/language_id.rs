//! VoxLingua107 ECAPA-TDNN language identification.
//!
//! Uses the int8 ONNX export of SpeechBrain's
//! `lang-id-voxlingua107-ecapa` (`doanhlt/cabin-lid-ecapa-voxlingua107-onnx`,
//! Apache-2.0). The graph takes SpeechBrain-compatible 60-bin log-mel fbank
//! features `(1, T, 60)` and returns log-probabilities over 107 languages.
//!
//! Preprocessing (must match SpeechBrain exactly — the int8 graph is
//! sensitive to front-end differences):
//! * 16 kHz mono, 400-point STFT (25 ms) with a 160-sample hop (10 ms)
//! * periodic Hamming window, `center=True` zero padding of 200 samples
//! * power spectrum, 60 triangular HTK-mel filters from 0 to 8 kHz
//! * `10 * log10(max(power, 1e-10))`, floored 80 dB below the frame maximum
//! * per-utterance mean normalization lives inside the ONNX graph

use anyhow::{anyhow, bail, Result};
use ndarray::Array3;
use ort::inputs;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::TensorRef;
use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use std::fs;
use std::path::Path;

const SAMPLE_RATE: usize = 16_000;
const N_FFT: usize = 400;
const WIN_LENGTH: usize = 400;
const HOP_LENGTH: usize = 160;
const N_MELS: usize = 60;
const N_FREQS: usize = N_FFT / 2 + 1;
const F_MAX_HZ: f32 = 8_000.0;
const LOG_GUARD: f32 = 1e-10;
const TOP_DB: f32 = 80.0;

/// Only analyze the first few seconds; the detector is trained on short
/// windows and this keeps a mid-speech check cheap.
const MAX_ANALYSIS_SAMPLES: usize = SAMPLE_RATE * 3;

pub struct LanguageIdEngine {
    session: Option<Session>,
    labels: Vec<String>,
}

impl LanguageIdEngine {
    pub fn new() -> Self {
        Self {
            session: None,
            labels: Vec::new(),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.session.is_some() && !self.labels.is_empty()
    }

    pub fn load_model(&mut self, model_dir: &Path) -> Result<()> {
        self.unload_model();

        let model_path = model_dir.join("ecapa.int8pc.onnx");
        let labels_path = model_dir.join("labels.txt");

        if !model_path.exists() {
            bail!(
                "Language detector model not found at {}",
                model_path.display()
            );
        }

        let labels: Vec<String> = fs::read_to_string(&labels_path)
            .map_err(|e| anyhow!("Failed to open {}: {}", labels_path.display(), e))?
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    return None;
                }
                line.split(':')
                    .next()
                    .map(|code| code.trim().to_string())
                    .filter(|code| !code.is_empty())
            })
            .collect();

        if labels.is_empty() {
            bail!("Language detector labels are empty");
        }

        let threads = std::thread::available_parallelism()
            .map(|count| count.get().min(4))
            .unwrap_or(2);

        let session = Session::builder()?
            .with_optimization_level(GraphOptimizationLevel::Level3)?
            .with_intra_threads(threads)?
            .commit_from_file(&model_path)
            .map_err(|e| anyhow!("Failed to load language detector ONNX model: {}", e))?;

        self.labels = labels;
        self.session = Some(session);
        Ok(())
    }

    pub fn unload_model(&mut self) {
        self.session = None;
        self.labels.clear();
    }

    /// Returns `(language_code, confidence)` sorted best first.
    pub fn detect(&mut self, audio: &[f32]) -> Result<Vec<(String, f32)>> {
        if audio.len() < SAMPLE_RATE / 2 {
            bail!("Audio too short for language detection");
        }
        if !self.is_loaded() {
            bail!("Language detector is not loaded");
        }

        let audio = &audio[..audio.len().min(MAX_ANALYSIS_SAMPLES)];
        let (features, frames) = speechbrain_fbank(audio);

        let input = Array3::from_shape_vec((1, frames, N_MELS), features)
            .map_err(|e| anyhow!("Failed to shape language detector input: {}", e))?
            .into_dyn();

        let log_probs = {
            let session = self
                .session
                .as_mut()
                .ok_or_else(|| anyhow!("Language detector is not loaded"))?;
            let outputs = session.run(inputs![
                "fbank" => TensorRef::from_array_view(input.view())?,
            ])?;
            outputs
                .get("logp")
                .unwrap_or(&outputs[0])
                .try_extract_array::<f32>()?
                .to_owned()
        };

        let mut scored: Vec<(String, f32)> = log_probs
            .iter()
            .enumerate()
            .filter_map(|(index, log_prob)| {
                self.labels
                    .get(index)
                    .map(|code| (code.clone(), log_prob.exp()))
            })
            .collect();

        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        Ok(scored)
    }
}

impl Default for LanguageIdEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn hz_to_mel(freq: f32) -> f32 {
    2595.0 * (1.0 + freq / 700.0).log10()
}

fn mel_to_hz(mel: f32) -> f32 {
    700.0 * (10f32.powf(mel / 2595.0) - 1.0)
}

/// SpeechBrain's 60-bin triangular filterbank over 0–8000 Hz (HTK mel scale).
fn mel_filterbank() -> Vec<f32> {
    let mel_min = hz_to_mel(0.0);
    let mel_max = hz_to_mel(F_MAX_HZ);
    let points: Vec<f32> = (0..N_MELS + 2)
        .map(|i| mel_to_hz(mel_min + (mel_max - mel_min) * i as f32 / (N_MELS + 1) as f32))
        .collect();
    let freqs: Vec<f32> = (0..N_FREQS)
        .map(|i| F_MAX_HZ * i as f32 / (N_FREQS - 1) as f32)
        .collect();

    let mut filters = vec![0f32; N_MELS * N_FREQS];
    for m in 0..N_MELS {
        let center = points[m + 1];
        // SpeechBrain uses the right-hand interval as the half-width for both
        // sides, making the triangle symmetric.
        let band = points[m + 2] - points[m + 1];
        for (k, &freq) in freqs.iter().enumerate() {
            let slope = (freq - center) / band;
            filters[m * N_FREQS + k] = (slope + 1.0).min(-slope + 1.0).max(0.0);
        }
    }
    filters
}

fn hamming_periodic() -> Vec<f32> {
    (0..WIN_LENGTH)
        .map(|n| 0.54 - 0.46 * (2.0 * std::f32::consts::PI * n as f32 / WIN_LENGTH as f32).cos())
        .collect()
}

/// Returns `(features, frames)` where features is row-major `(frames, N_MELS)`.
fn speechbrain_fbank(audio: &[f32]) -> (Vec<f32>, usize) {
    let pad = N_FFT / 2;
    let padded_len = audio.len() + 2 * pad;
    let mut padded = vec![0f32; padded_len];
    padded[pad..pad + audio.len()].copy_from_slice(audio);

    let frames = (padded_len - N_FFT) / HOP_LENGTH + 1;
    let window = hamming_periodic();
    let bank = mel_filterbank();

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N_FFT);
    let mut buffer = vec![Complex32::default(); N_FFT];

    let mut features = vec![0f32; frames * N_MELS];
    let mut frame_mel = [0f32; N_MELS];

    for frame in 0..frames {
        let start = frame * HOP_LENGTH;
        for n in 0..N_FFT {
            buffer[n] = Complex32::new(padded[start + n] * window[n], 0.0);
        }
        fft.process(&mut buffer);

        for m in 0..N_MELS {
            let mut energy = 0f32;
            for k in 0..N_FREQS {
                energy += buffer[k].norm_sqr() * bank[m * N_FREQS + k];
            }
            frame_mel[m] = 10.0 * energy.max(LOG_GUARD).log10();
        }

        features[frame * N_MELS..(frame + 1) * N_MELS].copy_from_slice(&frame_mel);
    }

    // SpeechBrain floors the whole utterance 80 dB below its global maximum.
    let peak = features.iter().cloned().fold(f32::MIN, f32::max);
    let floor = peak - TOP_DB;
    for value in &mut features {
        *value = value.max(floor);
    }

    (features, frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filterbank_has_expected_shape_and_peaks() {
        let bank = mel_filterbank();
        assert_eq!(bank.len(), N_MELS * N_FREQS);
        // Filters peak at 1.0 when a bin lands on their center; low-frequency
        // filters are narrower than the 40 Hz bin spacing, so their discrete
        // peak is lower.
        for m in 0..N_MELS {
            let peak = bank[m * N_FREQS..(m + 1) * N_FREQS]
                .iter()
                .cloned()
                .fold(0f32, f32::max);
            assert!(peak > 0.3, "filter {m} peak {peak}");
        }
    }

    #[test]
    fn fbank_frame_count_matches_speechbrain_padding() {
        // 1.5 s at 10 ms hops, center-padded: 1 + samples / hop.
        let audio = vec![0.1f32; SAMPLE_RATE * 3 / 2];
        let (features, frames) = speechbrain_fbank(&audio);
        assert_eq!(frames, 1 + audio.len() / HOP_LENGTH);
        assert_eq!(features.len(), frames * N_MELS);
        assert!(features.iter().all(|v| v.is_finite()));
    }
}
