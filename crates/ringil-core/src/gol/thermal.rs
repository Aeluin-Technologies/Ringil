//! Bind measured temperatures and local queue delays to the thermal contract.

use anyhow::{Result, bail, ensure};
use galadril_ontology::checked::BinaryOp;
use galadril_ontology::validation::{Contract, Limits, Scalar};
use galadril_ontology::{ModuleVersion, Version};

use super::{Condition, Facts, checked, invariants, threshold};
use crate::{Reading, State};

pub(crate) const THERMAL_SOURCE: &str =
    include_str!("../../../../tests/fixtures/gol/telemetry.gol");

pub(crate) struct ThermalRules {
    lower: Condition,
    upper: Condition,
    pub(crate) ingress: Contract,
    pub(crate) checks: Contract,
}

impl ThermalRules {
    /// Pin the supported outputs and reject overlapping classifications at
    /// admission.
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use anyhow::Context;
    use galadril_ontology::validation::Error;

    use super::*;

    #[test]
    fn thresholds_come_from_checked_gol() -> Result<()> {
        let rules =
            ThermalRules::compile(&THERMAL_SOURCE.replace("60000", "50000"))?;
        assert_eq!(
            rules.classify(Reading::new(1, 52.0, Duration::ZERO)?)?,
            State::Hot
        );
        for source in [
            THERMAL_SOURCE.replace("60000", "-21000"),
            THERMAL_SOURCE.replace("2.0.0", "1.1.0"),
            THERMAL_SOURCE.replace(">= 60000", "> 60000"),
            THERMAL_SOURCE.replace(">= 60000", ">= millicelsius"),
            THERMAL_SOURCE.replace("millicelsius <", "unknown <"),
            THERMAL_SOURCE.replace("derive AboveRange", "derive Extra on Observation.hot: bool = millicelsius == 42; derive AboveRange"),
        ] {
            assert!(ThermalRules::compile(&source).is_err());
        }
        Ok(())
    }

    #[test]
    fn owner_invariants_receive_inputs_and_derived_values() -> Result<()> {
        let source = THERMAL_SOURCE.replace("derive BelowRange", "invariant SensorCeiling on Observation { !cold && millicelsius <= 52000 } derive BelowRange");
        let rules = ThermalRules::compile(&source)?;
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
        let source = THERMAL_SOURCE.replace("derive BelowRange", "invariant Bounded on Observation { 10 / millicelsius > 0 } derive BelowRange");
        let rules = ThermalRules::compile(&source)?;
        let error = rules
            .classify(Reading::new(1, 0.0, Duration::ZERO)?)
            .err()
            .context("missing arithmetic error")?;
        assert_eq!(error.downcast_ref::<Error>(), Some(&Error::Arithmetic));
        Ok(())
    }

    #[test]
    fn ingress_deadline_is_an_executable_gol_invariant() -> Result<()> {
        let rules = ThermalRules::compile(
            &THERMAL_SOURCE.replace("250000000", "50000000"),
        )?;
        let classify = |ns| {
            rules.classify(Reading::new(1, 21.0, Duration::from_nanos(ns))?)
        };
        assert_eq!(classify(50_000_000)?, State::Nominal);
        let expired = classify(50_000_001)
            .err()
            .context("missing deadline violation")?;
        assert_eq!(expired.downcast_ref::<Error>(), Some(&Error::Violation));
        let unbounded = THERMAL_SOURCE
            .lines()
            .filter(|line| !line.contains("invariant BoundedAge"))
            .collect::<String>();
        assert!(ThermalRules::compile(&unbounded).is_err());
        Ok(())
    }
}
