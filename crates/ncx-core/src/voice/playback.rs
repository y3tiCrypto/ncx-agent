//! Pure-Rust audio playback queue and chime synthesizer built on `rodio 0.23.0` (`#![forbid(unsafe_code)]`).
//!
//! Plays ordered WAV/MP3 chunks from NCX Neural TTS seamlessly with `< 10 ms` instant stop,
//! plus pure-Rust synthesized harmonic chimes (`Wake`, `Sleep`, `Enrolled`, `ApprovalAlert`).

use std::f32::consts::PI;
use std::io::Cursor;
use std::num::NonZero;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait};
use tokio::sync::mpsc as tokio_mpsc;

/// Pure-Rust synthesized feedback chimes (zero bundled audio assets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChimeKind {
    /// Crisp rising futuristic two-note arpeggio when Jarvis wakes up.
    Wake,
    /// Warm descending two-note tone when returning to Standby/Off.
    Sleep,
    /// Bright three-note confirmation chord when wake-word enrollment completes.
    Enrolled,
    /// Calm double-pulse alert when an on-screen approval card requires user review.
    ApprovalAlert,
}

/// Events emitted by the playback worker thread to the core runtime.
#[derive(Debug)]
pub enum PlaybackEvent {
    /// All queued audio chunks and chimes have finished playing.
    Drained,
    /// Audio device open or decode error.
    Error(String),
}

enum PlaybackCommand {
    PlayAudio {
        bytes: Vec<u8>,
        output_device: Option<String>,
        notify_drain: bool,
    },
    PlayChime {
        kind: ChimeKind,
        output_device: Option<String>,
        notify_drain: bool,
    },
    Stop,
    Shutdown,
}

/// Synthesizes a smooth pure-Rust mono PCM (`f32`) audio chime at `sample_rate` Hz.
pub fn synth_chime_samples(kind: ChimeKind, sample_rate: u32) -> Vec<f32> {
    let notes: &[(f32, f32, f32)] = match kind {
        // (freq_hz, duration_ms, gain)
        ChimeKind::Wake => &[(587.33, 85.0, 0.18), (880.00, 125.0, 0.20)],
        ChimeKind::Sleep => &[(659.25, 90.0, 0.15), (440.00, 130.0, 0.16)],
        ChimeKind::Enrolled => &[
            (523.25, 80.0, 0.16),
            (659.25, 80.0, 0.18),
            (783.99, 130.0, 0.20),
        ],
        ChimeKind::ApprovalAlert => &[(740.00, 75.0, 0.16), (0.0, 45.0, 0.0), (740.00, 95.0, 0.18)],
    };

    let mut out = Vec::new();
    for &(freq, dur_ms, gain) in notes {
        let count = ((f32::from(dur_ms as u16) / 1000.0) * sample_rate as f32) as usize;
        for i in 0..count {
            if freq <= 0.0 {
                out.push(0.0);
                continue;
            }
            let t = i as f32 / sample_rate as f32;
            let frac = i as f32 / count.max(1) as f32;
            // Smooth attack & decay envelope prevents speaker pops/clicks.
            let attack = (frac / 0.12).min(1.0);
            let decay = ((1.0 - frac) / 0.35).min(1.0);
            let env = (attack * decay).powf(0.8);
            let fundamental = (2.0 * PI * freq * t).sin();
            let harmonic = 0.28 * (2.0 * PI * freq * 2.0 * t).sin();
            out.push((fundamental + harmonic) * env * gain);
        }
    }
    out
}

/// Thread-safe handle controlling the dedicated `rodio 0.23.0` playback queue worker thread.
pub struct VoicePlaybackController {
    cmd_tx: mpsc::Sender<PlaybackCommand>,
    is_playing: Arc<AtomicBool>,
}

