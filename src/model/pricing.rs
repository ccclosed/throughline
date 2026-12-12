//! Approximate USD pricing for known models.
//!
//! The numbers are per million tokens and are intentionally a small, editable
//! table: traces are for estimation, not for billing. When a log already carries
//! a real cost (OpenCode does), parsers keep that number instead.

use crate::model::tokens::TokenUsage;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPricing {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cache_read_per_mtok: f64,
    pub cache_write_per_mtok: f64,
}

impl ModelPricing {
    pub const fn new(input: f64, output: f64, cache_read: f64, cache_write: f64) -> Self {
        Self {
            input_per_mtok: input,
            output_per_mtok: output,
            cache_read_per_mtok: cache_read,
            cache_write_per_mtok: cache_write,
        }
    }

    pub fn cost(&self, usage: TokenUsage) -> f64 {
        (usage.input as f64 * self.input_per_mtok
            + usage.output as f64 * self.output_per_mtok
            + usage.cache_read as f64 * self.cache_read_per_mtok
            + usage.cache_write as f64 * self.cache_write_per_mtok)
            / 1_000_000.0
    }
}

/// Best-effort pricing lookup. Matching is case-insensitive and by substring,
/// so dated snapshots (`claude-sonnet-4-20250514`) resolve too.
pub fn pricing_for(model: &str) -> Option<ModelPricing> {
    let m = model.to_ascii_lowercase();
    if m.contains("opus") {
        Some(ModelPricing::new(15.0, 75.0, 1.5, 18.75))
    } else if m.contains("sonnet") {
        Some(ModelPricing::new(3.0, 15.0, 0.3, 3.75))
    } else if m.contains("haiku") {
        Some(ModelPricing::new(0.8, 4.0, 0.08, 1.0))
    } else if m.contains("gpt-5") || m.contains("codex") {
        Some(ModelPricing::new(1.25, 10.0, 0.125, 0.0))
    } else if m.contains("gpt-4.1") {
        Some(ModelPricing::new(2.0, 8.0, 0.5, 0.0))
    } else if m.contains("o3") || m.contains("o4") {
        Some(ModelPricing::new(2.0, 8.0, 0.5, 0.0))
    } else if m.contains("gemini-2.5-pro") {
        Some(ModelPricing::new(1.25, 10.0, 0.31, 0.0))
    } else if m.contains("gemini-2.5-flash") {
        Some(ModelPricing::new(0.3, 2.5, 0.075, 0.0))
    } else if m.contains("deepseek") {
        Some(ModelPricing::new(0.28, 0.42, 0.014, 0.0))
    } else if m.contains("qwen") || m.contains("subq") || m.contains("savant") {
        Some(ModelPricing::new(0.3, 1.2, 0.03, 0.0))
    } else {
        None
    }
}

/// Estimated cost in USD. Unknown models cost `0.0` rather than a made-up price.
pub fn estimate_cost(model: Option<&str>, usage: TokenUsage) -> f64 {
    model
        .and_then(pricing_for)
        .map(|p| p.cost(usage))
        .unwrap_or(0.0)
}

pub fn format_usd(cost: f64) -> String {
    if cost == 0.0 {
        "$0.00".to_string()
    } else if cost < 0.01 {
        format!("${cost:.4}")
    } else if cost < 100.0 {
        format!("${cost:.2}")
    } else {
        format!("${cost:.0}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_dated_snapshots() {
        assert!(pricing_for("claude-sonnet-4-20250514").is_some());
        assert!(pricing_for("gpt-5-codex").is_some());
        assert!(pricing_for("totally-unknown").is_none());
    }

    #[test]
    fn sonnet_cost_is_sane() {
        let usage = TokenUsage {
            input: 1_000_000,
            output: 1_000_000,
            ..TokenUsage::ZERO
        };
        let cost = estimate_cost(Some("claude-sonnet-4"), usage);
        assert!((cost - 18.0).abs() < 1e-9);
    }

    #[test]
    fn unknown_model_is_free_estimate() {
        assert_eq!(estimate_cost(Some("nope"), TokenUsage::new(10, 10)), 0.0);
        assert_eq!(estimate_cost(None, TokenUsage::new(10, 10)), 0.0);
    }
}
