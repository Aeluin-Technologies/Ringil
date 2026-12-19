use std::num::NonZeroU64;

use num_traits::ToPrimitive;

/// Invalid measurements are rejected before reserving a worker ticket.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SampleError {
    /// Non-finite value or temperature outside the sensor range.
    #[error("temperature outside sensor domain")]
    Temperature,
    /// Zero is reserved for an unset thermal source timestamp.
    #[error("unset timestamp")]
    SourceTime,
    /// The local waiting time cannot be represented in nanoseconds.
    #[error("queue age exceeds u64 nanoseconds")]
    QueueAge,
    /// The IMU has no timestamp within this boot epoch.
    #[error("unset boot clock")]
    BootTime,
}

/// A thermal observation with separate source and queue clocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    timestamp_ns: NonZeroU64,
    millicelsius: i32,
    queue_age_ns: u64,
}

impl Reading {
    /// Round Celsius to the nearest millidegree, with ties away from zero.
    ///
    /// # Errors
    /// Rejects temperatures outside −273.15 to 1000 °C inclusive, missing
    /// timestamps and durations too large for the GOL nanosecond field.
    pub fn new(
        timestamp_ns: u64,
        celsius: f64,
        queue_age: std::time::Duration,
    ) -> Result<Self, SampleError> {
        if !(-273.15..=1000.0).contains(&celsius) {
            return Err(SampleError::Temperature);
        }
        Ok(Self {
            timestamp_ns: NonZeroU64::new(timestamp_ns)
                .ok_or(SampleError::SourceTime)?,
            queue_age_ns: queue_age
                .as_nanos()
                .try_into()
                .map_err(|_| SampleError::QueueAge)?,
            millicelsius: (celsius * 1000.0)
                .round()
                .to_i32()
                .ok_or(SampleError::Temperature)?,
        })
    }

    /// Source time in nanoseconds within one ordered thermal stream.
    pub const fn timestamp_ns(self) -> u64 {
        self.timestamp_ns.get()
    }

    /// Local time from ingress to dequeue, independent of the source clock.
    pub const fn queue_age_ns(self) -> u64 {
        self.queue_age_ns
    }

    /// Signed fixed-point value used by the thermal predicates.
    pub const fn millicelsius(self) -> i32 {
        self.millicelsius
    }
}

/// Mutually exclusive outcomes of the admitted thermal rules.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// The reading is strictly below the lower threshold.
    Cold,
    /// The reading is within the half-open operating interval.
    Nominal,
    /// The reading meets or exceeds the upper threshold.
    Hot,
}

/// An accepted observation paired with the exact rule source used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    /// The measurement and queue age presented to the evaluator.
    pub reading: Reading,
    /// Classification after invariant checks.
    pub state: State,
    /// SHA-256 of the embedded GOL source bytes.
    pub source_sha256: [u8; 32],
}

/// Microseconds in one boot epoch. Never compare this value with a UTC clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImuStamp(NonZeroU64);

impl ImuStamp {
    /// Preserve the source's unsigned microseconds without clock conversion.
    ///
    /// # Errors
    /// Returns [`SampleError::BootTime`] when the source reports zero.
    pub fn new(boot_us: u64) -> Result<Self, SampleError> {
        NonZeroU64::new(boot_us)
            .map(Self)
            .ok_or(SampleError::BootTime)
    }

    /// Elapsed microseconds since the start of this boot epoch.
    pub const fn boot_us(self) -> u64 {
        self.0.get()
    }
}

/// Relationship to the last accepted sample in the same boot epoch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Continuity {
    /// No previous sample has been accepted.
    First,
    /// The interval is shorter than the admitted gap threshold.
    Continuous,
    /// The interval meets or exceeds the admitted gap threshold.
    Gap,
}

/// Three body-frame axes sampled over one integration window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImuVector {
    /// X, Y and Z in the units of the enclosing sensor field.
    pub xyz: [f32; 3],
    /// Integration duration in microseconds, positive on admission.
    pub integration_us: u32,
    /// Bit mask for X, Y and Z from least to most significant bit.
    pub clipped_axes: u8,
    /// Sensor calibration counter as reported by the vehicle.
    pub calibration_count: u8,
}

/// Both instants belong to one boot epoch and retain the sensor's own times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImuSample {
    /// Gyroscope sampling time used for stream ordering.
    pub stamp: ImuStamp,
    /// Angular rates in radians per second.
    pub gyro_rad_s: ImuVector,
    /// Accelerometer time after applying the signed sampling offset.
    pub acceleration_stamp: ImuStamp,
    /// Acceleration in metres per second squared.
    pub acceleration_m_s2: ImuVector,
}

/// An admitted sample and diagnostics computed in the same worker ticket.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImuEvent {
    /// The original sample, including measurements flagged as clipped.
    pub sample: ImuSample,
    /// Ordering relative to the preceding accepted gyroscope timestamp.
    pub continuity: Continuity,
    /// True when the contract detects clipping on either sensor.
    pub clipped: bool,
}
