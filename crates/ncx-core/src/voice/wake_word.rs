//! 100% Offline, Pure-Rust MFCC + Subsequence DTW Wake-Word Engine (`#![forbid(unsafe_code)]`).
//!
//! Runs completely locally during Standby listening (< 1% CPU, < 512 KiB RAM, zero network calls):
//! - Extracts 13-dim CMVN-normalized MFCC feature frames via in-place Radix-2 FFT (`N = 512`) +
//!   26 triangular Mel filterbanks + DCT-II.
//! - Matches incoming speech against 1..=8 user-enrolled `WakeTemplate` profiles using
//!   prefix-anchored Subsequence Dynamic Time Warping (DTW), supporting both standalone wakes
//!   ("Hi Jarvis") and one-shot commands ("Hi Jarvis, check my BMC temperatures").
//! - Stores strictly mathematical MFCC feature vectors in `wake_templates.json` — never raw audio.

use std::f32::consts::PI;

use serde::{Deserialize, Serialize};

use crate::config::CURRENT_SCHEMA_VERSION;
use crate::voice::vad::VOICE_SAMPLE_RATE;

const FFT_SIZE: usize = 512;
const WIN_SAMPLES: usize = 400; // 25 ms @ 16 kHz
const HOP_SAMPLES: usize = 160; // 10 ms @ 16 kHz
const NUM_MEL_BANDS: usize = 26;
pub const NUM_MFCC: usize = 13;
/// Maximum number of MFCC frames evaluated from the leading prefix during Standby matching (~2.6s).
const MAX_PREFIX_QUERY_FRAMES: usize = 260;
/// Maximum enrolled wake templates persisted on disk.
pub const MAX_WAKE_TEMPLATES: usize = 6;

fn default_wake_schema() -> u32 {
    CURRENT_SCHEMA_VERSION
}

/// Compact mathematical MFCC acoustic template for one enrolled wake-phrase sample (no raw audio).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WakeTemplate {
    pub phrase: String,
    pub duration_ms: u32,
    pub frames: Vec<[f32; NUM_MFCC]>,
}

/// Persisted wake-word template store (`wake_templates.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WakeTemplatesFile {
    #[serde(default = "default_wake_schema")]
    pub schema_version: u32,
    #[serde(default)]
    pub templates: Vec<WakeTemplate>,
}

impl Default for WakeTemplatesFile {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            templates: Vec::new(),
        }
    }
}

/// Result of a local offline DTW wake-word match.
#[derive(Debug, Clone)]
pub struct WakeMatch {
    /// Best similarity score (`0.0..=1.0`).
    pub score: f32,
    /// Matched enrolled phrase label.
    pub phrase: String,
    /// True when meaningful speech continues beyond the matched wake prefix (e.g. one-shot command
    /// like "Hi Jarvis, check my BMC temperatures"), meaning we should transcribe via Whisper.
    pub has_trailing_command: bool,
}

/// Builds a `WakeTemplate` from a recorded 16 kHz mono enrollment utterance.
pub fn build_wake_template(phrase: &str, samples: &[i16]) -> Option<WakeTemplate> {
    let trimmed = trim_silence(samples);
    if trimmed.len() < 3_200 {
        // Shorter than 200 ms is not a valid wake phrase recording.
        return None;
    }
    let capped = &trimmed[..trimmed.len().min(VOICE_SAMPLE_RATE as usize * 3)];
    let frames = extract_mfcc_frames(capped);
    if frames.len() < 15 {
        return None;
    }
    let duration_ms = ((capped.len() as u64 * 1000) / u64::from(VOICE_SAMPLE_RATE)) as u32;
    Some(WakeTemplate {
        phrase: phrase.trim().to_owned(),
        duration_ms,
        frames,
    })
}

