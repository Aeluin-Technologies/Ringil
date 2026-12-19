//! Verify admission, rejection and replay fences with independent sensor
//! clocks.

use std::time::Duration;

use ringil_core::{
    Continuity, ImuSample, ImuStamp, ImuVector, Pipeline, Reading, State,
};
use vision_orchestration::model::ResourceVector;

#[test]
fn rejects_empty_capacity_before_consuming_samples() {
    assert!(
        Pipeline::new(ResourceVector::new(0, 0, 0, 0))
            .admit_thermal()
            .is_err()
    );
}

#[test]
fn gol_classifies_boundaries_and_fences_replay() -> anyhow::Result<()> {
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    pipeline.admit_thermal()?;
    for (time, celsius, expected) in [
        (1, -20.01, State::Cold),
        (2, -20.0, State::Nominal),
        (3, 59.99, State::Nominal),
        (4, 60.0, State::Hot),
    ] {
        let reading = Reading::new(time, celsius, Duration::ZERO)?;
        let event = pipeline.process_thermal(reading)?;
        assert_eq!(event.state, expected);
        assert_eq!(event.reading, reading);
        assert!(pipeline.process_thermal(reading).is_err());
    }
    assert!(
        pipeline
            .process_thermal(Reading::new(2, 0.0, Duration::ZERO)?)
            .is_err()
    );
    Ok(())
}

#[test]
fn invalid_measurements_cannot_enter_the_pipeline() {
    use ringil_core::SampleError;
    for value in [f64::NAN, f64::INFINITY, -274.0, 1e30] {
        assert_eq!(
            Reading::new(1, value, Duration::ZERO),
            Err(SampleError::Temperature)
        );
    }
    assert_eq!(
        Reading::new(0, 1.0, Duration::ZERO),
        Err(SampleError::SourceTime)
    );
    assert_eq!(
        Reading::new(1, 1.0, Duration::MAX),
        Err(SampleError::QueueAge)
    );
    assert_eq!(ImuStamp::new(0), Err(SampleError::BootTime));
}

#[test]
fn saturation_workload_is_reproducible() -> anyhow::Result<()> {
    let report = ringil_core::simulation::measure(90)?;
    assert_eq!(report.counts, [30, 30, 30]);
    assert!(report.p50 <= report.p95 && report.p95 <= report.p99);
    assert!(ringil_core::simulation::measure(0).is_err());
    Ok(())
}

#[test]
fn classification_is_monotone_across_the_sensor_domain() -> anyhow::Result<()>
{
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    pipeline.admit_thermal()?;
    let mut previous = 0;
    for (index, centi) in (-27_315..=100_000).enumerate() {
        let reading = Reading::new(
            u64::try_from(index)? + 1,
            f64::from(centi) / 100.0,
            Duration::ZERO,
        )?;
        assert_eq!(reading.millicelsius(), centi * 10);
        let rank = match pipeline.process_thermal(reading)?.state {
            State::Cold => 0,
            State::Nominal => 1,
            State::Hot => 2,
        };
        assert!(rank >= previous);
        previous = rank;
    }
    assert_eq!(previous, 2);
    Ok(())
}

fn synchronized(time: u64) -> anyhow::Result<ImuSample> {
    let stamp = ImuStamp::new(time)?;
    let vector = ImuVector {
        xyz: [0.0, -0.5, 1.25],
        integration_us: 4000,
        clipped_axes: 0,
        calibration_count: 7,
    };
    Ok(ImuSample {
        stamp,
        acceleration_stamp: stamp,
        gyro_rad_s: vector,
        acceleration_m_s2: vector,
    })
}

#[test]
fn imu_clock_is_monotone_and_separate_from_wall_time() -> anyhow::Result<()> {
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    pipeline.admit_imu()?;
    assert!(ImuStamp::new(0).is_err());
    assert_eq!(
        pipeline.process_imu(synchronized(4_000)?)?.continuity,
        Continuity::First
    );
    assert_eq!(
        pipeline.process_imu(synchronized(23_999)?)?.continuity,
        Continuity::Continuous
    );
    assert!(pipeline.process_imu(synchronized(23_999)?).is_err());
    assert!(pipeline.process_imu(synchronized(1)?).is_err());
    assert_eq!(
        pipeline.process_imu(synchronized(43_999)?)?.continuity,
        Continuity::Gap
    );
    Ok(())
}

#[test]
fn imu_intervals_keep_the_full_boot_domain() -> anyhow::Result<()> {
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    pipeline.admit_imu()?;
    assert_eq!(
        pipeline.process_imu(synchronized(1)?)?.continuity,
        Continuity::First
    );
    assert_eq!(
        pipeline.process_imu(synchronized(u64::MAX)?)?.continuity,
        Continuity::Gap
    );
    Ok(())
}

