use crate::{Mode, Pair};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

/// Optional component floors and relative weights in RGBA, shape, structure order.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scoring {
    pub min_rgba: Option<f64>,
    pub min_shape: Option<f64>,
    pub min_structure: Option<f64>,
    pub weights: Option<[f64; 3]>,
}

impl Scoring {
    pub fn uses_shape(&self) -> bool {
        self.min_shape.is_some() || self.weights.is_some_and(|w| w[1] > 0.)
    }

    pub(crate) fn validate(&self, mode: Mode, external: bool) -> Result<()> {
        if *self == Self::default() {
            return Ok(());
        }
        ensure!(
            matches!(mode, Mode::Visual(_) | Mode::Similar(_)),
            "score settings require a visual or similar scan"
        );
        for limit in [self.min_rgba, self.min_shape, self.min_structure]
            .into_iter()
            .flatten()
        {
            ensure!(
                (0.0..=1.).contains(&limit),
                "component thresholds must be in [0,1]"
            );
        }
        if let Some(w) = self.weights {
            let sum = w.iter().sum::<f64>();
            ensure!(
                sum.is_finite() && sum > 0. && w.iter().all(|n| *n >= 0.),
                "weights must be finite, nonnegative and not all zero"
            );
            ensure!(
                !external,
                "external matchers compute their own scores; weights require built-in matching"
            );
        }
        ensure!(
            external || !self.uses_shape() || matches!(mode, Mode::Similar(_)),
            "shape scoring requires --level similar"
        );
        Ok(())
    }

    pub(crate) fn accepts(&self, p: &Pair) -> bool {
        [
            (self.min_rgba, p.rgba_score),
            (self.min_shape, p.shape_score),
            (self.min_structure, p.structure_score),
        ]
        .into_iter()
        .all(|(min, value)| min.is_none_or(|m| value.is_some_and(|v| v >= m)))
    }

    pub(crate) fn weighted(&self, rgba: f64, shape: Option<f64>, structure: f64) -> Option<f64> {
        let [r, s, t] = self.weights?;
        // Photos often have no foreground mask. Only available components vote.
        let s = if shape.is_some() { s } else { 0. };
        let sum = r + s + t;
        if sum == 0. {
            return None;
        }
        Some(((rgba * r + shape.unwrap_or_default() * s + structure * t) / sum).min(1.))
    }
}
