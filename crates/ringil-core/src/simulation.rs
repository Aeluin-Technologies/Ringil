//! Deterministic thermal replay with a bounded latency sample.

use crate::{Pipeline, Reading, State};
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

pub fn measure(samples: usize) -> Result<Report> {
    ensure!((1..=1_000_000).contains(&samples), "invalid replay size");
    let mut pipeline = Pipeline::start(Pipeline::BUDGET)?;
    let mut latency = Vec::with_capacity(samples);
    let (mut cold, mut nominal, mut hot) = (0, 0, 0);
    let start = Instant::now();
    for index in 1..=samples {
        let celsius = match index % 3 {
            1 => -21.0,
            2 => 25.0,
            _ => 61.0,
        };
        let reading =
            Reading::new(index.try_into()?, celsius, Duration::ZERO)?;
        let before = Instant::now();
        let event = pipeline.process(std::hint::black_box(reading))?;
        latency.push(before.elapsed());
        match event.state {
            State::Cold => cold += 1,
            State::Nominal => nominal += 1,
            State::Hot => hot += 1,
        }
    }
    let elapsed = start.elapsed();
    latency.sort_unstable();
    let percentile = |p: usize| {
        latency
            .get((samples * p).div_ceil(100) - 1)
            .copied()
            .context("missing latency")
    };
    Ok(Report {
        counts: [cold, nominal, hot],
        elapsed,
        p50: percentile(50)?,
        p95: percentile(95)?,
        p99: percentile(99)?,
    })
}
