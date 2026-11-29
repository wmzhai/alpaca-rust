use crate::error::{OptionError, OptionResult};
use alpaca_core::float;
use std::sync::OnceLock;

const SQRT_2: f64 = 1.414_213_562_373_095_1;
const SQRT_2PI: f64 = 2.506_628_274_631_000_2;
const SQRT_PI: f64 = 1.772_453_850_905_516;

fn ensure_finite(name: &str, value: f64) -> OptionResult<()> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(OptionError::new(
            "invalid_numeric_input",
            format!("{name} must be finite: {value}"),
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeExtrema {
    pub min_spot: f64,
    pub min_value: f64,
    pub max_spot: f64,
    pub max_value: f64,
}

fn erf_series(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let abs_x = x.abs();
    let neg_x2 = -(abs_x * abs_x);
    let mut term = abs_x;
    let mut total = abs_x;
    for n in 1..80 {
        term *= neg_x2 / n as f64;
        let delta = term / (2 * n + 1) as f64;
        total += delta;
        if delta.abs() < 1e-18 {
            break;
        }
    }
    sign * 2.0 * total / SQRT_PI
}

pub fn normal_cdf(x: f64) -> f64 {
    if x == 0.0 {
        return 0.5;
    }
    if x >= 9.0 {
        return 1.0;
    }
    if x <= -38.5 {
        return 0.0;
    }
    if x.abs() <= 4.0 {
        return 0.5 * (1.0 + erf_series(x / SQRT_2));
    }
    let tail = normal_cdf_tail(x.abs());
    if x > 0.0 { 1.0 - tail } else { tail }
}

fn normal_cdf_tail(x: f64) -> f64 {
    let steps = if x >= 16.0 {
        12
    } else if x >= 8.0 {
        24
    } else {
        60
    };
    let mut fraction = 0.0;
    for k in (1..=steps).rev() {
        fraction = k as f64 / (x + fraction);
    }
    normal_pdf(x) / (x + fraction)
}

pub fn normal_pdf(x: f64) -> f64 {
    (-0.5 * x * x).exp() / SQRT_2PI
}

// Positive half of the 16-point Gauss-Legendre rule on [-1, 1].
const GAUSS_16_NODE: [f64; 8] = [
    0.095_012_509_837_637_69,
    0.281_603_550_779_258_9,
    0.458_016_777_657_227_1,
    0.617_876_244_402_643_9,
    0.755_404_408_355_003,
    0.865_631_202_387_831_6,
    0.944_575_023_073_232_4,
    0.989_400_934_991_650_3,
];
const GAUSS_16_WEIGHT: [f64; 8] = [
    0.189_450_610_455_068_47,
    0.182_603_415_044_923_56,
    0.169_156_519_395_002_62,
    0.149_595_988_816_576_68,
    0.124_628_971_255_533_92,
    0.095_158_511_682_492_83,
    0.062_253_523_938_648_23,
    0.027_152_459_411_753_09,
];

/// Precomputed 16-point angles for one correlation. BJS-2002 reuses ±tau.
#[derive(Clone, Copy, Debug)]
pub struct BivariateQuadrature {
    rho: f64,
    angle: f64,
    sin: [f64; 16],
    inv_cos_sq: [f64; 16],
    weight: [f64; 16],
}

impl BivariateQuadrature {
    pub fn new(rho: f64) -> Option<Self> {
        if !rho.is_finite() || rho.abs() >= 0.999_999 {
            return None;
        }
        let angle = rho.asin();
        let mut sin = [0.0; 16];
        let mut inv_cos_sq = [0.0; 16];
        let mut weight = [0.0; 16];
        for index in 0..GAUSS_16_NODE.len() {
            let node = GAUSS_16_NODE[index];
            let node_weight = GAUSS_16_WEIGHT[index];
            let positive = angle * (node + 1.0) * 0.5;
            let negative = angle * (1.0 - node) * 0.5;
            sin[index] = positive.sin();
            inv_cos_sq[index] = inverse_cos_square(positive.cos());
            weight[index] = node_weight;
            sin[index + 8] = negative.sin();
            inv_cos_sq[index + 8] = inverse_cos_square(negative.cos());
            weight[index + 8] = node_weight;
        }
        Some(Self {
            rho,
            angle,
            sin,
            inv_cos_sq,
            weight,
        })
    }
}

fn inverse_cos_square(cosine: f64) -> f64 {
    let denominator = cosine * cosine;
    if denominator <= 1e-18 {
        0.0
    } else {
        1.0 / denominator
    }
}

/// `sqrt(t1 / T)` in Bjerksund-Stensland 2002. It does not depend on maturity.
pub(crate) const BJS2002_TAU: f64 = 0.786_151_377_757_423_3;

pub(crate) fn bjs_quadrature(positive: bool) -> &'static BivariateQuadrature {
    static POSITIVE: OnceLock<BivariateQuadrature> = OnceLock::new();
    static NEGATIVE: OnceLock<BivariateQuadrature> = OnceLock::new();
    if positive {
        POSITIVE.get_or_init(|| {
            BivariateQuadrature::new(BJS2002_TAU).expect("bjs tau quadrature")
        })
    } else {
        NEGATIVE.get_or_init(|| {
            BivariateQuadrature::new(-BJS2002_TAU).expect("bjs negative tau quadrature")
        })
    }
}

fn quadrature_for_rho(rho: f64) -> Option<&'static BivariateQuadrature> {
    if (rho - BJS2002_TAU).abs() <= 1e-12 {
        Some(bjs_quadrature(true))
    } else if (rho + BJS2002_TAU).abs() <= 1e-12 {
        Some(bjs_quadrature(false))
    } else {
        None
    }
}

