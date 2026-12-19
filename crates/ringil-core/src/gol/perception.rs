//! Bind the tracker output without admitting data-dependent policy or effects.

use super::{Facts, checked, invariants};
use crate::Obstacle;
use anyhow::Result;
use galadril_ontology::{
    ModuleVersion, SymbolRef, Version,
    validation::{Contract, Limits, Scalar},
};
use sha2::{Digest, Sha256};

const PERCEPTION_SOURCE: &str = include_str!("../../ontology/perception.gol");

/// Prevent NaNs, infinities and saturating casts from manufacturing valid facts.
fn integer(value: f64) -> Result<Scalar<'static>> {
    anyhow::ensure!(
        (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value),
        "visual fact outside fixed-point domain"
    );
    Ok(Scalar::I32(value as i32))
}

pub struct ObstacleContract {
    checks: Contract,
    source_hash: String,
}

impl ObstacleContract {
    /// Only the trusted build-time ontology is eligible for publication.
    pub fn load() -> Result<Self> {
        Self::compile(PERCEPTION_SOURCE)
    }

    fn compile(source: &str) -> Result<Self> {
        let project = checked("perception.gol", source)?;
        let module = ModuleVersion::new(
            "ringil.perception".parse()?,
            Version::new(1, 0, 0),
        );
        let owner = module.reference("Obstacle".parse()?);
        Ok(Self {
            checks: invariants(&project, &owner, &[])?,
            source_hash: crate::source_hash(
                Sha256::digest(source.as_bytes()).into(),
            )?,
        })
    }

    pub fn owner(&self) -> &SymbolRef {
        self.checks.owner()
    }

    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }

    pub fn check(&self, observation: &Obstacle) -> Result<()> {
        // GOL excludes floating-point ordering. Rounding toward the exterior
        // preserves negative centers and strictly positive subpixel extents.
        // One ppb resolves even adjacent binary32 scores at the upper bound.
        let center = |x: f32| integer((f64::from(x) * 1000.0).floor());
        let extent = |x: f32| integer((f64::from(x) * 1000.0).ceil());
        let score =
            integer((f64::from(observation.confidence) * 1e9).floor())?;
        self.checks.check(
            &Facts {
                owner: self.owner(),
                fields: &[
                    ("id", Scalar::U64(observation.id)),
                    ("class", Scalar::U8(observation.class as u8)),
                    ("cx_millipixels", center(observation.cx)?),
                    ("cy_millipixels", center(observation.cy)?),
                    ("width_millipixels", extent(observation.width)?),
                    ("height_millipixels", extent(observation.height)?),
                    ("confidence_ppb", score),
                ],
            },
            Limits::default(),
        )?;
        Ok(())
    }
}

#[test]
fn obstacle_policy_uses_the_compiled_ontology() -> Result<()> {
    use crate::{ObjectClass, Obstacle};
    let tighter = PERCEPTION_SOURCE
        .replace("confidence_ppb >= 0", "confidence_ppb >= 750000000");
    let observation = Obstacle {
        id: 1,
        class: ObjectClass::Animal,
        cx: 12.0,
        cy: 10.0,
        width: 4.0,
        height: 5.0,
        confidence: 0.72,
    };
    ObstacleContract::load()?.check(&observation)?;
    let policy = ObstacleContract::compile(&tighter)?;
    assert!(policy.check(&observation).is_err());
    policy.check(&Obstacle {
        confidence: 0.75,
        ..observation
    })?;
    assert!(
        ObstacleContract::compile(
            &PERCEPTION_SOURCE.replace("1.0.0", "2.0.0")
        )
        .is_err()
    );
    Ok(())
}
