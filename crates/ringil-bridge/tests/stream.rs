use ringil_bridge::{Pipeline, Reading, State};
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
        let reading = Reading::new(time, celsius)?;
        let event = pipeline.process(reading)?;
        assert_eq!(event.state, expected);
        assert_eq!(event.reading, reading);
        assert!(pipeline.process(reading).is_err());
    }
    assert!(pipeline.process(Reading::new(2, 0.0)?).is_err());
    Ok(())
}

#[test]
fn invalid_measurements_cannot_enter_the_pipeline() {
    for value in [f64::NAN, f64::INFINITY, -274.0, 1e30] {
        assert!(Reading::new(1, value).is_err());
    }
    assert!(Reading::new(0, 1.0).is_err());
}

#[test]
fn saturation_workload_is_reproducible() -> anyhow::Result<()> {
    let report = ringil_bridge::simulation::measure(90)?;
    assert_eq!(report.counts, [30, 30, 30]);
    assert!(report.p50 <= report.p95 && report.p95 <= report.p99);
    assert!(ringil_bridge::simulation::measure(0).is_err());
    Ok(())
}
