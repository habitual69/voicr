//! Feedback sounds — short synthesized tones played via cpal.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use log::warn;

/// Which feedback sound to play.
#[derive(Clone, Copy)]
pub enum Sound {
    /// Rising tone — recording started.
    RecordStart,
    /// Falling tone — recording stopped / transcribing.
    RecordStop,
}

/// Play a short feedback tone on the default output device.
/// Non-blocking: spawns a thread and returns immediately.
pub fn play(sound: Sound) {
    std::thread::spawn(move || {
        if let Err(e) = play_blocking(sound) {
            warn!("feedback sound: {}", e);
        }
    });
}

type SoundResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn play_blocking(sound: Sound) -> SoundResult<()> {
    let host = crate::audio_toolkit::get_cpal_host();
    let device = host.default_output_device().ok_or("no output device")?;

    let config = device.default_output_config()?;
    let sample_rate = config.sample_rate().0 as f32;
    let samples = generate(sound, sample_rate);

    // Playback time plus a small margin for the device buffer.
    let duration_ms = (samples.len() as f64 / sample_rate as f64 * 1000.0) as u64 + 30;

    let format = config.sample_format();
    let config = config.into();
    let stream = match format {
        SampleFormat::F32 => build_stream::<f32>(&device, &config, samples)?,
        SampleFormat::I16 => build_stream::<i16>(&device, &config, samples)?,
        SampleFormat::U16 => build_stream::<u16>(&device, &config, samples)?,
        SampleFormat::I32 => build_stream::<i32>(&device, &config, samples)?,
        other => return Err(format!("unsupported output format {other}").into()),
    };
    stream.play()?;
    std::thread::sleep(std::time::Duration::from_millis(duration_ms));

    Ok(())
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Vec<f32>,
) -> SoundResult<cpal::Stream> {
    let channels = config.channels as usize;
    let mut samples = samples.into_iter();
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            for frame in data.chunks_mut(channels) {
                frame.fill(T::from_sample(samples.next().unwrap_or(0.0)));
            }
        },
        |e| warn!("sound stream error: {}", e),
        None,
    )?)
}

fn generate(sound: Sound, sample_rate: f32) -> Vec<f32> {
    match sound {
        Sound::RecordStart => tone_sweep(sample_rate, 600.0, 900.0, 0.12),
        Sound::RecordStop => tone_sweep(sample_rate, 900.0, 600.0, 0.12),
    }
}

/// Generate a sine sweep from `freq_start` to `freq_end` over `duration_secs`
/// with a short fade-in/out to avoid clicks.
fn tone_sweep(sample_rate: f32, freq_start: f32, freq_end: f32, duration_secs: f32) -> Vec<f32> {
    let n = (sample_rate * duration_secs) as usize;
    let fade = (sample_rate * 0.005) as usize; // 5ms fade
    let volume = 0.25_f32;

    let mut samples = Vec::with_capacity(n);
    let mut phase: f32 = 0.0;

    for i in 0..n {
        let t = i as f32 / n as f32;
        let freq = freq_start + (freq_end - freq_start) * t;

        phase += freq / sample_rate;
        let val = (phase * 2.0 * std::f32::consts::PI).sin() * volume;

        // Fade envelope
        let env = if i < fade {
            i as f32 / fade as f32
        } else if i > n - fade {
            (n - i) as f32 / fade as f32
        } else {
            1.0
        };

        samples.push(val * env);
    }

    samples
}
