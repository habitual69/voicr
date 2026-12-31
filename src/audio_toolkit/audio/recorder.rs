use std::{
    collections::VecDeque,
    io::Error,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, Sample, SizedSample,
};

use crate::audio_toolkit::{
    audio::FrameResampler,
    constants,
    vad::{self, VadFrame},
    VoiceActivityDetector,
};
use crate::sync::LockExt;

/// Keep the last 300 ms (10 × 30 ms frames) of idle audio. When recording
/// starts, these frames are prepended so the first phonemes are not lost while
/// the hotkey signal travels to the recorder.
const PRE_ROLL_FRAMES: usize = 10;

/// How often the consumer looks for commands when no audio arrives.
const COMMAND_POLL: Duration = Duration::from_millis(50);

/// A live input stream delivers audio continuously, silence included. After
/// this long without any, treat it as dead even if the driver reported nothing.
const STALL_LIMIT: Duration = Duration::from_secs(3);

/// Upper bound on waiting for the consumer thread, so a caller holding a lock
/// can never be stuck on a misbehaving audio driver.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

enum Cmd {
    Start,
    Stop(mpsc::Sender<Vec<f32>>),
    /// Copy of the samples captured so far (used by mid-speech language ID).
    Snapshot(mpsc::Sender<Vec<f32>>),
    Shutdown,
}

pub struct AudioRecorder {
    device: Option<Device>,
    cmd_tx: Option<mpsc::Sender<Cmd>>,
    worker_handle: Option<std::thread::JoinHandle<()>>,
    vad: Option<Arc<Mutex<Box<dyn vad::VoiceActivityDetector>>>>,
    /// Set by the consumer thread once VAD has observed speech end and the
    /// hangover window has elapsed. Used by `--auto-stop`.
    speech_ended: Arc<AtomicBool>,
    /// Set once the stream has failed (device unplugged, driver error). The
    /// recorder cannot recover from that; the owner has to open a new one.
    stream_failed: Arc<AtomicBool>,
}

impl AudioRecorder {
    pub fn new() -> Result<Self, Box<dyn std::error::Error>> {
        Ok(AudioRecorder {
            device: None,
            cmd_tx: None,
            worker_handle: None,
            vad: None,
            speech_ended: Arc::new(AtomicBool::new(false)),
            stream_failed: Arc::new(AtomicBool::new(false)),
        })
    }

    /// False once the microphone stream has died. Audio captured before that is
    /// still returned by `stop`, but a new take needs a new recorder.
    pub fn is_healthy(&self) -> bool {
        self.cmd_tx.is_some() && !self.stream_failed.load(Ordering::Relaxed)
    }

    /// True once speech was detected and then ended (VAD hangover elapsed).
    /// Always false when no VAD is attached.
    pub fn speech_ended(&self) -> bool {
        self.speech_ended.load(Ordering::Relaxed)
    }

    /// Name of the input device this recorder is attached to, if known.
    /// Used to notice when the configured microphone changes while the
    /// recorder is being kept warm between takes.
    pub fn device_name(&self) -> Option<String> {
        self.device.as_ref().and_then(|d| d.name().ok())
    }

    pub fn with_vad(mut self, vad: Box<dyn VoiceActivityDetector>) -> Self {
        self.vad = Some(Arc::new(Mutex::new(vad)));
        self
    }

