//! Pure-Rust microphone capture controller built on `cpal 0.18.2` (`#![forbid(unsafe_code)]`).
//!
//! Opens the OS microphone stream strictly on demand and drops the stream immediately when voice
//! switches to `Off` or the application exits, so the OS microphone indicator turns off cleanly.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use cpal::SampleFormat;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use tokio::sync::mpsc as tokio_mpsc;
use zeroize::Zeroizing;

use crate::voice::vad::{VadConfig, VoiceActivityDetector};

/// Discovered host audio input/output device display names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioDeviceList {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

/// Events emitted from the audio capture thread to the core runtime.
#[derive(Debug)]
pub enum VoiceCaptureEvent {
    /// A bounded (`<= 20s`) 16 kHz mono PCM16 utterance closed by VAD or Push-to-Talk release.
    Utterance(Zeroizing<Vec<i16>>),
    /// Sustained speech onset detected during TTS playback while Headphone Barge-In is enabled.
    BargeIn,
    /// Throttled normalized RMS level (`0.0..=1.0`) for UI waveform visualization.
    Level(f32),
    /// Device open/stream failure (human-readable, redacted of sensitive paths).
    Error(String),
}

enum CaptureCommand {
    Start {
        device_name: Option<String>,
        vad_cfg: VadConfig,
        muted_for_tts: bool,
        barge_in: bool,
    },
    Stop,
    ForceFlush,
    UpdateVad(VadConfig),
    SetMutedForTts(bool),
    SetBargeIn(bool),
    Shutdown,
}

struct CallbackState {
    vad: VoiceActivityDetector,
    muted_for_tts: bool,
    barge_in: bool,
    last_level_sent: Instant,
    level_bits: Arc<AtomicU32>,
    event_tx: tokio_mpsc::Sender<VoiceCaptureEvent>,
}

impl CallbackState {
    fn feed_f32(&mut self, samples: &[f32]) {
        if self.muted_for_tts && !self.barge_in {
            self.vad.reset_utterance();
            self.publish_level(0.0);
            return;
        }

        let step = self.vad.push_interleaved_f32(samples);
        self.publish_level(step.level);

        if self.muted_for_tts {
            // Headphone Barge-In mode: interrupt active TTS on sustained speech onset, then
            // unmute capture so the user's interrupting utterance continues seamlessly.
            if step.speech_started {
                self.muted_for_tts = false;
                let _ = self.event_tx.try_send(VoiceCaptureEvent::BargeIn);
            }
            return;
        }

        if let Some(utterance) = step.completed_utterance {
            let _ = self
                .event_tx
                .try_send(VoiceCaptureEvent::Utterance(utterance));
        }
    }

    fn publish_level(&mut self, level: f32) {
        let clamped = level.clamp(0.0, 1.0);
        self.level_bits.store(clamped.to_bits(), Ordering::Relaxed);
        if self.last_level_sent.elapsed() >= Duration::from_millis(65) {
            self.last_level_sent = Instant::now();
            let _ = self.event_tx.try_send(VoiceCaptureEvent::Level(clamped));
        }
    }
}

/// Enumerates available audio input and output device names using the system default `cpal` host.
pub fn enumerate_audio_devices() -> AudioDeviceList {
    let host = cpal::default_host();
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();

    if let Ok(devs) = host.input_devices() {
        for dev in devs {
            if let Ok(desc) = dev.description() {
                let name = desc.name().to_owned();
                if !name.is_empty() && !inputs.contains(&name) {
                    inputs.push(name);
                }
            }
        }
    }

    if let Ok(devs) = host.output_devices() {
        for dev in devs {
            if let Ok(desc) = dev.description() {
                let name = desc.name().to_owned();
                if !name.is_empty() && !outputs.contains(&name) {
                    outputs.push(name);
                }
            }
        }
    }

    AudioDeviceList { inputs, outputs }
}

/// Thread-safe handle controlling the dedicated `cpal` microphone capture worker thread.
pub struct VoiceCaptureController {
    cmd_tx: mpsc::Sender<CaptureCommand>,
    level_bits: Arc<AtomicU32>,
}

