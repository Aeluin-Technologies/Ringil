//! Single-input float32 provider for verified, fixed-shape ONNX graphs.

use std::num::NonZeroU32;

use anyhow::{Context, Result, bail, ensure};
use num_traits::ToPrimitive;
use ort::session::Session;
use ort::value::{TensorElementType, TensorRef, ValueType};
use ringil_core::deployment::{Backend, Inference, Shape, TensorSession};

/// The host chooses CPU or the installed TensorRT provider through its
/// inventory. A graph cannot supply provider settings or library paths.
pub struct TensorModel {
    session: Session,
    input: Shape,
    output: Shape,
}

fn shape(value: &ValueType) -> Result<Shape> {
    ensure!(
        value.tensor_type() == Some(TensorElementType::Float32),
        "float32 required"
    );
    let dims = value.tensor_shape().context("missing tensor shape")?;
    let dims = dims
        .iter()
        .copied()
        .map(usize::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Shape::try_from(dims)?)
}

fn session(engine: &str, weights: &[u8]) -> Result<Session> {
    let env = super::environment()
        .map_err(|_| anyhow::anyhow!("ORT unavailable"))?;
    let builder = Session::builder(env)?
        .with_intra_threads(1)
        .map_err(|_| anyhow::anyhow!("invalid CPU configuration"))?;
    let mut builder = if engine == Backend::Cpu.abi() {
        builder
    } else if engine == Backend::TensorRt.abi() {
        #[cfg(not(feature = "jetson"))]
        bail!("TensorRT unavailable");
        #[cfg(feature = "jetson")]
        builder
            .with_execution_providers([ort::ep::TensorRT::default()
                .build()
                .error_on_failure()])
            .map_err(|_| anyhow::anyhow!("TensorRT unavailable"))?
            .with_disable_cpu_fallback()
            .map_err(|_| anyhow::anyhow!("TensorRT initialization failed"))?
    } else {
        bail!("unsupported inference ABI")
    };
    Ok(builder.commit_from_memory(weights)?)
}

impl TensorSession for TensorModel {
    type Error = anyhow::Error;

    fn shapes(&self) -> (&Shape, &Shape) {
        (&self.input, &self.output)
    }

    fn run<R>(
        &mut self,
        values: &[f32],
        read: impl FnOnce(&[f32]) -> Result<R>,
    ) -> Result<R> {
        ensure!(
            values.len() == self.input.elements() &&
                values.iter().all(|v| v.is_finite()),
            "invalid tensor input"
        );
        let input =
            TensorRef::from_array_view((self.input.dimensions(), values))?;
        let outputs = self.session.run(ort::inputs![input])?;
        let output = outputs.values().next().context("missing output")?;
        let (_, data) = output.try_extract_tensor::<f32>()?;
        ensure!(
            data.len() == self.output.elements() &&
                data.iter().all(|v| v.is_finite()),
            "invalid tensor output"
        );
        read(data)
    }
}

impl Inference for TensorModel {
    #[tracing::instrument(name = "ringil.inference.stage", skip_all)]
    fn load(engine: &str, weights: &[u8]) -> Result<Self> {
        let session = session(engine, weights)?;
        let ([input], [output]) = (session.inputs(), session.outputs()) else {
            bail!("expected a single input and output")
        };
        let input = shape(input.dtype())?;
        let output = shape(output.dtype())?;
        let mut model = Self {
            session,
            input,
            output,
        };
        model.run(&vec![0.0; model.input.elements()], |_| Ok(()))?;
        tracing::info!(
            accelerated = engine == Backend::TensorRt.abi(),
            "initialized local inference"
        );
        Ok(model)
    }

    fn tensor_layout(&self) -> Option<(&Shape, &Shape)> {
        Some(self.shapes())
    }

    fn score(&mut self, _: i32) -> Result<i32> {
        bail!("tensor input required")
    }

    fn project(
        &mut self,
        values: &[f32],
        component: usize,
        scale: NonZeroU32,
    ) -> Result<i32> {
        self.run(values, |output| {
            let value = output.get(component).context("missing component")?;
            (f64::from(*value) * f64::from(scale.get()))
                .round()
                .to_i32()
                .context("feature out of range")
        })
    }
}

#[test]
#[cfg(all(feature = "onnx-tests", not(feature = "jetson")))]
fn cpu_only_host_cannot_downgrade_a_gpu_assignment() {
    let weights =
        include_bytes!("../../../../tests/fixtures/onnx/yolo26s.onnx");
    assert!(TensorModel::load(Backend::TensorRt.abi(), weights).is_err());
}
