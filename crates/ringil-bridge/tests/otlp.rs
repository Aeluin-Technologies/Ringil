//! Exercise the real Galadril exporters on a private, ephemeral gRPC listener.

use anyhow::{Context, Result};
use opentelemetry_proto::tonic::{
    collector::{
        logs::v1::{
            ExportLogsServiceRequest, ExportLogsServiceResponse,
            logs_service_server::{LogsService, LogsServiceServer},
        },
        metrics::v1::{
            ExportMetricsServiceRequest, ExportMetricsServiceResponse,
            metrics_service_server::{MetricsService, MetricsServiceServer},
        },
        trace::v1::{
            ExportTraceServiceRequest, ExportTraceServiceResponse,
            trace_service_server::{TraceService, TraceServiceServer},
        },
    },
    metrics::v1::{metric::Data, number_data_point::Value},
    trace::v1::Span,
};
use std::{path::Path, process::Command, sync::Arc};
use tokio::{net::TcpListener, sync::Mutex};
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{Request, Response, Status};

#[derive(Default)]
struct Evidence {
    spans: Vec<Span>,
    counters: Vec<(String, i64)>,
    queue_ages: Vec<(u64, f64, f64)>,
    warnings: Vec<Vec<u8>>,
}

#[derive(Clone, Default)]
struct Receiver(Arc<Mutex<Evidence>>);

#[tonic::async_trait]
impl TraceService for Receiver {
    async fn export(
        &self,
        request: Request<ExportTraceServiceRequest>,
    ) -> Result<Response<ExportTraceServiceResponse>, Status> {
        let spans = request
            .into_inner()
            .resource_spans
            .into_iter()
            .flat_map(|resource| resource.scope_spans)
            .flat_map(|scope| scope.spans);
        let mut evidence = self.0.lock().await;
        for span in spans.filter(|s| s.name.starts_with("ringil.")) {
            if evidence.spans.len() >= 512 {
                return Err(Status::resource_exhausted(
                    "unexpected SIH trace volume",
                ));
            }
            evidence.spans.push(span);
        }
        Ok(Response::new(Default::default()))
    }
}

#[tonic::async_trait]
impl LogsService for Receiver {
    async fn export(
        &self,
        request: Request<ExportLogsServiceRequest>,
    ) -> Result<Response<ExportLogsServiceResponse>, Status> {
        let warnings = request
            .into_inner()
            .resource_logs
            .into_iter()
            .flat_map(|resource| resource.scope_logs)
            .flat_map(|scope| scope.log_records)
            .filter(|record| record.severity_text == "WARN")
            .map(|record| record.span_id);
        self.0.lock().await.warnings.extend(warnings);
        Ok(Response::new(Default::default()))
    }
}

#[tonic::async_trait]
impl MetricsService for Receiver {
    async fn export(
        &self,
        request: Request<ExportMetricsServiceRequest>,
    ) -> Result<Response<ExportMetricsServiceResponse>, Status> {
        let mut evidence = self.0.lock().await;
        for metric in request
            .into_inner()
            .resource_metrics
            .into_iter()
            .flat_map(|resource| resource.scope_metrics)
            .flat_map(|scope| scope.metrics)
        {
            if metric.name == "ringil.thermal.queue_age" &&
                let Some(Data::Histogram(histogram)) = &metric.data
            {
                for point in &histogram.data_points {
                    if let (Some(min), Some(max)) = (point.min, point.max) {
                        evidence.queue_ages.push((point.count, min, max));
                    }
                }
            }
            if let Some(Data::Sum(sum)) = metric.data {
                for point in sum.data_points {
                    if let Some(Value::AsInt(count)) = point.value {
                        evidence.counters.push((metric.name.clone(), count));
                    }
                }
            }
        }
        Ok(Response::new(Default::default()))
    }
}

fn replay(port: u16) -> Result<()> {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/imu.json");
    let mut process = Command::new(env!("CARGO_BIN_EXE_ringil-bridge"));
    process
        .arg("--imu")
        .env_clear()
        .env("RUST_LOG", "info")
        .env(
            "OTEL_EXPORTER_OTLP_ENDPOINT",
            format!("http://127.0.0.1:{port}"),
        )
        .env("DORA_TEST_WITH_INPUTS", source)
        .env("DORA_TEST_WRITE_OUTPUTS_TO", "/dev/null");
    if let Some(path) = std::env::var_os("LLVM_PROFILE_FILE") {
        process.env("LLVM_PROFILE_FILE", path);
    }
    let output = process.output()?;
    assert!(output.status.success(), "{output:?}");
    Ok(())
}

