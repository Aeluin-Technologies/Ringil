//! Passerelle embedding representation for the separate peer protocol.

use passerelle::ringil::swarm::v1::{CompressionType, FeatureEmbedding};

/// Compress high-dimensional AI embeddings for narrow-band transmission.
/// Binary mode sets one bit per strictly positive component, least
/// significant bit first. Unused high bits are zero. Raw mode preserves
/// little-endian float bytes. The model checksum is a routing hint.
///
/// # Errors
/// Rejects compression methods that need an external codebook.
pub fn compress_embedding(
    vec: &[f32],
    method: CompressionType,
    model_id: &str,
) -> anyhow::Result<FeatureEmbedding> {
    let bytes = match method {
        CompressionType::Binary => compress_binary(vec),
        CompressionType::None => vec_to_bytes(vec),
        _ => anyhow::bail!("advanced compression requires shared codebooks"),
    };

    Ok(FeatureEmbedding {
        model_hash: crc32fast::hash(model_id.as_bytes()),
        compression: method as i32,
        signature: bytes,
    })
}

fn compress_binary(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len().div_ceil(8));
    for chunk in vec.chunks(8) {
        let mut b = 0u8;
        for (i, &val) in chunk.iter().enumerate() {
            if val > 0.0 {
                b |= 1 << i;
            }
        }
        bytes.push(b);
    }
    bytes
}

fn vec_to_bytes(vec: &[f32]) -> Vec<u8> {
    vec.iter().flat_map(|f| f.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_signs_cross_byte_boundaries_with_zero_padding()
    -> anyhow::Result<()> {
        let input = [1.0, -1.0, 0.0, -0.0, 0.5, -2.0, -0.5, 1.0, -1.0, 0.1];
        let packed =
            compress_embedding(&input, CompressionType::Binary, "test")?;
        assert_eq!(packed.compression(), CompressionType::Binary);
        assert_eq!(packed.signature, [0b1001_0001, 0b0000_0010]);
        Ok(())
    }

    #[test]
    fn missing_codebook_is_a_recoverable_error() {
        assert!(
            compress_embedding(&[1.0], CompressionType::Pca, "test").is_err()
        );
    }
}
