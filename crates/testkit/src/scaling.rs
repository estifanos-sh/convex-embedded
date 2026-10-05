//! The scaling law every counted path obeys (AGENTS.md, Shape: "No path is quadratic"). Hegel
//! draws a workload's shape, a size for every dimension the path could multiply, and one dimension
//! to multiply; the path runs at the shape and again with that dimension `factor` times larger and
//! every other held, and each counter it reports may grow only as that dimension's `Growth`
//! allows, times a logarithmic factor. A failure shrinks to the smallest shape that breaks the law
//! and names the dimension and the counter that outgrew it.

use hegel::generators as gs;
use hegel::{Hegel, Settings, TestCase};

/// How a path's counted work may grow with one dimension of its workload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Growth {
    /// Not at all: the same work beside any amount of it, but for a counter's slack.
    Constant,
    /// Not at all but for the logarithmic factor: a read of what renders, whatever lies elsewhere.
    Flat,
    /// At most in proportion: the path touches each unit of the dimension a bounded number of
    /// times.
    Linear,
}

/// One size a workload can grow in, drawn from `low..=high` at the base shape.
#[derive(Clone, Copy, Debug)]
pub struct Dimension {
    pub name: &'static str,
    pub low: u64,
    pub high: u64,
    pub growth: Growth,
}

impl Dimension {
    #[must_use]
    pub const fn constant(name: &'static str, low: u64, high: u64) -> Self {
        Self {
            name,
            low,
            high,
            growth: Growth::Constant,
        }
    }

    #[must_use]
    pub const fn flat(name: &'static str, low: u64, high: u64) -> Self {
        Self {
            name,
            low,
            high,
            growth: Growth::Flat,
        }
    }

    #[must_use]
    pub const fn linear(name: &'static str, low: u64, high: u64) -> Self {
        Self {
            name,
            low,
            high,
            growth: Growth::Linear,
        }
    }
}

/// A drawn workload: a size for every dimension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    sizes: Vec<(&'static str, u64)>,
}

impl Shape {
    /// The size of dimension `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> u64 {
        self.sizes
            .iter()
            .find(|(dimension, _)| *dimension == name)
            .map_or_else(
                || panic!("the shape has no dimension {name}"),
                |(_, size)| *size,
            )
    }

    /// The size of dimension `name` as a count of things.
    #[must_use]
    pub fn count(&self, name: &str) -> usize {
        usize::try_from(self.get(name)).expect("a drawn size fits a usize")
    }

    fn scaled(&self, name: &str, factor: u64) -> Self {
        Self {
            sizes: self
                .sizes
                .iter()
                .map(|&(dimension, size)| {
                    (
                        dimension,
                        if dimension == name {
                            size * factor
                        } else {
                            size
                        },
                    )
                })
                .collect(),
        }
    }
}

impl std::fmt::Display for Shape {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, (name, size)) in self.sizes.iter().enumerate() {
            let separator = if index == 0 { "" } else { ", " };
            write!(formatter, "{separator}{name}={size}")?;
        }
        Ok(())
    }
}

/// What one run of a path counted: work units, bytes, blocks, frames, each under its own name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Work {
    counters: Vec<(String, u64)>,
}

impl Work {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: u64) -> Self {
        self.counters.push((name.into(), value));
        self
    }

    fn get(&self, name: &str) -> Option<u64> {
        self.counters
            .iter()
            .find(|(counter, _)| *counter == name)
            .map(|(_, value)| *value)
    }
}

/// The scaling law of one path over its dimensions.
#[derive(Clone, Debug)]
pub struct Scaling {
    dimensions: Vec<Dimension>,
    factor: u64,
    slack: Vec<(&'static str, u64)>,
    steady: Vec<&'static str>,
}

impl Scaling {
    /// The law over `dimensions`, each multiplied tenfold.
    #[must_use]
    pub fn new(dimensions: &[Dimension]) -> Self {
        assert!(!dimensions.is_empty(), "a scaling law needs a dimension");
        Self {
            dimensions: dimensions.to_vec(),
            factor: 10,
            slack: Vec::new(),
            steady: Vec::new(),
        }
    }

    /// Multiply the drawn dimension by `factor` instead.
    #[must_use]
    pub fn factor(mut self, factor: u64) -> Self {
        assert!(factor > 1, "a scaling factor multiplies");
        self.factor = factor;
        self
    }

