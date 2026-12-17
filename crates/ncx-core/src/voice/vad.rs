//! Pure-Rust resampler + Adaptive Noise-Floor Voice Activity Detector (VAD).
//!
//! Operates strictly in bounded RAM (`<= 20s` @ 16 kHz mono = `<= 640 KiB`), returning
//! `Zeroizing<Vec<i16>>` utterances so captured voice buffers are wiped when dropped.

use std::collections::VecDeque;
use zeroize::Zeroizing;

/// Canonical internal voice processing sample rate (16 kHz mono).
pub const VOICE_SAMPLE_RATE: u32 = 16_000;
/// VAD analysis frame size: 20 ms = 320 samples at 16 kHz.
const FRAME_SAMPLES: usize = 320;
/// Pre-roll buffer length: 500 ms = 8,000 samples so initial syllables ("Hi...") are never clipped.
const PRE_ROLL_SAMPLES: usize = 8_000;
/// Hard safety cap per utterance: 20 seconds (640 KiB of PCM16) to bound memory & upload size.
pub const MAX_UTTERANCE_SAMPLES: usize = 16_000 * 20;
/// Minimum utterance length (350 ms) to ignore clicks, coughs, and stray pops.
const MIN_UTTERANCE_SAMPLES: usize = 16_000 * 35 / 100;

#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    /// User-configurable sensitivity `0.1..=1.0` (higher = more sensitive to quieter speech).
    pub sensitivity: f32,
    /// Silence tail in milliseconds before closing an utterance (default `950 ms`).
    pub silence_timeout_ms: u32,
    /// Maximum utterance duration in milliseconds (clamped `1500..=20_000`).
    pub max_utterance_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sensitivity: 0.55,
            silence_timeout_ms: 950,
            max_utterance_ms: 20_000,
        }
    }
}

/// Output emitted by `VoiceActivityDetector::push_interleaved_f32`.
#[derive(Debug)]
pub struct VadStepOutput {
    /// Normalized RMS audio level (`0.0..=1.0`) for live UI waveform rendering.
    pub level: f32,
    /// True when sustained speech onset just fired (used for optional Headphone Barge-In).
    pub speech_started: bool,
    /// Completed utterance ready for local DTW wake-word gate or Whisper transcription.
    pub completed_utterance: Option<Zeroizing<Vec<i16>>>,
}

/// Stateful pure-Rust 16 kHz mono resampler + Adaptive Energy/ZCR VAD.
pub struct VoiceActivityDetector {
    cfg: VadConfig,
    src_rate: u32,
    src_channels: usize,
    resample_phase: f64,
    prev_mono: f32,
    frame_accum: Vec<f32>,
    pre_roll: VecDeque<i16>,
    active_buf: Vec<i16>,
    in_speech: bool,
    onset_frames: u32,
    silence_frames: u32,
    noise_floor: f32,
    last_level: f32,
}

impl VoiceActivityDetector {
    pub fn new(src_rate: u32, src_channels: usize, cfg: VadConfig) -> Self {
        Self {
            cfg,
            src_rate: src_rate.max(8_000),
            src_channels: src_channels.max(1),
            resample_phase: 0.0,
            prev_mono: 0.0,
            frame_accum: Vec::with_capacity(FRAME_SAMPLES * 2),
            pre_roll: VecDeque::with_capacity(PRE_ROLL_SAMPLES + FRAME_SAMPLES),
            active_buf: Vec::new(),
            in_speech: false,
            onset_frames: 0,
            silence_frames: 0,
            noise_floor: 0.008,
            last_level: 0.0,
        }
    }

    pub fn update_config(&mut self, cfg: VadConfig) {
        self.cfg = cfg;
    }

    /// Resets any in-progress utterance without discarding the adapted ambient noise floor.
    pub fn reset_utterance(&mut self) {
        self.in_speech = false;
        self.onset_frames = 0;
        self.silence_frames = 0;
        self.active_buf.clear();
        self.pre_roll.clear();
    }

