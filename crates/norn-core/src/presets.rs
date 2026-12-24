//! Built-in provider presets and model pricing tables (with user overrides in
//! `$DATA/presets/providers.json` and `$DATA/pricing.json`).

use std::io::Write;
use std::path::Path;

use norn_protocol::providers::{ModelPrice, ProviderPreset};

const DEFAULT_PRESETS_JSON: &str = include_str!("../../../presets/providers.json");
const DEFAULT_PRICING_JSON: &str = include_str!("../../../presets/pricing.json");

pub fn default_presets() -> Vec<ProviderPreset> {
    serde_json::from_str(DEFAULT_PRESETS_JSON).expect("bundled presets/providers.json must be valid")
}

pub fn load_presets(data_dir: &Path) -> Vec<ProviderPreset> {
    let custom = data_dir.join("presets").join("providers.json");
    if let Ok(text) = std::fs::read_to_string(&custom) {
        match serde_json::from_str::<Vec<ProviderPreset>>(&text) {
            Ok(list) => return list,
            Err(e) => tracing::warn!(path = %custom.display(), error = %e, "invalid custom presets; using defaults"),
        }
    }
    default_presets()
}

pub fn default_pricing() -> Vec<ModelPrice> {
    serde_json::from_str(DEFAULT_PRICING_JSON).expect("bundled presets/pricing.json must be valid")
}

pub fn load_pricing(data_dir: &Path) -> Vec<ModelPrice> {
    let custom = data_dir.join("pricing.json");
    if let Ok(text) = std::fs::read_to_string(&custom) {
        match serde_json::from_str::<Vec<ModelPrice>>(&text) {
            Ok(list) => return list,
            Err(e) => tracing::warn!(path = %custom.display(), error = %e, "invalid custom pricing; using defaults"),
        }
    }
    default_pricing()
}

pub fn save_pricing(data_dir: &Path, prices: &[ModelPrice]) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = data_dir.join("pricing.json");
    let tmp = data_dir.join("pricing.json.tmp");
    let json = serde_json::to_vec_pretty(prices).map_err(std::io::Error::other)?;
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Finds the best matching price entry for `model` using longest prefix match
/// (case-insensitive; also tries stripping a `vendor/` prefix like `openai/`).
pub fn find_price<'a>(prices: &'a [ModelPrice], model: &str) -> Option<&'a ModelPrice> {
    let lower = model.trim().to_ascii_lowercase();
    let stripped = lower.split_once('/').map_or(lower.as_str(), |(_, rest)| rest);
    let mut best: Option<(&ModelPrice, usize)> = None;
    for p in prices {
        let key = p.model.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        if (lower == key || lower.starts_with(&key) || stripped == key || stripped.starts_with(&key))
            && best.is_none_or(|(_, len)| key.len() > len)
        {
            best = Some((p, key.len()));
        }
    }
    best.map(|(p, _)| p)
}

/// Computes cost in micro-USD (1 USD = 1_000_000 micros).
/// Because `$X / 1_000_000 tokens == X micro-USD / token`, multiplying token
/// count by the per-million rate yields micro-USD directly.
pub fn cost_micros(
    price: &ModelPrice,
    input_tokens: i64,
    output_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
) -> i64 {
    let total = (input_tokens.max(0) as f64) * price.input_per_million
        + (output_tokens.max(0) as f64) * price.output_per_million
        + (cache_read_tokens.max(0) as f64) * price.cache_read_per_million
        + (cache_write_tokens.max(0) as f64) * price.cache_write_per_million;
    total.round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_presets_and_pricing_parse() {
        let presets = default_presets();
        assert!(presets.len() >= 5);
        assert!(presets.iter().any(|p| p.id == "anthropic-official"));
        assert!(presets.iter().any(|p| p.id == "openai-official"));

        let pricing = default_pricing();
        assert!(pricing.len() >= 10);
        let sonnet = find_price(&pricing, "claude-sonnet-4-5-20250929").unwrap();
        assert_eq!(sonnet.model, "claude-sonnet-4");
        let gpt = find_price(&pricing, "openai/gpt-5.3-codex").unwrap();
        assert_eq!(gpt.model, "gpt-5");
        // 1M input at $3 + 1M output at $15 = $18 = 18_000_000 micros.
        assert_eq!(cost_micros(sonnet, 1_000_000, 1_000_000, 0, 0), 18_000_000);
    }
}