    /// Allow `counter` a fixed `amount` beyond its bound: the constant a run spends whatever its
    /// size, such as a table or cache allocated once. A counter takes the slack named for it, else
    /// the slack named for its last word, so `bytes` covers `read bytes` and `write bytes`.
    #[must_use]
    pub fn slack(mut self, counter: &'static str, amount: u64) -> Self {
        self.slack.push((counter, amount));
        self
    }

    /// Hold `counter` (or every counter whose last word it is) level whatever dimension grows,
    /// within its slack: a ratio such as bytes per byte stored, or work per row.
    #[must_use]
    pub fn steady(mut self, counter: &'static str) -> Self {
        self.steady.push(counter);
        self
    }

    /// Check the law on Hegel-drawn shapes under `settings`; `measure` runs the path at a shape.
    pub fn run(&self, settings: Settings, mut measure: impl FnMut(&Shape) -> Work) {
        Hegel::new(|tc: TestCase| self.check(&tc, &mut measure))
            .settings(settings)
            .run();
    }

    /// One case: draw a shape and a dimension, measure both shapes and judge every counter.
    pub fn check(&self, tc: &TestCase, measure: &mut dyn FnMut(&Shape) -> Work) {
        let shape = Shape {
            sizes: self
                .dimensions
                .iter()
                .map(|dimension| {
                    let size = gs::integers::<u64>()
                        .min_value(dimension.low)
                        .max_value(dimension.high);
                    (dimension.name, tc.draw_named(dimension.name, size))
                })
                .collect(),
        };
        let chosen = tc.draw_named(
            "multiplied",
            gs::integers::<usize>().max_value(self.dimensions.len() - 1),
        );
        let dimension = self.dimensions[chosen];
        let grown = shape.scaled(dimension.name, self.factor);
        tc.note(&format!(
            "multiplying {} by {}",
            dimension.name, self.factor
        ));
        let base = measure(&shape);
        let scaled = measure(&grown);
        let allowed = self.allowed(dimension, shape.get(dimension.name));
        for (counter, before) in &base.counters {
            let (counter, before) = (counter.as_str(), *before);
            let after = scaled
                .get(counter)
                .unwrap_or_else(|| panic!("the scaled run did not count {counter}"));
            let slack = self.slack_of(counter);
            let growth = if self.steady.iter().any(|name| Self::names(name, counter)) {
                1.0
            } else {
                allowed
            };
            let bound = growth * as_float(before) + as_float(slack);
            assert!(
                as_float(after) <= bound,
                "{counter} grew from {before} to {after} when {} went from {} to {} \
                 (at most {growth:.2}x plus {slack}), at {shape}",
                dimension.name,
                shape.get(dimension.name),
                grown.get(dimension.name),
            );
        }
        for (counter, after) in &scaled.counters {
            if base.get(counter).is_none() {
                let slack = self.slack_of(counter);
                assert!(
                    *after <= slack,
                    "{counter} counted {after} when {} went from {} to {}, where it counted \
                     nothing (at most {slack}), at {shape}",
                    dimension.name,
                    shape.get(dimension.name),
                    grown.get(dimension.name),
                );
            }
        }
    }

    /// The growth `dimension` allows from size `size`: none for a constant one, else its own
    /// factor times the logarithmic factor `log(factor * size + 2) / log(size + 2)` an index
    /// lookup over it may add.
    fn allowed(&self, dimension: Dimension, size: u64) -> f64 {
        let growth = match dimension.growth {
            Growth::Constant => return 1.0,
            Growth::Flat => 1.0,
            Growth::Linear => as_float(self.factor),
        };
        let logarithm = as_float(self.factor * size + 2).log2() / as_float(size + 2).log2();
        growth * logarithm
    }

    fn slack_of(&self, counter: &str) -> u64 {
        self.slack
            .iter()
            .find(|(name, _)| *name == counter)
            .or_else(|| {
                self.slack
                    .iter()
                    .find(|(name, _)| Self::names(name, counter))
            })
            .map_or(0, |(_, amount)| *amount)
    }

    /// Whether `name` is `counter` or its last word.
    fn names(name: &str, counter: &str) -> bool {
        counter == name || counter.rsplit(' ').next() == Some(name)
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "counters far below 2^52, compared within a ratio"
)]
fn as_float(value: u64) -> f64 {
    value as f64
}