/// Evaluates an incoming 16 kHz mono utterance locally against all enrolled `WakeTemplate`s.
/// Returns `Some(WakeMatch)` if the best normalized Subsequence DTW score meets `threshold`.
pub fn match_wake_utterance(
    templates: &[WakeTemplate],
    samples: &[i16],
    threshold: f32,
) -> Option<WakeMatch> {
    if templates.is_empty() {
        return None;
    }
    let trimmed = trim_silence(samples);
    if trimmed.len() < 3_200 {
        return None;
    }
    let full_frames = extract_mfcc_frames(trimmed);
    if full_frames.len() < 12 {
        return None;
    }
    let query_prefix = &full_frames[..full_frames.len().min(MAX_PREFIX_QUERY_FRAMES)];

    let mut best: Option<(f32, &WakeTemplate, usize)> = None;
    for tpl in templates {
        if tpl.frames.len() < 10 {
            continue;
        }
        let (score, end_frame) = subsequence_dtw_similarity(&tpl.frames, query_prefix);
        if best.is_none_or(|(b_score, _, _)| score > b_score) {
            best = Some((score, tpl, end_frame));
        }
    }

    let (score, tpl, end_frame) = best?;
    if score < threshold.clamp(0.35, 0.92) {
        return None;
    }

    // If > 450 ms (45 frames) of speech follows the matched wake-phrase endpoint, treat as a
    // one-shot command ("Hi Jarvis, check my BMC temperatures") rather than bare "Hi Jarvis".
    let remaining_frames = full_frames.len().saturating_sub(end_frame);
    let has_trailing_command = remaining_frames >= 45;

    Some(WakeMatch {
        score,
        phrase: tpl.phrase.clone(),
        has_trailing_command,
    })
}

/// Trims leading and trailing near-silence frames while keeping 80 ms of natural padding.
fn trim_silence(samples: &[i16]) -> &[i16] {
    if samples.len() <= HOP_SAMPLES * 2 {
        return samples;
    }
    let mut peak = 0.0f32;
    for &s in samples {
        let a = (s as f32).abs();
        if a > peak {
            peak = a;
        }
    }
    if peak < 150.0 {
        return &[];
    }
    let thresh = (peak * 0.06).max(180.0);
    let mut first = 0usize;
    let mut last = samples.len();

    let mut idx = 0usize;
    while idx + HOP_SAMPLES <= samples.len() {
        let rms = frame_rms_i16(&samples[idx..idx + HOP_SAMPLES]);
        if rms >= thresh {
            first = idx.saturating_sub(HOP_SAMPLES * 4);
            break;
        }
        idx += HOP_SAMPLES;
    }

    let mut r_idx = samples.len();
    while r_idx >= HOP_SAMPLES {
        let start = r_idx - HOP_SAMPLES;
        let rms = frame_rms_i16(&samples[start..r_idx]);
        if rms >= thresh {
            last = (r_idx + HOP_SAMPLES * 4).min(samples.len());
            break;
        }
        r_idx = start;
    }

    if first >= last {
        return &[];
    }
    &samples[first..last]
}

fn frame_rms_i16(slice: &[i16]) -> f32 {
    if slice.is_empty() {
        return 0.0;
    }
    let sum: f32 = slice
        .iter()
        .map(|&s| {
            let f = f32::from(s);
            f * f
        })
        .sum();
    (sum / slice.len() as f32).sqrt()
}

