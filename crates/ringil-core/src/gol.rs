//! Evaluate embedded GOL contracts locally with no effect or traversal rights.

mod contract;
mod perception;
pub use perception::ObstacleContract;

use crate::{Reading, State};
use anyhow::{Context, Result, bail, ensure};
use contract::{Condition, Facts, invariants};
use galadril_ontology::validation::{Contract, Limits, Scalar};
use galadril_ontology::{
    Declaration, ExternalTypeRegistry, ModuleVersion, Primitive, SymbolRef,
    TypeRef, Version,
    checked::{BinaryOp, Literal, Value},
    semantic::{Environment, Project, ValidationState, analyze_project},
    syntax::parse_source,
};
use sha2::{Digest, Sha256};

pub const SOURCE: &str = include_str!("../ontology/telemetry.gol");

pub struct Rules {
    lower: Condition,
    upper: Condition,
    pub(super) ingress: Contract,
    pub(super) checks: Contract,
    pub digest: [u8; 32],
}

impl Rules {
    /// Pin the supported outputs and reject overlapping classifications at admission.
    pub fn compile(source: &str) -> Result<Self> {
        let project = checked("telemetry.gol", source)?;
        let module = ModuleVersion::new(
            "ringil.telemetry".parse()?,
            Version::new(2, 0, 0),
        );
        let owner = module.reference("Observation".parse()?);
        let (lower, low) = threshold(
            &project,
            &owner,
            "millicelsius",
            "BelowRange",
            "cold",
            BinaryOp::Less,
        )?;
        let (upper, high) = threshold(
            &project,
            &owner,
            "millicelsius",
            "AboveRange",
            "hot",
            BinaryOp::GreaterEqual,
        )?;
        ensure!(low < high, "overlapping ranges");
        Ok(Self {
            lower,
            upper,
            ingress: invariants(
                &project,
                &module.reference("OperationalConstraint".parse()?),
                &[],
            )?,
            checks: invariants(
                &project,
                &owner,
                &["BelowRange", "AboveRange"],
            )?,
            digest: Sha256::digest(source.as_bytes()).into(),
        })
    }

    pub fn classify(&self, reading: Reading) -> Result<State> {
        self.ingress.check(
            &Facts {
                owner: self.ingress.owner(),
                fields: &[(
                    "queue_age_ns",
                    Scalar::U64(reading.queue_age_ns()),
                )],
            },
            Limits::default(),
        )?;
        let owner = self.checks.owner();
        let value = ("millicelsius", Scalar::I32(reading.millicelsius()));
        let time = ("timestamp_ns", Scalar::U64(reading.timestamp_ns()));
        let facts = Facts {
            owner,
            fields: &[value, time],
        };
        let cold = self.lower.evaluate(&facts)?;
        let hot = self.upper.evaluate(&facts)?;
        self.checks.check(
            &Facts {
                owner,
                fields: &[
                    value,
                    time,
                    ("cold", Scalar::Bool(cold)),
                    ("hot", Scalar::Bool(hot)),
                ],
            },
            Limits::default(),
        )?;
        match (cold, hot) {
            (true, false) => Ok(State::Cold),
            (false, true) => Ok(State::Hot),
            (false, false) => Ok(State::Nominal),
            (true, true) => bail!("ambiguous thermal state"),
        }
    }
}

pub const IMU_SOURCE: &str = include_str!("../ontology/imu.gol");

mod imu;
pub(crate) use imu::ImuRules;

fn checked(filename: &str, source: &str) -> Result<Project> {
    let tree = parse_source(filename, source)?;
    let registry = ExternalTypeRegistry::default();
    let project = analyze_project(&[tree], &Environment::new(&registry))?;
    ensure!(
        project.validation() == ValidationState::Local
            && project.effects().is_empty()
            && project.labels().is_empty()
            && project.security().values().all(|s| s.label.is_none()),
        "nonlocal GOL contract"
    );
    Ok(project)
}

fn derivation<'a>(
    project: &'a Project,
    owner: &SymbolRef,
    name: &str,
    output: &str,
) -> Result<&'a galadril_ontology::QualifiedName> {
    let module = project
        .modules()
        .get(owner.key().ontology())
        .context("missing module")?;
    let Some(Declaration::Derive(rule)) = module.declarations().get(name)
    else {
        bail!("missing derivation");
    };
    ensure!(
        &rule.target.owner == owner && rule.target.name.as_str() == output,
        "unbound output"
    );
    Ok(&rule.value.expression.definition)
}

