//! Unpaced replay with preallocated, bounded latency samples.

use crate::{
    Continuity, ImuSample, ImuStamp, ImuVector, Pipeline, Reading, State,
};
use anyhow::{Context, Result, ensure};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Report {
    pub counts: [u64; 3],
    pub elapsed: Duration,
    pub p50: Duration,
    pub p95: Duration,
    pub p99: Duration,
}

#[derive(Debug)]
pub struct Latency {
    pub p50: Duration,
    pub p95: Duration,
    pub p99: Duration,
}

#[derive(Debug)]
pub struct CombinedReport {
    pub elapsed: Duration,
    pub thermal: Latency,
    pub imu: Latency,
    pub thermal_states: [u64; 3],
    pub imu_first: u64,
    pub imu_continuous: u64,
    pub imu_gaps: u64,
}

fn latency_summary(latency: &mut [Duration]) -> Result<Latency> {
    ensure!(!latency.is_empty(), "empty latency sample");
    latency.sort_unstable();
    let percentile = |p: usize| {
        latency
            .get((latency.len() * p).div_ceil(100) - 1)
            .copied()
            .context("missing latency")
    };
    Ok(Latency {
        p50: percentile(50)?,
        p95: percentile(95)?,
        p99: percentile(99)?,
    })
}

fn thermal_sample(index: u64, timestamp: u64) -> Result<Reading> {
    let celsius = match index % 3 {
        1 => -21.0,
        2 => 25.0,
        _ => 61.0,
    };
    Reading::new(timestamp, celsius, Duration::ZERO)
}

fn classify(
    pipeline: &mut Pipeline,
    reading: Reading,
    latency: &mut Vec<Duration>,
    counts: &mut [u64; 3],
) -> Result<()> {
    let before = Instant::now();
    let event = pipeline.process_thermal(std::hint::black_box(reading))?;
    latency.push(before.elapsed());
    let [cold, nominal, hot] = counts;
    match event.state {
        State::Cold => *cold += 1,
        State::Nominal => *nominal += 1,
        State::Hot => *hot += 1,
    }
    Ok(())
}

pub fn measure(samples: usize) -> Result<Report> {
    ensure!((1..=1_000_000).contains(&samples), "invalid replay size");
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    pipeline.admit_thermal()?;
    let mut latency = Vec::with_capacity(samples);
    let mut counts = [0; 3];
    let start = Instant::now();
    for index in 1..=u64::try_from(samples)? {
        classify(
            &mut pipeline,
            thermal_sample(index, index)?,
            &mut latency,
            &mut counts,
        )?;
    }
    let elapsed = start.elapsed();
    let Latency { p50, p95, p99 } = latency_summary(&mut latency)?;
    Ok(Report {
        counts,
        elapsed,
        p50,
        p95,
        p99,
    })
}

fn inertial_sample(boot_us: u64) -> Result<ImuSample> {
    let stamp = ImuStamp::new(boot_us)?;
    let gyro_rad_s = ImuVector {
        xyz: [0.01, -0.02, 0.03],
        integration_us: 4_000,
        clipped_axes: 0,
        calibration_count: 1,
    };
    Ok(ImuSample {
        stamp,
        acceleration_stamp: stamp,
        gyro_rad_s,
        acceleration_m_s2: ImuVector {
            xyz: [0.0, 0.0, -9.81],
            ..gyro_rad_s
        },
    })
}

/// The last four IMU packets of every second are lost. The thermal sensor
/// keeps running at 20 Hz, including the final tick of each outage.
pub fn measure_combined(seconds: usize) -> Result<CombinedReport> {
    ensure!((1..=3600).contains(&seconds), "invalid replay duration");
    let mut pipeline = Pipeline::new(Pipeline::COMBINED_BUDGET);
    pipeline.admit_imu()?;
    pipeline.admit_thermal()?;
    let mut thermal = Vec::with_capacity(seconds * 20);
    let mut imu = Vec::with_capacity(seconds * 246);
    let mut thermal_states = [0; 3];
    let (mut imu_first, mut imu_continuous, mut imu_gaps) = (0, 0, 0);
    let start = Instant::now();
    for second in 0..u64::try_from(seconds)? {
        for ms in (2..=1000).step_by(2) {
            let at_ms = second * 1000 + ms;
            if ms % 4 == 0 && ms <= 984 {
                let sample = inertial_sample(at_ms * 1000)?;
                let before = Instant::now();
                let event =
                    pipeline.process_imu(std::hint::black_box(sample))?;
                imu.push(before.elapsed());
                match event.continuity {
                    Continuity::First => imu_first += 1,
                    Continuity::Continuous => imu_continuous += 1,
                    Continuity::Gap => imu_gaps += 1,
                }
            }
            if ms % 50 == 0 {
                let reading = thermal_sample(at_ms / 50, at_ms * 1_000_000)?;
                classify(
                    &mut pipeline,
                    reading,
                    &mut thermal,
                    &mut thermal_states,
                )?;
            }
        }
    }
    Ok(CombinedReport {
        elapsed: start.elapsed(),
        thermal: latency_summary(&mut thermal)?,
        imu: latency_summary(&mut imu)?,
        thermal_states,
        imu_first,
        imu_continuous,
        imu_gaps,
    })
}
