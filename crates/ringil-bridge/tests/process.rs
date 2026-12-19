//! Test configuration and graceful shutdown at the executable boundary.

use std::{path::Path, process::Command};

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