impl VoiceCaptureController {
    pub fn spawn(event_tx: tokio_mpsc::Sender<VoiceCaptureEvent>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<CaptureCommand>();
        let level_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let level_bits_worker = Arc::clone(&level_bits);

        let _ = std::thread::Builder::new()
            .name("ncx-voice-capture".to_owned())
            .spawn(move || capture_worker_loop(cmd_rx, event_tx, level_bits_worker));

        Self { cmd_tx, level_bits }
    }

    /// Starts (or restarts) OS microphone capture on the requested device (or system default).
    pub fn start(
        &self,
        device_name: Option<String>,
        vad_cfg: VadConfig,
        muted_for_tts: bool,
        barge_in: bool,
    ) {
        let _ = self.cmd_tx.send(CaptureCommand::Start {
            device_name,
            vad_cfg,
            muted_for_tts,
            barge_in,
        });
    }

    /// Stops microphone capture and immediately drops the OS audio stream handle.
    pub fn stop(&self) {
        self.level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        let _ = self.cmd_tx.send(CaptureCommand::Stop);
    }

    /// Forces VAD flush (used when Push-to-Talk is released).
    pub fn force_flush(&self) {
        let _ = self.cmd_tx.send(CaptureCommand::ForceFlush);
    }

    /// Updates VAD thresholds dynamically without reopening the microphone stream.
    pub fn update_vad(&self, cfg: VadConfig) {
        let _ = self.cmd_tx.send(CaptureCommand::UpdateVad(cfg));
    }

    /// Enables or disables the half-duplex echo guard while TTS is speaking.
    pub fn set_muted_for_tts(&self, muted: bool) {
        let _ = self.cmd_tx.send(CaptureCommand::SetMutedForTts(muted));
    }

    /// Updates opt-in Headphone Barge-In mode.
    pub fn set_barge_in(&self, enabled: bool) {
        let _ = self.cmd_tx.send(CaptureCommand::SetBargeIn(enabled));
    }

    /// Reads the latest normalized microphone RMS level (`0.0..=1.0`).
    pub fn current_level(&self) -> f32 {
        f32::from_bits(self.level_bits.load(Ordering::Relaxed))
    }

    /// Cleanly stops any active microphone stream and terminates the worker thread.
    pub fn shutdown(&self) {
        self.level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        let _ = self.cmd_tx.send(CaptureCommand::Shutdown);
    }
}

impl Drop for VoiceCaptureController {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(CaptureCommand::Shutdown);
    }
}

fn capture_worker_loop(
    cmd_rx: mpsc::Receiver<CaptureCommand>,
    event_tx: tokio_mpsc::Sender<VoiceCaptureEvent>,
    level_bits: Arc<AtomicU32>,
) {
    let mut active_stream: Option<cpal::Stream> = None;
    let mut shared_state: Option<Arc<Mutex<CallbackState>>> = None;

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            CaptureCommand::Start {
                device_name,
                vad_cfg,
                muted_for_tts,
                barge_in,
            } => {
                // Drop any prior stream before opening a new one.
                active_stream = None;
                shared_state = None;

                match open_input_stream(
                    device_name.as_deref(),
                    vad_cfg,
                    muted_for_tts,
                    barge_in,
                    event_tx.clone(),
                    Arc::clone(&level_bits),
                ) {
                    Ok((stream, state)) => {
                        active_stream = Some(stream);
                        shared_state = Some(state);
                    }
                    Err(err) => {
                        level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                        let _ = event_tx.try_send(VoiceCaptureEvent::Error(err));
                    }
                }
            }
            CaptureCommand::Stop => {
                active_stream = None;
                shared_state = None;
                level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                let _ = event_tx.try_send(VoiceCaptureEvent::Level(0.0));
            }
            CaptureCommand::ForceFlush => {
                if let Some(state) = shared_state.as_ref()
                    && let Ok(mut guard) = state.lock()
                    && let Some(utt) = guard.vad.force_flush()
                {
                    let _ = guard.event_tx.try_send(VoiceCaptureEvent::Utterance(utt));
                }
            }
            CaptureCommand::UpdateVad(cfg) => {
                if let Some(state) = shared_state.as_ref()
                    && let Ok(mut guard) = state.lock()
                {
                    guard.vad.update_config(cfg);
                }
            }
            CaptureCommand::SetMutedForTts(muted) => {
                if let Some(state) = shared_state.as_ref()
                    && let Ok(mut guard) = state.lock()
                {
                    guard.muted_for_tts = muted;
                    if muted && !guard.barge_in {
                        guard.vad.reset_utterance();
                    }
                }
            }
            CaptureCommand::SetBargeIn(enabled) => {
                if let Some(state) = shared_state.as_ref()
                    && let Ok(mut guard) = state.lock()
                {
                    guard.barge_in = enabled;
                }
            }
            CaptureCommand::Shutdown => {
                drop(active_stream.take());
                drop(shared_state.take());
                break;
            }
        }
    }

    drop(active_stream);
}

