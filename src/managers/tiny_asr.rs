//! TinyASR: small INT4 speech recognizers (30-40 MB) for one or a few languages.
//!
//! The recognizer is the vendored `tinyasr` crate; the models come from
//! `TelegramMessenger/TinyASR` on Hugging Face (both Apache-2.0). A model
//! directory holds the recognizer, the Silero VAD it cuts pauses with, and
//! `tinylid`, which detects the spoken language. All three stay gzipped on disk.
//!
//! TinyASR recognizes in exactly one language at a time, so a pack with several
//! needs to be told which: see [`TinyAsrEngine::transcribe`].

use anyhow::{anyhow, bail, Context, Result};
use flate2::read::GzDecoder;
use log::debug;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use tinyasr::{lid, Files, Models, Transcription};

/// Beam width of the decoder. 1 (greedy) is the fastest, and in a comparison on
/// 40 short English clips it was no less accurate than the library's default, 4.
const BEAM: usize = 1;

/// Enough speech to tell a pack's languages apart. More only adds delay.
const MAX_DETECTION_SAMPLES: usize = 10 * tinyasr::SAMPLE_RATE as usize;

/// Far above the largest pack, so a bad file cannot fill the memory.
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;

struct Loaded {
    models: Models,
    detector: lid::Model,
}

pub struct TinyAsrEngine {
    /// Boxed because the models are large next to the other engines' handles.
    loaded: Option<Box<Loaded>>,
}

impl TinyAsrEngine {
    pub fn new() -> Self {
        Self { loaded: None }
    }

    pub fn load_model(&mut self, model_dir: &Path) -> Result<()> {
        self.unload_model();

        let asr = read_gz(&model_dir.join("model.tzf.gz"))?;
        let vad = read_gz(&model_dir.join("silero_vad.onnx.gz"))?;
        let lid = read_gz(&model_dir.join("tinylid.bin.gz"))?;

        let threads = std::thread::available_parallelism()
            .map(|count| count.get().min(4))
            .unwrap_or(2);

        let mut models = Models::load(Files {
            asr: &asr,
            vad: &vad,
        })
        .map_err(|e| anyhow!("Invalid TinyASR model in {}: {e}", model_dir.display()))?;
        models.set_threads(threads);

        let mut detector = lid::Model::from_bytes(&lid)
            .map_err(|e| anyhow!("Invalid language detector in {}: {e}", model_dir.display()))?;
        detector
            .set_vad(&vad)
            .map_err(|e| anyhow!("Invalid VAD model in {}: {e}", model_dir.display()))?;
        detector.set_threads(threads);

        self.loaded = Some(Box::new(Loaded { models, detector }));
        Ok(())
    }

    pub fn unload_model(&mut self) {
        self.loaded = None;
    }

    /// Transcribe 16 kHz mono audio. `language` is the configured language or
    /// "auto". If the pack does not have it, the pack's own languages are
    /// compared and the one being spoken is used.
    pub fn transcribe(&self, audio: &[f32], language: &str) -> Result<String> {
        let loaded = self
            .loaded
            .as_ref()
            .ok_or_else(|| anyhow!("TinyASR model is not loaded"))?;

        let mut transcription = match Transcription::new(&loaded.models, language, BEAM) {
            Ok(transcription) => transcription,
            Err(_) => {
                let detected = loaded.spoken_language(audio);
                Transcription::new(&loaded.models, &detected, BEAM).map_err(|e| anyhow!(e))?
            }
        };
        debug!("TinyASR language: {}", transcription.lang());

        transcription.push(audio);
        transcription.finish();

        let mut text = String::new();
        for word in transcription.flatten() {
            // `join` marks scripts written without spaces between words.
            if !text.is_empty() && !word.join {
                text.push(' ');
            }
            text.push_str(&word.text);
        }
        Ok(text)
    }
}

impl Loaded {
    /// The language of this pack that is being spoken. Without a clear answer it
    /// is the first one: the detector may miss speech the recognizer can hear.
    fn spoken_language(&self, audio: &[f32]) -> String {
        let languages = self.models.langs();
        if let [only] = languages[..] {
            return only.to_string();
        }
        let start = &audio[..audio.len().min(MAX_DETECTION_SAMPLES)];
        let mut detected = self.detector.detect(start, &languages);
        if detected.is_none() && start.len() < audio.len() {
            // A long silence first: look for speech in the rest as well.
            detected = self.detector.detect(audio, &languages);
        }
        detected
            .map(|(language, _)| language)
            .or_else(|| languages.first().map(|code| code.to_string()))
            .unwrap_or_default()
    }
}

impl Default for TinyAsrEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn read_gz(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("Could not open {}", path.display()))?;
    let mut bytes = Vec::new();
    GzDecoder::new(file)
        .take(MAX_UNPACKED_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| {
            format!(
                "{} is damaged. Delete the model and download it again",
                path.display()
            )
        })?;
    if bytes.len() as u64 > MAX_UNPACKED_BYTES {
        bail!("{} is larger than expected", path.display());
    }
    Ok(bytes)
}
