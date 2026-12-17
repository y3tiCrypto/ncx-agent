//! Hands-free Voice Input & Output ("Jarvis Mode") engine for NCX-Agent (`#![forbid(unsafe_code)]`).
//!
//! Combines:
//! - Pure-Rust offline MFCC + Subsequence DTW wake-word gating (`wake_word.rs`, 0 network while Standby)
//! - Pure-Rust 16 kHz resampler + adaptive VAD (`vad.rs`, bounded `<= 640 KiB` `Zeroizing` RAM)
//! - Pure-Rust PCM16 WAV encoder (`wav.rs`)
//! - Streaming Markdown-to-Speech sentence chunker (`speech_chunker.rs`)
//! - Native OS microphone capture (`capture.rs`, `cpal 0.18.2`) & audio playback (`playback.rs`, `rodio 0.23.0`)

pub mod capture;
pub mod playback;
pub mod speech_chunker;
pub mod vad;
pub mod wake_word;
pub mod wav;

use serde::{Deserialize, Serialize};

pub use capture::{
    AudioDeviceList, VoiceCaptureController, VoiceCaptureEvent, enumerate_audio_devices,
};
pub use playback::{ChimeKind, PlaybackEvent, VoicePlaybackController, synth_chime_samples};
pub use speech_chunker::{SpeechChunker, sanitize_markdown_for_speech};
pub use vad::{
    MAX_UTTERANCE_SAMPLES, VOICE_SAMPLE_RATE, VadConfig, VadStepOutput, VoiceActivityDetector,
};
pub use wake_word::{
    MAX_WAKE_TEMPLATES, NUM_MFCC, WakeMatch, WakeTemplate, WakeTemplatesFile, build_wake_template,
    extract_mfcc_frames, match_wake_utterance, subsequence_dtw_similarity,
};
pub use wav::encode_pcm16_wav;

/// Number of enrollment samples collected by the Settings -> Voice & Audio wizard.
pub const WAKE_ENROLLMENT_TARGET: usize = 3;

/// Instant greeting spoken on bare *"Hi Jarvis"* wake-word detection (cached in RAM per voice/speed).
pub const JARVIS_WAKE_GREETING: &str = "Online and ready. How can I help?";

/// Current operational state of the NCX-Agent voice subsystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VoiceState {
    /// Microphone handle is completely closed; zero audio capture.
    #[default]
    Off,
    /// Guided 3-sample wake-phrase enrollment in progress.
    Enrolling { recorded: usize, target: usize },
    /// Local offline MFCC + DTW wake-word gate active (0 bytes sent over network).
    Standby,
    /// Active microphone listening (Push-to-Talk, Live Voice, or post-wake follow-up window).
    Listening,
    /// Uploading bounded 16 kHz WAV utterance to NCX Whisper Large v3 Turbo.
    Transcribing,
    /// Streaming NCX Neural TTS playback through speakers/headphones.
    Speaking,
}

impl VoiceState {
    pub fn is_mic_open(&self) -> bool {
        !matches!(self, Self::Off)
    }

    pub fn is_active_session(&self) -> bool {
        matches!(self, Self::Listening | Self::Transcribing | Self::Speaking)
    }
}

/// Live UI snapshot broadcast whenever voice state, enrollment count, or audio level updates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct VoiceStatusSnapshot {
    pub state: VoiceState,
    /// Normalized microphone RMS level (`0.0..=1.0`) for live waveform display.
    pub audio_level: f32,
    /// Number of locally enrolled offline MFCC wake templates (`0..=6`).
    pub enrolled_count: usize,
    /// Primary display wake phrase (e.g., `"Hi Jarvis"`).
    pub wake_phrase_label: String,
    /// True while Push-to-Talk capture is actively held/toggled.
    pub push_to_talk_active: bool,
    /// Last transient audio/API error for UI banner feedback.
    pub last_error: Option<String>,
}

