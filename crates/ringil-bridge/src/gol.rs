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
        let tree = parse_source("telemetry.gol", source)?;
        let registry = ExternalTypeRegistry::default();
        let project = analyze_project(&[tree], &Environment::new(&registry))?;
        ensure!(
            project.validation() == ValidationState::Local
                && project.effects().is_empty(),
            "nonlocal GOL contract"
        );
        let module = ModuleVersion::new(
            "ringil.telemetry".parse()?,
            Version::new(1, 0, 0),
        );
        let owner = module.reference("Observation".parse()?);
        let lower =
            threshold(&project, &owner, "BelowRange", "cold", BinaryOp::Less)?;
        let upper = threshold(
            &project,
            &owner,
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

fn threshold(
    project: &Project,
    owner: &SymbolRef,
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
        matches!(path.as_slice(), [f] if &f.owner == owner && f.name.as_str() == "millicelsius"),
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
