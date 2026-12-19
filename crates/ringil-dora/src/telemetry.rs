//! Propagate only the W3C parent across the local Dora boundary.

use anyhow::Result;
use dora_node_api::{MetadataParameters, OPEN_TELEMETRY_CONTEXT, Parameter};
use galadril_telemetry::{ConfigureTelemetry, TelemetryConfig};
use opentelemetry::metrics::{Counter, Meter};
use opentelemetry::propagation::Extractor;
use opentelemetry::trace::TraceContextExt;
use opentelemetry::{Context, global};
use tracing::Span;
use tracing::span::EnteredSpan;
use tracing_opentelemetry::OpenTelemetrySpanExt;

/// Keep Tokio alive until all Galadril providers finish draining their queues.
///
/// # Errors
/// Propagates runtime, subscriber, workload and exporter failures.
/// A shutdown error takes precedence over a workload failure.
pub fn with_telemetry(
    name: &'static str,
    work: impl FnOnce(&tokio::runtime::Runtime) -> Result<()>,
) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let _guard = runtime.enter();
    let otlp = std::env::var_os("OTEL_EXPORTER_OTLP_ENDPOINT").is_some();
    let telemetry = if otlp {
        Some(
            TelemetryConfig::Binary {
                name,
                version: env!("CARGO_PKG_VERSION"),
            }
            .configure()?,
        )
    } else {
        tracing_subscriber::fmt()
            .with_target(false)
            .try_init()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        None
    };
    let result = work(&runtime);
    if let Some(telemetry) = telemetry {
        telemetry.shutdown()?;
    }
    result
}

struct Parent<'a>(&'a str);

impl<'a> Parent<'a> {
    fn parse(wire: &'a str) -> Option<Self> {
        if wire.len() > 1024 {
            return None;
        }
        let mut fields = wire
            .split(';')
            .filter_map(|s| s.strip_prefix("traceparent:"));
        let header = fields.next()?;
        (header.len() == 55 &&
            header.starts_with("00-") &&
            fields.next().is_none())
        .then_some(Self(header))
    }
}

impl Extractor for Parent<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        (key == "traceparent").then_some(self.0)
    }

    fn keys(&self) -> Vec<&str> {
        vec!["traceparent"]
    }
}

fn remote_parent(value: &Parameter) -> Option<Context> {
    let Parameter::String(wire) = value else {
        return None;
    };
    let parent = Parent::parse(wire)?;
    let context = global::get_text_map_propagator(|prop| {
        prop.extract_with_context(&Context::new(), &parent)
    });
    let valid = context.span().span_context().is_valid();
    valid.then_some(context)
}

/// Offline mode skips span construction and all carrier allocations.
pub struct DoraTrace {
    invalid: Option<Counter<u64>>,
}

impl DoraTrace {
    /// Register invalid-parent counts only when the OTLP exporter is
    /// configured.
    pub fn new(meter: &Meter) -> Self {
        Self {
            invalid: std::env::var_os("OTEL_EXPORTER_OTLP_ENDPOINT")
                .map(|_| meter.u64_counter("ringil.trace.invalid").build()),
        }
    }

    /// Keep a bad carrier from dropping a valid measurement or leaking into
    /// the next span.
    pub fn enter(
        &self,
        input: &MetadataParameters,
        create: impl FnOnce() -> Span,
    ) -> EnteredSpan {
        let Some(invalid) = &self.invalid else {
            return Span::none().entered();
        };
        let span = create();
        if let Some(value) = input.get(OPEN_TELEMETRY_CONTEXT) {
            if let Some(parent) = remote_parent(value) {
                if !span.is_disabled() &&
                    let Err(error) = span.set_parent(parent)
                {
                    tracing::warn!(%error, "cannot attach Dora trace parent");
                }
            } else {
                invalid.add(1, &[]);
            }
        }
        span.entered()
    }

    /// Dora frames W3C fields as key:value; pairs. Omit baggage and vendor
    /// state.
    pub fn inject(span: &Span, output: &mut MetadataParameters) {
        if span.is_disabled() {
            return;
        }
        let context = span.context();
        let current = context.span();
        let sc = current.span_context();
        if sc.is_valid() {
            let carrier = format!(
                "traceparent:00-{}-{}-{:02x};",
                sc.trace_id(),
                sc.span_id(),
                u8::from(sc.is_sampled())
            );
            output.insert(
                OPEN_TELEMETRY_CONTEXT.into(),
                Parameter::String(carrier),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use opentelemetry::propagation::Extractor;

    use super::*;

    #[test]
    fn only_a_single_bounded_parent_can_cross_the_boundary()
    -> anyhow::Result<()> {
        let header = "00-11111111111111111111111111111111-2222222222222222-01";
        let dora = format!(
            "tracestate:a=private;traceparent:{header};baggage:secret;"
        );
        let carrier = Parent::parse(&dora)
            .ok_or_else(|| anyhow::anyhow!("valid Dora parent"))?;
        assert_eq!(carrier.keys(), ["traceparent"]);
        assert_eq!(carrier.get("traceparent"), Some(header));
        assert_eq!(carrier.get("tracestate"), None);
        assert_eq!(carrier.get("baggage"), None);
        assert!(Parent::parse(&dora.repeat(2)).is_none());
        assert!(
            Parent::parse(&format!("{dora}{}", "x".repeat(1024))).is_none()
        );
        assert!(Parent::parse("traceparent:short;").is_none());
        assert!(Parent::parse("traceparent:;").is_none());
        Ok(())
    }
}
