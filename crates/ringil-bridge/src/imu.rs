//! Boundary for the Lyrical SensorCombined contract on either ROS middleware.

use anyhow::{Context, Result, ensure};
use dora_node_api::arrow_v59::array::{Array, UInt8Array};
use dora_node_api::{MetadataParameters, Parameter};
use dora_ros2_bridge::transport::zenoh::deserialize_cdr;
use ringil_core::{ImuEvent, ImuSample, ImuStamp, ImuVector};

/// Pinned REP-2016 identity of the accepted PX4 SensorCombined definition.
pub const TYPE_HASH: &str =
    "RIHS01_e8bb561edb3106315085519255a844e4420677c58bb5dece8f7e3005f9e91d4c";
/// Total encoded size including the four-byte CDR encapsulation.
pub const CDR_SIZE: usize = 52;

/// Field order and widths are fixed by the pinned px4_msgs type description.
#[derive(serde::Deserialize)]
struct SensorCombined {
    timestamp: u64,
    gyro_rad: [f32; 3],
    gyro_integral_dt: u32,
    accelerometer_timestamp_relative: i32,
    accelerometer_m_s2: [f32; 3],
    accelerometer_integral_dt: u32,
    accelerometer_clipping: u8,
    gyro_clipping: u8,
    accel_calibration_count: u8,
    gyro_calibration_count: u8,
}

/// Decode a single non-null byte array with boot-relative microseconds.
/// Vector and integration invariants run during pipeline admission of the
/// sample.
///
/// # Errors
/// Rejects a foreign type, invalid layout or encoding, missing relative
/// time, arithmetic overflow and timestamps outside positive Dora integers.
pub fn decode(data: &dyn Array, type_hash: &str) -> Result<ImuSample> {
    ensure!(type_hash == TYPE_HASH, "unexpected SensorCombined identity");
    let bytes = data
        .as_any()
        .downcast_ref::<UInt8Array>()
        .filter(|a| a.len() == CDR_SIZE && a.null_count() == 0)
        .context("invalid SensorCombined payload")?;
    let wire: SensorCombined = deserialize_cdr(bytes.values())?;
    let offset = wire.accelerometer_timestamp_relative;
    ensure!(offset != i32::MAX, "accelerometer timestamp unavailable");
    let acceleration_time = wire
        .timestamp
        .checked_add_signed(i64::from(offset))
        .context("invalid accelerometer offset")?;
    // Check both Dora integer conversions before the stream watermark moves.
    i64::try_from(wire.timestamp)?;
    i64::try_from(acceleration_time)?;
    Ok(ImuSample {
        stamp: ImuStamp::new(wire.timestamp)?,
        gyro_rad_s: ImuVector {
            xyz: wire.gyro_rad,
            integration_us: wire.gyro_integral_dt,
            clipped_axes: wire.gyro_clipping,
            calibration_count: wire.gyro_calibration_count,
        },
        acceleration_stamp: ImuStamp::new(acceleration_time)?,
        acceleration_m_s2: ImuVector {
            xyz: wire.accelerometer_m_s2,
            integration_us: wire.accelerometer_integral_dt,
            clipped_axes: wire.accelerometer_clipping,
            calibration_count: wire.accel_calibration_count,
        },
    })
}

pub(crate) fn annotate(
    metadata: &mut MetadataParameters,
    event: &ImuEvent,
    owner: &str,
) -> Result<()> {
    let sample = event.sample;
    let gyro = sample.gyro_rad_s;
    let accel = sample.acceleration_m_s2;
    metadata
        .insert("sample_owner".into(), Parameter::String(owner.to_owned()));
    metadata.insert("clipped".into(), Parameter::Bool(event.clipped));
    for (name, value) in [
        ("boot_us", i64::try_from(sample.stamp.boot_us())?),
        (
            "acceleration_time_us",
            i64::try_from(sample.acceleration_stamp.boot_us())?,
        ),
        ("gyro_integration_us", i64::from(gyro.integration_us)),
        (
            "acceleration_integration_us",
            i64::from(accel.integration_us),
        ),
        ("gyro_clipping", i64::from(gyro.clipped_axes)),
        ("acceleration_clipping", i64::from(accel.clipped_axes)),
        ("gyro_calibration", i64::from(gyro.calibration_count)),
        (
            "acceleration_calibration",
            i64::from(accel.calibration_count),
        ),
    ] {
        metadata.insert(name.into(), Parameter::Integer(value));
    }
    for (name, vector) in [("gyro_rad_s", gyro), ("acceleration_m_s2", accel)]
    {
        metadata.insert(
            name.into(),
            Parameter::ListFloat(vector.xyz.map(f64::from).into()),
        );
    }
    Ok(())
}