fn open_input_stream(
    preferred_device: Option<&str>,
    vad_cfg: VadConfig,
    muted_for_tts: bool,
    barge_in: bool,
    event_tx: tokio_mpsc::Sender<VoiceCaptureEvent>,
    level_bits: Arc<AtomicU32>,
) -> Result<(cpal::Stream, Arc<Mutex<CallbackState>>), String> {
    let host = cpal::default_host();

    let device = if let Some(wanted) = preferred_device.filter(|s| !s.trim().is_empty()) {
        host.input_devices()
            .ok()
            .and_then(|mut iter| {
                iter.find(|d| {
                    d.description()
                        .map(|desc| desc.name() == wanted)
                        .unwrap_or(false)
                })
            })
            .or_else(|| host.default_input_device())
    } else {
        host.default_input_device()
    }
    .ok_or_else(|| {
        "No microphone input device detected. Connect a microphone and refresh audio devices in Settings -> Voice & Audio.".to_owned()
    })?;

    let supported_cfg = device
        .default_input_config()
        .map_err(|e| format!("Failed to query microphone audio format: {e}"))?;

    let sample_rate = supported_cfg.sample_rate();
    let channels = usize::from(supported_cfg.channels()).max(1);
    let sample_format = supported_cfg.sample_format();
    let stream_cfg: cpal::StreamConfig = supported_cfg.into();

    let state = Arc::new(Mutex::new(CallbackState {
        vad: VoiceActivityDetector::new(sample_rate, channels, vad_cfg),
        muted_for_tts,
        barge_in,
        last_level_sent: Instant::now(),
        level_bits,
        event_tx: event_tx.clone(),
    }));

    let err_tx = event_tx;
    let err_fn = move |err| {
        let _ = err_tx.try_send(VoiceCaptureEvent::Error(format!(
            "Microphone stream error: {err}"
        )));
    };

    let state_cb = Arc::clone(&state);
    let stream = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            stream_cfg,
            move |data: &[f32], _| {
                if let Ok(mut guard) = state_cb.lock() {
                    guard.feed_f32(data);
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            stream_cfg,
            move |data: &[i16], _| {
                let converted: Vec<f32> = data.iter().map(|&s| f32::from(s) / 32768.0).collect();
                if let Ok(mut guard) = state_cb.lock() {
                    guard.feed_f32(&converted);
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            stream_cfg,
            move |data: &[u16], _| {
                let converted: Vec<f32> = data
                    .iter()
                    .map(|&s| (f32::from(s) - 32768.0) / 32768.0)
                    .collect();
                if let Ok(mut guard) = state_cb.lock() {
                    guard.feed_f32(&converted);
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            stream_cfg,
            move |data: &[i32], _| {
                let converted: Vec<f32> = data
                    .iter()
                    .map(|&s| (s as f64 / 2_147_483_648.0) as f32)
                    .collect();
                if let Ok(mut guard) = state_cb.lock() {
                    guard.feed_f32(&converted);
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::F64 => device.build_input_stream(
            stream_cfg,
            move |data: &[f64], _| {
                let converted: Vec<f32> = data.iter().map(|&s| s as f32).collect();
                if let Ok(mut guard) = state_cb.lock() {
                    guard.feed_f32(&converted);
                }
            },
            err_fn,
            None,
        ),
        other => {
            return Err(format!("Unsupported microphone sample format: {other:?}"));
        }
    }
    .map_err(|e| format!("Failed to open microphone input stream: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("Failed to start microphone capture: {e}"))?;

    Ok((stream, state))
}
