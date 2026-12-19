//! Pixel-space observations identify a track within a single camera stream.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum ObjectClass {
    Person = 0,
    Bicycle = 1,
    Car = 2,
    Motorcycle = 3,
    Bus = 4,
    Truck = 5,
    Train = 6,
    Animal = 7,
    TrafficLight = 10,
    FireHydrant = 11,
    StopSign = 12,
    ParkingMeter = 13,
    Bench = 14,
    Tree = 15,
    Building = 16,
    Fence = 17,
    Pole = 20,
    PowerLine = 21,
    TrafficSign = 22,
    Wall = 23,
    Backpack = 30,
    Umbrella = 31,
    Handbag = 32,
    Suitcase = 33,
    TrashCan = 34,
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

#[derive(Clone, Copy, Debug)]
pub struct Obstacle {
    pub id: u64,
    pub class: ObjectClass,
    pub cx: f32,
    pub cy: f32,
    pub width: f32,
    pub height: f32,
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
