//! Chopping a loop into slices: an even grid, or cuts at the transients (ADR 0008).

use crate::sample::Sample;

/// The analysis hop, in frames.
const HOP: usize = 256;
/// How many hops before an onset make up the level it is compared with.
const HISTORY: usize = 4;
/// The shortest slice transient detection makes, in seconds.
const MIN_GAP_SECONDS: f32 = 0.05;

/// `count` equal slices, as (start, end) fractions of the sample.
pub fn grid(count: usize) -> Vec<(f32, f32)> {
    let count = count.max(1);
    (0..count)
        .map(|i| (i as f32 / count as f32, (i + 1) as f32 / count as f32))
        .collect()
}

/// Up to `max` slices cut at the strongest transients. `sensitivity` from 0 to 1 lowers the
/// rise in level a transient needs, from 12 dB to 3 dB. The first slice always starts at the
/// beginning.
pub fn transients(sample: &Sample, max: usize, sensitivity: f32) -> Vec<(f32, f32)> {
    let frames = sample.frames();
    let max = max.max(1);
    if frames < HOP * 2 {
        return vec![(0.0, 1.0)];
    }
    let energy: Vec<f32> = (0..frames / HOP)
        .map(|h| {
            let range = h * HOP..(h + 1) * HOP;
            let sum: f32 = sample.left[range.clone()]
                .iter()
                .zip(&sample.right[range])
                .map(|(l, r)| {
                    let m = 0.5 * (l + r);
                    m * m
                })
                .sum();
            sum / HOP as f32
        })
        .collect();
    let threshold_db = 12.0 - 9.0 * sensitivity.clamp(0.0, 1.0);
    let floor = 1e-6f32; // -60 dB
    let mut onsets: Vec<(usize, f32)> = Vec::new();
    for h in 1..energy.len() {
        let from = h.saturating_sub(HISTORY);
        let before = energy[from..h].iter().sum::<f32>() / (h - from) as f32;
        let rise = 10.0 * ((energy[h] + floor) / (before + floor)).log10();
        if energy[h] > floor && rise >= threshold_db {
            onsets.push((h, rise));
        }
    }
    // Keep the strongest onset of each cluster, then the strongest overall.
    let min_gap = ((MIN_GAP_SECONDS * sample.sample_rate) as usize / HOP).max(1);
    onsets.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut cuts: Vec<usize> = Vec::new();
    for (h, _) in onsets {
        if cuts.len() + 1 >= max {
            break;
        }
        if h >= min_gap && cuts.iter().all(|&c| c.abs_diff(h) >= min_gap) {
            cuts.push(h);
        }
    }
    cuts.sort_unstable();
    let mut starts = vec![0usize];
    // Start each slice a little before the hop that jumped, at the quietest frame, so the attack
    // is whole.
    starts.extend(cuts.into_iter().map(|h| {
        let from = (h - 1) * HOP;
        (from..h * HOP)
            .min_by(|&a, &b| {
                let level = |n: usize| sample.left[n].abs() + sample.right[n].abs();
                level(a).total_cmp(&level(b))
            })
            .unwrap_or(h * HOP)
    }));
    let mut slices: Vec<(f32, f32)> = starts
        .windows(2)
        .map(|w| (w[0] as f32 / frames as f32, w[1] as f32 / frames as f32))
        .collect();
    slices.push((*starts.last().unwrap_or(&0) as f32 / frames as f32, 1.0));
    slices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_covers_the_sample_evenly() {
        let slices = grid(4);
        assert_eq!(slices, vec![(0.0, 0.25), (0.25, 0.5), (0.5, 0.75), (0.75, 1.0)]);
    }

    /// Four hits of decaying noise-like tone, a quarter of a second apart.
    fn loop_with_hits(rate: f32, hits: &[f32]) -> Sample {
        let frames = rate as usize;
        let mut left = vec![0.0f32; frames];
        for &at in hits {
            let start = (at * rate) as usize;
            for n in 0..(rate * 0.15) as usize {
                if start + n < frames {
                    let decay = (-(n as f32) / (rate * 0.03)).exp();
                    left[start + n] += decay * ((n as f32 * 0.37).sin() + (n as f32 * 1.13).sin()) * 0.4;
                }
            }
        }
        Sample::from_frames("loop", rate, left, None)
    }

    #[test]
    fn finds_the_hits() {
        let hits = [0.0, 0.25, 0.5, 0.75];
        let sample = loop_with_hits(48_000.0, &hits);
        let slices = transients(&sample, 16, 0.5);
        assert_eq!(slices.len(), 4, "{slices:?}");
        for ((start, _), hit) in slices.iter().zip(hits) {
            assert!((start - hit).abs() < 0.012, "{start} vs {hit}");
        }
        assert_eq!(slices.last().unwrap().1, 1.0);
        for w in slices.windows(2) {
            assert_eq!(w[0].1, w[1].0);
        }
    }

    #[test]
    fn keeps_to_the_maximum() {
        let sample = loop_with_hits(48_000.0, &[0.0, 0.2, 0.4, 0.6, 0.8]);
        assert_eq!(transients(&sample, 3, 0.5).len(), 3);
    }

    #[test]
    fn silence_is_one_slice() {
        let sample = Sample::from_frames("quiet", 48_000.0, vec![0.0; 48_000], None);
        assert_eq!(transients(&sample, 16, 1.0), vec![(0.0, 1.0)]);
    }
}
