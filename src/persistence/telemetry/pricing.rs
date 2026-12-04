//! Operator-local model API tariffs. All arithmetic uses integer USD micros.
use crate::harness::ModelCallUsage;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

mod storage;
pub use storage::{load, replace};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub version: u32,
    pub models: Vec<ModelPrice>,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            version: 1,
            models: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPrice {
    pub harness: String,
    pub provider: String,
    pub model: String,
    pub billing: Billing,
}

/// Rates are USD micros per million tokens. A rate of 1,000,000 means USD 1 per million.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Billing {
    Subscription,
    Local,
    Metered { input: InputRates, output: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "counts", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputRates {
    /// The reported input total includes all cache tokens and all have the same rate.
    Combined { rate: u64 },
    /// The provider counts cache reads and writes within the reported input.
    Inclusive {
        regular: u64,
        cache_read: u64,
        cache_write: u64,
    },
    /// The provider reports ordinary input and both cache classes separately.
    Separate {
        regular: u64,
        cache_read: u64,
        cache_write: u64,
    },
}

impl Schedule {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.version == 1,
            "Unsupported model price schedule version"
        );
        anyhow::ensure!(self.models.len() <= 512, "Too many model price entries");
        let mut keys = BTreeSet::new();
        for model in &self.models {
            for field in [&model.harness, &model.provider, &model.model] {
                anyhow::ensure!(
                    !field.is_empty()
                        && field.trim() == field
                        && field.len() <= 256
                        && !field.chars().any(char::is_control),
                    "Invalid harness, provider or model identifier"
                );
            }
            anyhow::ensure!(
                keys.insert((&model.harness, &model.provider, &model.model)),
                "Duplicate harness, provider and model"
            );
        }
        Ok(())
    }

    pub fn revision(&self) -> String {
        format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(self).expect("serializable model prices"))
        )
    }

    pub fn price(
        &self,
        harness: &str,
        pinned_model: Option<&str>,
        call: &ModelCallUsage,
    ) -> Option<&ModelPrice> {
        let provider = call.provider.as_deref()?;
        let model = call.model.as_deref().or(pinned_model)?;
        self.models.iter().find(|entry| {
            entry.harness == harness && entry.provider == provider && entry.model == model
        })
    }
}

/// An estimate stays attached to the rate and schedule that produced it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppliedPrice {
    pub revision: String,
    pub model_price: ModelPrice,
    pub usd_micros: Option<u64>,
}

pub struct CapturedSchedule {
    configured: Option<(Schedule, String)>,
    pub diagnostic: Option<String>,
}

impl CapturedSchedule {
    pub fn load() -> Self {
        match load() {
            Ok(schedule) => {
                let revision = schedule.revision();
                Self {
                    configured: Some((schedule, revision)),
                    diagnostic: None,
                }
            }
            Err(error) => Self {
                configured: None,
                diagnostic: Some(error.to_string()),
            },
        }
    }

    pub fn quote(
        &self,
        harness: &str,
        pinned_model: Option<&str>,
        call: &ModelCallUsage,
    ) -> Option<AppliedPrice> {
        let (schedule, revision) = self.configured.as_ref()?;
        let price = schedule.price(harness, pinned_model, call)?;
        Some(AppliedPrice {
            revision: revision.clone(),
            model_price: price.clone(),
            usd_micros: price.billing.estimate(call),
        })
    }
}

impl Billing {
    /// Unknown or inconsistent quantities stay unpriced. Reasoning is part of output.
    pub fn estimate(&self, call: &ModelCallUsage) -> Option<u64> {
        let Self::Metered { input, output } = self else {
            return Some(0);
        };
        let charge = |n: Option<u64>, rate: u64| {
            if rate == 0 {
                Some(0)
            } else {
                n.map(|n| u128::from(n) * u128::from(rate))
            }
        };
        let input_charge = match input {
            InputRates::Combined { rate } => charge(call.input_tokens, *rate)?,
            InputRates::Inclusive {
                regular,
                cache_read,
                cache_write,
            } => {
                let subtotal = call.input_tokens?;
                let reads = call.cache_read_tokens;
                let writes = call.cache_write_tokens;
                let known_cached = reads.unwrap_or(0).checked_add(writes.unwrap_or(0))?;
                subtotal.checked_sub(known_cached)?;
                // Missing counts at the ordinary rate do not change the estimate.
                let reads = if cache_read == regular {
                    reads.unwrap_or(0)
                } else {
                    reads?
                };
                let writes = if cache_write == regular {
                    writes.unwrap_or(0)
                } else {
                    writes?
                };
                let ordinary = subtotal.checked_sub(reads)?.checked_sub(writes)?;
                charge(Some(ordinary), *regular)?
                    .checked_add(charge(Some(reads), *cache_read)?)?
                    .checked_add(charge(Some(writes), *cache_write)?)?
            }
            InputRates::Separate {
                regular,
                cache_read,
                cache_write,
            } => charge(call.input_tokens, *regular)?
                .checked_add(charge(call.cache_read_tokens, *cache_read)?)?
                .checked_add(charge(call.cache_write_tokens, *cache_write)?)?,
        };
        let total = input_charge.checked_add(charge(call.output_tokens, *output)?)?;
        u64::try_from(total.checked_add(500_000)? / 1_000_000).ok()
    }
}

#[cfg(test)]
mod tests;
