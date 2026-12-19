//! Test-only Dora source and independent observer for the isolated SIH
//! fixture.

use std::io::{BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use dora_node_api::arrow_v59::array::{Array, StringArray};
use dora_node_api::{
    DoraNode, Event, MetadataParameters, Parameter, TryRecvError,
    get_bool_param, get_integer_param, get_string_param,
};
use ringil_bridge::imu::{CDR_SIZE, TYPE_HASH};
use ringil_dora::telemetry::{DoraTrace, with_telemetry};

#[derive(serde::Serialize)]
struct Record<'a> {
    boot_us: u64,
    state: &'a str,
    clipped: bool,
    gyro_rad_s: &'a [f64],
    acceleration_m_s2: &'a [f64],
    acceleration_time_us: i64,
    gyro_integration_us: i64,
    acceleration_integration_us: i64,
    gyro_clipping: i64,
    acceleration_clipping: i64,
    gyro_calibration: i64,
    acceleration_calibration: i64,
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
    for (field, name) in
        [("gol_owner", "ImuInterval"), ("sample_owner", "ImuSample")]
    {
        let owner =
            get_string_param(metadata, field).context("missing GOL owner")?;
        let reference: galadril_ontology::SymbolRef =
            serde_json::from_str(owner)?;
        ensure!(
            reference.key().ontology().to_string() == "ringil.imu" &&
                reference.version() ==
                    &galadril_ontology::Version::new(1, 2, 0) &&
                reference.key().name().as_str() == name,
            "incorrect GOL owner"
        );
    }
    let integer = |name: &str| {
        get_integer_param(metadata, name).context("missing integer")
    };
    let axes = |name: &str| match metadata.get(name) {
        Some(Parameter::ListFloat(values))
            if values.len() == 3 && values.iter().all(|v| v.is_finite()) =>
        {
            Ok(values.as_slice())
        },
        _ => bail!("invalid axes"),
    };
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
        clipped: get_bool_param(metadata, "clipped")
            .context("missing clipping")?,
        gyro_rad_s: axes("gyro_rad_s")?,
        acceleration_m_s2: axes("acceleration_m_s2")?,
        acceleration_time_us: integer("acceleration_time_us")?,
        gyro_integration_us: integer("gyro_integration_us")?,
        acceleration_integration_us: integer("acceleration_integration_us")?,
        gyro_clipping: integer("gyro_clipping")?,
        acceleration_clipping: integer("acceleration_clipping")?,
        gyro_calibration: integer("gyro_calibration")?,
        acceleration_calibration: integer("acceleration_calibration")?,
        source_sha256: digest,
    })
}

/// Clean EOF is permitted only between complete frames.
fn read_sample(reader: &mut impl Read) -> Result<Option<[u8; CDR_SIZE]>> {
    let mut buffer = [0u8; CDR_SIZE];
    let (first, rest) = buffer.split_at_mut(1);
    if reader.read(first)? == 0 {
        return Ok(None);
    }
    reader.read_exact(rest)?;
    ensure!(
        buffer.starts_with(&[0, 1, 0, 0]),
        "invalid CDR encapsulation"
    );
    Ok(Some(buffer))
}

fn source(stream: UnixStream) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(180)))?;
    let (mut node, mut events) = DoraNode::init_from_env_force()?;
    let mut reader = BufReader::new(stream);
    let output =
        dora_node_api::dora_core::config::DataId::from("sensor_combined_cdr");
    let traces =
        DoraTrace::new(&opentelemetry::global::meter("ringil.sih.source"));
    while let Some(raw) = read_sample(&mut reader)? {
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
        metadata.insert(
            "ros_type_hash".into(),
            Parameter::String(TYPE_HASH.into()),
        );
        DoraTrace::inject(&span, &mut metadata);
        node.send_output_raw(output.clone(), metadata, raw.len(), |out| {
            out.copy_from_slice(&raw)
        })?;
    }
    Ok(())
}

fn observe(mut stream: UnixStream) -> Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let (_node, mut events) = DoraNode::init_from_env_force()?;
    let traces =
        DoraTrace::new(&opentelemetry::global::meter("ringil.sih.observe"));
    let mut buffer = Vec::with_capacity(1024);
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
    use dora_node_api::arrow_v59::array::StringArray;
    use dora_node_api::{MetadataParameters, Parameter};

    use super::*;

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
            galadril_ontology::Version::new(1, 2, 0),
        );
        let owner = module.reference("ImuInterval".parse()?);
        metadata.insert(
            "gol_owner".into(),
            Parameter::String(serde_json::to_string(&owner)?),
        );
        assert!(record(&state, &metadata).is_err());
        metadata.insert(
            "sample_owner".into(),
            Parameter::String(serde_json::to_string(
                &module.reference("ImuSample".parse()?),
            )?),
        );
        for key in [
            "acceleration_time_us",
            "gyro_integration_us",
            "acceleration_integration_us",
            "gyro_clipping",
            "acceleration_clipping",
            "gyro_calibration",
            "acceleration_calibration",
        ] {
            metadata.insert(key.into(), Parameter::Integer(1));
        }
        metadata.insert("clipped".into(), Parameter::Bool(true));
        for key in ["gyro_rad_s", "acceleration_m_s2"] {
            metadata
                .insert(key.into(), Parameter::ListFloat(vec![1.0, 2.0, 3.0]));
        }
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
        let mut payload = [0u8; 52];
        if let [_, version, ..] = &mut payload[..] {
            *version = 1;
        }
        let mut bytes = payload.as_slice();
        assert_eq!(read_sample(&mut bytes)?, Some(payload));
        assert_eq!(read_sample(&mut bytes)?, None);
        for n in 1..payload.len() {
            assert!(
                read_sample(&mut payload.get(..n).context("slice")?).is_err()
            );
        }
        assert!(read_sample(&mut &[0u8; 52][..]).is_err());
        Ok(())
    }
}
