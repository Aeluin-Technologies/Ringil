//! A deployment never conveys control authority, even when signed.

use anyhow::Result;
use ringil_core::deployment::{NoInference, Program, Sample};

const SOURCE: &[u8] = include_bytes!("../../../tests/fixtures/gol/scalar.gol");
const PLAN: &str = include_str!("../../../tests/fixtures/scalar.json");

#[test]
fn operator_policy_and_gol_both_bound_the_same_observation() -> Result<()> {
    let mut run =
        Program::<NoInference>::compile(PLAN.as_bytes(), SOURCE, None)?;
    let input = |value, age_ms| Sample::scalar(1, value, age_ms);
    assert!(run.evaluate(input(-1, 0)?).is_err());
    assert!(run.evaluate(input(40, 101)?).is_err());
    assert_eq!(run.evaluate(input(39, 100)?)?, (39, false));
    assert_eq!(run.evaluate(input(40, 100)?)?, (40, true));
    let changed = std::str::from_utf8(SOURCE)?.replace(">= 40", ">= 41");
    let mut changed = Program::<NoInference>::compile(
        PLAN.as_bytes(),
        changed.as_bytes(),
        None,
    )?;
    assert_eq!(changed.evaluate(input(40, 0)?)?, (40, false));
    Ok(())
}

#[test]
fn closed_plan_refuses_unknown_effects_versions_and_missing_dependencies() {
    for invalid in [
        PLAN.replace("scalar\"", "control\""),
        PLAN.replace("1.0.0", "2.0.0"),
        PLAN.replace("Detect", "Missing"),
        PLAN.replace("false", "true"),
        PLAN.replace("100", "0"),
        PLAN.replace("100", "251"),
        PLAN.replace("100", "100, \"executable\":\"tool\""),
    ] {
        assert!(
            Program::<NoInference>::compile(invalid.as_bytes(), SOURCE, None)
                .is_err()
        );
    }
}

#[test]
fn distance_from_local_fixes_is_read_only_and_checked() -> Result<()> {
    let plan = PLAN
        .replace("\"scalar\"", r#"{"distance_mm":{"east":100,"north":200}}"#);
    let mut run =
        Program::<NoInference>::compile(plan.as_bytes(), SOURCE, None)?;
    assert_eq!(run.evaluate(Sample::fix(1, 130, 160, 10)?)?, (50, true));
    assert!(run.evaluate(Sample::scalar(2, 50, 0)?).is_err());
    assert!(
        run.evaluate(Sample::fix(2, i32::MIN, i32::MAX, 10)?)
            .is_err()
    );
    assert!(Sample::fix(0, 0, 0, 0).is_err());
    Ok(())
}

#[test]
fn empty_state_cannot_run_or_restore_without_a_valid_predecessor() -> Result<()>
{
    use ringil_core::deployment::{Checkpoint, Runtime, Store};
    use vision_orchestration::deployment::{
        Device, Identity, Inventory, Target,
    };
    use vision_orchestration::model::ResourceVector;

    struct Empty;
    impl Store for Empty {
        fn checkpoint(&self) -> Result<Checkpoint> {
            Ok(Checkpoint::default())
        }

        fn commit(&mut self, _: &Checkpoint) -> Result<()> {
            anyhow::bail!("disk full")
        }

        fn read(&self, _: Target) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }

        fn cache(&mut self, _: Target, _: &[u8]) -> Result<()> {
            anyhow::bail!("disk full")
        }
    }
    let identity = Identity::generate()?;
    let inventory = Inventory {
        device: Device {
            tenant: "lab".try_into()?,
            key: identity.public(),
        },
        challenge: [1; 32],
        capacity: ResourceVector::new(1, 1, 0, 0),
        runtime: "ringil.scalar.v1".try_into()?,
        inference: None,
    };
    let mut run = Runtime::<_, NoInference>::new(
        Empty,
        &identity,
        Identity::generate()?.public(),
        inventory,
    )?;
    assert!(run.resume(1).is_err());
    assert!(
        run.observe(
            Sample::scalar(1, 1, 1)?,
            1,
            &opentelemetry::trace::SpanContext::empty_context()
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn unavailable_facts_fail_during_preparation_before_activation() -> Result<()>
{
    let source = std::str::from_utf8(SOURCE)?;
    for invalid in [
        source.replace("score >= 40", "!event"),
        source.replace("score: i32", "score: u16"),
        source.replace(
            "entity Sample",
            "entity Extra { field data: bool; } entity Sample",
        ),
        source
            .replace("observation: i32", "extra: i32; field observation: i32"),
    ] {
        assert!(
            Program::<NoInference>::compile(
                PLAN.as_bytes(),
                invalid.as_bytes(),
                None
            )
            .is_err()
        );
    }
    Ok(())
}

#[test]
fn unavailable_inference_denies_loading_and_scoring() {
    use ringil_core::deployment::Inference;
    assert!(NoInference::load("onnx.i32.v1", b"untrusted").is_err());
    assert!(NoInference.score(1).is_err());
    assert!(
        NoInference
            .project(&[], 0, std::num::NonZeroU32::MIN)
            .is_err()
    );
}
