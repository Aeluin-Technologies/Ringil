//! Evaluate embedded GOL contracts locally with no effect or traversal rights.

mod contract;
mod imu;
mod perception;
mod thermal;
use anyhow::{Context, Result, bail, ensure};
use contract::{Condition, Facts, invariants};
use galadril_ontology::checked::{BinaryOp, Literal, Value};
use galadril_ontology::semantic::{
    Environment, Project, ValidationState, analyze_project,
};
use galadril_ontology::syntax::parse_source;
use galadril_ontology::{
    Declaration, ExternalTypeRegistry, Primitive, SymbolRef, TypeRef,
};
pub(crate) use imu::{IMU_SOURCE, ImuRules};
pub use perception::ObstacleContract;
pub(crate) use thermal::{THERMAL_SOURCE, ThermalRules};

fn checked(filename: &str, source: &str) -> Result<Project> {
    let tree = parse_source(filename, source)?;
    let registry = ExternalTypeRegistry::default();
    let project = analyze_project(&[tree], &Environment::new(&registry))?;
    ensure!(
        project.validation() == ValidationState::Local &&
            project.effects().is_empty() &&
            project.labels().is_empty() &&
            project.security().values().all(|s| s.label.is_none()),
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
