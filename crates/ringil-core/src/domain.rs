use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    timestamp_ns: NonZeroU64,
    millicelsius: i32,
    queue_age_ns: u64,
}

impl Reading {
    /// Rejects unset timestamps and values outside the sensor's physical domain.
    pub fn new(
        timestamp_ns: u64,
        celsius: f64,
        queue_age: std::time::Duration,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            (-273.15..=1000.0).contains(&celsius),
            "temperature outside sensor domain"
        );
        Ok(Self {
            timestamp_ns: NonZeroU64::new(timestamp_ns)
                .ok_or_else(|| anyhow::anyhow!("unset timestamp"))?,
            queue_age_ns: queue_age.as_nanos().try_into()?,
            millicelsius: (celsius * 1000.0).round() as i32,
        })
    }

    pub const fn timestamp_ns(self) -> u64 {
        self.timestamp_ns.get()
    }

    /// Local time from ingress to dequeue, independent of the source clock.
    pub const fn queue_age_ns(self) -> u64 {
        self.queue_age_ns
    }

    pub const fn millicelsius(self) -> i32 {
        self.millicelsius
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Cold,
    Nominal,
    Hot,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub reading: Reading,
    pub state: State,
    pub source_sha256: [u8; 32],
}

/// Microseconds in one boot epoch. Never compare this value with a UTC clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImuStamp(NonZeroU64);

impl ImuStamp {
    pub fn new(boot_us: u64) -> anyhow::Result<Self> {
        Ok(Self(
            NonZeroU64::new(boot_us)
                .ok_or_else(|| anyhow::anyhow!("unset boot clock"))?,
        ))
    }

    pub const fn boot_us(self) -> u64 {
        self.0.get()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Continuity {
    First,
    Continuous,
    Gap,
}

/// Three body-frame axes sampled over one integration window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImuVector {
    pub xyz: [f32; 3],
    pub integration_us: u32,
    pub clipped_axes: u8,
    pub calibration_count: u8,
}

/// Both instants belong to one boot epoch and retain the sensor's own times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImuSample {
    pub stamp: ImuStamp,
    pub gyro_rad_s: ImuVector,
    pub acceleration_stamp: ImuStamp,
    pub acceleration_m_s2: ImuVector,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImuEvent {
    pub sample: ImuSample,
    pub continuity: Continuity,
    pub clipped: bool,
}
