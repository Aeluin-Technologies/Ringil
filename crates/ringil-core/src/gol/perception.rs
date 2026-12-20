//! Bind the tracker output without admitting data-dependent policy or effects.

use anyhow::{Context, Result};
use galadril_ontology::validation::{Contract, Limits, Scalar};
use galadril_ontology::{ModuleVersion, SymbolRef, Version};
use num_traits::ToPrimitive;
use sha2::{Digest, Sha256};

use super::{Facts, checked, invariants};
use crate::Obstacle;

const PERCEPTION_SOURCE: &str =
    include_str!("../../../../tests/fixtures/gol/perception.gol");

/// Prevent NaNs, infinities and saturating casts from manufacturing valid
/// facts.
fn integer(value: f64) -> Result<Scalar<'static>> {
    Ok(Scalar::I32(
        value
            .to_i32()
            .context("visual fact outside fixed-point domain")?,
    ))
}

/// Checked GOL invariants for observations in image coordinates.
pub struct ObstacleContract {
    checks: Contract,
    source_hash: String,
}

impl ObstacleContract {
    /// Only the trusted build-time ontology is eligible for publication.
    ///
    /// # Errors
    /// Fails if the embedded ontology cannot bind its versioned obstacle
    /// owner and executable invariants.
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

    /// Nominal symbol used to identify the validated rows.
    pub fn owner(&self) -> &SymbolRef {
        self.checks.owner()
    }

    /// Lowercase SHA-256 of the embedded perception source.
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }

    /// Validate one track in millipixels and parts per billion.
    ///
    /// # Errors
    /// Rejects invalid IDs, nonfinite or unrepresentable facts, negative
    /// centres, nonpositive extents and confidence outside the unit interval.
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
