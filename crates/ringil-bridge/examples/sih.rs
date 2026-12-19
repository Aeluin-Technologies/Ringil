//! Test-only Dora source and independent observer for the isolated SIH fixture.

use std::io::{BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use dora_node_api::{
    DoraNode, Event, MetadataParameters, TryRecvError,
    arrow_v59::array::{Array, StringArray},
    get_integer_param, get_string_param,
};
use ringil_bridge::telemetry::{DoraTrace, with_telemetry};

#[derive(serde::Serialize)]
struct Record<'a> {
    boot_us: u64,
    state: &'a str,
    source_sha256: &'a str,
}

fn record<'a>(
    data: &'a StringArray,
    metadata: &'a MetadataParameters,
) -> Result<Record<'a>> {
    ensure!(
        data.len() == 1 && data.is_valid(0),
        "invalid continuity output"
    );
    let owner = get_string_param(metadata, "gol_owner")
        .context("missing GOL owner")?;
    let reference: galadril_ontology::SymbolRef = serde_json::from_str(owner)?;
    ensure!(
        reference.key().ontology().to_string() == "ringil.imu"
            && reference.version()
                == &galadril_ontology::Version::new(1, 1, 0)
            && reference.key().name().as_str() == "ImuInterval",
        "incorrect GOL owner"
    );
    let boot =
        get_integer_param(metadata, "boot_us").context("missing boot time")?;
    let digest = get_string_param(metadata, "source_sha256")
        .context("missing source identity")?;
    ensure!(
        boot > 0 && digest.len() == 64,
        "invalid observation metadata"
    );
    Ok(Record {
        boot_us: boot.try_into()?,
        state: data.value(0),
        source_sha256: digest,
    })
}

/// Clean EOF is permitted only between complete frames.
fn read_stamp(reader: &mut impl Read) -> Result<Option<u64>> {
    let mut buffer = [0u8; 8];
    let (first, rest) = buffer.split_at_mut(1);
    if reader.read(first)? == 0 {
        return Ok(None);
    }
    reader.read_exact(rest)?;
    let time = u64::from_le_bytes(buffer);
    ensure!(time > 0, "missing boot time");
    Ok(Some(time))
}

fn source(stream: UnixStream) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(180)))?;
    let (mut node, mut events) = DoraNode::init_from_env_force()?;
    let mut reader = BufReader::new(stream);
    let output = dora_node_api::dora_core::config::DataId::from("imu_time_us");
    let traces =
        DoraTrace::new(&opentelemetry::global::meter("ringil.sih.source"));
    while let Some(time) = read_stamp(&mut reader)? {
        match events.try_recv() {
            Ok(Event::Stop(_)) | Err(TryRecvError::Closed) => break,
            Ok(Event::Error(_) | Event::NodeFailed { .. }) => {
                bail!("source failed")
            },
            Err(TryRecvError::Empty) | Ok(_) => {},
        }
        let mut metadata = MetadataParameters::default();
        let span = traces.enter(
            &metadata,
            || tracing::info_span!(parent: None, "ringil.sih.source"),
        );
        DoraTrace::inject(&span, &mut metadata);
        node.send_output(output.clone(), metadata, time)?;
    }
    Ok(())
}

fn observe(mut stream: UnixStream) -> Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let (_node, mut events) = DoraNode::init_from_env_force()?;
    let traces =
        DoraTrace::new(&opentelemetry::global::meter("ringil.sih.observe"));
    let mut buffer = Vec::with_capacity(192);
    while let Some(event) = events.recv() {
        match event {
            Event::Input { id, data, metadata }
                if id.as_str() == "continuity" =>
            {
                let _span = traces.enter(
                    &metadata.parameters,
                    || tracing::info_span!(parent: None, "ringil.sih.observe"),
                );
                let array = data.into_inner();
                let values = array
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .context("expected Utf8")?;
                let row = record(values, &metadata.parameters)?;
                buffer.clear();
                serde_json::to_writer(&mut buffer, &row)?;
                buffer.push(b'\n');
                stream.write_all(&buffer)?;
            },
            Event::Stop(_) | Event::InputClosed { .. } => break,
            Event::Error(_) | Event::NodeFailed { .. } => {
                bail!("observer failed")
            },
            _ => {},
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let role = std::env::args().nth(1).context("expected role")?;
    let endpoint = std::env::var_os("RINGIL_SIH_DIR")
        .context("missing simulation directory")?;
    let connect = |name: &str| {
        UnixStream::connect(std::path::Path::new(&endpoint).join(name))
    };
    match role.as_str() {
        "source" => {
            with_telemetry("ringil-sih-source", |_| source(connect("input")?))
        },
        "observe" => with_telemetry("ringil-sih-observer", |_| {
            observe(connect("output")?)
        }),
        _ => bail!("unknown SIH role"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dora_node_api::arrow_v59::array::StringArray;
    use dora_node_api::{MetadataParameters, Parameter};

    #[test]
    fn refuses_missing_or_mistyped_clock_and_provenance() -> anyhow::Result<()>
    {
        let mut metadata = MetadataParameters::default();
        let state = StringArray::from(vec!["Gap"]);
        assert!(record(&state, &metadata).is_err());
        metadata.insert("boot_us".into(), Parameter::Integer(32000));
        assert!(record(&state, &metadata).is_err());
        metadata
            .insert("source_sha256".into(), Parameter::String("a".repeat(64)));
        assert!(record(&state, &metadata).is_err());
        let module = galadril_ontology::ModuleVersion::new(
            "ringil.imu".parse()?,
            galadril_ontology::Version::new(1, 1, 0),
        );
        let owner = module.reference("ImuInterval".parse()?);
        metadata.insert(
            "gol_owner".into(),
            Parameter::String(serde_json::to_string(&owner)?),
        );
        let row = record(&state, &metadata)?;
        assert_eq!(row.boot_us, 32000);
        assert_eq!(row.state, "Gap");
        assert_eq!(row.source_sha256, "a".repeat(64));
        assert!(
            record(&StringArray::from(vec![None::<&str>]), &metadata).is_err()
        );
        let wrong = module.reference("Other".parse()?);
        metadata.insert(
            "gol_owner".into(),
            Parameter::String(serde_json::to_string(&wrong)?),
        );
        assert!(record(&state, &metadata).is_err());
        metadata.insert(
            "gol_owner".into(),
            Parameter::String(serde_json::to_string(&owner)?),
        );
        metadata.insert("boot_us".into(), Parameter::Integer(-1));
        assert!(record(&state, &metadata).is_err());
        Ok(())
    }

    #[test]
    fn interrupted_stream_never_yields_a_partial_frame() -> anyhow::Result<()>
    {
        let mut bytes = &32000u64.to_le_bytes()[..];
        assert_eq!(read_stamp(&mut bytes)?, Some(32000));
        assert_eq!(read_stamp(&mut bytes)?, None);
        assert!(read_stamp(&mut &[1u8, 2, 3][..]).is_err());
        assert!(read_stamp(&mut &[0u8; 8][..]).is_err());
        Ok(())
    }
}