    /// Forces completion of any currently captured utterance (e.g., Push-to-Talk button released).
    pub fn force_flush(&mut self) -> Option<Zeroizing<Vec<i16>>> {
        if self.active_buf.len() >= MIN_UTTERANCE_SAMPLES {
            let taken = std::mem::take(&mut self.active_buf);
            self.in_speech = false;
            self.onset_frames = 0;
            self.silence_frames = 0;
            return Some(Zeroizing::new(taken));
        }
        // In push-to-talk, if the user held the button briefly while audio stayed in pre_roll,
        // flush pre_roll if it contains enough samples.
        if self.pre_roll.len() >= MIN_UTTERANCE_SAMPLES {
            let taken: Vec<i16> = self.pre_roll.drain(..).collect();
            self.reset_utterance();
            return Some(Zeroizing::new(taken));
        }
        self.reset_utterance();
        None
    }

    /// Feeds interleaved `f32` audio samples (`-1.0..=1.0`) from `cpal` and runs 16 kHz resampling + VAD.
    pub fn push_interleaved_f32(&mut self, interleaved: &[f32]) -> VadStepOutput {
        let ch = self.src_channels;
        let frames = interleaved.len() / ch;
        if frames == 0 {
            return VadStepOutput {
                level: self.last_level,
                speech_started: false,
                completed_utterance: None,
            };
        }

        // Downmix to mono and resample cleanly to 16 kHz.
        let step = f64::from(self.src_rate) / f64::from(VOICE_SAMPLE_RATE);
        if self.src_rate == VOICE_SAMPLE_RATE {
            for i in 0..frames {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    sum += interleaved[i * ch + c];
                }
                self.frame_accum.push(sum / ch as f32);
            }
        } else {
            let mut mono = Vec::with_capacity(frames);
            for i in 0..frames {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    sum += interleaved[i * ch + c];
                }
                mono.push(sum / ch as f32);
            }
            let total_in = mono.len() as f64;
            while self.resample_phase < total_in {
                let idx = self.resample_phase.floor() as usize;
                let frac = (self.resample_phase - idx as f64) as f32;
                let s0 = if idx == 0 {
                    self.prev_mono
                } else {
                    mono[idx - 1]
                };
                let s1 = mono[idx.min(mono.len() - 1)];
                self.frame_accum.push(s0 + (s1 - s0) * frac);
                self.resample_phase += step;
            }
            self.resample_phase -= total_in;
            if let Some(&last) = mono.last() {
                self.prev_mono = last;
            }
        }

        let mut speech_started = false;
        let mut completed: Option<Zeroizing<Vec<i16>>> = None;

        while self.frame_accum.len() >= FRAME_SAMPLES {
            let frame: Vec<f32> = self.frame_accum.drain(..FRAME_SAMPLES).collect();
            let (started, done) = self.process_16khz_frame(&frame);
            if started {
                speech_started = true;
            }
            if done.is_some() {
                completed = done;
            }
        }

        VadStepOutput {
            level: self.last_level,
            speech_started,
            completed_utterance: completed,
        }
    }

    fn process_16khz_frame(&mut self, frame: &[f32]) -> (bool, Option<Zeroizing<Vec<i16>>>) {
        let mut sum_sq = 0.0f32;
        let mut zero_crossings = 0u32;
        let mut prev_sign = frame.first().copied().unwrap_or(0.0) >= 0.0;
        for &s in frame {
            sum_sq += s * s;
            let sign = s >= 0.0;
            if sign != prev_sign {
                zero_crossings += 1;
                prev_sign = sign;
            }
        }
        let rms = (sum_sq / frame.len() as f32).sqrt();
        let zcr = zero_crossings as f32 / frame.len() as f32;

        // Smooth visual RMS level mapped nicely into 0.0..=1.0 for UI bars.
        let visual = (rms * 7.5).clamp(0.0, 1.0);
        self.last_level = self.last_level * 0.6 + visual * 0.4;

        // Adaptive threshold scaled by user sensitivity (0.1 = strict, 1.0 = very sensitive).
        let sens = self.cfg.sensitivity.clamp(0.1, 1.0);
        let mult = 4.6 - sens * 2.7; // 4.33x at 0.1 -> 1.9x at 1.0
        let abs_floor = 0.028 - sens * 0.018; // 0.026 at 0.1 -> 0.010 at 1.0
        let speech_thresh = (self.noise_floor * mult).max(abs_floor);
        // Human speech typically has ZCR between 0.02 and 0.42 (filters pure DC hum & high-freq hiss).
        let speech_like = rms > speech_thresh && (0.015..=0.48).contains(&zcr);

        let pcm16: Vec<i16> = frame
            .iter()
            .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
            .collect();

        if !self.in_speech {
            // Track ambient noise floor gently only during non-speech frames.
            if !speech_like {
                self.noise_floor = (self.noise_floor * 0.96 + rms * 0.04).clamp(0.002, 0.08);
            }
            for s in pcm16 {
                if self.pre_roll.len() >= PRE_ROLL_SAMPLES {
                    self.pre_roll.pop_front();
                }
                self.pre_roll.push_back(s);
            }
            if speech_like {
                self.onset_frames += 1;
                // Require 160 ms (8 consecutive 20ms frames) to reject keyboard clicks.
                if self.onset_frames >= 8 {
                    self.in_speech = true;
                    self.silence_frames = 0;
                    self.active_buf.clear();
                    self.active_buf.extend(self.pre_roll.drain(..));
                    return (true, None);
                }
            } else {
                self.onset_frames = self.onset_frames.saturating_sub(1);
            }
            return (false, None);
        }

        // Currently recording active speech utterance.
        self.active_buf.extend_from_slice(&pcm16);
        let hang_frames = (self.cfg.silence_timeout_ms.clamp(400, 3000) / 20).max(15);
        let max_samples = ((self.cfg.max_utterance_ms.clamp(1500, 20_000) as usize) * 16)
            .min(MAX_UTTERANCE_SAMPLES);

        if speech_like {
            self.silence_frames = 0;
        } else {
            self.silence_frames += 1;
        }

        if self.silence_frames >= hang_frames || self.active_buf.len() >= max_samples {
            let taken = std::mem::take(&mut self.active_buf);
            self.in_speech = false;
            self.onset_frames = 0;
            self.silence_frames = 0;
            self.pre_roll.clear();
            if taken.len() >= MIN_UTTERANCE_SAMPLES {
                return (false, Some(Zeroizing::new(taken)));
            }
        }
        (false, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_48khz_to_16khz_and_segments_speech_from_ambient_noise() {
        let mut vad = VoiceActivityDetector::new(
            48_000,
            2,
            VadConfig {
                sensitivity: 0.65,
                silence_timeout_ms: 500,
                max_utterance_ms: 10_000,
            },
        );

        // 0.5s quiet room at 48 kHz stereo
        let quiet = vec![0.001f32; 48_000]; // 0.5s * 2ch
        let r0 = vad.push_interleaved_f32(&quiet);
        assert!(!r0.speech_started);
        assert!(r0.completed_utterance.is_none());

        // 0.8s synthetic voice-band 440 Hz + 880 Hz signal at 48 kHz stereo
        let speech_frames = 38_400usize;
        let mut speech = Vec::with_capacity(speech_frames * 2);
        for i in 0..speech_frames {
            let t = i as f32 / 48_000.0;
            let sample = 0.25 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                + 0.12 * (2.0 * std::f32::consts::PI * 880.0 * t).sin();
            speech.push(sample);
            speech.push(sample);
        }
        let r1 = vad.push_interleaved_f32(&speech);
        assert!(r1.speech_started, "expected VAD speech onset");
        assert!(r1.level > 0.2);

        // 0.7s trailing silence -> should complete the utterance cleanly
        let tail = vec![0.0005f32; 67_200]; // 0.7s * 2ch
        let r2 = vad.push_interleaved_f32(&tail);
        let utt = r2
            .completed_utterance
            .expect("expected completed utterance after silence tail");
        // Resampled to 16 kHz mono: ~0.5s pre-roll + 0.8s speech + 0.5s tail => ~16k..36k samples
        assert!(utt.len() >= 12_000 && utt.len() <= 40_000);
    }
}
