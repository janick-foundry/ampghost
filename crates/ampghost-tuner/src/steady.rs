use std::collections::VecDeque;

use crate::note::cents_between;

const REMEMBERED: usize = 5;
const NEEDED_IN_A_ROW: usize = 3;
const SAME_TONE_CENTS: f64 = 50.0;
const MISSES_UNTIL_SILENCE: u32 = 5;

#[derive(Debug, Default)]
pub(crate) struct Steady {
    recent: VecDeque<f64>,
    shown: Option<f64>,
    misses: u32,
}

impl Steady {
    pub(crate) fn push(&mut self, frequency: Option<f64>) -> Option<f64> {
        match frequency {
            Some(frequency) => self.remember(frequency),
            None => self.recent.clear(),
        }
        if self.recent.len() >= NEEDED_IN_A_ROW {
            self.misses = 0;
            self.shown = median(&self.recent);
        } else {
            self.misses += 1;
            if self.misses >= MISSES_UNTIL_SILENCE {
                self.shown = None;
            }
        }
        self.shown
    }

    fn remember(&mut self, frequency: f64) {
        let same_tone = self
            .recent
            .iter()
            .all(|earlier| cents_between(*earlier, frequency).abs() <= SAME_TONE_CENTS);
        if !same_tone {
            self.recent.clear();
        }
        self.recent.push_back(frequency);
        if self.recent.len() > REMEMBERED {
            self.recent.pop_front();
        }
    }
}

fn median(frequencies: &VecDeque<f64>) -> Option<f64> {
    let mut sorted = frequencies.iter().copied().collect::<Vec<_>>();
    sorted.sort_by(f64::total_cmp);
    sorted.get(sorted.len() / 2).copied()
}
