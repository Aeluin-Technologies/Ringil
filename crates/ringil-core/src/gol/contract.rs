//! Bind the compiler's checked local predicates to Galadril's scalar
//! evaluator.

use anyhow::{Context, Result, ensure};
use galadril_ontology::checked::Checked;
use galadril_ontology::semantic::Project;
use galadril_ontology::validation::{
    Bindings, Contract, Error, Limits, Scalar,
};
use galadril_ontology::{
    Declaration, FieldRef, QualifiedName, SymbolRef, TypeRef,
};

pub(crate) struct Facts<'a> {
    pub owner: &'a SymbolRef,
    pub fields: &'a [(&'static str, Scalar<'static>)],
}

impl Bindings for Facts<'_> {
    fn field<'a>(
        &'a self,
        base: Option<&Checked>,
        path: &[FieldRef],
        _: &TypeRef,
    ) -> Result<Scalar<'a>, Error> {
        let [field] = path else {
            return Err(Error::Unsupported);
        };
        if base.is_some() || field.owner != *self.owner {
            return Err(Error::Unsupported);
        }
        self.fields
            .iter()
            .find_map(|(name, value)| {
                (*name == field.name.as_str()).then_some(*value)
            })
            .ok_or(Error::MissingBinding)
    }
}

pub(crate) fn invariants(
    project: &Project,
    owner: &SymbolRef,
    derives: &[&str],
) -> Result<Contract> {
    let module = project
        .modules()
        .get(owner.key().ontology())
        .context("missing module")?;
    for (name, declaration) in module.declarations().iter() {
        if let Declaration::Derive(rule) = declaration &&
            rule.target.owner == *owner
        {
            ensure!(
                derives.contains(&name.as_str()),
                "unsupported derived field"
            );
        }
    }
    Ok(Contract::local_invariants(project, owner)?)
}

/// Only a single Boolean derivation may interpret a false predicate as data.
/// Owner invariants always propagate violations as rejections.
pub(crate) struct Condition(Contract);

impl Condition {
    pub fn new(
        project: &Project,
        owner: &SymbolRef,
        name: &QualifiedName,
    ) -> Result<Self> {
        Ok(Self(Contract::local_condition(project, owner, name)?))
    }

    pub fn evaluate(&self, facts: &Facts<'_>) -> Result<bool, Error> {
        match self.0.check(facts, Limits::default()) {
            Ok(()) => Ok(true),
            Err(Error::Violation) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