/// P(X <= x, Y <= y) for standard normals with correlation `rho`.
///
/// Uses the Drezner-Wesolowsky arcsine integral with 16-point Gauss-Legendre
/// quadrature. Bjerksund-Stensland 2002 calls this with correlation near ±0.786.
pub fn bivariate_normal_cdf(x: f64, y: f64, rho: f64) -> f64 {
    bivariate_normal_cdf_with(x, y, rho, None)
}

/// Fast path when quadrature nodes and `normal_cdf(x)` are already known.
pub(crate) fn bivariate_normal_cdf_prepared(
    x: f64,
    y: f64,
    cdf_x: f64,
    cdf_y: Option<f64>,
    prepared: &BivariateQuadrature,
) -> f64 {
    if !x.is_finite() || !y.is_finite() {
        return f64::NAN;
    }
    if x <= -8.0 || y <= -8.0 {
        return 0.0;
    }
    if x >= 8.0 && y >= 8.0 {
        return 1.0;
    }
    if x >= 8.0 {
        return cdf_y.unwrap_or_else(|| normal_cdf(y));
    }
    if y >= 8.0 {
        return cdf_x;
    }

    let cdf_y = cdf_y.unwrap_or_else(|| normal_cdf(y));
    let half_square = 0.5 * (x * x + y * y);
    let product = x * y;
    let upper_exp = if prepared.rho * product > 0.0 {
        prepared.rho * product - half_square
    } else {
        -half_square
    };
    if upper_exp <= -45.0 {
        return (cdf_x * cdf_y).clamp(0.0, 1.0);
    }

    let mut sum = 0.0;
    for index in 0..16 {
        sum += prepared.weight[index]
            * ((prepared.sin[index] * product - half_square) * prepared.inv_cos_sq[index]).exp();
    }
    (cdf_x * cdf_y + prepared.angle * sum / (4.0 * std::f64::consts::PI)).clamp(0.0, 1.0)
}

