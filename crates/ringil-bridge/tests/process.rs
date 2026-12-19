//! Test configuration and graceful shutdown at the executable boundary.

use std::path::Path;
use std::process::Command;

#[test]
fn isolated_process_requires_policy_and_exits_on_dora_stop()
-> anyhow::Result<()> {
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut process = Command::new(env!("CARGO_BIN_EXE_ringil-bridge"));
    let profile = std::env::var_os("LLVM_PROFILE_FILE");
    process
        .env_clear()
        .env("ROS_DOMAIN_ID", "42")
        .env("DORA_TEST_WRITE_OUTPUTS_TO", "/dev/null")
        .env("AMENT_PREFIX_PATH", &fixtures)
        .env("DORA_TEST_WITH_INPUTS", fixtures.join("stop.json"));
    if let Some(path) = profile {
        process.env("LLVM_PROFILE_FILE", path);
    }
    let rejected = process.output()?;
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr)
            .contains("missing Zenoh session policy")
    );
    let outcome = process
        .env("ZENOH_SESSION_CONFIG_URI", fixtures.join("isolated.json5"))
        .output()?;
    assert!(outcome.status.success(), "{outcome:?}");
    Ok(())
}

#[test]
fn dora_imu_replay_reports_the_gap_and_discards_duplicate_ticks()
-> anyhow::Result<()> {
    verify_imu_replay("--imu")
}

#[test]
fn combined_mode_keeps_imu_running_during_thermal_silence()
-> anyhow::Result<()> {
    verify_imu_replay("--combined")
}

fn verify_imu_replay(mode: &str) -> anyhow::Result<()> {
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dir = std::env::temp_dir()
        .join(format!("ringil{mode}-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let output = dir.join("combined.jsonl");
    let mut process = Command::new(env!("CARGO_BIN_EXE_ringil-bridge"));
    process
        .arg(mode)
        .env_clear()
        .env("DORA_TEST_WITH_INPUTS", fixtures.join("imu.json"))
        .env("DORA_TEST_WRITE_OUTPUTS_TO", &output);
    if mode == "--combined" {
        process
            .env("ROS_DOMAIN_ID", "42")
            .env("AMENT_PREFIX_PATH", &fixtures)
            .env("ZENOH_SESSION_CONFIG_URI", fixtures.join("isolated.json5"));
    }
    if let Some(path) = std::env::var_os("LLVM_PROFILE_FILE") {
        process.env("LLVM_PROFILE_FILE", path);
    }
    let outcome = process.output()?;
    let payload = std::fs::read_to_string(&output);
    if output.exists() {
        std::fs::remove_file(output)?;
    }
    std::fs::remove_dir(dir)?;
    assert!(outcome.status.success(), "{outcome:?}");
    let rows = payload?
        .lines()
        .map(serde_json::from_str::<serde_json::Value>)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(rows.len(), 3);
    for (row, state) in rows.iter().zip(["First", "Continuous", "Gap"]) {
        assert_eq!(row.get("id"), Some(&serde_json::json!("continuity")));
        assert_eq!(row.get("data"), Some(&serde_json::json!([state])));
    }
    Ok(())
}

#[test]
fn sensor_combined_checks_layout_type_and_relative_time_before_admission()
-> anyhow::Result<()> {
    use dora_node_api::arrow_v59::array::UInt8Array;
    use dora_ros2_bridge::transport::zenoh::serialize_cdr;
    use ringil_bridge::imu::{TYPE_HASH, decode};
    use ringil_core::Pipeline;
    let bytes = |time: u64, offset: i32| {
        serialize_cdr(&(
            time,
            [1.0_f32, -2.0, 3.0],
            3000_u32,
            offset,
            [4.0_f32, -5.0, 6.0],
            4000_u32,
            1u8,
            2u8,
            3u8,
            4u8,
        ))
    };
    let raw = bytes(4000, -20)?;
    let array = UInt8Array::from(raw.clone());
    let sample = decode(&array, TYPE_HASH)?;
    assert_eq!(sample.stamp.boot_us(), 4000);
    assert_eq!(sample.acceleration_stamp.boot_us(), 3980);
    assert_eq!(sample.gyro_rad_s.xyz, [1.0, -2.0, 3.0]);
    assert_eq!(sample.acceleration_m_s2.xyz, [4.0, -5.0, 6.0]);
    assert_eq!(sample.acceleration_m_s2.integration_us, 4000);
    assert_eq!(sample.gyro_rad_s.integration_us, 3000);
    assert_eq!(
        (
            sample.gyro_rad_s.clipped_axes,
            sample.acceleration_m_s2.clipped_axes
        ),
        (2, 1)
    );
    assert_eq!(
        (
            sample.gyro_rad_s.calibration_count,
            sample.acceleration_m_s2.calibration_count
        ),
        (4, 3)
    );
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    pipeline.admit_imu()?;
    assert!(pipeline.process_imu(sample)?.clipped);
    assert!(decode(&array, "foreign").is_err());
    let mut padded = raw.clone();
    padded.resize(76, 0);
    for (index, value) in [(1, 0), (2, 1), (3, 1)] {
        let mut alternate = raw.clone();
        *alternate
            .get_mut(index)
            .ok_or_else(|| anyhow::anyhow!("short header"))? = value;
        assert!(
            decode(&UInt8Array::from(alternate), TYPE_HASH).is_err(),
            "unsupported CDR header octet {index}"
        );
    }
    let mut bad_header = raw;
    *bad_header
        .first_mut()
        .ok_or_else(|| anyhow::anyhow!("missing header"))? = 7;
    for invalid in [
        padded,
        bad_header,
        bytes(4000, i32::MAX)?,
        bytes(4000, -4000)?,
        bytes(4000, -4001)?,
        bytes(i64::MAX as u64, 1)?,
        bytes(1 << 63, 0)?,
        bytes(0, 1)?,
    ] {
        assert!(decode(&UInt8Array::from(invalid), TYPE_HASH).is_err());
    }
    assert!(decode(&UInt8Array::from(vec![None; 52]), TYPE_HASH).is_err());
    Ok(())
}
