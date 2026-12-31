use anyhow::Result;
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use std::path::Path;

/// Save audio samples as a WAV file.
///
/// Synchronous: history writes happen on the transcription worker thread, not
/// in an async context.
pub fn save_wav_file<P: AsRef<Path>>(file_path: P, samples: &[f32]) -> Result<()> {
    let spec = WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };

    let mut writer = WavWriter::create(file_path.as_ref(), spec)?;

    for sample in samples {
        let sample_i16 = (sample * i16::MAX as f32) as i16;
        writer.write_sample(sample_i16)?;
    }

    writer.finalize()?;
    log::debug!("Saved WAV file: {:?}", file_path.as_ref());
    Ok(())
}

/// Read a WAV file as 16 kHz mono, whatever its sample rate, channel count and
/// bit depth.
pub fn read_wav_file<P: AsRef<Path>>(file_path: P) -> Result<Vec<f32>> {
    let mut reader = WavReader::open(file_path)?;
    let spec = reader.spec();

    let samples: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        SampleFormat::Int => {
            // hound widens every integer format (8, 16, 24 and 32 bit) to i32.
            let full_scale = (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|sample| sample.map(|value| value as f32 / full_scale))
                .collect::<Result<_, _>>()?
        }
    };

    let channels = spec.channels.max(1) as usize;
    let mono: Vec<f32> = if channels == 1 {
        samples
    } else {
        samples
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    };

    if spec.sample_rate == 16_000 {
        return Ok(mono);
    }
    resample_to_16k(&mono, spec.sample_rate as usize)
}

fn resample_to_16k(samples: &[f32], in_rate: usize) -> Result<Vec<f32>> {
    use rubato::{FftFixedIn, Resampler};

    const CHUNK: usize = 1024;
    let mut resampler = FftFixedIn::<f32>::new(in_rate, 16_000, CHUNK, 1, 1)?;
    let mut out = Vec::with_capacity(samples.len() * 16_000 / in_rate + CHUNK);
    for chunk in samples.chunks(CHUNK) {
        let mut chunk = chunk.to_vec();
        chunk.resize(CHUNK, 0.0);
        out.extend_from_slice(&resampler.process(&[&chunk], None)?[0]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, channels: u16, rate: u32, bits: u16, samples: &[i32]) {
        let spec = WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: bits,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::create(path, spec).unwrap();
        for sample in samples {
            writer.write_sample(*sample).unwrap();
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn stereo_wav_is_mixed_down() {
        let dir = crate::test_util::TempDir::new("wav");
        let path = dir.join("stereo.wav");
        // Left at half scale, right silent.
        write(&path, 2, 16_000, 16, &[16_384, 0].repeat(1_600));
        let audio = read_wav_file(&path).unwrap();
        assert_eq!(audio.len(), 1_600, "one second must stay one second");
        assert!(audio.iter().all(|s| (s - 0.25).abs() < 1e-4));

        write(&path, 2, 48_000, 16, &[8_192, 8_192].repeat(48_000));
        let audio = read_wav_file(&path).unwrap();
        assert!((audio.len() as i64 - 16_000).abs() < 1_024);
    }

    #[test]
    fn every_bit_depth_has_the_same_scale() {
        let dir = crate::test_util::TempDir::new("wav-bits");
        for bits in [8u16, 16, 24, 32] {
            let path = dir.join(format!("{bits}.wav"));
            let half = 1 << (bits - 2);
            write(&path, 1, 16_000, bits, &[half; 100]);
            let audio = read_wav_file(&path).unwrap();
            assert!((audio[50] - 0.5).abs() < 0.01, "{bits} bit: {}", audio[50]);
        }
    }
}
