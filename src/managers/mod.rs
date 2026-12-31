pub mod history;
pub mod indic_conformer;
pub mod language_id;
pub mod model;
mod model_files;
pub mod tiny_asr;
pub mod transcription;

// The CPU backend is only used when the GPU (`whisper`) feature is absent.
#[cfg(all(feature = "whisper-cpu", not(feature = "whisper")))]
pub mod whisper_cpu;