/// Strips a leading wake phrase (such as `"Hi Jarvis,"`, `"Hey Jarvis!"`, or custom user phrases)
/// from a Whisper transcript.
///
/// Returns:
/// - `Some("")` if the transcript was solely a wake phrase (bare `"Hi Jarvis"`).
/// - `Some(remaining_command)` if a wake phrase led a one-shot command.
/// - `None` if no configured wake phrase matched at the start of the transcript.
pub fn strip_wake_prefix(transcript: &str, phrases: &[String]) -> Option<String> {
    let trimmed = transcript.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Tokenize words alongside their original byte end-offsets so we preserve casing/punctuation
    // in the remaining user command after stripping the wake prefix.
    let mut words: Vec<(String, usize)> = Vec::new();
    let mut idx = 0usize;
    let bytes = trimmed.as_bytes();
    while idx < bytes.len() {
        // Skip non-alphanumeric separator bytes
        let rest = &trimmed[idx..];
        let mut ch_iter = rest.char_indices();
        let mut found_start = None;
        for (off, ch) in &mut ch_iter {
            if ch.is_alphanumeric() {
                found_start = Some(idx + off);
                break;
            }
        }
        let Some(start) = found_start else {
            break;
        };
        let mut end = trimmed.len();
        for (off, ch) in trimmed[start..].char_indices() {
            if !ch.is_alphanumeric() && ch != '\'' {
                end = start + off;
                break;
            }
        }
        let word = trimmed[start..end].to_ascii_lowercase();
        if !word.is_empty() {
            words.push((word, end));
        }
        idx = end;
    }

    if words.is_empty() {
        return None;
    }

    // Build candidate normalized word sequences sorted longest-first so "hi jarvis" beats "jarvis".
    let mut candidates: Vec<Vec<String>> = phrases
        .iter()
        .map(|p| normalize_words(p))
        .filter(|w| !w.is_empty())
        .collect();

    // Also include natural STT variations of default phrases when "jarvis" appears in configured phrases.
    let has_jarvis = candidates
        .iter()
        .any(|w| w.iter().any(|tok| tok == "jarvis"));
    if has_jarvis {
        for extra in [
            "hi jarvis",
            "hey jarvis",
            "hello jarvis",
            "okay jarvis",
            "ok jarvis",
            "jarvis",
        ] {
            let norm = normalize_words(extra);
            if !candidates.contains(&norm) {
                candidates.push(norm);
            }
        }
    }

    candidates.sort_by_key(|c| std::cmp::Reverse(c.len()));

    for cand in &candidates {
        if words.len() >= cand.len() && words.iter().zip(cand.iter()).all(|((w, _), c)| w == c) {
            let cut_at = words[cand.len() - 1].1;
            let remainder = trimmed[cut_at..]
                .trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, ',' | '.' | '!' | '?' | ':' | ';' | '-' | '—')
                })
                .trim();
            return Some(remainder.to_owned());
        }
    }

    None
}

/// Returns true when the user spoke a natural end-of-session / sleep command so Jarvis returns
/// to Standby (or Off) with a gentle Sleep Chime instead of burning an LLM turn.
pub fn is_sleep_phrase(transcript: &str) -> bool {
    let joined = normalize_words(transcript).join(" ");
    if joined.is_empty() {
        return false;
    }
    matches!(
        joined.as_str(),
        "thanks jarvis"
            | "thank you jarvis"
            | "thanks"
            | "thank you"
            | "go to sleep"
            | "go to sleep jarvis"
            | "sleep"
            | "sleep jarvis"
            | "sleep mode"
            | "stop listening"
            | "stop listening jarvis"
            | "standby"
            | "stand by"
            | "jarvis standby"
            | "jarvis stand by"
            | "jarvis stop"
            | "that's all"
            | "thats all"
            | "that's all jarvis"
            | "thats all jarvis"
            | "dismissed"
            | "bye jarvis"
            | "goodbye jarvis"
            | "never mind"
            | "nevermind"
    )
}

fn normalize_words(input: &str) -> Vec<String> {
    input
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_wake_prefix_and_detects_sleep_phrases() {
        let phrases = vec![
            "hi jarvis".to_owned(),
            "hey jarvis".to_owned(),
            "jarvis".to_owned(),
        ];

        assert_eq!(
            strip_wake_prefix("Hi Jarvis.", &phrases).as_deref(),
            Some("")
        );
        assert_eq!(
            strip_wake_prefix("Hi, Jarvis! Check my BMC temperatures.", &phrases).as_deref(),
            Some("Check my BMC temperatures.")
        );
        assert_eq!(
            strip_wake_prefix("Hey Jarvis: what GPUs are online?", &phrases).as_deref(),
            Some("what GPUs are online?")
        );
        assert_eq!(
            strip_wake_prefix("Jarvis, run a fleet audit", &phrases).as_deref(),
            Some("run a fleet audit")
        );
        assert_eq!(
            strip_wake_prefix("Check my BMC temperatures", &phrases),
            None
        );

        assert!(is_sleep_phrase("Thanks, Jarvis!"));
        assert!(is_sleep_phrase("go to sleep"));
        assert!(is_sleep_phrase("Stop listening."));
        assert!(is_sleep_phrase("Standby"));
        assert!(!is_sleep_phrase("Thanks, now check my GPU temps"));
    }
}