impl VoicePlaybackController {
    pub fn spawn(event_tx: tokio_mpsc::Sender<PlaybackEvent>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<PlaybackCommand>();
        let is_playing = Arc::new(AtomicBool::new(false));
        let is_playing_worker = Arc::clone(&is_playing);

        let _ = std::thread::Builder::new()
            .name("ncx-voice-playback".to_owned())
            .spawn(move || playback_worker_loop(cmd_rx, event_tx, is_playing_worker));

        Self { cmd_tx, is_playing }
    }

    /// Appends an encoded WAV or MP3 buffer to the ordered playback queue.
    pub fn enqueue_audio(&self, bytes: Vec<u8>, output_device: Option<String>, notify_drain: bool) {
        self.is_playing.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(PlaybackCommand::PlayAudio {
            bytes,
            output_device,
            notify_drain,
        });
    }

    /// Appends a pure-Rust synthesized chime to the playback queue.
    pub fn play_chime(&self, kind: ChimeKind, output_device: Option<String>, notify_drain: bool) {
        self.is_playing.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(PlaybackCommand::PlayChime {
            kind,
            output_device,
            notify_drain,
        });
    }

    /// Immediately silences active playback and clears any queued chunks (`< 10 ms`).
    pub fn stop_immediately(&self) {
        self.is_playing.store(false, Ordering::Release);
        let _ = self.cmd_tx.send(PlaybackCommand::Stop);
    }

    /// Returns true while audio is actively playing or queued.
    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::Acquire)
    }

    /// Stops playback and tears down the audio output device cleanly.
    pub fn shutdown(&self) {
        self.is_playing.store(false, Ordering::Release);
        let _ = self.cmd_tx.send(PlaybackCommand::Shutdown);
    }
}

impl Drop for VoicePlaybackController {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(PlaybackCommand::Shutdown);
    }
}

struct ActiveOutput {
    device_key: Option<String>,
    sink: rodio::MixerDeviceSink,
    player: rodio::Player,
}

fn open_output(preferred_device: Option<&str>) -> Result<ActiveOutput, String> {
    let mut sink = if let Some(wanted) = preferred_device.filter(|s| !s.trim().is_empty()) {
        let host = cpal::default_host();
        let found = host.output_devices().ok().and_then(|mut iter| {
            iter.find(|d| {
                d.description()
                    .map(|desc| desc.name() == wanted)
                    .unwrap_or(false)
            })
        });
        if let Some(dev) = found {
            rodio::DeviceSinkBuilder::from_device(dev)
                .map_err(|e| format!("Failed to initialize selected speaker '{wanted}': {e}"))?
                .open_sink_or_fallback()
                .map_err(|e| format!("Failed to open audio output sink: {e}"))?
        } else {
            rodio::DeviceSinkBuilder::open_default_sink()
                .map_err(|e| format!("Failed to open default speaker output: {e}"))?
        }
    } else {
        rodio::DeviceSinkBuilder::open_default_sink()
            .map_err(|e| format!("Failed to open default speaker output: {e}"))?
    };

    sink.log_on_drop(false);
    let player = rodio::Player::connect_new(sink.mixer());

    Ok(ActiveOutput {
        device_key: preferred_device.map(|s| s.to_owned()),
        sink,
        player,
    })
}

fn ensure_output<'a>(
    slot: &'a mut Option<ActiveOutput>,
    preferred_device: Option<&str>,
) -> Result<&'a mut ActiveOutput, String> {
    let wanted_key = preferred_device
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let needs_reopen = match slot.as_ref() {
        Some(existing) => existing.device_key != wanted_key,
        None => true,
    };

    if needs_reopen {
        *slot = Some(open_output(wanted_key.as_deref())?);
    }

    slot.as_mut()
        .ok_or_else(|| "Audio output sink unavailable".to_owned())
}

