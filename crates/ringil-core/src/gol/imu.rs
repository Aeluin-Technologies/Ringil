//! Validate independent integration windows without translating sensor clocks.

use anyhow::{Result, ensure};
use galadril_ontology::checked::BinaryOp;
use galadril_ontology::validation::{Contract, Limits, Scalar};
use galadril_ontology::{ModuleVersion, Version};

use super::{Condition, Facts, checked, derivation, invariants, threshold};
use crate::{Continuity, ImuSample, ImuStamp};

pub(crate) const IMU_SOURCE: &str =
    include_str!("../../../../tests/fixtures/gol/imu.gol");

pub(crate) struct ImuRules {
    gap: Condition,
    clipping: Condition,
    pub(crate) sample_checks: Contract,
    pub(crate) checks: Contract,
}

impl ImuRules {
    pub fn compile(source: &str) -> Result<Self> {
        let project = checked("imu.gol", source)?;
        let module =
            ModuleVersion::new("ringil.imu".parse()?, Version::new(1, 2, 0));
        let owner = module.reference("ImuInterval".parse()?);
        let (gap, limit) = threshold(
            &project,
            &owner,
            "elapsed_us",
            "Gap",
            "interrupted",
            BinaryOp::GreaterEqual,
        )?;
        ensure!(limit > 0, "nonpositive sample gap");
        let sample = module.reference("ImuSample".parse()?);
        let definition = derivation(&project, &sample, "Clipping", "clipped")?;
        Ok(Self {
            gap,
            clipping: Condition::new(&project, &sample, definition)?,
            sample_checks: invariants(&project, &sample, &["Clipping"])?,
            checks: invariants(&project, &owner, &["Gap"])?,
        })
    }

    pub fn interrupted(&self, boot_us: u64, elapsed: u64) -> Result<bool> {
        let owner = self.checks.owner();
        let time = ("boot_time_us", Scalar::U64(boot_us));
        let interval = ("elapsed_us", Scalar::U64(elapsed));
        let gap = self.gap.evaluate(&Facts {
            owner,
            fields: &[time, interval],
        })?;
        self.checks.check(
            &Facts {
                owner,
                fields: &[time, interval, ("interrupted", Scalar::Bool(gap))],
            },
            Limits::default(),
        )?;
        Ok(gap)
    }

    pub fn continuity(
        &self,
        stamp: ImuStamp,
        elapsed: Option<u64>,
    ) -> Result<Continuity> {
        match elapsed {
            None => Ok(Continuity::First),
            Some(dt) if self.interrupted(stamp.boot_us(), dt)? => {
                Ok(Continuity::Gap)
            },
            Some(_) => Ok(Continuity::Continuous),
        }
    }

    pub fn clipped(&self, sample: &ImuSample) -> Result<bool> {
        let gyro = sample.gyro_rad_s;
        let accel = sample.acceleration_m_s2;
        ensure!(
            gyro.xyz.into_iter().chain(accel.xyz).all(f32::is_finite),
            "non-finite IMU axis"
        );
        let [gx, gy, gz] = gyro.xyz;
        let [ax, ay, az] = accel.xyz;
        let owner = self.sample_checks.owner();
        let mut fields = [
            ("boot_time_us", Scalar::U64(sample.stamp.boot_us())),
            (
                "acceleration_time_us",
                Scalar::U64(sample.acceleration_stamp.boot_us()),
            ),
            ("gyro_x_rad_s", Scalar::F32(gx)),
            ("gyro_y_rad_s", Scalar::F32(gy)),
            ("gyro_z_rad_s", Scalar::F32(gz)),
            ("acceleration_x_m_s2", Scalar::F32(ax)),
            ("acceleration_y_m_s2", Scalar::F32(ay)),
            ("acceleration_z_m_s2", Scalar::F32(az)),
            ("gyro_integration_us", Scalar::U32(gyro.integration_us)),
            (
                "acceleration_integration_us",
                Scalar::U32(accel.integration_us),
            ),
            ("gyro_clipping", Scalar::U8(gyro.clipped_axes)),
            ("acceleration_clipping", Scalar::U8(accel.clipped_axes)),
            ("gyro_calibration", Scalar::U8(gyro.calibration_count)),
            (
                "acceleration_calibration",
                Scalar::U8(accel.calibration_count),
            ),
            ("clipped", Scalar::Bool(false)),
        ];
        let Some((derived, inputs)) = fields.split_last_mut() else {
            anyhow::bail!("missing derived field");
        };
        let clipped = self.clipping.evaluate(&Facts {
            owner,
            fields: inputs,
        })?;
        derived.1 = Scalar::Bool(clipped);
        self.sample_checks.check(
            &Facts {
                owner,
                fields: &fields,
            },
            Limits::default(),
        )?;
        Ok(clipped)
    }
}

#[test]
fn clipping_and_sample_invariants_are_bound_to_compiled_gol() -> Result<()> {
    use crate::ImuVector;
    let rules = ImuRules::compile(&IMU_SOURCE
        .replace("gyro_clipping > 0", "gyro_clipping > 1")
        .replace("    entity ImuInterval", "    invariant Fresh on ImuSample { !clipped && gyro_calibration == 5 }\n    entity ImuInterval"))?;
    let acceleration_m_s2 = ImuVector {
        xyz: [0.0, 0.0, 9.81],
        integration_us: 4000,
        clipped_axes: 0,
        calibration_count: 7,
    };
    let mut reading = ImuSample {
        stamp: ImuStamp::new(4000)?,
        acceleration_stamp: ImuStamp::new(3999)?,
        gyro_rad_s: ImuVector {
            clipped_axes: 1,
            calibration_count: 5,
            ..acceleration_m_s2
        },
        acceleration_m_s2,
    };
    assert!(!rules.clipped(&reading)?);
    reading.gyro_rad_s.clipped_axes = 2;
    assert!(rules.clipped(&reading).is_err());
    reading.gyro_rad_s.clipped_axes = 0;
    reading.gyro_rad_s.calibration_count = 6;
    assert!(rules.clipped(&reading).is_err());
    Ok(())
}

#[test]
fn sample_gap_is_a_checked_ontology_predicate() -> Result<()> {
    let rules = ImuRules::compile(&IMU_SOURCE.replace("20000", "15000"))?;
    assert!(!rules.interrupted(30_000, 14_999)?);
    assert!(rules.interrupted(30_000, 15_000)?);
    assert!(rules.interrupted(30_000, 0).is_err());
    assert!(ImuRules::compile(&IMU_SOURCE.replace("20000", "0")).is_err());
    assert!(
        ImuRules::compile(&IMU_SOURCE.replace(">= 20000", "< 20000")).is_err()
    );
    Ok(())
}
