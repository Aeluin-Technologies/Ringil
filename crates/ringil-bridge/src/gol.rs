use crate::{Reading, State};
use anyhow::{Context, Result, bail, ensure};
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
    lower: i32,
    upper: i32,
    pub digest: [u8; 32],
}

impl Rules {
    /// Specialize the two checked predicates once. Reject unsupported changes
    /// instead of interpreting arbitrary actions in the sensor loop.
    pub fn compile(source: &str) -> Result<Self> {
        let project = checked("telemetry.gol", source)?;
        let module = ModuleVersion::new(
            "ringil.telemetry".parse()?,
            Version::new(1, 0, 0),
        );
        let owner = module.reference("Observation".parse()?);
        let lower = threshold(
            &project,
            &owner,
            "millicelsius",
            "BelowRange",
            "cold",
            BinaryOp::Less,
        )?;
        let upper = threshold(
            &project,
            &owner,
            "millicelsius",
            "AboveRange",
            "hot",
            BinaryOp::GreaterEqual,
        )?;
        ensure!(lower < upper, "overlapping ranges");
        Ok(Self {
            lower,
            upper,
            digest: Sha256::digest(source.as_bytes()).into(),
        })
    }

    pub fn classify(&self, reading: Reading) -> State {
        if reading.millicelsius() < self.lower {
            State::Cold
        } else if reading.millicelsius() >= self.upper {
            State::Hot
        } else {
            State::Nominal
        }
    }
}

pub const IMU_SOURCE: &str = include_str!("../ontology/imu.gol");

pub fn gap_limit(source: &str) -> Result<u64> {
    let project = checked("imu.gol", source)?;
    let module =
        ModuleVersion::new("ringil.imu".parse()?, Version::new(1, 0, 0));
    let owner = module.reference("ImuInterval".parse()?);
    let limit = threshold(
        &project,
        &owner,
        "elapsed_us",
        "Gap",
        "interrupted",
        BinaryOp::GreaterEqual,
    )?;
    ensure!(limit > 0, "nonpositive sample gap");
    Ok(limit.try_into()?)
}

fn checked(filename: &str, source: &str) -> Result<Project> {
    let tree = parse_source(filename, source)?;
    let registry = ExternalTypeRegistry::default();
    let project = analyze_project(&[tree], &Environment::new(&registry))?;
    ensure!(
        project.validation() == ValidationState::Local
            && project.effects().is_empty(),
        "nonlocal GOL contract"
    );
    Ok(project)
}

fn threshold(
    project: &Project,
    owner: &SymbolRef,
    input: &str,
    name: &str,
    output: &str,
    op: BinaryOp,
) -> Result<i32> {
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
    let checked = project
        .expressions()
        .get(&rule.value.expression.definition)
        .context("missing expression")?;
    let Value::Binary(left, rest) = &checked.value else {
        bail!("expected comparison")
    };
    let [(operator, limit)] = rest.as_slice() else {
        bail!("expected one comparison")
    };
    ensure!(
        *operator == op && left.ty == TypeRef::Primitive(Primitive::I32),
        "incompatible comparison"
    );
    let Value::Field { base: None, path } = &left.value else {
        bail!("expected local field")
    };
    ensure!(
        matches!(path.as_slice(), [f] if &f.owner == owner && f.name.as_str() == input),
        "unbound input"
    );
    match limit.value {
        Value::Literal(Literal::Integer(value)) => Ok(i32::try_from(value)?),
        Value::Literal(Literal::NegativeInteger(value)) => {
            Ok(i32::try_from(-i64::try_from(value)?)?)
        },
        _ => bail!("expected a constant threshold"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_gap_is_a_checked_ontology_predicate() -> Result<()> {
        assert_eq!(gap_limit(&IMU_SOURCE.replace("20000", "15000"))?, 15000);
        assert!(gap_limit(&IMU_SOURCE.replace("20000", "0")).is_err());
        assert!(
            gap_limit(&IMU_SOURCE.replace(">= 20000", "< 20000")).is_err()
        );
        Ok(())
    }

    #[test]
    fn thresholds_come_from_checked_gol() -> Result<()> {
        let rules = Rules::compile(&SOURCE.replace("60000", "50000"))?;
        assert_eq!(rules.classify(Reading::new(1, 52.0)?), State::Hot);
        for source in [
            SOURCE.replace("60000", "-21000"),
            SOURCE.replace("1.0.0", "1.1.0"),
            SOURCE.replace(">= 60000", "> 60000"),
            SOURCE.replace(">= 60000", ">= millicelsius"),
            SOURCE.replace("millicelsius <", "unknown <"),
        ] {
            assert!(Rules::compile(&source).is_err());
        }
        Ok(())
    }
}
