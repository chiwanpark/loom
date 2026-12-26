use std::collections::BTreeMap;

use loom_config::ModelCost;
use loom_proto::Usage;

const ANTHROPIC: &str = "anthropic";

const fn price(input: f64, output: f64, cache_write: f64, cache_read: f64) -> ModelCost {
    ModelCost {
        input,
        output,
        cache_write,
        cache_read,
    }
}

struct LongPrompt {
    above: u64,
    cost: ModelCost,
}

struct Entry {
    models: &'static [&'static str],
    cost: ModelCost,
    long_prompt: Option<LongPrompt>,
}

const fn entry(models: &'static [&'static str], cost: ModelCost) -> Entry {
    Entry {
        models,
        cost,
        long_prompt: None,
    }
}

const BUILT_IN: &[Entry] = &[
    entry(
        &["claude-fable-5-2", "claude-mythos-5-2"],
        price(8.0, 40.0, 10.0, 0.2),
    ),
    entry(
        &["claude-fable-5-1", "claude-mythos-5-1"],
        price(10.0, 50.0, 12.5, 0.25),
    ),
    entry(
        &["claude-fable-5", "claude-mythos-5"],
        price(10.0, 50.0, 12.5, 1.0),
    ),
    entry(
        &["claude-opus-5-6", "claude-opus-5-5"],
        price(4.0, 20.0, 5.0, 0.2),
    ),
    entry(
        &[
            "claude-opus-5",
            "claude-opus-4-8",
            "claude-opus-4-7",
            "claude-opus-4-6",
            "claude-opus-4-5",
        ],
        price(5.0, 25.0, 6.25, 0.5),
    ),
    entry(
        &["claude-opus-4-1", "claude-opus-4"],
        price(15.0, 75.0, 18.75, 1.5),
    ),
    entry(
        &["claude-sonnet-5-6", "claude-sonnet-5-5"],
        price(2.0, 10.0, 2.5, 0.1),
    ),
    entry(&["claude-sonnet-5"], price(2.0, 10.0, 2.5, 0.2)),
    entry(
        &[
            "claude-sonnet-4-6",
            "claude-sonnet-4-5",
            "claude-sonnet-4",
            "claude-3-7-sonnet",
            "claude-3-5-sonnet",
        ],
        price(3.0, 15.0, 3.75, 0.3),
    ),
    Entry {
        models: &["claude-haiku-5-5"],
        cost: price(0.1, 0.5, 0.125, 0.01),
        long_prompt: Some(LongPrompt {
            above: 100_000,
            cost: price(0.5, 2.5, 0.625, 0.05),
        }),
    },
    entry(&["claude-haiku-4-5"], price(1.0, 5.0, 1.25, 0.1)),
    entry(&["claude-3-5-haiku"], price(0.8, 4.0, 1.0, 0.08)),
];

fn canonical(model: &str) -> String {
    let model = model.trim().to_ascii_lowercase();
    let model = model.strip_suffix("[1m]").unwrap_or(&model);
    match model.rsplit_once('-') {
        Some((name, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => {
            name.to_owned()
        }
        _ => model.to_owned(),
    }
}

fn family_and_version(model: &str) -> Option<(&str, Vec<u32>)> {
    let parts = model.strip_prefix("claude-")?.split(['-', '.']);
    let (numbers, names): (Vec<&str>, Vec<&str>) =
        parts.partition(|part| part.parse::<u32>().is_ok());
    let version = numbers.iter().filter_map(|n| n.parse().ok()).collect();
    Some((*names.first()?, version))
}

fn closest(model: &str) -> Option<&'static Entry> {
    let (family, wanted) = family_and_version(model)?;
    let known: Vec<_> = BUILT_IN
        .iter()
        .flat_map(|entry| entry.models.iter().map(move |name| (entry, name)))
        .filter_map(|(entry, name)| {
            let (known_family, version) = family_and_version(name)?;
            (known_family == family).then_some((entry, version))
        })
        .collect();
    let older = known.iter().filter(|(_, version)| *version <= wanted);
    older
        .max_by(|a, b| a.1.cmp(&b.1))
        .or_else(|| known.iter().min_by(|a, b| a.1.cmp(&b.1)))
        .map(|(entry, _)| *entry)
}

fn built_in(model: &str, usage: &Usage) -> Option<&'static ModelCost> {
    let model = canonical(model);
    let entry = BUILT_IN
        .iter()
        .find(|entry| entry.models.contains(&model.as_str()))
        .or_else(|| closest(&model))?;
    Some(match &entry.long_prompt {
        Some(long) if usage.prompt_tokens() > long.above => &long.cost,
        _ => &entry.cost,
    })
}

fn apply(cost: &ModelCost, usage: &Usage) -> f64 {
    [
        (usage.input, cost.input),
        (usage.output, cost.output),
        (usage.cache_write, cost.cache_write),
        (usage.cache_read, cost.cache_read),
    ]
    .iter()
    .map(|&(tokens, price)| tokens as f64 * price / 1_000_000.0)
    .sum()
}

