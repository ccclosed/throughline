//! Token accounting shared by every parser.

use serde::{Deserialize, Serialize};

/// Normalized token usage for a single step or a whole session.
///
/// Providers report usage differently; parsers normalize into these fields:
/// * `input` – uncached prompt tokens
/// * `cache_read` – prompt tokens served from the prompt cache
/// * `cache_write` – prompt tokens written to the prompt cache
/// * `output` – generated tokens (including reasoning tokens, when reported)
/// * `reasoning` – subset of `output` that was reasoning, kept for display only
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
}

impl TokenUsage {
    pub const ZERO: Self = Self {
        input: 0,
        output: 0,
        cache_read: 0,
        cache_write: 0,
        reasoning: 0,
    };

    pub fn new(input: u64, output: u64) -> Self {
        Self {
            input,
            output,
            ..Self::ZERO
        }
    }

    /// All billable tokens. `reasoning` is not added because it is a subset of
    /// `output` for every provider we support.
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    pub fn prompt_tokens(&self) -> u64 {
        self.input + self.cache_read + self.cache_write
    }

    /// Fraction of prompt tokens that came from the cache, in `0.0..=1.0`.
    pub fn cache_hit_rate(&self) -> f64 {
        let prompt = self.prompt_tokens();
        if prompt == 0 {
            0.0
        } else {
            self.cache_read as f64 / prompt as f64
        }
    }

    pub fn add_assign(&mut self, other: Self) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.reasoning += other.reasoning;
    }

    pub fn is_zero(&self) -> bool {
        *self == Self::ZERO
    }

    /// `12.3k` style compact rendering used in badges.
    pub fn compact(&self) -> String {
        compact_count(self.total())
    }
}

pub fn compact_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => {
            let v = n as f64 / 1_000.0;
            if v >= 100.0 {
                format!("{v:.0}k")
            } else {
                format!("{v:.1}k")
            }
        }
        1_000_000..=999_999_999 => {
            let v = n as f64 / 1_000_000.0;
            if v >= 100.0 {
                format!("{v:.0}M")
            } else {
                format!("{v:.1}M")
            }
        }
        _ => {
            let v = n as f64 / 1_000_000_000.0;
            format!("{v:.1}B")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_exclude_reasoning_subset() {
        let usage = TokenUsage {
            input: 10,
            output: 20,
            cache_read: 30,
            cache_write: 40,
            reasoning: 15,
        };
        assert_eq!(usage.total(), 100);
        assert_eq!(usage.prompt_tokens(), 80);
        assert!((usage.cache_hit_rate() - 30.0 / 80.0).abs() < 1e-9);
    }

    #[test]
    fn cache_rate_is_zero_without_prompt_tokens() {
        assert_eq!(TokenUsage::ZERO.cache_hit_rate(), 0.0);
    }

    #[test]
    fn compact_formats_ranges() {
        assert_eq!(compact_count(999), "999");
        assert_eq!(compact_count(1_500), "1.5k");
        assert_eq!(compact_count(123_456), "123k");
        assert_eq!(compact_count(2_500_000), "2.5M");
    }
}