#[test]
fn clipping_is_observed_and_invalid_measurements_cannot_advance_time()
-> anyhow::Result<()> {
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    pipeline.admit_imu()?;
    let vector = synchronized(4000)?.gyro_rad_s;
    let sample = |time, gyro, acceleration| -> anyhow::Result<ImuSample> {
        Ok(ImuSample {
            stamp: ImuStamp::new(time)?,
            gyro_rad_s: gyro,
            acceleration_m_s2: acceleration,
            acceleration_stamp: ImuStamp::new(time - 10)?,
        })
    };
    for bad in [
        ImuVector {
            integration_us: 0,
            ..vector
        },
        ImuVector {
            clipped_axes: 8,
            ..vector
        },
        ImuVector {
            xyz: [0.0, f32::NAN, 1.0],
            ..vector
        },
        ImuVector {
            xyz: [f32::INFINITY, 0.0, 0.0],
            ..vector
        },
    ] {
        assert!(pipeline.process_imu(sample(20000, bad, vector)?).is_err());
        assert!(pipeline.process_imu(sample(20000, vector, bad)?).is_err());
    }
    let first = pipeline.process_imu(sample(4000, vector, vector)?)?;
    assert_eq!(first.continuity, Continuity::First);
    assert!(!first.clipped);
    let mut time = 4000;
    for gyro in 0..=7 {
        for accel in 0..=7 {
            time += 4000;
            let reading = sample(
                time,
                ImuVector {
                    clipped_axes: gyro,
                    ..vector
                },
                ImuVector {
                    clipped_axes: accel,
                    ..vector
                },
            )?;
            let result = pipeline.process_imu(reading)?;
            assert_eq!(result.continuity, Continuity::Continuous);
            assert_eq!(result.clipped, gyro != 0 || accel != 0);
            assert!(pipeline.process_imu(reading).is_err());
        }
    }
    assert_eq!(
        pipeline
            .process_imu(sample(time + 20000, vector, vector)?)?
            .continuity,
        Continuity::Gap
    );
    Ok(())
}

#[test]
fn expiry_is_local_and_cannot_poison_the_source_clock() -> anyhow::Result<()> {
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    pipeline.admit_thermal()?;
    let limit = Duration::from_millis(250);
    let first = Reading::new(1, -21.0, limit)?;
    assert_eq!(
        pipeline.process_thermal(first)?.reading.queue_age_ns(),
        250_000_000
    );
    let expired =
        Reading::new(u64::MAX, 75.0, limit + Duration::from_nanos(1))?;
    assert!(pipeline.process_thermal(expired).is_err());
    assert!(Reading::new(2, 75.0, Duration::MAX).is_err());
    assert!(pipeline.process_thermal(first).is_err());
    let fresh = Reading::new(2, 25.0, Duration::ZERO)?;
    assert_eq!(pipeline.process_thermal(fresh)?.state, State::Nominal);
    Ok(())
}

#[test]
fn interleaved_streams_keep_distinct_clocks_rules_and_replay_fences()
-> anyhow::Result<()> {
    let mut runtime = Pipeline::new(ResourceVector::new(500, 128 << 20, 0, 0));
    let reading = Reading::new(1_000_000_000, 61.0, Duration::ZERO)?;
    assert!(runtime.process_thermal(reading).is_err());
    assert!(runtime.process_imu(synchronized(4000)?).is_err());
    let imu_hash = runtime.admit_imu()?.source_hash.to_owned();
    let thermal_hash = runtime.admit_thermal()?.source_hash;
    assert_ne!(imu_hash, thermal_hash);
    assert_eq!(runtime.process_thermal(reading)?.state, State::Hot);
    assert_eq!(
        runtime.process_imu(synchronized(4000)?)?.continuity,
        Continuity::First
    );
    assert!(runtime.admit_imu().is_err());
    assert!(runtime.admit_thermal().is_err());
    assert!(runtime.process_thermal(reading).is_err());
    assert!(runtime.process_imu(synchronized(4000)?).is_err());
    let mut invalid = synchronized(22000)?;
    invalid.gyro_rad_s.integration_us = 0;
    assert!(runtime.process_imu(invalid).is_err());
    assert_eq!(
        runtime
            .process_thermal(Reading::new(
                1_000_000_001,
                10.0,
                Duration::ZERO
            )?)?
            .state,
        State::Nominal
    );
    assert_eq!(
        runtime.process_imu(synchronized(24000)?)?.continuity,
        Continuity::Gap
    );
    Ok(())
}

#[test]
fn shared_runtime_sustains_twenty_minutes_of_interleaved_sensor_time()
-> anyhow::Result<()> {
    use ringil_core::simulation::measure_combined;
    assert!(measure_combined(0).is_err());
    assert!(measure_combined(3601).is_err());
    let report = measure_combined(1200)?;
    assert_eq!(report.thermal_states, [8000, 8000, 8000]);
    assert_eq!(report.imu_first, 1);
    assert_eq!(report.imu_gaps, 1199);
    assert_eq!(report.imu_continuous, 245 * 1200);
    for timing in [&report.thermal, &report.imu] {
        assert!(timing.p50 <= timing.p95 && timing.p95 <= timing.p99);
    }
    println!("{report:?}");
    Ok(())
}

#[test]
fn admissions_bind_each_gol_owner_to_the_loaded_module() -> anyhow::Result<()>
{
    use galadril_ontology::{ModuleVersion, Version};
    let mut pipeline = Pipeline::new(Pipeline::COMBINED_BUDGET);
    let thermal = pipeline.admit_thermal()?;
    let module =
        ModuleVersion::new("ringil.telemetry".parse()?, Version::new(2, 0, 0));
    assert_eq!(
        thermal.observation,
        &module.reference("Observation".parse()?)
    );
    assert_eq!(
        thermal.constraint,
        &module.reference("OperationalConstraint".parse()?)
    );
    let imu = pipeline.admit_imu()?;
    let module =
        ModuleVersion::new("ringil.imu".parse()?, Version::new(1, 2, 0));
    assert_eq!(imu.sample, &module.reference("ImuSample".parse()?));
    assert_eq!(imu.interval, &module.reference("ImuInterval".parse()?));
    Ok(())
}
