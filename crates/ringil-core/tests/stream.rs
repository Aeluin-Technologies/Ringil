use ringil_core::{
    Continuity, ImuSample, ImuStamp, ImuVector, Pipeline, Reading, State,
};
use std::time::Duration;
use vision_orchestration::model::ResourceVector;

#[test]
fn rejects_empty_capacity_before_consuming_samples() {
    assert!(Pipeline::start(ResourceVector::new(0, 0, 0, 0)).is_err());
}

#[test]
fn gol_classifies_boundaries_and_fences_replay() -> anyhow::Result<()> {
    let mut pipeline = Pipeline::start(Pipeline::BUDGET)?;
    for (time, celsius, expected) in [
        (1, -20.01, State::Cold),
        (2, -20.0, State::Nominal),
        (3, 59.99, State::Nominal),
        (4, 60.0, State::Hot),
    ] {
        let reading = Reading::new(time, celsius, Duration::ZERO)?;
        let event = pipeline.process(reading)?;
        assert_eq!(event.state, expected);
        assert_eq!(event.reading, reading);
        assert!(pipeline.process(reading).is_err());
    }
    assert!(
        pipeline
            .process(Reading::new(2, 0.0, Duration::ZERO)?)
            .is_err()
    );
    Ok(())
}

#[test]
fn invalid_measurements_cannot_enter_the_pipeline() {
    for value in [f64::NAN, f64::INFINITY, -274.0, 1e30] {
        assert!(Reading::new(1, value, Duration::ZERO).is_err());
    }
    assert!(Reading::new(0, 1.0, Duration::ZERO).is_err());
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
    let mut pipeline = Pipeline::start(Pipeline::BUDGET)?;
    let mut previous = 0;
    for (index, centi) in (-27_315..=100_000).enumerate() {
        let reading = Reading::new(
            u64::try_from(index)? + 1,
            f64::from(centi) / 100.0,
            Duration::ZERO,
        )?;
        assert_eq!(reading.millicelsius(), centi * 10);
        let rank = match pipeline.process(reading)?.state {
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
    let mut pipeline = Pipeline::start_imu(Pipeline::BUDGET)?;
    assert!(ImuStamp::new(0).is_err());
    assert_eq!(
        pipeline.process(synchronized(4_000)?)?.continuity,
        Continuity::First
    );
    assert_eq!(
        pipeline.process(synchronized(23_999)?)?.continuity,
        Continuity::Continuous
    );
    assert!(pipeline.process(synchronized(23_999)?).is_err());
    assert!(pipeline.process(synchronized(1)?).is_err());
    assert_eq!(
        pipeline.process(synchronized(43_999)?)?.continuity,
        Continuity::Gap
    );
    Ok(())
}

#[test]
fn imu_intervals_keep_the_full_boot_domain() -> anyhow::Result<()> {
    let mut pipeline = Pipeline::start_imu(Pipeline::BUDGET)?;
    assert_eq!(
        pipeline.process(synchronized(1)?)?.continuity,
        Continuity::First
    );
    assert_eq!(
        pipeline.process(synchronized(u64::MAX)?)?.continuity,
        Continuity::Gap
    );
    Ok(())
}

#[test]
fn clipping_is_observed_and_invalid_measurements_cannot_advance_time()
-> anyhow::Result<()> {
    let mut pipeline = Pipeline::start_imu(Pipeline::BUDGET)?;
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
        assert!(pipeline.process(sample(20000, bad, vector)?).is_err());
        assert!(pipeline.process(sample(20000, vector, bad)?).is_err());
    }
    let first = pipeline.process(sample(4000, vector, vector)?)?;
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
            let result = pipeline.process(reading)?;
            assert_eq!(result.continuity, Continuity::Continuous);
            assert_eq!(result.clipped, gyro != 0 || accel != 0);
            assert!(pipeline.process(reading).is_err());
        }
    }
    assert_eq!(
        pipeline
            .process(sample(time + 20000, vector, vector)?)?
            .continuity,
        Continuity::Gap
    );
    Ok(())
}

#[test]
fn expiry_is_local_and_cannot_poison_the_source_clock() -> anyhow::Result<()> {
    let mut pipeline = Pipeline::start(Pipeline::BUDGET)?;
    let limit = Duration::from_millis(250);
    let first = Reading::new(1, -21.0, limit)?;
    assert_eq!(pipeline.process(first)?.reading.queue_age_ns(), 250_000_000);
    let expired =
        Reading::new(u64::MAX, 75.0, limit + Duration::from_nanos(1))?;
    assert!(pipeline.process(expired).is_err());
    assert!(Reading::new(2, 75.0, Duration::MAX).is_err());
    assert!(pipeline.process(first).is_err());
    let fresh = Reading::new(2, 25.0, Duration::ZERO)?;
    assert_eq!(pipeline.process(fresh)?.state, State::Nominal);
    Ok(())
}
