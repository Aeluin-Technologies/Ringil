//! Pixel-space observations identify a track within a single camera stream.

use serde::{Deserialize, Serialize};

/// Stable Ringil class codes on the obstacle wire, independent of COCO
/// indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum ObjectClass {
    /// Human presence without any identity assertion.
    Person = 0,
    /// Pedal cycle, distinct from a motorized two-wheeler.
    Bicycle = 1,
    /// Passenger car excluding buses and heavy goods vehicles.
    Car = 2,
    /// Motorized two-wheeler.
    Motorcycle = 3,
    /// Passenger bus, including a coach.
    Bus = 4,
    /// Road freight vehicle.
    Truck = 5,
    /// Rail vehicle including its carriages.
    Train = 6,
    /// Animal detection with species distinctions discarded.
    Animal = 7,
    /// Illuminated road signal without a phase estimate.
    TrafficLight = 10,
    /// Roadside water access fixture.
    FireHydrant = 11,
    /// Distinct stop-sign code retained for legacy receivers.
    StopSign = 12,
    /// On-street parking payment equipment.
    ParkingMeter = 13,
    /// Fixed outdoor seating.
    Bench = 14,
    /// Tree or trunk in the observed scene.
    Tree = 15,
    /// Structure classified as a building.
    Building = 16,
    /// Linear barrier distinct from a solid wall.
    Fence = 17,
    /// Upright support such as a utility pole.
    Pole = 20,
    /// Overhead electrical conductor.
    PowerLine = 21,
    /// Road sign without a dedicated class code.
    TrafficSign = 22,
    /// Solid vertical barrier.
    Wall = 23,
    /// Bag intended for carrying on the back.
    Backpack = 30,
    /// Handheld canopy.
    Umbrella = 31,
    /// Small hand-carried bag.
    Handbag = 32,
    /// Travel luggage.
    Suitcase = 33,
    /// Waste collection receptacle.
    TrashCan = 34,
    /// Fallback for unsupported or unrecognized codes.
    Unknown = 255,
}

impl From<i64> for ObjectClass {
    fn from(val: i64) -> Self {
        match val {
            0 => ObjectClass::Person,
            1 => ObjectClass::Bicycle,
            2 => ObjectClass::Car,
            3 => ObjectClass::Motorcycle,
            4 => ObjectClass::Bus,
            5 => ObjectClass::Truck,
            6 => ObjectClass::Train,
            7 => ObjectClass::Animal,
            10 => ObjectClass::TrafficLight,
            11 => ObjectClass::FireHydrant,
            12 => ObjectClass::StopSign,
            13 => ObjectClass::ParkingMeter,
            14 => ObjectClass::Bench,
            15 => ObjectClass::Tree,
            16 => ObjectClass::Building,
            17 => ObjectClass::Fence,
            20 => ObjectClass::Pole,
            21 => ObjectClass::PowerLine,
            22 => ObjectClass::TrafficSign,
            23 => ObjectClass::Wall,
            30 => ObjectClass::Backpack,
            31 => ObjectClass::Umbrella,
            32 => ObjectClass::Handbag,
            33 => ObjectClass::Suitcase,
            34 => ObjectClass::TrashCan,
            _ => ObjectClass::Unknown,
        }
    }
}

/// Axis-aligned image observation awaiting GOL validation.
#[derive(Clone, Copy, Debug)]
pub struct Obstacle {
    /// Nonzero tracker ID scoped to the current camera stream.
    pub id: u64,
    /// Ringil class after mapping detector-specific indices.
    pub class: ObjectClass,
    /// Horizontal centre in pixels from the left edge.
    pub cx: f32,
    /// Vertical centre in pixels from the top edge.
    pub cy: f32,
    /// Positive horizontal extent in pixels.
    pub width: f32,
    /// Positive vertical extent in pixels.
    pub height: f32,
    /// Detector score in the inclusive unit interval.
    pub confidence: f32,
}

#[test]
fn wire_classes_roundtrip_without_wrapping_unknown_values() {
    for id in 0..=255 {
        let class = ObjectClass::from(id);
        if matches!(id, 0..=7 | 10..=17 | 20..=23 | 30..=34) {
            assert_eq!(i64::from(class as u8), id);
        } else {
            assert_eq!(class, ObjectClass::Unknown);
        }
    }
    for id in [-1, 256, i64::MAX] {
        assert_eq!(ObjectClass::from(id), ObjectClass::Unknown);
    }
}
