//! API list prices (USD per 1M tokens). Used to show what the usage would
//! cost on the pay-as-you-go API; subscription plans are not billed this way.

pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
}

impl Price {
    const fn new(input: f64, output: f64, cache_read: f64) -> Self {
        Self {
            input,
            output,
            cache_read,
        }
    }
}

/// Ordered by prefix: more specific ids must come before shorter ones.
const TABLE: &[(&str, Price)] = &[
    ("claude-fable-5-1", Price::new(10.0, 50.0, 0.25)),
    ("claude-mythos-5-1", Price::new(10.0, 50.0, 0.25)),
    ("claude-fable-5", Price::new(10.0, 50.0, 1.0)),
    ("claude-mythos-5", Price::new(10.0, 50.0, 1.0)),
    ("claude-opus-5-5", Price::new(4.0, 20.0, 0.2)),
    ("claude-opus-5", Price::new(5.0, 25.0, 0.5)),
    ("claude-opus-4-8", Price::new(5.0, 25.0, 0.5)),
    ("claude-opus-4-7", Price::new(5.0, 25.0, 0.5)),
    ("claude-opus-4-6", Price::new(5.0, 25.0, 0.5)),
    ("claude-opus-4-5", Price::new(5.0, 25.0, 0.5)),
    ("claude-opus-4", Price::new(15.0, 75.0, 1.5)),
    ("claude-sonnet-5", Price::new(2.0, 10.0, 0.2)),
    ("claude-sonnet-4", Price::new(3.0, 15.0, 0.3)),
    ("claude-3-7-sonnet", Price::new(3.0, 15.0, 0.3)),
    ("claude-haiku-4-5", Price::new(1.0, 5.0, 0.1)),
    ("claude-3-5-haiku", Price::new(0.8, 4.0, 0.08)),
];

pub fn lookup(model: &str) -> Option<&'static Price> {
    TABLE
        .iter()
        .find(|(p, _)| model.starts_with(p))
        .map(|(_, price)| price)
}

/// Cost in USD for one message's usage.
/// Cache writes: 5-minute TTL at 1.25x input, 1-hour TTL at 2x input.
pub fn cost(
    model: &str,
    fast: bool,
    input: u64,
    output: u64,
    cache_write_5m: u64,
    cache_write_1h: u64,
    cache_read: u64,
) -> f64 {
    let Some(p) = lookup(model) else { return 0.0 };
    let m = 1_000_000.0;
    let usd = input as f64 * p.input / m
        + output as f64 * p.output / m
        + cache_write_5m as f64 * p.input * 1.25 / m
        + cache_write_1h as f64 * p.input * 2.0 / m
        + cache_read as f64 * p.cache_read / m;
    // Fast mode is billed at 2x the standard rate.
    if fast {
        usd * 2.0
    } else {
        usd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longer_ids_match_before_their_prefix() {
        assert_eq!(lookup("claude-fable-5-1").unwrap().cache_read, 0.25);
        assert_eq!(lookup("claude-fable-5").unwrap().cache_read, 1.0);
        assert_eq!(lookup("claude-opus-5-5").unwrap().input, 4.0);
        assert_eq!(lookup("claude-opus-5").unwrap().input, 5.0);
        assert_eq!(lookup("claude-opus-4-8").unwrap().input, 5.0);
        assert_eq!(lookup("claude-opus-4-20250514").unwrap().input, 15.0);
        assert!(lookup("<synthetic>").is_none());
    }

    #[test]
    fn cost_applies_cache_and_fast_multipliers() {
        // 1M of each bucket on Opus 5: 5 + 25 + 6.25 + 10 + 0.5
        let m = 1_000_000;
        let usd = cost("claude-opus-5", false, m, m, m, m, m);
        assert!((usd - 46.75).abs() < 1e-9);
        assert!((cost("claude-opus-5", true, m, m, m, m, m) - 93.5).abs() < 1e-9);
        assert_eq!(cost("unknown-model", false, m, m, m, m, m), 0.0);
    }
}