fn playback_worker_loop(
    cmd_rx: mpsc::Receiver<PlaybackCommand>,
    event_tx: tokio_mpsc::Sender<PlaybackEvent>,
    is_playing: Arc<AtomicBool>,
) {
    let mut output: Option<ActiveOutput> = None;
    let mut tracking_active = false;
    let mut notify_drain_pending = false;

    loop {
        let next = if tracking_active {
            match cmd_rx.recv_timeout(Duration::from_millis(45)) {
                Ok(cmd) => Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match cmd_rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => break,
            }
        };

        if let Some(cmd) = next {
            match cmd {
                PlaybackCommand::PlayAudio {
                    bytes,
                    output_device,
                    notify_drain,
                } => match ensure_output(&mut output, output_device.as_deref()) {
                    Ok(active) => match rodio::Decoder::new(Cursor::new(bytes)) {
                        Ok(source) => {
                            active.player.append(source);
                            active.player.play();
                            tracking_active = true;
                            notify_drain_pending |= notify_drain;
                            is_playing.store(true, Ordering::Release);
                        }
                        Err(err) => {
                            let _ = event_tx.try_send(PlaybackEvent::Error(format!(
                                "Failed to decode NCX TTS audio: {err}"
                            )));
                            if active.player.empty() {
                                tracking_active = false;
                                is_playing.store(false, Ordering::Release);
                                if notify_drain || notify_drain_pending {
                                    notify_drain_pending = false;
                                    let _ = event_tx.try_send(PlaybackEvent::Drained);
                                }
                            }
                        }
                    },
                    Err(err) => {
                        tracking_active = false;
                        is_playing.store(false, Ordering::Release);
                        notify_drain_pending = false;
                        let _ = event_tx.try_send(PlaybackEvent::Error(err));
                        let _ = event_tx.try_send(PlaybackEvent::Drained);
                    }
                },
                PlaybackCommand::PlayChime {
                    kind,
                    output_device,
                    notify_drain,
                } => match ensure_output(&mut output, output_device.as_deref()) {
                    Ok(active) => {
                        const CHIME_RATE: u32 = 24_000;
                        let samples = synth_chime_samples(kind, CHIME_RATE);
                        let source = rodio::buffer::SamplesBuffer::new(
                            NonZero::new(1).expect("mono channel non-zero"),
                            NonZero::new(CHIME_RATE).expect("sample rate non-zero"),
                            samples,
                        );
                        active.player.append(source);
                        active.player.play();
                        tracking_active = true;
                        notify_drain_pending |= notify_drain;
                        is_playing.store(true, Ordering::Release);
                    }
                    Err(err) => {
                        let _ = event_tx.try_send(PlaybackEvent::Error(err));
                        if notify_drain {
                            let _ = event_tx.try_send(PlaybackEvent::Drained);
                        }
                    }
                },
                PlaybackCommand::Stop => {
                    if let Some(active) = output.as_mut() {
                        active.player.stop();
                        active.player = rodio::Player::connect_new(active.sink.mixer());
                    }
                    tracking_active = false;
                    notify_drain_pending = false;
                    is_playing.store(false, Ordering::Release);
                }
                PlaybackCommand::Shutdown => {
                    drop(output.take());
                    is_playing.store(false, Ordering::Release);
                    break;
                }
            }
        }

        if tracking_active {
            let drained = output.as_ref().map(|a| a.player.empty()).unwrap_or(true);
            if drained {
                tracking_active = false;
                is_playing.store(false, Ordering::Release);
                if notify_drain_pending {
                    notify_drain_pending = false;
                    let _ = event_tx.try_send(PlaybackEvent::Drained);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesizes_bounded_non_empty_harmonic_chimes() {
        for kind in [
            ChimeKind::Wake,
            ChimeKind::Sleep,
            ChimeKind::Enrolled,
            ChimeKind::ApprovalAlert,
        ] {
            let samples = synth_chime_samples(kind, 24_000);
            assert!(samples.len() > 2_000);
            assert!(samples.iter().all(|s| s.is_finite() && s.abs() <= 0.5));
        }
    }
}