pub(crate) fn bivariate_normal_cdf_with(
    x: f64,
    y: f64,
    rho: f64,
    quadrature: Option<&BivariateQuadrature>,
) -> f64 {
    if !x.is_finite() || !y.is_finite() || !rho.is_finite() {
        return f64::NAN;
    }
    if rho >= 0.999_999 {
        return normal_cdf(x.min(y));
    }
    if rho <= -0.999_999 {
        return (normal_cdf(x) - normal_cdf(-y)).max(0.0);
    }
    if x <= -8.0 || y <= -8.0 {
        return 0.0;
    }
    if x >= 8.0 && y >= 8.0 {
        return 1.0;
    }
    // One-sided tails are smaller than 1e-15, so the joint cdf collapses to one margin.
    if x >= 8.0 {
        return normal_cdf(y);
    }
    if y >= 8.0 {
        return normal_cdf(x);
    }

    if let Some(prepared) = quadrature
        .filter(|item| (item.rho - rho).abs() <= 1e-12)
        .or_else(|| quadrature_for_rho(rho))
    {
        return bivariate_normal_cdf_prepared(x, y, normal_cdf(x), None, prepared);
    }

    let angle = rho.asin();
    let half_square = 0.5 * (x * x + y * y);
    let product = x * y;
    let upper_exp = if rho * product > 0.0 {
        rho * product - half_square
    } else {
        -half_square
    };
    if upper_exp <= -45.0 {
        return (normal_cdf(x) * normal_cdf(y)).clamp(0.0, 1.0);
    }

    let mut sum = 0.0;
    for index in 0..GAUSS_16_NODE.len() {
        let node = GAUSS_16_NODE[index];
        let weight = GAUSS_16_WEIGHT[index];
        sum += weight
            * bivariate_angle_density(angle * (node + 1.0) * 0.5, product, half_square);
        sum += weight
            * bivariate_angle_density(angle * (1.0 - node) * 0.5, product, half_square);
    }
    (normal_cdf(x) * normal_cdf(y) + angle * sum / (4.0 * std::f64::consts::PI)).clamp(0.0, 1.0)
}

fn bivariate_angle_density(theta: f64, product: f64, half_square: f64) -> f64 {
    bivariate_density_prepared(theta.sin(), inverse_cos_square(theta.cos()), product, half_square)
}

fn bivariate_density_prepared(
    sine: f64,
    inv_cos_sq: f64,
    product: f64,
    half_square: f64,
) -> f64 {
    if inv_cos_sq == 0.0 {
        return 0.0;
    }
    ((sine * product - half_square) * inv_cos_sq).exp()
}

pub fn round(value: f64, decimals: u32) -> OptionResult<f64> {
    ensure_finite("value", value)?;
    Ok(float::round(value, decimals))
}

pub fn linspace(start: f64, end: f64, count: usize) -> OptionResult<Vec<f64>> {
    ensure_finite("start", start)?;
    ensure_finite("end", end)?;
    if count == 0 {
        return Err(OptionError::new(
            "invalid_numeric_input",
            "count must be greater than zero",
        ));
    }
    if count == 1 {
        return Ok(vec![start]);
    }

    let step = (end - start) / (count - 1) as f64;
    Ok((0..count)
        .map(|index| start + step * index as f64)
        .collect())
}

fn validate_brent_params(
    lower_bound: f64,
    upper_bound: f64,
    tolerance: Option<f64>,
    max_iterations: Option<usize>,
) -> OptionResult<(f64, usize)> {
    ensure_finite("lower_bound", lower_bound)?;
    ensure_finite("upper_bound", upper_bound)?;
    if lower_bound >= upper_bound {
        return Err(OptionError::new(
            "invalid_numeric_input",
            format!("lower_bound must be less than upper_bound: {lower_bound} >= {upper_bound}"),
        ));
    }

    let tolerance = tolerance.unwrap_or(1e-10);
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(OptionError::new(
            "invalid_numeric_input",
            format!("tolerance must be positive: {tolerance}"),
        ));
    }

    let max_iterations = max_iterations.unwrap_or(100);
    if max_iterations == 0 {
        return Err(OptionError::new(
            "invalid_numeric_input",
            "max_iterations must be greater than zero",
        ));
    }

    Ok((tolerance, max_iterations))
}

fn brent_solve_impl<F>(
    lower_bound: f64,
    upper_bound: f64,
    evaluate: F,
    tolerance: Option<f64>,
    max_iterations: Option<usize>,
) -> OptionResult<f64>
where
    F: Fn(f64) -> OptionResult<f64>,
{
    brent_solve_with_values(
        lower_bound,
        upper_bound,
        None,
        evaluate,
        tolerance,
        max_iterations,
    )
}

