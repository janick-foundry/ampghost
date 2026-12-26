use std::iter;

const LOWEST_FREQUENCY: u32 = 60;
const HIGHEST_FREQUENCY: u32 = 1400;
const QUIETEST_SWING: f64 = 0.002;
const CLEAREST_DIFFERENCE_LIMIT: f64 = 0.4;
const SIMILARLY_CLEAR_MARGIN: f64 = 0.2;

struct Candidate {
    period: f64,
    difference: f64,
}

pub(crate) fn detect(samples: &[f64], sample_rate: u32) -> Option<f64> {
    if swing(samples) < QUIETEST_SWING {
        return None;
    }
    let shortest = usize::try_from(sample_rate / HIGHEST_FREQUENCY).ok()?;
    let longest = usize::try_from(sample_rate / LOWEST_FREQUENCY).ok()?;
    let compared = samples.len().checked_sub(longest + 1)?;
    let curve = normalized_differences(samples, compared, longest + 1);
    let candidates = curve
        .windows(3)
        .zip(1_u32..)
        .skip(shortest.saturating_sub(1))
        .filter_map(|(around, lag)| {
            let &[before, difference, after] = around else {
                return None;
            };
            (difference <= before && difference < after).then(|| Candidate {
                period: f64::from(lag)
                    + (before - after) / (2.0 * (before - 2.0 * difference + after)),
                difference,
            })
        })
        .collect::<Vec<_>>();
    let clearest = candidates
        .iter()
        .map(|candidate| candidate.difference)
        .fold(f64::INFINITY, f64::min);
    if clearest >= CLEAREST_DIFFERENCE_LIMIT {
        return None;
    }
    candidates
        .iter()
        .find(|candidate| candidate.difference <= clearest + SIMILARLY_CLEAR_MARGIN)
        .map(|candidate| f64::from(sample_rate) / candidate.period)
}

fn swing(samples: &[f64]) -> f64 {
    let highest = samples.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let lowest = samples.iter().copied().fold(f64::INFINITY, f64::min);
    highest - lowest
}

fn normalized_differences(samples: &[f64], compared: usize, longest: usize) -> Vec<f64> {
    let mut total = 0.0;
    let normalized = (1..=longest).zip(1_u32..).map(|(lag, count)| {
        let difference = samples
            .iter()
            .zip(samples.iter().skip(lag))
            .take(compared)
            .map(|(sample, later)| (sample - later) * (sample - later))
            .sum::<f64>();
        total += difference;
        if total > 0.0 {
            difference * f64::from(count) / total
        } else {
            1.0
        }
    });
    iter::once(1.0).chain(normalized).collect()
}
