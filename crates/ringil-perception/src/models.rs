pub mod buffalo;
pub mod yolo;

use std::path::Path;
use std::sync::OnceLock;

use eyre::{Context, Result};
use ort::environment::Environment;
use ort::session::Session;

/// ORT permits only one environment, including across concurrent workers.
fn session(path: &Path) -> Result<Session> {
    static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();
    let environment = ENV
        .get_or_init(|| {
            let library = std::env::var_os("ORT_DYLIB_PATH")
                .ok_or("ORT_DYLIB_PATH is required")?;
            ort::init_from(library)
                .map_err(|e| e.to_string())?
                .with_telemetry(false)
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| eyre::eyre!("{e}"))?;
    let builder = Session::builder(environment)?
        .with_intra_threads(4)
        .map_err(|e| eyre::eyre!("{e}"))?;
    #[cfg(feature = "jetson")]
    let builder = builder
        .with_execution_providers([ort::ep::TensorRT::default()
            .build()
            .error_on_failure()])
        .map_err(|e| eyre::eyre!("{e}"))?;
    tracing::info!(model=?path, tensorrt=cfg!(feature="jetson"), "loading ONNX session");
    let mut builder = builder;
    builder
        .commit_from_file(path)
        .with_context(|| format!("loading {}", path.display()))
}