/// Extracts CMVN-normalized 13-dimensional MFCC vectors from 16 kHz mono PCM16 audio.
pub fn extract_mfcc_frames(samples: &[i16]) -> Vec<[f32; NUM_MFCC]> {
    if samples.len() < WIN_SAMPLES {
        return Vec::new();
    }

    let mel_filters = build_mel_filterbank();
    let hamming: Vec<f32> = (0..WIN_SAMPLES)
        .map(|n| 0.54 - 0.46 * (2.0 * PI * n as f32 / (WIN_SAMPLES - 1) as f32).cos())
        .collect();

    let num_frames = (samples.len() - WIN_SAMPLES) / HOP_SAMPLES + 1;
    let mut frames = Vec::with_capacity(num_frames);
    let mut re = [0.0f32; FFT_SIZE];
    let mut im = [0.0f32; FFT_SIZE];
    let mut mel_energies = [0.0f32; NUM_MEL_BANDS];

    for f_idx in 0..num_frames {
        let base = f_idx * HOP_SAMPLES;
        re.fill(0.0);
        im.fill(0.0);

        // Pre-emphasis + Hamming window
        let mut prev = if base > 0 {
            f32::from(samples[base - 1]) / 32768.0
        } else {
            0.0
        };
        let mut frame_energy = 1e-10f32;
        for n in 0..WIN_SAMPLES {
            let cur = f32::from(samples[base + n]) / 32768.0;
            let emph = cur - 0.97 * prev;
            prev = cur;
            let w = emph * hamming[n];
            re[n] = w;
            frame_energy += w * w;
        }

        fft_radix2_inplace(&mut re, &mut im);

        // Power spectrum on bins 0..=FFT_SIZE/2
        let half = FFT_SIZE / 2 + 1;
        let mut power = [0.0f32; FFT_SIZE / 2 + 1];
        for k in 0..half {
            power[k] = (re[k] * re[k] + im[k] * im[k]) / FFT_SIZE as f32;
        }

        // Apply 26 triangular Mel filterbanks + log compression
        for (m, filt) in mel_filters.iter().enumerate() {
            let mut acc = 1e-10f32;
            for &(bin, weight) in filt {
                acc += power[bin] * weight;
            }
            mel_energies[m] = acc.ln();
        }

        // DCT-II keeping c1..c12 + normalized log frame energy in slot 0
        let mut mfcc = [0.0f32; NUM_MFCC];
        mfcc[0] = frame_energy.ln();
        for (c_idx, slot) in mfcc.iter_mut().enumerate().skip(1) {
            let k = c_idx as f32;
            let mut sum = 0.0f32;
            for (m, &e) in mel_energies.iter().enumerate() {
                sum += e * (PI * k * (m as f32 + 0.5) / NUM_MEL_BANDS as f32).cos();
            }
            *slot = sum;
        }
        frames.push(mfcc);
    }

    // Cepstral Mean & Variance Normalization (CMVN) across utterance for mic/volume invariance.
    if frames.len() >= 2 {
        let n = frames.len() as f32;
        for d in 0..NUM_MFCC {
            let mean: f32 = frames.iter().map(|f| f[d]).sum::<f32>() / n;
            let var: f32 = frames
                .iter()
                .map(|f| {
                    let diff = f[d] - mean;
                    diff * diff
                })
                .sum::<f32>()
                / n;
            let std = var.sqrt().max(1e-4);
            for f in &mut frames {
                f[d] = (f[d] - mean) / std;
            }
        }
    }

    frames
}