async fn collect(
    run: impl FnOnce(u16) -> Result<()> + Send + 'static,
) -> Result<Evidence> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let receiver = Receiver::default();
    let server = tonic::transport::Server::builder()
        .add_service(TraceServiceServer::new(receiver.clone()))
        .add_service(LogsServiceServer::new(receiver.clone()))
        .add_service(MetricsServiceServer::new(receiver.clone()))
        .serve_with_incoming(TcpListenerStream::new(listener));
    tokio::select! {
        result = server => {
            result?;
            anyhow::bail!("OTLP receiver exited early")
        }
        result = tokio::task::spawn_blocking(move || run(port)) => result??,
    }
    Ok(std::mem::take(&mut *receiver.0.lock().await))
}

fn live(port: u16) -> Result<()> {
    let result = Command::new("python3")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(["-B", "tests/live.py"])
        .env("RINGIL_SIH_OTLP_PORT", port.to_string())
        .status()?;
    anyhow::ensure!(result.success(), "SIH fixture failed: {result}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exported_observations_preserve_parentage_and_correlated_warnings()
-> Result<()> {
    let evidence = collect(replay).await?;
    verify_imu(&evidence)?;
    if std::env::var("RINGIL_TRACE_SIH").as_deref() == Ok("1") {
        check_chain(&collect(live).await?.spans)?;
    }
    if std::env::var("RINGIL_TRACE_LYRICAL").as_deref() == Ok("1") {
        check_thermal(false).await?;
        check_thermal(true).await?;
    }
    Ok(())
}

fn verify_imu(evidence: &Evidence) -> Result<()> {
    assert!(evidence.counters.contains(&("ringil.imu.gaps".into(), 1)));
    assert!(
        evidence
            .counters
            .contains(&("ringil.imu.clipped".into(), 1))
    );
    assert!(
        evidence
            .counters
            .contains(&("ringil.imu.rejected".into(), 3))
    );
    let spans: Vec<_> = evidence
        .spans
        .iter()
        .filter(|s| s.name == "ringil.imu.observe")
        .collect();
    assert_eq!(spans.len(), 6);
    let linked = spans
        .iter()
        .find(|s| s.trace_id == [0x11; 16])
        .context("missing remote parent")?;
    assert_eq!(linked.parent_span_id, [0x22; 8]);
    assert!(spans.iter().all(|s| s.trace_state.is_empty()));
    assert_eq!(
        spans.iter().filter(|s| s.parent_span_id.is_empty()).count(),
        5
    );
    assert_eq!(
        spans
            .iter()
            .filter(|s| evidence.warnings.contains(&s.span_id))
            .count(),
        4
    );
    assert!(
        evidence
            .counters
            .contains(&("ringil.trace.invalid".into(), 1))
    );
    Ok(())
}

async fn check_thermal(combined: bool) -> Result<()> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    anyhow::ensure!(
        workspace
            .join("target/debug/ringil-bridge")
            .canonicalize()? ==
            Path::new(env!("CARGO_BIN_EXE_ringil-bridge"))
                .canonicalize()?,
        "Lyrical simulation requires the workspace debug binary"
    );
    let report = collect(move |port| {
        let mut command = Command::new("python3");
        command
            .current_dir(workspace)
            .args(["-B", "tests/lyrical.py"])
            .env("RINGIL_LYRICAL_OTLP_PORT", port.to_string());
        if combined {
            command.arg("--combined");
        }
        let result = command.status()?;
        anyhow::ensure!(result.success(), "Lyrical fixture failed: {result}");
        Ok(())
    })
    .await?;
    if combined {
        verify_imu(&report)?;
    } else {
        assert!(!report.spans.iter().any(|s| s.name == "ringil.imu.observe"));
    }
    assert_eq!(
        report
            .spans
            .iter()
            .filter(|s| s.name == "ringil.thermal.tick")
            .count(),
        300
    );
    let &(count, min, max) =
        report.queue_ages.last().context("missing queue metrics")?;
    println!(
        "Thermal queue age combined={combined} count={count} min_s={min} max_s={max}"
    );
    assert_eq!(count, 30);
    assert!(0.0 < min && min <= max && max <= 0.250);
    Ok(())
}

fn check_chain(spans: &[Span]) -> Result<()> {
    for name in [
        "ringil.sih.source",
        "ringil.imu.observe",
        "ringil.sih.observe",
    ] {
        assert_eq!(
            spans.iter().filter(|s| s.name == name).count(),
            128,
            "{name}"
        );
    }
    let mut traces = std::collections::HashSet::new();
    for source in spans.iter().filter(|s| s.name == "ringil.sih.source") {
        assert_eq!(source.trace_id.len(), 16);
        assert!(traces.insert(&source.trace_id));
        assert!(source.parent_span_id.is_empty());
        let child = |parent: &Span, name: &str| {
            spans.iter().find(|s| {
                s.name == name &&
                    s.trace_id == source.trace_id &&
                    s.parent_span_id == parent.span_id
            })
        };
        let analysis = child(source, "ringil.imu.observe")
            .context("orphaned IMU analysis")?;
        child(analysis, "ringil.sih.observe")
            .context("orphaned SIH observer")?;
    }
    Ok(())
}
