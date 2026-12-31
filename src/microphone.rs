//! The microphone as the hotkey modes use it: kept open between takes, and
//! reopened when it was unplugged or a different one was configured.

use crate::audio_toolkit::{list_input_devices, AudioRecorder};
use crate::config::Config;
use crate::sync::LockExt;
use log::{info, warn};
use std::sync::{Arc, Mutex};

pub struct Microphone {
    config: Arc<Mutex<Config>>,
    open: Option<OpenMicrophone>,
}

struct OpenMicrophone {
    recorder: AudioRecorder,
    /// The configured device it was opened for (`None` = system default).
    requested: Option<String>,
    /// The configured device was missing, so this is the system default.
    is_fallback: bool,
}

impl Microphone {
    pub fn new(config: Arc<Mutex<Config>>) -> Self {
        Self { config, open: None }
    }

    /// Open the stream ahead of time, so that the first take starts instantly
    /// and includes the 300 ms before the key press.
    pub fn warm_up(&mut self) -> Result<(), String> {
        if self.open.is_none() {
            self.open = Some(open(self.configured_device())?);
        }
        Ok(())
    }

    /// Start a take. An unplugged or replaced microphone is reopened here.
    pub fn start(&mut self) -> Result<(), String> {
        let wanted = self.configured_device();
        if self.open.as_ref().is_some_and(|mic| mic.is_stale(&wanted)) {
            self.close();
        }
        if let Some(mic) = &self.open {
            match mic.recorder.start() {
                Ok(()) => return Ok(()),
                Err(e) => warn!("Reopening the microphone: {}", e),
            }
            self.close();
        }

        let mic = self.open.insert(open(wanted)?);
        mic.recorder
            .start()
            .map_err(|e| format!("Failed to start recording: {}", e))
    }

    /// End the take and return its audio. If the microphone died meanwhile this
    /// is what was captured until then.
    pub fn stop(&mut self) -> Result<Vec<f32>, String> {
        let Some(mic) = &self.open else {
            return Err("Microphone is not open".to_string());
        };
        let audio = mic.recorder.stop();
        if audio.is_err() || !mic.recorder.is_healthy() {
            self.close();
        }
        audio.map_err(|e| format!("Microphone failed: {}", e))
    }

    /// Audio captured so far in the running take.
    pub fn snapshot(&self) -> Option<Vec<f32>> {
        self.open.as_ref()?.recorder.snapshot().ok()
    }

    fn close(&mut self) {
        if let Some(mut mic) = self.open.take() {
            let _ = mic.recorder.close();
        }
    }

    fn configured_device(&self) -> Option<String> {
        self.config.locked().audio.device.clone()
    }
}

impl OpenMicrophone {
    fn is_stale(&self, wanted: &Option<String>) -> bool {
        if !self.recorder.is_healthy() || self.requested != *wanted {
            return true;
        }
        match wanted {
            // Follow the system default when it changes.
            None => {
                let default = default_device_name();
                default.is_some() && default != self.recorder.device_name()
            }
            // Only look again for a configured device while it is missing;
            // listing devices is too slow to do on every key press.
            Some(name) => self.is_fallback && find_input_device(name).is_some(),
        }
    }
}

fn open(requested: Option<String>) -> Result<OpenMicrophone, String> {
    let device = requested.as_deref().and_then(find_input_device);
    let is_fallback = requested.is_some() && device.is_none();
    if let (true, Some(name)) = (is_fallback, &requested) {
        warn!("Microphone '{}' not found, using the system default", name);
    }

    let mut recorder =
        AudioRecorder::new().map_err(|e| format!("Failed to initialize recorder: {}", e))?;
    recorder
        .open(device)
        .map_err(|e| format!("Failed to open microphone: {}", e))?;
    info!("Microphone open (300 ms pre-roll)");
    Ok(OpenMicrophone {
        recorder,
        requested,
        is_fallback,
    })
}

fn default_device_name() -> Option<String> {
    use cpal::traits::{DeviceTrait as _, HostTrait as _};
    crate::audio_toolkit::get_cpal_host()
        .default_input_device()
        .and_then(|d| d.name().ok())
}

pub fn find_input_device(name: &str) -> Option<cpal::Device> {
    list_input_devices()
        .ok()?
        .into_iter()
        .find(|d| d.name == name)
        .map(|d| d.device)
}