    pub fn open(&mut self, device: Option<Device>) -> Result<(), Box<dyn std::error::Error>> {
        if self.worker_handle.is_some() {
            return Ok(());
        }

        let (sample_tx, sample_rx) = mpsc::channel::<Vec<f32>>();
        let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let host = crate::audio_toolkit::get_cpal_host();
        let device = match device {
            Some(dev) => dev,
            None => host
                .default_input_device()
                .ok_or_else(|| Error::new(std::io::ErrorKind::NotFound, "No input device found"))?,
        };

        let thread_device = device.clone();
        let vad = self.vad.clone();
        let speech_ended = self.speech_ended.clone();
        self.stream_failed.store(false, Ordering::Relaxed);
        let stream_failed = self.stream_failed.clone();

        let worker = std::thread::spawn(move || {
            let init_result = (|| -> Result<(cpal::Stream, u32), String> {
                let config = AudioRecorder::get_preferred_config(&thread_device)
                    .map_err(|e| format!("Failed to fetch preferred config: {e}"))?;

                let sample_rate = config.sample_rate().0;
                let channels = config.channels() as usize;

                log::info!(
                    "Using device: {:?}\nSample rate: {}\nChannels: {}\nFormat: {:?}",
                    thread_device.name(),
                    sample_rate,
                    channels,
                    config.sample_format()
                );

                let stream = match config.sample_format() {
                    cpal::SampleFormat::U8 => AudioRecorder::build_stream::<u8>(
                        &thread_device,
                        &config,
                        sample_tx,
                        channels,
                        stream_failed.clone(),
                    )
                    .map_err(|e| format!("Failed to build input stream: {e}"))?,
                    cpal::SampleFormat::I8 => AudioRecorder::build_stream::<i8>(
                        &thread_device,
                        &config,
                        sample_tx,
                        channels,
                        stream_failed.clone(),
                    )
                    .map_err(|e| format!("Failed to build input stream: {e}"))?,
                    cpal::SampleFormat::I16 => AudioRecorder::build_stream::<i16>(
                        &thread_device,
                        &config,
                        sample_tx,
                        channels,
                        stream_failed.clone(),
                    )
                    .map_err(|e| format!("Failed to build input stream: {e}"))?,
                    cpal::SampleFormat::I32 => AudioRecorder::build_stream::<i32>(
                        &thread_device,
                        &config,
                        sample_tx,
                        channels,
                        stream_failed.clone(),
                    )
                    .map_err(|e| format!("Failed to build input stream: {e}"))?,
                    cpal::SampleFormat::F32 => AudioRecorder::build_stream::<f32>(
                        &thread_device,
                        &config,
                        sample_tx,
                        channels,
                        stream_failed.clone(),
                    )
                    .map_err(|e| format!("Failed to build input stream: {e}"))?,
                    sample_format => {
                        return Err(format!("Unsupported sample format: {sample_format:?}"));
                    }
                };

                stream
                    .play()
                    .map_err(|e| format!("Failed to start microphone stream: {e}"))?;

                Ok((stream, sample_rate))
            })();

            match init_result {
                Ok((stream, sample_rate)) => {
                    let _ = init_tx.send(Ok(()));
                    run_consumer(
                        sample_rate,
                        vad,
                        speech_ended,
                        stream_failed,
                        stream,
                        sample_rx,
                        cmd_rx,
                    );
                }
                Err(error_message) => {
                    log::error!("{error_message}");
                    let _ = init_tx.send(Err(error_message));
                }
            }
        });

        match init_rx.recv() {
            Ok(Ok(())) => {
                self.device = Some(device);
                self.cmd_tx = Some(cmd_tx);
                self.worker_handle = Some(worker);
                Ok(())
            }
            Ok(Err(error_message)) => {
                let _ = worker.join();
                let kind = if error_message.to_lowercase().contains("permission denied")
                    || error_message.to_lowercase().contains("access is denied")
                {
                    std::io::ErrorKind::PermissionDenied
                } else {
                    std::io::ErrorKind::Other
                };
                Err(Box::new(Error::new(kind, error_message)))
            }
            Err(recv_error) => {
                let _ = worker.join();
                Err(Box::new(Error::other(format!(
                    "Failed to initialize microphone worker: {recv_error}"
                ))))
            }
        }
    }

    fn send(&self, cmd: Cmd) -> Result<(), Box<dyn std::error::Error>> {
        let tx = self
            .cmd_tx
            .as_ref()
            .ok_or_else(|| Error::other("Microphone is not open"))?;
        tx.send(cmd)
            .map_err(|_| Error::other("Microphone worker has stopped"))?;
        Ok(())
    }

    pub fn start(&self) -> Result<(), Box<dyn std::error::Error>> {
        if self.cmd_tx.is_some() && !self.is_healthy() {
            return Err(Error::other("Microphone was disconnected").into());
        }
        self.send(Cmd::Start)
    }