pub(crate) struct Pricing {
    configured: BTreeMap<String, ModelCost>,
}

impl Pricing {
    pub(crate) fn new(configured: BTreeMap<String, ModelCost>) -> Self {
        Self { configured }
    }

    pub(crate) fn cost(&self, model: &str, usage: &Usage) -> Option<f64> {
        if let Some(cost) = self.configured.get(model) {
            return Some(apply(cost, usage));
        }
        let (provider, name) = model.split_once('/')?;
        if provider != ANTHROPIC {
            return None;
        }
        built_in(name, usage).map(|cost| apply(cost, usage))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(input: u64, output: u64, cache_write: u64, cache_read: u64) -> Usage {
        Usage {
            input,
            output,
            cache_read,
            cache_write,
            reasoning: 0,
            total: input + output + cache_read + cache_write,
        }
    }

    fn close(actual: Option<f64>, expected: f64) {
        let actual = actual.expect("no cost");
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    #[test]
    fn prices_each_kind_of_token() {
        let pricing = Pricing::new(BTreeMap::new());
        let one_each = usage(1_000_000, 1_000_000, 1_000_000, 1_000_000);
        close(
            pricing.cost("anthropic/claude-opus-4-7", &one_each),
            5.0 + 25.0 + 6.25 + 0.5,
        );
        close(
            pricing.cost("anthropic/claude-sonnet-4-6", &usage(2_000, 500, 0, 10_000)),
            0.006 + 0.0075 + 0.003,
        );
        close(
            pricing.cost("anthropic/claude-opus-5-6", &one_each),
            4.0 + 20.0 + 5.0 + 0.2,
        );
        close(
            pricing.cost("anthropic/claude-sonnet-5-6", &one_each),
            2.0 + 10.0 + 2.5 + 0.1,
        );
    }

    #[test]
    fn matches_model_ids_without_their_suffixes() {
        let pricing = Pricing::new(BTreeMap::new());
        let output = usage(0, 1_000_000, 0, 0);
        close(
            pricing.cost("anthropic/claude-sonnet-4-5-20250929", &output),
            15.0,
        );
        close(
            pricing.cost("anthropic/claude-opus-4-20250514", &output),
            75.0,
        );
        close(
            pricing.cost("anthropic/claude-opus-4-1-20250805", &output),
            75.0,
        );
        close(pricing.cost("anthropic/claude-opus-4-6[1m]", &output), 25.0);
    }

    #[test]
    fn unknown_models_cost_as_much_as_the_closest_one_of_their_family() {
        let pricing = Pricing::new(BTreeMap::new());
        let output = usage(0, 1_000_000, 0, 0);
        for (model, price) in [
            ("claude-opus-5-7", 20.0),
            ("claude-opus-6", 20.0),
            ("claude-opus-6-20270301", 20.0),
            ("claude-opus-5-1", 25.0),
            ("claude-opus-4-9", 25.0),
            ("claude-3-opus-20240229", 75.0),
            ("claude-sonnet-5-7", 10.0),
            ("claude-sonnet-4-7", 15.0),
            ("claude-3-haiku-20240307", 4.0),
            ("claude-fable-6", 40.0),
        ] {
            close(pricing.cost(&format!("anthropic/{model}"), &output), price);
        }
        close(
            pricing.cost("anthropic/claude-haiku-6", &usage(100_001, 0, 0, 0)),
            0.0500005,
        );
        assert_eq!(pricing.cost("anthropic/claude-x", &output), None);
        assert_eq!(pricing.cost("anthropic/other-opus-5", &output), None);
        assert_eq!(pricing.cost("copilot/claude-opus-5-7", &output), None);
    }

    #[test]
    fn long_prompts_cost_more_where_the_price_list_says() {
        let pricing = Pricing::new(BTreeMap::new());
        close(
            pricing.cost("anthropic/claude-haiku-5-5", &usage(100_000, 0, 0, 0)),
            0.01,
        );
        close(
            pricing.cost("anthropic/claude-haiku-5-5", &usage(1_000, 0, 0, 100_000)),
            0.0005 + 0.005,
        );
    }

    #[test]
    fn only_configured_models_of_other_providers_have_a_cost() {
        let tokens = usage(1_000_000, 1_000_000, 0, 1_000_000);
        assert_eq!(
            Pricing::new(BTreeMap::new()).cost("copilot/claude-opus-4-7", &tokens),
            None
        );
        let pricing = Pricing::new(BTreeMap::from([
            ("openai/gpt-5".to_owned(), price(1.25, 10.0, 0.0, 0.125)),
            (
                "anthropic/claude-opus-4-7".to_owned(),
                price(1.0, 1.0, 1.0, 1.0),
            ),
        ]));
        close(pricing.cost("openai/gpt-5", &tokens), 1.25 + 10.0 + 0.125);
        close(pricing.cost("anthropic/claude-opus-4-7", &tokens), 3.0);
        assert_eq!(pricing.cost("openai/gpt-4o", &tokens), None);
        assert_eq!(pricing.cost("claude-opus-4-7", &tokens), None);
    }
}
