//! Historical IV window statistics and term-curve interpolation.
//!
//! The percentile is an empirical rank: count of samples strictly below the
//! reference, divided by the sample count. It is not IV rank and not the IV
//! value that sits at a requested percentile.

use alpaca_time::range;

pub const IV_LOOKBACK_DAYS: i32 = 365;
pub const YEAR_DAYS: f64 = 365.0;

#[derive(Debug, Clone, PartialEq)]
pub struct IvWindowMetrics {
    pub current_iv: f64,
    pub iv_percentile: f64,
    pub iv_rank: f64,
    pub iv_max: f64,
    pub iv_min: f64,
    pub sample_size: i32,
    pub as_of_date: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermIvQuality {
    Observed,
    Interpolated,
    Extrapolated,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TermIvValue {
    pub iv: Option<f64>,
    pub quality: TermIvQuality,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IvWindowError {
    Empty,
    BadWindow,
}

impl std::fmt::Display for IvWindowError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(formatter, "窗口内没有 IV 样本"),
            Self::BadWindow => write!(formatter, "IV 窗口日期无效"),
        }
    }
}

/// `points` are `(YYYY-MM-DD, sigma)`. Samples after `window_end` are excluded.
/// The cutoff is `window_end` minus `lookback_days` calendar days, inclusive.
pub fn iv_window_metrics(
    points: &[(&str, f64)],
    window_end: &str,
    lookback_days: i32,
) -> Result<IvWindowMetrics, IvWindowError> {
    if lookback_days < 0 || window_end.len() != 10 {
        return Err(IvWindowError::BadWindow);
    }
    let cutoff = range::add_days(window_end, -lookback_days).map_err(|_| IvWindowError::BadWindow)?;
    let mut filtered = points
        .iter()
        .filter(|(date, _)| date.len() == 10 && *date >= cutoff.as_str() && *date <= window_end)
        .copied()
        .collect::<Vec<_>>();
    filtered.sort_by(|left, right| left.0.cmp(right.0));
    if filtered.is_empty() {
        return Err(IvWindowError::Empty);
    }
    let ivs = filtered.iter().map(|(_, iv)| *iv).collect::<Vec<_>>();
    let current_iv = filtered.last().map(|(_, iv)| *iv).unwrap_or(0.0);
    let as_of_date = filtered.last().map(|(date, _)| (*date).to_string()).unwrap_or_default();
    let iv_max = ivs.iter().copied().fold(f64::NEG_INFINITY, f64::max).max(0.0);
    let iv_min = ivs.iter().copied().fold(f64::INFINITY, f64::min).max(0.0);
    let below = ivs.iter().filter(|iv| **iv < current_iv).count();
    Ok(IvWindowMetrics {
        current_iv,
        iv_percentile: below as f64 / ivs.len() as f64,
        iv_rank: if iv_max > iv_min {
            (current_iv - iv_min) / (iv_max - iv_min)
        } else {
            0.5
        },
        iv_max,
        iv_min,
        sample_size: ivs.len() as i32,
        as_of_date,
    })
}

/// Live reference against an already-truncated historical sample. `None` when
/// the sample or the reference cannot support a rank.
pub fn empirical_percentile(samples: &[f64], reference: f64) -> Option<f64> {
    if samples.is_empty() || !reference.is_finite() {
        return None;
    }
    if samples.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let below = samples.iter().filter(|value| **value < reference).count();
    Some(below as f64 / samples.len() as f64)
}