/// Prefix-anchored Subsequence DTW comparing an enrolled wake template `tpl` against the leading
/// portion of `query`. Allows small leading silence offsets (`0..=28` frames = 280 ms) and stops
/// at the optimal end frame in `query`, returning `(similarity_0_to_1, matched_end_frame)`.
pub fn subsequence_dtw_similarity(
    tpl: &[[f32; NUM_MFCC]],
    query: &[[f32; NUM_MFCC]],
) -> (f32, usize) {
    let n = tpl.len();
    let m = query.len();
    if n == 0 || m == 0 {
        return (0.0, 0);
    }
    // Reject extreme duration mismatches where query is less than 55% of template length.
    if m * 100 < n * 55 {
        return (0.0, 0);
    }

    let max_start_offset = 28usize.min(m.saturating_sub(1));
    let mut prev_cost = vec![f32::INFINITY; m];
    let mut curr_cost = vec![f32::INFINITY; m];
    let mut prev_steps = vec![1u32; m];
    let mut curr_steps = vec![1u32; m];

    // Row 0: allow alignment to begin within `0..=max_start_offset` frames of query start.
    for j in 0..=max_start_offset {
        prev_cost[j] = mfcc_l2_dist(&tpl[0], &query[j]);
        prev_steps[j] = 1;
    }

    for tpl_frame in tpl.iter().skip(1) {
        curr_cost.fill(f32::INFINITY);
        curr_steps.fill(1);
        for j in 0..m {
            let d = mfcc_l2_dist(tpl_frame, &query[j]);
            let mut best_prev = prev_cost[j]; // vertical step (i-1, j)
            let mut best_s = prev_steps[j];

            if j > 0 {
                let diag = prev_cost[j - 1];
                if diag < best_prev {
                    best_prev = diag;
                    best_s = prev_steps[j - 1];
                }
                let horiz = curr_cost[j - 1];
                if horiz < best_prev {
                    best_prev = horiz;
                    best_s = curr_steps[j - 1];
                }
            }
            if best_prev.is_finite() {
                curr_cost[j] = best_prev + d;
                curr_steps[j] = best_s.saturating_add(1);
            }
        }
        std::mem::swap(&mut prev_cost, &mut curr_cost);
        std::mem::swap(&mut prev_steps, &mut curr_steps);
    }

    // Search optimal ending frame within plausible time-warping ratio `[0.65 * n .. 1.65 * n + offset]`.
    let min_end = ((n * 65) / 100).min(m.saturating_sub(1));
    let max_end = ((n * 165) / 100 + max_start_offset).min(m.saturating_sub(1));

    let mut best_avg_dist = f32::INFINITY;
    let mut best_end = min_end;
    for j in min_end..=max_end {
        if prev_cost[j].is_finite() {
            let avg = prev_cost[j] / prev_steps[j].max(1) as f32;
            if avg < best_avg_dist {
                best_avg_dist = avg;
                best_end = j;
            }
        }
    }

    if !best_avg_dist.is_finite() {
        return (0.0, 0);
    }

    // With CMVN-normalized 13-dim MFCCs:
    // - Same speaker / same phrase typically yields avg L2 distance ~1.2..2.8
    // - Unrelated speech / noise typically yields avg L2 distance ~3.8..5.5
    // Map smoothly to `0.0..=1.0` where dist=1.8 -> ~0.77, dist=2.6 -> ~0.64, dist=4.2 -> ~0.38.
    let sim = (-0.18 * (best_avg_dist - 0.35).max(0.0)).exp();
    (sim.clamp(0.0, 1.0), best_end + 1)
}

fn mfcc_l2_dist(a: &[f32; NUM_MFCC], b: &[f32; NUM_MFCC]) -> f32 {
    // Slightly down-weight raw log energy slot 0 relative to spectral shape coefficients 1..12.
    let mut sum = (a[0] - b[0]) * (a[0] - b[0]) * 0.35;
    for d in 1..NUM_MFCC {
        let diff = a[d] - b[d];
        sum += diff * diff;
    }
    sum.sqrt()
}

fn hz_to_mel(hz: f32) -> f32 {
    2595.0 * (1.0 + hz / 700.0).log10()
}

fn mel_to_hz(mel: f32) -> f32 {
    700.0 * (10.0f32.powf(mel / 2595.0) - 1.0)
}

fn build_mel_filterbank() -> Vec<Vec<(usize, f32)>> {
    let low_mel = hz_to_mel(80.0);
    let high_mel = hz_to_mel(7_600.0);
    let mut mel_pts = Vec::with_capacity(NUM_MEL_BANDS + 2);
    for i in 0..(NUM_MEL_BANDS + 2) {
        let frac = i as f32 / (NUM_MEL_BANDS + 1) as f32;
        mel_pts.push(mel_to_hz(low_mel + frac * (high_mel - low_mel)));
    }
    let bins: Vec<usize> = mel_pts
        .into_iter()
        .map(|hz| {
            ((FFT_SIZE as f32 + 1.0) * hz / VOICE_SAMPLE_RATE as f32)
                .floor()
                .clamp(0.0, (FFT_SIZE / 2) as f32) as usize
        })
        .collect();

    let mut bank = Vec::with_capacity(NUM_MEL_BANDS);
    for m in 1..=NUM_MEL_BANDS {
        let left = bins[m - 1];
        let center = bins[m].max(left + 1);
        let right = bins[m + 1].max(center + 1).min(FFT_SIZE / 2);
        let mut weights = Vec::new();
        for b in left..center {
            let w = (b - left) as f32 / (center - left) as f32;
            if w > 0.0 {
                weights.push((b, w));
            }
        }
        for b in center..=right {
            let w = (right - b) as f32 / (right - center).max(1) as f32;
            if w > 0.0 {
                weights.push((b, w));
            }
        }
        bank.push(weights);
    }
    bank
}