pub(crate) fn brent_solve_with_values<F>(
    lower_bound: f64,
    upper_bound: f64,
    known_values: Option<(f64, f64)>,
    evaluate: F,
    tolerance: Option<f64>,
    max_iterations: Option<usize>,
) -> OptionResult<f64>
where
    F: Fn(f64) -> OptionResult<f64>,
{
    let (tolerance, max_iterations) =
        validate_brent_params(lower_bound, upper_bound, tolerance, max_iterations)?;

    let mut a = lower_bound;
    let mut b = upper_bound;
    let (mut fa, mut fb) = if let Some((lower_value, upper_value)) = known_values {
        (lower_value, upper_value)
    } else {
        (evaluate(a)?, evaluate(b)?)
    };
    ensure_finite("f(lower_bound)", fa)?;
    ensure_finite("f(upper_bound)", fb)?;

    if fa.abs() <= tolerance {
        return Ok(a);
    }
    if fb.abs() <= tolerance {
        return Ok(b);
    }
    if fa * fb > 0.0 {
        return Err(OptionError::new(
            "root_not_bracketed",
            format!("root is not bracketed: f({a})={fa}, f({b})={fb}"),
        ));
    }

    if fa.abs() < fb.abs() {
        std::mem::swap(&mut a, &mut b);
        std::mem::swap(&mut fa, &mut fb);
    }

    let mut c = a;
    let mut fc = fa;
    let mut d = b - a;
    let mut mflag = true;

    for _ in 0..max_iterations {
        let mut s = if fa != fc && fb != fc {
            a * fb * fc / ((fa - fb) * (fa - fc))
                + b * fa * fc / ((fb - fa) * (fb - fc))
                + c * fa * fb / ((fc - fa) * (fc - fb))
        } else {
            b - fb * (b - a) / (fb - fa)
        };

        let lower_window = (3.0 * a + b) / 4.0;
        let outside_window = if a < b {
            s <= lower_window || s >= b
        } else {
            s >= lower_window || s <= b
        };
        let cond2 = mflag && (s - b).abs() >= (b - c).abs() / 2.0;
        let cond3 = !mflag && (s - b).abs() >= (c - d).abs() / 2.0;
        let cond4 = mflag && (b - c).abs() < tolerance;
        let cond5 = !mflag && (c - d).abs() < tolerance;

        if outside_window || cond2 || cond3 || cond4 || cond5 {
            s = (a + b) / 2.0;
            mflag = true;
        } else {
            mflag = false;
        }

        let fs = evaluate(s)?;
        ensure_finite("f(candidate)", fs)?;

        d = c;
        c = b;
        fc = fb;

        if fa * fs < 0.0 {
            b = s;
            fb = fs;
        } else {
            a = s;
            fa = fs;
        }

        if fa.abs() < fb.abs() {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut fa, &mut fb);
        }

        if fb.abs() <= tolerance || (b - a).abs() <= tolerance {
            return Ok(b);
        }
    }

    Err(OptionError::new(
        "root_not_converged",
        format!("root solver did not converge in {max_iterations} iterations"),
    ))
}

pub fn brent_solve<F>(
    lower_bound: f64,
    upper_bound: f64,
    evaluate: F,
    tolerance: Option<f64>,
    max_iterations: Option<usize>,
) -> OptionResult<f64>
where
    F: Fn(f64) -> f64,
{
    brent_solve_impl(
        lower_bound,
        upper_bound,
        |spot| Ok(evaluate(spot)),
        tolerance,
        max_iterations,
    )
}

pub fn refine_bracketed_root<F>(
    lower_bound: f64,
    upper_bound: f64,
    evaluate: F,
    tolerance: Option<f64>,
    max_iterations: Option<usize>,
) -> OptionResult<f64>
where
    F: Fn(f64) -> OptionResult<f64>,
{
    brent_solve_impl(
        lower_bound,
        upper_bound,
        evaluate,
        tolerance,
        max_iterations,
    )
}

pub fn evaluate_points<F>(points: &[f64], evaluate: F) -> OptionResult<Vec<f64>>
where
    F: Fn(f64) -> OptionResult<f64>,
{
    let mut values = Vec::with_capacity(points.len());
    for point in points {
        ensure_finite("point", *point)?;
        let value = evaluate(*point)?;
        ensure_finite("f(point)", value)?;
        values.push(value);
    }
    Ok(values)
}