fn threshold(
    project: &Project,
    owner: &SymbolRef,
    input: &str,
    name: &str,
    output: &str,
    op: BinaryOp,
) -> Result<(Condition, i128)> {
    let definition = derivation(project, owner, name, output)?;
    let checked = project
        .expressions()
        .get(definition)
        .context("missing expression")?;
    let Value::Binary(left, rest) = &checked.value else {
        bail!("expected comparison")
    };
    let [(operator, limit)] = rest.as_slice() else {
        bail!("expected one comparison")
    };
    let primitive = match input {
        "millicelsius" => Primitive::I32,
        "elapsed_us" => Primitive::U64,
        _ => bail!("unsupported measurement"),
    };
    ensure!(
        *operator == op && left.ty == TypeRef::Primitive(primitive),
        "incompatible comparison"
    );
    let Value::Field { base: None, path } = &left.value else {
        bail!("expected local field")
    };
    ensure!(
        matches!(path.as_slice(), [f] if &f.owner == owner && f.name.as_str() == input),
        "unbound input"
    );
    let threshold = match limit.value {
        Value::Literal(Literal::Integer(value)) => i128::try_from(value)?,
        Value::Literal(Literal::NegativeInteger(value)) => {
            -i128::try_from(value)?
        },
        _ => bail!("expected a constant threshold"),
    };
    Ok((Condition::new(project, owner, definition)?, threshold))
}

#[cfg(test)]
mod tests {
    use super::*;
    use galadril_ontology::validation::Error;
    use std::time::Duration;

    #[test]
    fn sample_gap_is_a_checked_ontology_predicate() -> Result<()> {
        let rules = ImuRules::compile(&IMU_SOURCE.replace("20000", "15000"))?;
        assert!(!rules.interrupted(30_000, 14_999)?);
        assert!(rules.interrupted(30_000, 15_000)?);
        assert!(rules.interrupted(30_000, 0).is_err());
        assert!(ImuRules::compile(&IMU_SOURCE.replace("20000", "0")).is_err());
        assert!(
            ImuRules::compile(&IMU_SOURCE.replace(">= 20000", "< 20000"))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn thresholds_come_from_checked_gol() -> Result<()> {
        let rules = Rules::compile(&SOURCE.replace("60000", "50000"))?;
        assert_eq!(
            rules.classify(Reading::new(1, 52.0, Duration::ZERO)?)?,
            State::Hot
        );
        for source in [
            SOURCE.replace("60000", "-21000"),
            SOURCE.replace("2.0.0", "1.1.0"),
            SOURCE.replace(">= 60000", "> 60000"),
            SOURCE.replace(">= 60000", ">= millicelsius"),
            SOURCE.replace("millicelsius <", "unknown <"),
            SOURCE.replace("derive AboveRange", "derive Extra on Observation.hot: bool = millicelsius == 42; derive AboveRange"),
        ] {
            assert!(Rules::compile(&source).is_err());
        }
        Ok(())
    }

    #[test]
    fn owner_invariants_receive_inputs_and_derived_values() -> Result<()> {
        let source = SOURCE.replace("derive BelowRange", "invariant SensorCeiling on Observation { !cold && millicelsius <= 52000 } derive BelowRange");
        let rules = Rules::compile(&source)?;
        assert_eq!(
            rules.classify(Reading::new(1, 52.0, Duration::ZERO)?)?,
            State::Nominal
        );
        for temperature in [-21.0, 52.1] {
            let error = rules
                .classify(Reading::new(2, temperature, Duration::ZERO)?)
                .err()
                .context("missing violation")?;
            assert_eq!(error.downcast_ref::<Error>(), Some(&Error::Violation));
        }
        Ok(())
    }

    #[test]
    fn invariant_evaluation_errors_are_not_negative_classifications()
    -> Result<()> {
        let source = SOURCE.replace("derive BelowRange", "invariant Bounded on Observation { 10 / millicelsius > 0 } derive BelowRange");
        let rules = Rules::compile(&source)?;
        let error = rules
            .classify(Reading::new(1, 0.0, Duration::ZERO)?)
            .err()
            .context("missing arithmetic error")?;
        assert_eq!(error.downcast_ref::<Error>(), Some(&Error::Arithmetic));
        Ok(())
    }

    #[test]
    fn ingress_deadline_is_an_executable_gol_invariant() -> Result<()> {
        let rules = Rules::compile(&SOURCE.replace("250000000", "50000000"))?;
        let classify = |ns| {
            rules.classify(Reading::new(1, 21.0, Duration::from_nanos(ns))?)
        };
        assert_eq!(classify(50_000_000)?, State::Nominal);
        let expired = classify(50_000_001)
            .err()
            .context("missing deadline violation")?;
        assert_eq!(expired.downcast_ref::<Error>(), Some(&Error::Violation));
        let unbounded = SOURCE
            .lines()
            .filter(|line| !line.contains("invariant BoundedAge"))
            .collect::<String>();
        assert!(Rules::compile(&unbounded).is_err());
        Ok(())
    }
}