    pub fn stop(&self) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
        let (resp_tx, resp_rx) = mpsc::channel();
        self.send(Cmd::Stop(resp_tx))?;
        Ok(resp_rx.recv_timeout(REPLY_TIMEOUT)?)
    }

    /// Clone of the audio captured since `start` was called. Safe to call while
    /// recording; used by the mid-speech language detector.
    pub fn snapshot(&self) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
        let (resp_tx, resp_rx) = mpsc::channel();
        self.send(Cmd::Snapshot(resp_tx))?;
        Ok(resp_rx.recv_timeout(REPLY_TIMEOUT)?)
    }

    pub fn close(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.send(Cmd::Shutdown);
        }
        if let Some(h) = self.worker_handle.take() {
            let _ = h.join();
        }
        self.device = None;
        Ok(())
    }

    fn build_stream<T>(
        device: &cpal::Device,
        config: &cpal::SupportedStreamConfig,
        sample_tx: mpsc::Sender<Vec<f32>>,
        channels: usize,
        stream_failed: Arc<AtomicBool>,
    ) -> Result<cpal::Stream, cpal::BuildStreamError>
    where
        T: Sample + SizedSample + Send + 'static,
        f32: cpal::FromSample<T>,
    {
        let mut output_buffer = Vec::new();

        let stream_cb = move |data: &[T], _: &cpal::InputCallbackInfo| {
            output_buffer.clear();

            if channels == 1 {
                output_buffer.extend(data.iter().map(|&sample| sample.to_sample::<f32>()));
            } else {
                let frame_count = data.len() / channels;
                output_buffer.reserve(frame_count);

                for frame in data.chunks_exact(channels) {
                    let mono_sample = frame
                        .iter()
                        .map(|&sample| sample.to_sample::<f32>())
                        .sum::<f32>()
                        / channels as f32;
                    output_buffer.push(mono_sample);
                }
            }

            // Fails only while the consumer is shutting the stream down.
            let _ = sample_tx.send(output_buffer.clone());
        };

        device.build_input_stream(
            &config.clone().into(),
            stream_cb,
            move |err| {
                // ALSA repeats the same error in a tight loop until the stream
                // is dropped; log it once.
                if !stream_failed.swap(true, Ordering::Relaxed) {
                    log::error!("Microphone stream failed: {}", err);
                }
            },
            None,
        )
    }

    fn get_preferred_config(
        device: &cpal::Device,
    ) -> Result<cpal::SupportedStreamConfig, Box<dyn std::error::Error>> {
        let supported_configs = device.supported_input_configs()?;
        let mut best_config: Option<cpal::SupportedStreamConfigRange> = None;

        for config_range in supported_configs {
            if config_range.min_sample_rate().0 <= constants::WHISPER_SAMPLE_RATE
                && config_range.max_sample_rate().0 >= constants::WHISPER_SAMPLE_RATE
            {
                match best_config {
                    None => best_config = Some(config_range),
                    Some(ref current) => {
                        let score = |fmt: cpal::SampleFormat| match fmt {
                            cpal::SampleFormat::F32 => 4,
                            cpal::SampleFormat::I16 => 3,
                            cpal::SampleFormat::I32 => 2,
                            _ => 1,
                        };

                        if score(config_range.sample_format()) > score(current.sample_format()) {
                            best_config = Some(config_range);
                        }
                    }
                }
            }
        }

        if let Some(config) = best_config {
            return Ok(config.with_sample_rate(cpal::SampleRate(constants::WHISPER_SAMPLE_RATE)));
        }

        Ok(device.default_input_config()?)
    }
}