pub fn scan_range_extrema<F>(
    lower_bound: f64,
    upper_bound: f64,
    step: Option<f64>,
    evaluate: F,
) -> OptionResult<RangeExtrema>
where
    F: Fn(f64) -> OptionResult<f64>,
{
    ensure_finite("lower_bound", lower_bound)?;
    ensure_finite("upper_bound", upper_bound)?;
    if lower_bound > upper_bound {
        return Err(OptionError::new(
            "invalid_numeric_input",
            format!(
                "lower_bound must be less than or equal to upper_bound: {lower_bound} > {upper_bound}"
            ),
        ));
    }

    let step = step.unwrap_or(1.0);
    if !step.is_finite() || step <= 0.0 {
        return Err(OptionError::new(
            "invalid_numeric_input",
            format!("step must be positive: {step}"),
        ));
    }

    let mut spot = lower_bound;
    let mut value = evaluate(spot)?;
    ensure_finite("f(lower_bound)", value)?;

    let mut extrema = RangeExtrema {
        min_spot: spot,
        min_value: value,
        max_spot: spot,
        max_value: value,
    };

    while spot < upper_bound {
        spot = (spot + step).min(upper_bound);
        value = evaluate(spot)?;
        ensure_finite("f(point)", value)?;
        if value < extrema.min_value {
            extrema.min_value = value;
            extrema.min_spot = spot;
        }
        if value > extrema.max_value {
            extrema.max_value = value;
            extrema.max_spot = spot;
        }
    }

    Ok(extrema)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn erf_series(x: f64) -> f64 {
        let sign = if x < 0.0 { -1.0 } else { 1.0 };
        let abs_x = x.abs();
        let mut term = abs_x;
        let mut total = abs_x;
        for n in 1..200 {
            term *= -(abs_x * abs_x) / n as f64;
            let delta = term / (2 * n + 1) as f64;
            total += delta;
            if delta.abs() < 1e-18 {
                break;
            }
        }
        sign * 2.0 * total / 1.772_453_850_905_516
    }

    fn normal_cdf_reference(x: f64) -> f64 {
        if x == 0.0 {
            return 0.5;
        }
        if x.abs() <= 4.0 {
            return 0.5 * (1.0 + erf_series(x / SQRT_2));
        }
        let mut fraction = 0.0;
        for k in (1..=200).rev() {
            fraction = k as f64 / (x.abs() + fraction);
        }
        let tail = normal_pdf(x.abs()) / (x.abs() + fraction);
        if x > 0.0 { 1.0 - tail } else { tail }
    }

    #[test]
    fn normal_cdf_stays_within_one_ulps_fifteen_of_the_long_tail() {
        let mut x = -10.0;
        while x <= 10.0 {
            let actual = normal_cdf(x);
            let expected = normal_cdf_reference(x);
            assert!(
                (actual - expected).abs() <= 1e-15,
                "cdf({x}) {actual} vs {expected}"
            );
            x += 0.05;
        }
        for extreme in [-35.0, -25.0, -16.0, -12.0, -8.5, -8.0] {
            let actual = normal_cdf(extreme);
            let expected = normal_cdf_reference(extreme);
            assert!(
                (actual - expected).abs() <= expected.abs() * 1e-14 + 1e-300,
                "tail cdf({extreme}) {actual} vs {expected}"
            );
        }
        assert!(
            (BJS2002_TAU - (0.5 * (5.0_f64.sqrt() - 1.0)).sqrt()).abs() <= 1e-15,
            "BJS2002_TAU mismatch"
        );
        assert_eq!(normal_cdf(9.0), 1.0);
        assert_eq!(normal_cdf(-38.5), 0.0);
        assert_eq!(normal_cdf(12.0), 1.0);
        assert_eq!(normal_cdf(-40.0), 0.0);
    }

    #[test]
    fn bivariate_quadrature_and_one_sided_tail_stay_within_tolerance() {
        let rho = (0.5_f64 / 1.0).sqrt();
        let quadrature = BivariateQuadrature::new(rho).expect("tau quadrature");
        for x in [-2.0, -0.5, 0.0, 0.4, 1.5, 3.0] {
            for y in [-1.5, 0.2, 1.0, 2.5] {
                let direct = bivariate_normal_cdf(x, y, rho);
                let prepared = bivariate_normal_cdf_with(x, y, rho, Some(&quadrature));
                assert!(
                    (direct - prepared).abs() <= 1e-15,
                    "bivariate({x}, {y}) {direct} vs {prepared}"
                );
            }
        }
        let wide = bivariate_normal_cdf(8.5, 0.25, rho);
        assert!((wide - normal_cdf(0.25)).abs() <= 1e-15);
        let tall = bivariate_normal_cdf(0.25, 8.5, rho);
        assert!((tall - normal_cdf(0.25)).abs() <= 1e-15);
    }
}
