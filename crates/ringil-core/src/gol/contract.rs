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
use serde::Serialize;

pub(super) struct Facts<'a> {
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

/// The pinned API exposes the portable contract decoder. Only compiler-owned
/// expressions from the embedded source enter it. No external wire data or
/// archive permission is accepted here.
#[derive(Serialize)]
struct Projection<'a> {
    owner: &'a SymbolRef,
    predicates: Vec<Predicate<'a>>,
}

#[derive(Serialize)]
struct Predicate<'a> {
    name: &'a QualifiedName,
    body: &'a Checked,
}

fn project_contract<'a>(
    project: &'a Project,
    owner: &'a SymbolRef,
    names: impl IntoIterator<Item = &'a QualifiedName>,
) -> Result<Contract> {
    let mut predicates = Vec::new();
    for name in names {
        let body = project
            .expressions()
            .get(name)
            .context("missing checked predicate")?;
        predicates.push(Predicate { name, body });
    }
    predicates.sort_unstable_by_key(|predicate| predicate.name);
    ensure!(!predicates.is_empty(), "missing required GOL predicate");
    let bytes = serde_json::to_vec(&Projection { owner, predicates })?;
    Ok(Contract::decode(&bytes, Limits::default())?)
}

pub(super) fn invariants(
    project: &Project,
    owner: &SymbolRef,
    derives: &[&str],
) -> Result<Contract> {
    let mut names = Vec::new();
    let module = project
        .modules()
        .get(owner.key().ontology())
        .context("missing module")?;
    for (name, declaration) in module.declarations().iter() {
        match declaration {
            Declaration::Invariant(rule) if rule.subject == *owner => {
                names.push(&rule.condition.expression.definition);
            },
            Declaration::Derive(rule) if rule.target.owner == *owner => {
                ensure!(
                    derives.contains(&name.as_str()),
                    "unsupported derived field"
                );
            },
            _ => {},
        }
    }
    project_contract(project, owner, names)
}

/// Only a single Boolean derivation may interpret a false predicate as data.
/// Owner invariants always propagate violations as rejections.
pub(super) struct Condition(Contract);

impl Condition {
    pub fn new(
        project: &Project,
        owner: &SymbolRef,
        name: &QualifiedName,
    ) -> Result<Self> {
        Ok(Self(project_contract(project, owner, [name])?))
    }

    pub fn evaluate(&self, facts: &Facts<'_>) -> Result<bool, Error> {
        match self.0.check(facts, Limits::default()) {
            Ok(()) => Ok(true),
            Err(Error::Violation) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
