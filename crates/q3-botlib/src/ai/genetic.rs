//! Genetic selection of bots for weight-configuration breeding.
//!
//! Port of `code/botlib/be_ai_gen.c`. Random numbers come from the shared
//! AI generator ([`crate::ai::weight::CRand`] in `Botlib::weights.rng`).

use crate::ai::weight::CRand;
use crate::{Botlib, PRT_WARNING};

/// `GeneticSelection`: picks the index of a non-negative ranking.
///
/// As in retail the weighted pick is broken: the running sum is reduced
/// until it reaches zero, so it returns the last valid index whenever the
/// sum is positive. ioq3 fix: the unused random value is no longer drawn.
/// With all rankings 0 a random valid index is chosen.
fn genetic_selection(rankings: &[f32], rng: &mut CRand) -> usize {
    let numranks = rankings.len();
    if numranks == 0 {
        return 0;
    }
    let mut sum: f32 = rankings.iter().filter(|&&r| r >= 0.0).sum();
    if sum > 0.0 {
        for (i, &r) in rankings.iter().enumerate() {
            if r < 0.0 {
                continue;
            }
            sum -= r;
            if sum <= 0.0 {
                return i;
            }
        }
    }
    let mut index = ((rng.random() * numranks as f32) as usize).min(numranks - 1);
    for _ in 0..numranks {
        if rankings[index] >= 0.0 {
            return index;
        }
        index = (index + 1) % numranks;
    }
    0
}

impl Botlib {
    /// `GeneticParentsAndChildSelection`: two parents among the best
    /// ranked bots and a child among the worst. `ranks` holds one ranking
    /// per bot (negative for bots that don't take part). Returns
    /// `(parent1, parent2, child)`, or `None` (with a warning) for more
    /// than 256 bots or fewer than 3 valid ones.
    pub fn bot_genetic_parents_and_child_selection(&mut self, ranks: &[f32]) -> Option<(i32, i32, i32)> {
        if ranks.len() > 256 {
            bot_print!(PRT_WARNING, "GeneticParentsAndChildSelection: too many bots\n");
            return None;
        }
        if ranks.iter().filter(|&&r| r >= 0.0).count() < 3 {
            bot_print!(PRT_WARNING, "GeneticParentsAndChildSelection: too few valid bots\n");
            return None;
        }
        let rng = &mut self.weights.rng;
        let mut rankings = ranks.to_vec();
        let parent1 = genetic_selection(&rankings, rng);
        rankings[parent1] = -1.0;
        let parent2 = genetic_selection(&rankings, rng);
        rankings[parent2] = -1.0;
        // invert the remaining rankings so the worst bot is the likeliest
        let max = rankings.iter().copied().filter(|&r| r >= 0.0).fold(0.0f32, f32::max);
        for r in rankings.iter_mut().filter(|r| **r >= 0.0) {
            *r = max - *r;
        }
        let child = genetic_selection(&rankings, rng);
        Some((parent1 as i32, parent2 as i32, child as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection() {
        let mut bl = Botlib::default();
        assert_eq!(bl.bot_genetic_parents_and_child_selection(&[1.0, -1.0, 2.0]), None);
        let (p1, p2, c) = bl.bot_genetic_parents_and_child_selection(&[5.0, 1.0, 3.0, -1.0, 2.0]).unwrap();
        assert!(p1 != p2 && p1 != c && p2 != c);
        for i in [p1, p2, c] {
            assert_ne!(i, 3);
        }
        // all-zero rankings fall back to random picks
        let (p1, p2, c) = bl.bot_genetic_parents_and_child_selection(&[0.0; 4]).unwrap();
        assert!(p1 != p2 && (0..4).contains(&c));
    }
}
