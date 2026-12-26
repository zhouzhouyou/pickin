use anyhow::{Result, ensure};
use serde::{Deserialize, Deserializer, de::Error};
use std::str::FromStr;

/// Relative aspect ratio tolerance. None disables the aspect filter.
#[derive(Clone, Copy)]
pub struct Aspect(pub Option<f64>);

impl Default for Aspect {
    fn default() -> Self {
        Self(Some(0.05))
    }
}

impl Aspect {
    pub fn accepts(self, a: f64, b: f64) -> bool {
        self.0
            .is_none_or(|limit| a.max(b) <= a.min(b) * (1. + limit + 1e-12))
    }
}

impl FromStr for Aspect {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        if s == "off" {
            return Ok(Self(None));
        }
        let value = match s.strip_suffix('%') {
            Some(number) => number.parse::<f64>()? / 100.,
            None => s.parse()?,
        };
        ensure!(
            value.is_finite() && value >= 0.,
            "expected a nonnegative ratio, percentage or off"
        );
        Ok(Self(Some(value)))
    }
}
impl<'de> Deserialize<'de> for Aspect {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            Number(f64),
            Text(String),
        }
        match Input::deserialize(deserializer)? {
            Input::Number(n) => n.to_string(),
            Input::Text(s) => s,
        }
        .parse()
        .map_err(D::Error::custom)
    }
}
