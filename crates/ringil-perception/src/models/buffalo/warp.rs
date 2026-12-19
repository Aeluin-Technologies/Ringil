use image::Rgba32FImage;
use nalgebra::{
    ArrayStorage, Matrix1x2, Matrix2, Matrix2x1, Matrix3, Matrix3x1,
};

// Maps points from source to destination using the calculated transformation
// matrix.
pub fn warp_into(
    input: &Rgba32FImage,
    matrix: Matrix3<f32>,
    output: &mut Rgba32FImage,
) -> eyre::Result<()> {
    let inverse = matrix
        .try_inverse()
        .ok_or_else(|| eyre::eyre!("singular transform"))?;

    for (x, y, pixel) in output.enumerate_pixels_mut() {
        let point = inverse * Matrix3x1::new(x as f32, y as f32, 1.0);
        if point.x >= 0.0
            && point.y >= 0.0
            && let Some(source) =
                input.get_pixel_checked(point.x as u32, point.y as u32)
        {
            *pixel = *source;
        }
    }
    Ok(())
}

// Computes the optimal affine transformation (rotation, scaling, translation)
// between two point sets.
pub fn umeyama<const R: usize>(
    src: &[(f32, f32); R],
    dst: &[(f32, f32); R],
) -> eyre::Result<Matrix3<f32>> {
    eyre::ensure!(
        R > 0
            && src
                .iter()
                .chain(dst)
                .all(|(x, y)| x.is_finite() && y.is_finite()),
        "invalid landmarks"
    );
    let r_f32 = R as f32;

    let src_mean = (
        src.iter().map(|v| v.0).sum::<f32>() / r_f32,
        src.iter().map(|v| v.1).sum::<f32>() / r_f32,
    );
    let dst_mean = (
        dst.iter().map(|v| v.0).sum::<f32>() / r_f32,
        dst.iter().map(|v| v.1).sum::<f32>() / r_f32,
    );

    let src_demean = nalgebra::Matrix::from_array_storage(ArrayStorage(
        src.map(|v| [v.0 - src_mean.0, v.1 - src_mean.1]),
    ));
    let dst_demean = nalgebra::Matrix::from_array_storage(ArrayStorage(
        dst.map(|v| [v.0 - dst_mean.0, v.1 - dst_mean.1]),
    ));

    // Covariance matrix
    let a = (dst_demean * src_demean.transpose()) / r_f32;
    let svd = a
        .try_svd(true, true, f32::EPSILON, 64)
        .ok_or_else(|| eyre::eyre!("SVD failed"))?;

    let mut d = [1.0, 1.0];
    if a.determinant() < 0.0 {
        d[1] = -1.0;
    }

    let mut t = Matrix2::identity();
    let u = svd.u.ok_or_else(|| eyre::eyre!("missing basis"))?;
    let v_t = svd.v_t.ok_or_else(|| eyre::eyre!("missing basis"))?;

    let rank = svd.rank(1e-5);
    eyre::ensure!(
        rank > 0,
        "Collinear points, cannot compute transformation."
    );

    // Handle degenerate cases for rotation matrix estimation
    if rank == 1 {
        if u.determinant() * v_t.determinant() > 0.0 {
            u.mul_to(&v_t, &mut t);
        } else {
            let s = d[1];
            d[1] = -1.0;
            let dg = Matrix2::new(d[0], 0.0, 0.0, d[1]);
            (u * dg).mul_to(&v_t, &mut t);
            d[1] = s;
        }
    } else {
        let dg = Matrix2::new(d[0], 0.0, 0.0, d[1]);
        (u * dg).mul_to(&v_t, &mut t);
    }

    // Scale estimation
    let var0 = src_demean.row(0).variance();
    let var1 = src_demean.row(1).variance();
    let scale =
        (Matrix1x2::new(d[0], d[1]) * svd.singular_values).x / (var0 + var1);

    // Translation estimation
    let t_scale = t * scale;
    let t_mean = t_scale * Matrix2x1::new(src_mean.0, src_mean.1);
    let trans = Matrix2x1::new(dst_mean.0, dst_mean.1) - t_mean;

    Ok(Matrix3::new(
        t_scale.m11,
        t_scale.m12,
        trans.x,
        t_scale.m21,
        t_scale.m22,
        trans.y,
        0.0,
        0.0,
        1.0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_singular_and_nonfinite_landmarks() {
        let points = [(1.0, 1.0); 5];
        assert!(umeyama(&points, &points).is_err());
        assert!(umeyama(&[(f32::NAN, 1.0); 5], &points).is_err());
        assert!(
            warp_into(
                &Rgba32FImage::new(1, 1),
                Matrix3::zeros(),
                &mut Rgba32FImage::new(1, 1)
            )
            .is_err()
        );
    }
}