/// Turns the raw stream into 30 ms frames and serves commands until `Shutdown`.
///
/// Owns `stream` (generic so tests can run without a sound card) and drops it as
/// soon as it fails, but keeps answering commands afterwards: a take that was in
/// progress when the microphone vanished can still be stopped and transcribed.
fn run_consumer<S>(
    in_sample_rate: u32,
    vad: Option<Arc<Mutex<Box<dyn vad::VoiceActivityDetector>>>>,
    speech_ended: Arc<AtomicBool>,
    stream_failed: Arc<AtomicBool>,
    stream: S,
    sample_rx: mpsc::Receiver<Vec<f32>>,
    cmd_rx: mpsc::Receiver<Cmd>,
) {
    let mut frame_resampler = FrameResampler::new(
        in_sample_rate as usize,
        constants::WHISPER_SAMPLE_RATE as usize,
        Duration::from_millis(30),
    );

    let mut processed_samples = Vec::<f32>::new();
    let mut recording = false;
    let mut saw_speech = false;
    let mut pre_roll: VecDeque<Vec<f32>> = VecDeque::with_capacity(PRE_ROLL_FRAMES + 1);

    fn handle_frame(
        samples: &[f32],
        recording: bool,
        vad: &Option<Arc<Mutex<Box<dyn vad::VoiceActivityDetector>>>>,
        saw_speech: &mut bool,
        speech_ended: &AtomicBool,
        pre_roll: &mut VecDeque<Vec<f32>>,
        out_buf: &mut Vec<f32>,
    ) {
        if !recording {
            // Keep a rolling pre-roll of idle audio. When the hotkey is pressed,
            // the first speech happens before `Cmd::Start` reaches this thread;
            // prepending these frames prevents clipped words.
            pre_roll.push_back(samples.to_vec());
            while pre_roll.len() > PRE_ROLL_FRAMES {
                pre_roll.pop_front();
            }
            return;
        }

        if let Some(vad_arc) = vad {
            let mut det = vad_arc.locked();
            match det.push_frame(samples).unwrap_or(VadFrame::Speech(samples)) {
                VadFrame::Speech(buf) => {
                    *saw_speech = true;
                    out_buf.extend_from_slice(buf);
                }
                VadFrame::Noise => {
                    // The hangover window has elapsed: report speech end so the
                    // caller can stop on silence (`--auto-stop`).
                    if *saw_speech {
                        speech_ended.store(true, Ordering::Relaxed);
                    }
                }
            }
        } else {
            out_buf.extend_from_slice(samples);
        }
    }

    let mut stream = Some(stream);
    let mut last_audio = Instant::now();

    loop {
        // With a live stream, audio paces the loop. Without one, wait on the
        // commands instead.
        let mut next_cmd = None;
        if stream.is_some() {
            match sample_rx.recv_timeout(COMMAND_POLL) {
                Ok(raw) => {
                    last_audio = Instant::now();
                    frame_resampler.push(&raw, &mut |frame: &[f32]| {
                        handle_frame(
                            frame,
                            recording,
                            &vad,
                            &mut saw_speech,
                            &speech_ended,
                            &mut pre_roll,
                            &mut processed_samples,
                        )
                    });
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if last_audio.elapsed() > STALL_LIMIT
                        && !stream_failed.swap(true, Ordering::Relaxed)
                    {
                        log::error!("Microphone stopped delivering audio");
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    stream_failed.store(true, Ordering::Relaxed);
                }
            }
            if stream_failed.load(Ordering::Relaxed) {
                stream = None;
            }
        } else {
            match cmd_rx.recv() {
                Ok(cmd) => next_cmd = Some(cmd),
                Err(_) => return,
            }
        }

        while let Some(cmd) = next_cmd.take().or_else(|| cmd_rx.try_recv().ok()) {
            match cmd {
                Cmd::Start => {
                    processed_samples.clear();
                    // Include the audio captured just before the Start command.
                    for frame in pre_roll.drain(..) {
                        processed_samples.extend_from_slice(&frame);
                    }
                    recording = true;
                    saw_speech = false;
                    speech_ended.store(false, Ordering::Relaxed);
                    if let Some(v) = &vad {
                        v.locked().reset();
                    }
                }
                Cmd::Stop(reply_tx) => {
                    // Keep capturing for a short tail after the release
                    // signal so the last phoneme is not clipped by event
                    // latency between the hotkey and the daemon.
                    let tail_deadline = Instant::now() + Duration::from_millis(120);
                    while Instant::now() < tail_deadline {
                        match sample_rx.recv_timeout(Duration::from_millis(10)) {
                            Ok(samples) => {
                                last_audio = Instant::now();
                                frame_resampler.push(&samples, &mut |frame: &[f32]| {
                                    handle_frame(
                                        frame,
                                        true,
                                        &vad,
                                        &mut saw_speech,
                                        &speech_ended,
                                        &mut pre_roll,
                                        &mut processed_samples,
                                    )
                                });
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }

                    recording = false;

                    while let Ok(remaining) = sample_rx.try_recv() {
                        frame_resampler.push(&remaining, &mut |frame: &[f32]| {
                            handle_frame(
                                frame,
                                true,
                                &vad,
                                &mut saw_speech,
                                &speech_ended,
                                &mut pre_roll,
                                &mut processed_samples,
                            )
                        });
                    }

                    frame_resampler.finish(&mut |frame: &[f32]| {
                        handle_frame(
                            frame,
                            true,
                            &vad,
                            &mut saw_speech,
                            &speech_ended,
                            &mut pre_roll,
                            &mut processed_samples,
                        )
                    });

                    pre_roll.clear();
                    let _ = reply_tx.send(std::mem::take(&mut processed_samples));
                }
                Cmd::Snapshot(reply_tx) => {
                    let _ = reply_tx.send(processed_samples.clone());
                }
                Cmd::Shutdown => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rig {
        samples: Option<mpsc::Sender<Vec<f32>>>,
        recorder: AudioRecorder,
        stream_alive: std::sync::Weak<()>,
    }

    /// A recorder whose "stream" is a channel the test feeds.
    fn rig() -> Rig {
        let (sample_tx, sample_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let mut recorder = AudioRecorder::new().unwrap();
        let stream = Arc::new(());
        let stream_alive = Arc::downgrade(&stream);
        let speech_ended = recorder.speech_ended.clone();
        let failed = recorder.stream_failed.clone();
        recorder.cmd_tx = Some(cmd_tx);
        recorder.worker_handle = Some(std::thread::spawn(move || {
            run_consumer(
                16_000,
                None,
                speech_ended,
                failed,
                stream,
                sample_rx,
                cmd_rx,
            )
        }));
        Rig {
            samples: Some(sample_tx),
            recorder,
            stream_alive,
        }
    }

    fn wait_until(what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn captures_audio_between_start_and_stop() {
        let rig = rig();
        rig.recorder.start().unwrap();
        // Commands are served even though no audio has arrived yet.
        assert!(rig.recorder.snapshot().unwrap().is_empty());
        let tx = rig.samples.as_ref().unwrap();
        tx.send(vec![0.5; 4_800]).unwrap();
        let audio = rig.recorder.stop().unwrap();
        assert_eq!(audio.iter().filter(|s| **s == 0.5).count(), 4_800);
        assert!(rig.recorder.is_healthy());
    }

    #[test]
    fn stop_returns_when_the_stream_reports_an_error_but_stays_open() {
        // ALSA after an unplug: errors, no audio, sender still alive.
        let rig = rig();
        rig.recorder.start().unwrap();
        assert!(rig.recorder.snapshot().unwrap().is_empty());
        rig.samples.as_ref().unwrap().send(vec![0.5; 480]).unwrap();
        wait_until("audio", || !rig.recorder.snapshot().unwrap().is_empty());

        rig.recorder.stream_failed.store(true, Ordering::Relaxed);
        wait_until("stream drop", || rig.stream_alive.upgrade().is_none());

        assert_eq!(rig.recorder.stop().unwrap().len(), 480);
        assert!(!rig.recorder.is_healthy());
        assert!(rig.recorder.start().is_err());
    }

    #[test]
    fn stop_and_close_return_when_the_stream_thread_exits() {
        // WASAPI after an unplug: the sender is dropped.
        let mut rig = rig();
        rig.recorder.start().unwrap();
        assert!(rig.recorder.snapshot().unwrap().is_empty());
        rig.samples.as_ref().unwrap().send(vec![0.5; 480]).unwrap();
        rig.samples = None;
        wait_until("failure", || !rig.recorder.is_healthy());

        assert_eq!(rig.recorder.stop().unwrap().len(), 480);
        rig.recorder.close().unwrap();
        assert!(rig.recorder.stop().is_err());
    }

    #[test]
    fn a_silently_stalled_stream_is_reported() {
        let rig = rig();
        wait_until("stall detection", || !rig.recorder.is_healthy());
        assert!(rig.stream_alive.upgrade().is_none() || rig.recorder.start().is_err());
    }

    #[test]
    fn a_closed_recorder_errors_instead_of_blocking() {
        let recorder = AudioRecorder::new().unwrap();
        assert!(recorder.start().is_err());
        assert!(recorder.stop().is_err());
        assert!(recorder.snapshot().is_err());
    }
}