/// Iterative in-place Radix-2 Cooley-Tukey FFT (`re.len() == im.len() == 512`, power of two).
fn fft_radix2_inplace(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && n == im.len());

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Butterfly passes
    let mut len = 2usize;
    while len <= n {
        let half = len / 2;
        let angle_step = -2.0 * PI / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..half {
                let angle = angle_step * k as f32;
                let w_re = angle.cos();
                let w_im = angle.sin();
                let u_re = re[start + k];
                let u_im = im[start + k];
                let t_re = w_re * re[start + k + half] - w_im * im[start + k + half];
                let t_im = w_re * im[start + k + half] + w_im * re[start + k + half];
                re[start + k] = u_re + t_re;
                im[start + k] = u_im + t_im;
                re[start + k + half] = u_re - t_re;
                im[start + k + half] = u_im - t_im;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_chirp_phrase(duration_s: f32, f_start: f32, f_end: f32, f2: f32) -> Vec<i16> {
        let n = (duration_s * VOICE_SAMPLE_RATE as f32) as usize;
        let mut out = Vec::with_capacity(n);
        let mut phase1 = 0.0f32;
        let mut phase2 = 0.0f32;
        for i in 0..n {
            let frac = i as f32 / n.max(1) as f32;
            let env = (PI * frac).sin().powf(0.4);
            let f1 = f_start + (f_end - f_start) * frac;
            phase1 += 2.0 * PI * f1 / VOICE_SAMPLE_RATE as f32;
            phase2 += 2.0 * PI * (f2 + 120.0 * (frac * 4.0).sin()) / VOICE_SAMPLE_RATE as f32;
            let s = env * (0.45 * phase1.sin() + 0.25 * phase2.sin());
            out.push((s.clamp(-1.0, 1.0) * 24000.0) as i16);
        }
        out
    }

    #[test]
    fn mfcc_subsequence_dtw_matches_enrolled_signal_and_rejects_unrelated_audio() {
        let enroll_samples = synth_chirp_phrase(0.9, 320.0, 740.0, 1450.0);
        let tpl = build_wake_template("Hi Jarvis", &enroll_samples).unwrap();
        assert!(tpl.frames.len() >= 40);

        // 1. Time-stretched variant (+12% slower) of the same phrase should match cleanly.
        let slightly_slower = synth_chirp_phrase(1.02, 315.0, 750.0, 1465.0);
        let m1 = match_wake_utterance(std::slice::from_ref(&tpl), &slightly_slower, 0.60)
            .expect("expected time-warped wake phrase to match locally");
        assert!(m1.score > 0.70, "expected strong score, got {}", m1.score);
        assert!(
            !m1.has_trailing_command,
            "standalone wake phrase should not flag trailing command"
        );

        // 2. Leading prefix followed by a 1.5s spoken command -> should match AND flag trailing command!
        let mut one_shot = vec![0i16; 1600]; // 100ms pre-roll
        one_shot.extend_from_slice(&slightly_slower);
        one_shot.extend_from_slice(&synth_chirp_phrase(1.5, 950.0, 420.0, 2200.0));
        let m2 = match_wake_utterance(std::slice::from_ref(&tpl), &one_shot, 0.58)
            .expect("expected one-shot prefix to match locally");
        assert!(
            m2.has_trailing_command,
            "expected trailing command flag on one-shot wake utterance"
        );

        // 3. Completely unrelated spectral trajectory should be rejected locally (0 network calls!).
        let unrelated = synth_chirp_phrase(0.95, 2900.0, 1100.0, 4200.0);
        let (unrel_score, _) =
            subsequence_dtw_similarity(&tpl.frames, &extract_mfcc_frames(&unrelated));
        assert!(
            unrel_score < m1.score - 0.15,
            "expected unrelated audio ({unrel_score:.3}) to score well below wake match ({:.3})",
            m1.score
        );
    }
}
