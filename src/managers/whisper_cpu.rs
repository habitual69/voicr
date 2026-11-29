//! CPU-only Whisper engine backed by whisper.cpp.
//!
//! `transcribe-rs`'s Whisper engine is compiled with Vulkan/Metal and therefore
//! needs a GPU-capable toolchain. This module is a small CPU-only equivalent
//! used for the multilingual Whisper models — including Hindi and the other
//! Indian languages — on machines with no GPU. The transcription flow is
//! adapted from `transcribe-rs` 0.2.8 (MIT).

use anyhow::{anyhow, Result};
use std::path::Path;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

/// CPU Whisper engine. The model context is loaded once and reused; fresh
/// inference parameters are created for every transcription.
pub struct WhisperCpuEngine {
    // The state must be dropped before the context it refers to.
    state: Option<WhisperState>,
    context: Option<WhisperContext>,
}

impl WhisperCpuEngine {
    pub fn new() -> Self {
        Self {
            state: None,
            context: None,
        }
    }

    pub fn load_model(&mut self, model_path: &Path) -> Result<()> {
        self.unload_model();

        let path = model_path
            .to_str()
            .ok_or_else(|| anyhow!("Whisper model path is not valid UTF-8"))?;

        let context_params = WhisperContextParameters {
            use_gpu: false,
            ..Default::default()
        };

        let context = WhisperContext::new_with_params(path, context_params)
            .map_err(|e| anyhow!("Failed to load Whisper model: {}", e))?;
        let state = context
            .create_state()
            .map_err(|e| anyhow!("Failed to create Whisper state: {}", e))?;

        self.context = Some(context);
        self.state = Some(state);
        Ok(())
    }

    pub fn unload_model(&mut self) {
        self.state = None;
        self.context = None;
    }

    pub fn transcribe(
        &mut self,
        audio: Vec<f32>,
        language: Option<String>,
        translate: bool,
        initial_prompt: Option<String>,
        n_threads: i32,
    ) -> Result<String> {
        let state = self
            .state
            .as_mut()
            .ok_or_else(|| anyhow!("Whisper model is not loaded"))?;

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(language.as_deref());
        params.set_translate(translate);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_suppress_blank(true);
        params.set_suppress_non_speech_tokens(true);
        params.set_no_speech_thold(0.2);
        params.set_n_threads(n_threads);
        if let Some(prompt) = initial_prompt {
            params.set_initial_prompt(&prompt);
        }

        state
            .full(params, &audio)
            .map_err(|e| anyhow!("Whisper transcription failed: {}", e))?;

        let segment_count = state
            .full_n_segments()
            .map_err(|e| anyhow!("Failed to read Whisper segments: {}", e))?;

        let mut text = String::new();
        for index in 0..segment_count {
            let segment = state
                .full_get_segment_text(index)
                .map_err(|e| anyhow!("Failed to read Whisper segment: {}", e))?;
            text.push_str(&segment);
        }

        Ok(text.trim().to_string())
    }
}

impl Default for WhisperCpuEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WhisperCpuEngine {
    fn drop(&mut self) {
        self.unload_model();
    }
}