pub fn round_iv(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

fn is_valid_term_node(days: i32, iv: f64) -> bool {
    days > 0 && iv.is_finite() && iv > 0.0 && iv < 10.0
}

fn is_strictly_sorted_valid_nodes(points: &[(i32, f64)]) -> bool {
    let mut prev_days = 0;
    for &(days, iv) in points {
        if !is_valid_term_node(days, iv) || days <= prev_days {
            return false;
        }
        prev_days = days;
    }
    !points.is_empty()
}

fn evaluate_sorted_term_iv(
    nodes: &[(i32, f64)],
    days: i32,
    max_extrapolation_days: Option<i32>,
) -> TermIvValue {
    let insert_idx = match nodes.binary_search_by_key(&days, |point| point.0) {
        Ok(index) => {
            return TermIvValue {
                iv: Some(round_iv(nodes[index].1)),
                quality: TermIvQuality::Observed,
            };
        }
        Err(index) => index,
    };
    if days < 7 {
        return TermIvValue { iv: None, quality: TermIvQuality::Unavailable };
    }
    let first = nodes[0];
    let last = nodes[nodes.len() - 1];
    if days < first.0 {
        if let Some(max_extrap) = max_extrapolation_days
            && i64::from(first.0) - i64::from(days) > i64::from(max_extrap)
        {
            return TermIvValue { iv: None, quality: TermIvQuality::Unavailable };
        }
        return TermIvValue {
            iv: Some(round_iv(first.1)),
            quality: TermIvQuality::Extrapolated,
        };
    }
    if days > last.0 {
        if let Some(max_extrap) = max_extrapolation_days
            && i64::from(days) - i64::from(last.0) > i64::from(max_extrap)
        {
            return TermIvValue { iv: None, quality: TermIvQuality::Unavailable };
        }
        let iv = if nodes.len() >= 2 {
            let prev = nodes[nodes.len() - 2];
            let t_last = last.0 as f64;
            let t_prev = prev.0 as f64;
            let v_last = last.1 * last.1 * t_last;
            let v_prev = prev.1 * prev.1 * t_prev;
            let v_slope = ((v_last - v_prev) / (t_last - t_prev)).max(0.0);
            let t = days as f64;
            let var = v_last + v_slope * (t - t_last);
            round_iv((var / t).max(0.0).sqrt())
        } else {
            round_iv(last.1)
        };
        return TermIvValue { iv: Some(iv), quality: TermIvQuality::Extrapolated };
    }
    if insert_idx > 0 && insert_idx < nodes.len() {
        let (left_days, left_iv) = nodes[insert_idx - 1];
        let (right_days, right_iv) = nodes[insert_idx];
        let t_left = left_days as f64;
        let t_right = right_days as f64;
        let t = days as f64;
        let w = (t - t_left) / (t_right - t_left);
        let var = (1.0 - w) * (left_iv * left_iv * t_left) + w * (right_iv * right_iv * t_right);
        return TermIvValue {
            iv: Some(round_iv((var / t).max(0.0).sqrt())),
            quality: TermIvQuality::Interpolated,
        };
    }
    TermIvValue { iv: None, quality: TermIvQuality::Unavailable }
}

fn interpolate_term_iv_with_bound(
    points: &[(i32, f64)],
    days: i32,
    max_extrapolation_days: Option<i32>,
) -> TermIvValue {
    if points.is_empty() {
        return TermIvValue { iv: None, quality: TermIvQuality::Unavailable };
    }
    if is_strictly_sorted_valid_nodes(points) {
        return evaluate_sorted_term_iv(points, days, max_extrapolation_days);
    }
    let mut nodes: Vec<(i32, f64)> = points
        .iter()
        .copied()
        .filter(|&(d, iv)| is_valid_term_node(d, iv))
        .collect();
    if nodes.is_empty() {
        return TermIvValue { iv: None, quality: TermIvQuality::Unavailable };
    }
    nodes.sort_by_key(|point| point.0);
    nodes.dedup_by_key(|point| point.0);
    evaluate_sorted_term_iv(&nodes, days, max_extrapolation_days)
}

/// Evaluates fixed-tenor IV via total-variance (`sigma^2 * T`) linear interpolation.
/// Exact valid nodes (`0 < iv < 10`, `d > 0`) are `Observed`. Interior brackets are
/// `Interpolated` linearly in total variance. Below the shortest node uses flat IV
/// extrapolation; above the longest node extrapolates total variance linearly with a
/// non-negative variance slope (calendar no-arbitrage). Targets with `days < 7`
/// without an exact node return `Unavailable`.
pub fn interpolate_term_iv(points: &[(i32, f64)], days: i32) -> TermIvValue {
    interpolate_term_iv_with_bound(points, days, None)
}

/// Same total-variance interpolation as [`interpolate_term_iv`], except extrapolated
/// estimates are downgraded to `Unavailable` whenever the nearest valid node is more
/// than `max_extrapolation_days` calendar days away from `days`.
pub fn interpolate_term_iv_bounded(
    points: &[(i32, f64)],
    days: i32,
    max_extrapolation_days: i32,
) -> TermIvValue {
    interpolate_term_iv_with_bound(points, days, Some(max_extrapolation_days))
}

pub fn term_ratio(sigma_short: f64, sigma_long: f64) -> Option<f64> {
    if sigma_short.is_finite() && sigma_long.is_finite() && sigma_short > 0.0 && sigma_long > 0.0 {
        Some(sigma_short / sigma_long)
    } else {
        None
    }
}

pub fn expected_move(spot: f64, sigma: f64, horizon_days: f64) -> Option<f64> {
    if spot.is_finite() && sigma.is_finite() && horizon_days.is_finite()
        && spot > 0.0 && sigma > 0.0 && horizon_days > 0.0
    {
        Some(spot * sigma * (horizon_days / YEAR_DAYS).sqrt())
    } else {
        None
    }
}

pub fn sigma_30_move_scale(sigma_30: f64) -> Option<f64> {
    if sigma_30.is_finite() && sigma_30 > 0.0 {
        Some(sigma_30 * (30.0 / YEAR_DAYS).sqrt())
    } else {
        None
    }
}

pub fn iv_momentum(sigma: f64, ema: f64) -> Option<f64> {
    if sigma.is_finite() && ema.is_finite() && ema > 0.0 {
        Some((sigma - ema) / ema)
    } else {
        None
    }
}

pub fn price_distance_atr(spot: f64, ema: f64, atr: f64) -> Option<f64> {
    if spot.is_finite() && ema.is_finite() && atr.is_finite() && atr > 0.0 {
        Some((spot - ema) / atr)
    } else {
        None
    }
}

pub fn drawdown_from_high(high: f64, spot: f64) -> Option<f64> {
    if high.is_finite() && spot.is_finite() && high > 0.0 {
        Some((high - spot) / high)
    } else {
        None
    }
}

/// SMA 起算后按 `2/(period+1)` 递推，返回最后一点的 EMA。
pub fn ema_last(values: &[f64], period: usize) -> Option<f64> {
    if period == 0 || values.len() < period || values.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let mut ema = values[..period].iter().sum::<f64>() / period as f64;
    let k = 2.0 / (period as f64 + 1.0);
    for value in &values[period..] {
        ema = value * k + ema * (1.0 - k);
    }
    ema.is_finite().then_some(ema)
}

/// Wilder ATR。`highs/lows/closes` 按时间从早到晚，至少 `period + 1` 根。
pub fn wilder_atr(highs: &[f64], lows: &[f64], closes: &[f64], period: usize) -> Option<f64> {
    if period == 0 || highs.len() != lows.len() || highs.len() != closes.len() || highs.len() < period + 1 {
        return None;
    }
    let mut trs = Vec::with_capacity(highs.len() - 1);
    for index in 1..highs.len() {
        if ![highs[index], lows[index], closes[index], closes[index - 1]].iter().all(|value| value.is_finite()) {
            return None;
        }
        let range = (highs[index] - lows[index])
            .max((highs[index] - closes[index - 1]).abs())
            .max((lows[index] - closes[index - 1]).abs());
        trs.push(range);
    }
    if trs.len() < period {
        return None;
    }
    let mut atr = trs[..period].iter().sum::<f64>() / period as f64;
    for range in &trs[period..] {
        atr = (atr * (period as f64 - 1.0) + range) / period as f64;
    }
    (atr.is_finite() && atr > 0.0).then_some(atr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_is_strict_and_rank_is_separate() {
        let points = [
            ("2026-01-01", 0.20),
            ("2026-01-02", 0.30),
            ("2026-01-03", 0.30),
            ("2026-01-04", 0.40),
        ];
        let metrics = iv_window_metrics(&points, "2026-01-04", 365).expect("window");
        assert_eq!(metrics.current_iv, 0.40);
        assert_eq!(metrics.sample_size, 4);
        assert_eq!(metrics.iv_percentile, 0.75);
        assert!((metrics.iv_rank - 1.0).abs() < 1e-12);
        let live = empirical_percentile(&[0.20, 0.30, 0.30], 0.30).unwrap();
        assert!((live - (1.0 / 3.0)).abs() < 1e-12);
    }

    #[test]
    fn replay_drops_samples_after_the_window() {
        let points = [("2026-01-01", 0.20), ("2026-02-01", 0.50)];
        let metrics = iv_window_metrics(&points, "2026-01-15", 365).expect("truncated");
        assert_eq!(metrics.sample_size, 1);
        assert_eq!(metrics.current_iv, 0.20);
        assert_eq!(metrics.iv_percentile, 0.0);
    }

    #[test]
    fn curve_marks_extrapolation() {
        let points = [(30, 0.20), (90, 0.30)];
        assert_eq!(interpolate_term_iv(&points, 30).quality, TermIvQuality::Observed);
        assert_eq!(interpolate_term_iv(&points, 60).quality, TermIvQuality::Interpolated);
        assert_eq!(interpolate_term_iv(&points, 120).quality, TermIvQuality::Extrapolated);
        assert_eq!(interpolate_term_iv(&points, 3).quality, TermIvQuality::Unavailable);
        let move_30 = expected_move(100.0, 0.20, 30.0).unwrap();
        let scaled = 100.0 * sigma_30_move_scale(0.20).unwrap();
        assert!((move_30 - scaled).abs() < 1e-12);
    }

    #[test]
    fn total_variance_interior_interpolation_preserves_linear_variance() {
        // Steep earnings-like backwardation: 10d IV = 0.80, 40d IV = 0.30.
        // Linear IV at 30d would be 0.80 + (20/30)*(0.30 - 0.80) = 0.466667.
        // Total variance at 10d = 0.64 * 10 = 6.40; at 40d = 0.09 * 40 = 3.60.
        // Wait: even better, test a normal upward/steep curve and an event backwardation curve!
        let contango = [(10, 0.20), (40, 0.50)];
        let mid_20 = interpolate_term_iv(&contango, 20);
        let mid_30 = interpolate_term_iv(&contango, 30);
        assert_eq!(mid_20.quality, TermIvQuality::Interpolated);
        assert_eq!(mid_30.quality, TermIvQuality::Interpolated);

        let v10 = 0.20 * 0.20 * 10.0; // 0.40
        let v40 = 0.50 * 0.50 * 40.0; // 10.00
        let expected_v20 = v10 + (10.0 / 30.0) * (v40 - v10); // 3.60 -> iv = sqrt(0.18) = 0.424264
        let expected_v30 = v10 + (20.0 / 30.0) * (v40 - v10); // 6.80 -> iv = sqrt(6.8/30) = 0.476095
        let linear_iv_30 = 0.20 + (20.0 / 30.0) * (0.50 - 0.20); // 0.40

        let iv20 = mid_20.iv.unwrap();
        let iv30 = mid_30.iv.unwrap();
        assert_eq!(iv20, round_iv((expected_v20 / 20.0_f64).sqrt()));
        assert_eq!(iv30, round_iv((expected_v30 / 30.0_f64).sqrt()));
        assert!((iv30 - linear_iv_30).abs() > 0.07);
        // Verify sigma^2 * T is linear across (10, 20, 30, 40) within rounding tolerance.
        let obs_v20 = iv20 * iv20 * 20.0;
        let obs_v30 = iv30 * iv30 * 30.0;
        assert!(((obs_v20 - v10) - (obs_v30 - obs_v20)).abs() < 1e-4);
    }

    #[test]
    fn extrapolation_enforces_calendar_no_arbitrage_on_negative_variance_slope() {
        // Extreme event spike at 20d: v20 = 0.90^2 * 20 = 16.2, v40 = 0.30^2 * 40 = 3.6.
        // Raw total-variance slope is negative; clamping slope to 0 keeps total variance >= v40 = 3.6.
        let points = [(20, 0.90), (40, 0.30)];
        let extrap_60 = interpolate_term_iv(&points, 60);
        assert_eq!(extrap_60.quality, TermIvQuality::Extrapolated);
        let iv60 = extrap_60.iv.unwrap();
        let expected_iv60 = round_iv((3.6_f64 / 60.0).sqrt());
        assert_eq!(iv60, expected_iv60);
        let v40 = 0.30 * 0.30 * 40.0;
        let v60 = iv60 * iv60 * 60.0;
        assert!(v60 + 1e-5 >= v40);

        // Positive variance slope extrapolates total variance linearly; flat term structure stays flat.
        let flat = [(30, 0.25), (60, 0.25)];
        let flat_90 = interpolate_term_iv(&flat, 90);
        assert_eq!(flat_90.quality, TermIvQuality::Extrapolated);
        assert_eq!(flat_90.iv, Some(0.25));

        // Left-side extrapolation (7 <= days < first_dte) is flat at first valid node.
        let left_14 = interpolate_term_iv(&flat, 14);
        assert_eq!(left_14.quality, TermIvQuality::Extrapolated);
        assert_eq!(left_14.iv, Some(0.25));
    }

    #[test]
    fn filters_invalid_nodes_deduplicates_first_valid_and_bounds_extrapolation() {
        let noisy = [
            (0, 0.25),
            (-5, 0.30),
            (20, f64::NAN),
            (20, 0.0),
            (20, 10.0),
            (45, 0.30),
            (20, 0.20),
            (20, 0.99), // duplicate DTE after first valid (20, 0.20) must be ignored
        ];
        // Exact node at 20 uses first valid (0.20).
        assert_eq!(
            interpolate_term_iv(&noisy, 20),
            TermIvValue { iv: Some(0.20), quality: TermIvQuality::Observed }
        );
        // Bounded extrapolation with max_extrapolation_days = 15:
        // Nearest valid nodes are 20 and 45.
        // days = 14 -> distance 6 <= 15 -> Extrapolated (flat 0.20).
        assert_eq!(
            interpolate_term_iv_bounded(&noisy, 14, 15),
            TermIvValue { iv: Some(0.20), quality: TermIvQuality::Extrapolated }
        );
        // days = 60 -> distance 15 <= 15 -> Extrapolated.
        let at_bound = interpolate_term_iv_bounded(&noisy, 60, 15);
        assert_eq!(at_bound.quality, TermIvQuality::Extrapolated);
        assert!(at_bound.iv.is_some());
        // days = 61 -> distance 16 > 15 -> Unavailable.
        assert_eq!(
            interpolate_term_iv_bounded(&noisy, 61, 15),
            TermIvValue { iv: None, quality: TermIvQuality::Unavailable }
        );
        // Left-side outside bound: nodes = [(30, 0.25)], days = 14 -> distance 16 > 15 -> Unavailable.
        assert_eq!(
            interpolate_term_iv_bounded(&[(30, 0.25)], 14, 15),
            TermIvValue { iv: None, quality: TermIvQuality::Unavailable }
        );
        // Exact short-DTE node (< 7) remains Observed, while missing < 7 is Unavailable.
        assert_eq!(
            interpolate_term_iv_bounded(&[(5, 0.42)], 5, 15),
            TermIvValue { iv: Some(0.42), quality: TermIvQuality::Observed }
        );
        assert_eq!(
            interpolate_term_iv_bounded(&[(10, 0.42)], 6, 15),
            TermIvValue { iv: None, quality: TermIvQuality::Unavailable }
        );
        // All invalid points -> Unavailable.
        assert_eq!(
            interpolate_term_iv_bounded(&[(0, 0.2), (30, -0.1), (30, 12.0)], 30, 15),
            TermIvValue { iv: None, quality: TermIvQuality::Unavailable }
        );
    }
}
