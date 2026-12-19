//! Dora outputs identify their checked local rules independently of input
//! metadata.

pub mod telemetry;

use anyhow::{Result, ensure};
use dora_node_api::{MetadataParameters, Parameter};
use galadril_ontology::SymbolRef;
use telemetry::DoraTrace;

/// Serialize the nominal GOL owner once during pipeline admission.
pub struct Provenance {
    owner: String,
    digest: String,
}

impl Provenance {
    /// Cache the owner encoding and lowercase SHA-256 for this worker.
    ///
    /// # Errors
    /// Fails on malformed digest text or an unserializable symbol.
    pub fn new(owner: &SymbolRef, digest: &str) -> Result<Self> {
        ensure!(
            digest.len() == 64 &&
                digest
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "invalid GOL source digest"
        );
        Ok(Self {
            owner: serde_json::to_string(owner)?,
            digest: digest.to_owned(),
        })
    }

    /// Build a fresh envelope so an upstream node cannot substitute
    /// provenance.
    pub fn metadata(&self, span: &tracing::Span) -> MetadataParameters {
        let mut metadata = MetadataParameters::default();
        metadata
            .insert("gol_owner".into(), Parameter::String(self.owner.clone()));
        metadata.insert(
            "source_sha256".into(),
            Parameter::String(self.digest.clone()),
        );
        DoraTrace::inject(span, &mut metadata);
        metadata
    }
}

#[cfg(test)]
mod tests {
    use dora_node_api::get_string_param;
    use galadril_ontology::{ModuleVersion, Version};

    use super::*;

    #[test]
    fn only_the_compiled_contract_and_current_span_own_output_metadata()
    -> anyhow::Result<()> {
        let owner =
            ModuleVersion::new("ringil.imu".parse()?, Version::new(1, 2, 0))
                .reference("ImuInterval".parse()?);
        let digest = "d".repeat(64);
        let provenance = Provenance::new(&owner, &digest)?;
        let metadata = provenance.metadata(&tracing::Span::none());
        assert_eq!(metadata.len(), 2);
        let encoded = get_string_param(&metadata, "gol_owner")
            .ok_or_else(|| anyhow::anyhow!("missing owner"))?;
        assert_eq!(
            serde_json::from_str::<galadril_ontology::SymbolRef>(encoded)?,
            owner
        );
        assert_eq!(
            get_string_param(&metadata, "source_sha256"),
            Some(digest.as_str())
        );
        for invalid in ["short".to_string(), "X".repeat(64), "A".repeat(64)] {
            assert!(Provenance::new(&owner, &invalid).is_err());
        }
        Ok(())
    }
}
