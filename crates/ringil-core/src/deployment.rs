//! Closed, data-only programs for replay. No host effect or path is accepted.

use std::num::{NonZeroU32, NonZeroU64};

use anyhow::{Context, Result, bail, ensure};
use galadril_ontology::semantic::Project;
use galadril_ontology::validation::{Contract, Limits, Scalar};
use galadril_ontology::{
    Declaration, FieldKind, ModuleVersion, Primitive, SymbolRef, TypeRef,
};
use serde::Deserialize;
pub use vision_orchestration::inference::{Backend, Shape, TensorSession};

use crate::gol::{Condition, Facts, checked, derivation, invariants};

/// Inference sessions are loaded once during staging from verified bytes.
pub trait Inference: Sized {
    /// Bind an installed engine, rejecting unknown ABIs.
    ///
    /// # Errors
    /// Returns an error on an incompatible or unusable model.
    fn load(engine: &str, weights: &[u8]) -> Result<Self>;

    /// Score one input without retaining borrowed observations.
    ///
    /// # Errors
    /// Rejects invalid tensors, unavailable sessions and arithmetic failures.
    fn score(&mut self, input: i32) -> Result<i32>;

    /// Fixed tensor layouts for a local feature extractor.
    fn tensor_layout(&self) -> Option<(&Shape, &Shape)> {
        None
    }

    /// Return only the approved fixed-point output of a borrowed tensor.
    ///
    /// # Errors
    /// Scalar providers and invalid or unrepresentable outputs fail closed.
    fn project(&mut self, _: &[f32], _: usize, _: NonZeroU32) -> Result<i32> {
        bail!("tensor input unavailable")
    }
}

/// A host without inference cannot load even a correctly signed model.
pub struct NoInference;

impl Inference for NoInference {
    fn load(_: &str, _: &[u8]) -> Result<Self> {
        bail!("no inference engine")
    }

