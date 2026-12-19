//! Authenticated encryption of individual Passerelle frames.

use anyhow::{Context, Result};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use passerelle::ringil::swarm::v1::RingilFrame;
use prost::Message;
use rand::Rng;

/// Each sealed payload includes a 12-byte nonce and a 16-byte tag.
pub struct PayloadEncryptor {
    cipher: ChaCha20Poly1305,
}

impl PayloadEncryptor {
    /// Use a 32-byte shared key provisioned by the caller.
    pub fn new(key_bytes: &[u8; 32]) -> Self {
        let key = Key::from_slice(key_bytes);
        Self {
            cipher: ChaCha20Poly1305::new(key),
        }
    }

    /// Serialize and encrypt a Protobuf frame.
    ///
    /// # Errors
    /// Returns a serialization or authenticated encryption failure.
    pub fn encrypt(&self, frame: &RingilFrame) -> Result<Vec<u8>> {
        let mut buf = Vec::with_capacity(frame.encoded_len());
        frame.encode(&mut buf)?;

        let mut nonce_bytes = [0u8; 12];
        rand::rng().fill_bytes(&mut nonce_bytes);

        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = self
            .cipher
            .encrypt(nonce, buf.as_ref())
            .map_err(|_| anyhow::anyhow!("Encryption failed"))?;

        // Prepend nonce to ciphertext for decryption.
        let mut final_payload = Vec::with_capacity(12 + ciphertext.len());
        final_payload.extend_from_slice(&nonce_bytes);
        final_payload.extend(ciphertext);

        Ok(final_payload)
    }

    /// Decrypt and deserialize a Protobuf frame.
    ///
    /// # Errors
    /// Rejects truncated payloads, failed authentication and malformed frames.
    /// Successful authentication alone does not establish freshness.
    pub fn decrypt(&self, payload: &[u8]) -> Result<RingilFrame> {
        if payload.len() < 28 {
            anyhow::bail!("Payload too short, missing nonce or MAC");
        }

        let (prefix, ciphertext) =
            payload.split_at_checked(12).context("missing nonce")?;
        let nonce = Nonce::from_slice(prefix);

        let plaintext =
            self.cipher.decrypt(nonce, ciphertext).map_err(|_| {
                anyhow::anyhow!(
                    "Decryption/Authentication failed (Compromised?)"
                )
            })?;

        let frame = RingilFrame::decode(plaintext.as_slice())
            .context("Failed to decode Protobuf frame")?;

        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticated_roundtrip_rejects_truncation_and_mutation() -> Result<()>
    {
        let codec = PayloadEncryptor::new(&rand::random());
        let frame = RingilFrame {
            source_node_id: 17,
            ..Default::default()
        };
        let mut bytes = codec.encrypt(&frame)?;
        assert_eq!(codec.decrypt(&bytes)?, frame);
        let other = PayloadEncryptor::new(&rand::random());
        assert!(other.decrypt(&bytes).is_err());
        for size in 0..bytes.len() {
            assert!(
                codec
                    .decrypt(bytes.get(..size).context("invalid test prefix")?)
                    .is_err()
            );
        }
        *bytes.last_mut().context("missing tag")? ^= 1;
        assert!(codec.decrypt(&bytes).is_err());
        Ok(())
    }
}
