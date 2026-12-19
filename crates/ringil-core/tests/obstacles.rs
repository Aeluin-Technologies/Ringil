//! Exercise the full GOL path for the exact data types published to Arrow.

use ringil_core::{ObjectClass, Obstacle, ObstacleContract};
use sha2::{Digest, Sha256};

const SAMPLE: Obstacle = Obstacle {
    id: 1,
    class: ObjectClass::Car,
    cx: 64.0,
    cy: 32.0,
    width: 4.0,
    height: 1.0,
    confidence: 1.0,
};

#[test]
fn admits_only_well_formed_visual_observations() -> anyhow::Result<()> {
    let contract = ObstacleContract::load()?;
    assert_eq!(contract.owner().key().name().as_str(), "Obstacle");
    assert_eq!(
        contract.owner().key().ontology().to_string(),
        "ringil.perception"
    );
    assert_eq!(contract.owner().version().to_string(), "1.0.0");
    let digest = Sha256::digest(include_bytes!(
        "../../../tests/fixtures/gol/perception.gol"
    ));
    let (pairs, remainder) =
        contract.source_hash().as_bytes().as_chunks::<2>();
    assert!(remainder.is_empty());
    let actual = pairs
        .iter()
        .map(|pair| Ok(u8::from_str_radix(std::str::from_utf8(pair)?, 16)?))
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert_eq!(actual.as_slice(), digest.as_slice());
    for score in [0.0, 0.1, 0.5, 1.0] {
        contract.check(&Obstacle {
            confidence: score,
            class: ObjectClass::Unknown,
            ..SAMPLE
        })?;
    }
    for invalid in [
        Obstacle { id: 0, ..SAMPLE },
        Obstacle {
            width: 0.0,
            ..SAMPLE
        },
        Obstacle {
            height: -1.0,
            ..SAMPLE
        },
        Obstacle {
            confidence: -0.01,
            ..SAMPLE
        },
        Obstacle {
            confidence: 1.001,
            ..SAMPLE
        },
        Obstacle { cx: -1.0, ..SAMPLE },
        Obstacle { cy: -1.0, ..SAMPLE },
    ] {
        assert!(contract.check(&invalid).is_err());
    }
    for invalid in [
        Obstacle {
            cx: -f32::MIN_POSITIVE,
            ..SAMPLE
        },
        Obstacle {
            width: f32::MAX,
            ..SAMPLE
        },
        Obstacle {
            confidence: 1.0_f32.next_up(),
            ..SAMPLE
        },
        Obstacle {
            confidence: -f32::MIN_POSITIVE,
            ..SAMPLE
        },
    ] {
        assert!(contract.check(&invalid).is_err());
    }
    contract.check(&Obstacle {
        width: f32::MIN_POSITIVE,
        ..SAMPLE
    })?;
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for invalid in [
            Obstacle { cx: bad, ..SAMPLE },
            Obstacle { cy: bad, ..SAMPLE },
            Obstacle {
                height: bad,
                ..SAMPLE
            },
            Obstacle {
                width: bad,
                ..SAMPLE
            },
            Obstacle {
                confidence: bad,
                ..SAMPLE
            },
        ] {
            assert!(contract.check(&invalid).is_err());
        }
    }
    contract.check(&SAMPLE)?;
    Ok(())
}
