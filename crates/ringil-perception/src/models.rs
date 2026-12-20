pub mod buffalo;
pub mod tensor;
pub mod yolo;

use std::path::Path;
use std::sync::OnceLock;

use eyre::{Context, Result};
use ort::environment::Environment;
use ort::session::Session;

/// ORT permits only one environment, including across concurrent workers.
fn environment() -> Result<&'static Environment> {
    static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        let library = std::env::var_os("ORT_DYLIB_PATH")
            .ok_or("ORT_DYLIB_PATH is required")?;
        ort::init_from(library)
            .map_err(|e| e.to_string())?
            .with_telemetry(false)
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| eyre::eyre!("{e}"))
}

fn session(path: &Path) -> Result<Session> {
    let builder = Session::builder(environment()?)?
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

/// CPU-only fixed-shape analytics adapter. Signed bytes never select a path,
/// execution provider or custom operator library.
pub struct ScalarModel(Session);

impl ringil_core::deployment::Inference for ScalarModel {
    fn load(engine: &str, weights: &[u8]) -> anyhow::Result<Self> {
        use ort::value::TensorElementType;
        anyhow::ensure!(engine == "onnx.i32.v1", "unknown inference ABI");
        let env =
            environment().map_err(|_| anyhow::anyhow!("ORT unavailable"))?;
        let session = Session::builder(env)?
            .with_intra_threads(1)
            .map_err(|_| anyhow::anyhow!("invalid CPU configuration"))?
            .commit_from_memory(weights)?;
        let ([input], [output]) = (session.inputs(), session.outputs()) else {
            anyhow::bail!("single scalar input and output required");
        };
        for tensor in [input, output] {
            let ty = tensor.dtype();
            anyhow::ensure!(
                ty.tensor_type() == Some(TensorElementType::Int32) &&
                    ty.tensor_shape()
                        .is_some_and(|shape| matches!(**shape, [1])),
                "invalid scalar shape"
            );
        }
        let mut model = Self(session);
        model.score(0)?;
        Ok(model)
    }

    fn score(&mut self, input: i32) -> anyhow::Result<i32> {
        use ort::value::TensorRef;
        let values = [input];
        let tensor =
            TensorRef::from_array_view(([1usize], values.as_slice()))?;
        let outputs = self.0.run(ort::inputs![tensor])?;
        let Some(output) = outputs.values().next() else {
            anyhow::bail!("missing score");
        };
        let (_, [score]) = output.try_extract_tensor::<i32>()? else {
            anyhow::bail!("invalid score shape");
        };
        Ok(*score)
    }
}