    fn score(&mut self, _: i32) -> Result<i32> {
        bail!("no inference engine")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Input {
    Scalar,
    DistanceMm {
        east: i32,
        north: i32,
    },
    Tensor {
        input: Shape,
        output: Shape,
        component: usize,
        scale: NonZeroU32,
    },
}

impl Input {
    fn bind(&self, shapes: Option<(&Shape, &Shape)>) -> Result<()> {
        match (self, shapes) {
            (
                Self::Tensor {
                    input,
                    output,
                    component,
                    ..
                },
                Some(layout),
            ) => {
                ensure!(
                    layout == (input, output) &&
                        *component < output.elements(),
                    "incompatible tensor binding"
                );
            },
            (Self::Scalar | Self::DistanceMm { .. }, None) => {},
            _ => bail!("incompatible inference profile"),
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan<'a> {
    input: Input,
    module: &'a str,
    version: &'a str,
    predicate: &'a str,
    inference: bool,
    heartbeat_ns: Option<NonZeroU64>,
    max_age_ms: u32,
}

#[derive(Clone, Copy)]
enum Measurement<'a> {
    Scalar(i32),
    Fix(i32, i32),
    Tensor(&'a [f32]),
}

/// A single ordered replay input. Its clock is independent of lease time.
#[derive(Clone, Copy)]
pub struct Sample<'a> {
    timestamp: NonZeroU64,
    measurement: Measurement<'a>,
    age_ms: u32,
}

impl<'a> Sample<'a> {
    /// Borrow contiguous sensor features until the synchronous call returns.
    ///
    /// # Errors
    /// Rejects an unset timestamp. Staged layouts constrain element counts.
    pub fn tensor(
        timestamp_ns: u64,
        values: &'a [f32],
        age_ms: u32,
    ) -> Result<Self> {
        Self::new(timestamp_ns, Measurement::Tensor(values), age_ms)
    }

    /// Admit a fixed-point value in the configured input units.
    ///
    /// # Errors
    /// Zero is reserved for an unset source timestamp.
    pub fn scalar(timestamp_ns: u64, value: i32, age_ms: u32) -> Result<Self> {
        Self::new(timestamp_ns, Measurement::Scalar(value), age_ms)
    }

    /// Admit a recorded local east/north position in millimetres.
    ///
    /// # Errors
    /// Rejects an unset source timestamp.
    pub fn fix(
        timestamp_ns: u64,
        east: i32,
        north: i32,
        age_ms: u32,
    ) -> Result<Self> {
        Self::new(timestamp_ns, Measurement::Fix(east, north), age_ms)
    }

    fn new(
        timestamp_ns: u64,
        measurement: Measurement<'a>,
        age_ms: u32,
    ) -> Result<Self> {
        Ok(Self {
            timestamp: NonZeroU64::new(timestamp_ns)
                .context("unset source time")?,
            measurement,
            age_ms,
        })
    }

    /// Source clock for the ordered replay stream.
    pub fn timestamp_ns(self) -> NonZeroU64 {
        self.timestamp
    }
}

/// A checked scalar or range calculation, optional inference and GOL decision.
pub struct Program<M> {
    input: Input,
    age_limit: u32,
    heartbeat_ns: Option<NonZeroU64>,
    model: Option<M>,
    condition: Condition,
    checks: Contract,
}

impl<M: Inference> Program<M> {
    /// Compile one closed dependency set before changing the active pointer.
    ///
    /// # Errors
    /// Rejects unavailable inputs, effects, missing models, unsupported
    /// fields, invalid GOL, or a queue deadline above the local 250 ms
    /// ceiling.
    pub fn compile(
        plan: &[u8],
        source: &[u8],
        model: Option<M>,
    ) -> Result<Self> {
        let plan: Plan<'_> = serde_json::from_slice(plan)?;
        ensure!(
            (1..=250).contains(&plan.max_age_ms),
            "invalid queue deadline"
        );
        ensure!(plan.inference == model.is_some(), "unbound inference step");
        ensure!(
            plan.heartbeat_ns
                .is_none_or(|interval| interval.get() <= 60_000_000_000),
            "heartbeat exceeds one minute"
        );
        plan.input
            .bind(model.as_ref().and_then(Inference::tensor_layout))?;
        let project = checked("package.gol", std::str::from_utf8(source)?)?;
        let module =
            ModuleVersion::new(plan.module.parse()?, plan.version.parse()?);
        let owner = module.reference("Sample".parse()?);
        validate_shape(&project, &owner)?;
        let name = derivation(&project, &owner, plan.predicate, "event")?;
        let condition = Condition::new(&project, &owner, name)?;
        let checks = invariants(&project, &owner, &[plan.predicate])?;
        Ok(Self {
            input: plan.input,
            age_limit: plan.max_age_ms,
            heartbeat_ns: plan.heartbeat_ns,
            model,
            condition,
            checks,
        })
    }

    fn observation(&mut self, sample: Sample<'_>) -> Result<i32> {
        ensure!(sample.age_ms <= self.age_limit, "queue deadline exceeded");
        match (&self.input, sample.measurement) {
            (Input::Scalar, Measurement::Scalar(value)) => Ok(value),
            (
                Input::Tensor {
                    component, scale, ..
                },
                Measurement::Tensor(values),
            ) => self
                .model
                .as_mut()
                .context("missing tensor model")?
                .project(values, *component, *scale),
            (Input::DistanceMm { east, north }, Measurement::Fix(x, y)) => {
                let dx = i128::from(x) - i128::from(*east);
                let dy = i128::from(y) - i128::from(*north);
                Ok(i32::try_from((dx * dx + dy * dy).isqrt())?)
            },
            _ => bail!("incompatible sample"),
        }
    }

    /// Evaluate a replay sample without advancing a durable watermark.
    ///
    /// # Errors
    /// Rejects stale, incompatible or unrepresentable facts and failed checks.
    pub fn evaluate(&mut self, sample: Sample<'_>) -> Result<(i32, bool)> {
        let value = self.observation(sample)?;
        self.decide(value)
    }

    fn decide(&mut self, value: i32) -> Result<(i32, bool)> {
        let score = match self.model.as_mut() {
            Some(model) if !matches!(self.input, Input::Tensor { .. }) => {
                model.score(value)?
            },
            _ => value,
        };
        let owner = self.checks.owner();
        let observed = ("observation", Scalar::I32(value));
        let result = ("score", Scalar::I32(score));
        let event = self.condition.evaluate(&Facts {
            owner,
            fields: &[observed, result],
        })?;
        self.checks.check(
            &Facts {
                owner,
                fields: &[observed, result, ("event", Scalar::Bool(event))],
            },
            Limits::default(),
        )?;
        Ok((score, event))
    }
}

fn validate_shape(project: &Project, owner: &SymbolRef) -> Result<()> {
    ensure!(project.modules().len() == 1, "unexpected GOL dependency");
    let module = project
        .modules()
        .get(owner.key().ontology())
        .context("missing GOL owner")?;
    for (name, declaration) in module.declarations().iter() {
        match declaration {
            Declaration::Entity(entity) if name.as_str() == "Sample" => {
                ensure!(
                    entity.security.is_none() && entity.fields.len() == 3,
                    "unsupported entity"
                );
                for (field, ty) in [
                    ("observation", Primitive::I32),
                    ("score", Primitive::I32),
                    ("event", Primitive::Bool),
                ] {
                    let field =
                        entity.fields.get(field).context("missing input")?;
                    ensure!(
                        field.security.is_none() &&
                            field.kind ==
                                FieldKind::Value(TypeRef::Primitive(ty)),
                        "unsupported field"
                    );
                }
            },
            Declaration::Invariant(_) | Declaration::Derive(_) => {},
            _ => bail!("unsupported GOL declaration"),
        }
    }
    Ok(())
}

mod runtime;
pub use runtime::{Checkpoint, Repository, Retention, Runtime, Store};
