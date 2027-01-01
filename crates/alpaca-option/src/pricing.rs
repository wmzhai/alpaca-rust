use serde::{Deserialize, Serialize};

use crate::error::{OptionError, OptionResult};
use crate::numeric::{brent_solve, normal_cdf, normal_pdf};
use crate::types::{
    BlackScholesImpliedVolatilityInput, BlackScholesInput, Greeks, OptionContract, OptionRight,
};

fn ensure_finite(name: &str, value: f64) -> OptionResult<()> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(OptionError::new(
            "invalid_pricing_input",
            format!("{name} must be finite: {value}"),
        ))
    }
}

fn ensure_positive(name: &str, value: f64) -> OptionResult<()> {
    ensure_finite(name, value)?;
    if value > 0.0 {
        Ok(())
    } else {
        Err(OptionError::new(
            "invalid_pricing_input",
            format!("{name} must be greater than zero: {value}"),
        ))
    }
}

fn parse_option_right(option_right: &str) -> OptionResult<OptionRight> {
    OptionRight::from_str(option_right).map_err(|_| {
        OptionError::new(
            "invalid_pricing_input",
            format!("invalid option right: {option_right}"),
        )
    })
}

fn validate_black_scholes_inputs(input: &BlackScholesInput) -> OptionResult<()> {
    ensure_positive("spot", input.spot)?;
    ensure_positive("strike", input.strike)?;
    ensure_positive("years", input.years)?;
    ensure_finite("rate", input.rate)?;
    ensure_finite("dividend_yield", input.dividend_yield)?;
    ensure_positive("volatility", input.volatility)?;
    Ok(())
}

fn d1_terms(input: &BlackScholesInput) -> (f64, f64, f64) {
    let sqrt_years = input.years.sqrt();
    let sigma_sqrt_t = input.volatility * sqrt_years;
    let d1 = ((input.spot / input.strike).ln()
        + (input.rate - input.dividend_yield + 0.5 * input.volatility * input.volatility)
            * input.years)
        / sigma_sqrt_t;
    (sqrt_years, sigma_sqrt_t, d1)
}

fn gamma_black_scholes_core(spot: f64, sigma_sqrt_t: f64, exp_minus_qt: f64, phi_d1: f64) -> f64 {
    exp_minus_qt * phi_d1 / (spot * sigma_sqrt_t)
}

fn price_black_scholes_core(input: &BlackScholesInput) -> f64 {
    let (_, sigma_sqrt_t, d1) = d1_terms(input);
    let d2 = d1 - sigma_sqrt_t;
    let discount_spot = (-input.dividend_yield * input.years).exp();
    let discount_strike = (-input.rate * input.years).exp();

    match input.option_right {
        OptionRight::Call => {
            input.spot * discount_spot * normal_cdf(d1)
                - input.strike * discount_strike * normal_cdf(d2)
        }
        OptionRight::Put => {
            input.strike * discount_strike * normal_cdf(-d2)
                - input.spot * discount_spot * normal_cdf(-d1)
        }
    }
}

fn discounted_forward_minus_strike(input: &BlackScholesInput) -> f64 {
    input.spot * (-input.dividend_yield * input.years).exp()
        - input.strike * (-input.rate * input.years).exp()
}

fn european_no_arbitrage_lower_bound(input: &BlackScholesInput) -> f64 {
    let parity = discounted_forward_minus_strike(input);
    match input.option_right {
        OptionRight::Call => parity.max(0.0),
        OptionRight::Put => (-parity).max(0.0),
    }
}

pub fn price_black_scholes(input: &BlackScholesInput) -> OptionResult<f64> {
    validate_black_scholes_inputs(input)?;
    Ok(price_black_scholes_core(input))
}

pub fn price_default(input: &BlackScholesInput) -> OptionResult<f64> {
    if input.spot == 0.0 {
        ensure_positive("strike", input.strike)?;
        ensure_positive("years", input.years)?;
        ensure_finite("rate", input.rate)?;
        ensure_finite("dividend_yield", input.dividend_yield)?;
        ensure_positive("volatility", input.volatility)?;
        return Ok(match input.option_right {
            OptionRight::Call => 0.0,
            OptionRight::Put => input.strike,
        });
    }
    crate::math::american::bjerksund_stensland_2002_price(
        input.spot,
        input.strike,
        input.years,
        input.rate,
        input.dividend_yield,
        input.volatility,
        input.option_right.as_str(),
    )
}

/// Computes Black-Scholes-Merton gamma without calculating price or the other Greeks.
///
/// The calculation uses the rate supplied by [`BlackScholesInput`] and applies the same input
/// validation as [`price_black_scholes`] and [`greeks_black_scholes`].
pub fn gamma_black_scholes(input: &BlackScholesInput) -> OptionResult<f64> {
    validate_black_scholes_inputs(input)?;
    let (_, sigma_sqrt_t, d1) = d1_terms(input);
    let exp_minus_qt = (-input.dividend_yield * input.years).exp();
    let phi_d1 = normal_pdf(d1);
    Ok(gamma_black_scholes_core(
        input.spot,
        sigma_sqrt_t,
        exp_minus_qt,
        phi_d1,
    ))
}

pub fn greeks_black_scholes(input: &BlackScholesInput) -> OptionResult<Greeks> {
    validate_black_scholes_inputs(input)?;
    let (sqrt_years, sigma_sqrt_t, d1) = d1_terms(input);
    let d2 = d1 - sigma_sqrt_t;
    let exp_minus_qt = (-input.dividend_yield * input.years).exp();
    let exp_minus_rt = (-input.rate * input.years).exp();
    let nd1 = normal_cdf(d1);
    let nd2 = normal_cdf(d2);
    let n_minus_d1 = normal_cdf(-d1);
    let n_minus_d2 = normal_cdf(-d2);
    let phi_d1 = normal_pdf(d1);

    let delta = match input.option_right {
        OptionRight::Call => exp_minus_qt * nd1,
        OptionRight::Put => -exp_minus_qt * n_minus_d1,
    };
    let gamma = gamma_black_scholes_core(input.spot, sigma_sqrt_t, exp_minus_qt, phi_d1);
    let vega = input.spot * exp_minus_qt * phi_d1 * sqrt_years / 100.0;
    let theta_annual = match input.option_right {
        OptionRight::Call => {
            -input.spot * exp_minus_qt * phi_d1 * input.volatility / (2.0 * sqrt_years)
                - input.rate * input.strike * exp_minus_rt * nd2
                + input.dividend_yield * input.spot * exp_minus_qt * nd1
        }
        OptionRight::Put => {
            -input.spot * exp_minus_qt * phi_d1 * input.volatility / (2.0 * sqrt_years)
                + input.rate * input.strike * exp_minus_rt * n_minus_d2
                - input.dividend_yield * input.spot * exp_minus_qt * n_minus_d1
        }
    };
    let theta = theta_annual / 365.0;
    let rho = match input.option_right {
        OptionRight::Call => input.strike * input.years * exp_minus_rt * nd2,
        OptionRight::Put => -input.strike * input.years * exp_minus_rt * n_minus_d2,
    };

    Ok(Greeks {
        delta,
        gamma,
        vega,
        theta,
        rho,
    })
}

fn default_price_or_intrinsic(
    input: &BlackScholesInput,
    spot: f64,
    years: f64,
    volatility: f64,
    rate: f64,
) -> OptionResult<f64> {
    if years <= 0.0 {
        return intrinsic_value(spot, input.strike, input.option_right.as_str());
    }
    price_default(&BlackScholesInput {
        spot,
        years,
        volatility,
        rate,
        ..input.clone()
    })
}

pub fn greeks_default(input: &BlackScholesInput) -> OptionResult<Greeks> {
    if input.years <= 0.0 {
        let delta = match input.option_right {
            OptionRight::Call if input.spot >= input.strike => 1.0,
            OptionRight::Call => 0.0,
            OptionRight::Put if input.spot < input.strike => -1.0,
            OptionRight::Put => 0.0,
        };
        return Ok(Greeks {
            delta,
            ..Greeks::default()
        });
    }
    validate_black_scholes_inputs(input)?;
    let spot_step = 0.01;
    let up = default_price_or_intrinsic(input, input.spot + spot_step, input.years, input.volatility, input.rate)?;
    let down = default_price_or_intrinsic(input, input.spot - spot_step, input.years, input.volatility, input.rate)?;
    let mid = default_price_or_intrinsic(input, input.spot, input.years, input.volatility, input.rate)?;
    let delta = (up - down) / (2.0 * spot_step);
    let gamma = (up - 2.0 * mid + down) / (spot_step * spot_step);

    let days = input.years * 365.0;
    let day_step = (days / 24.0).min(1.0 / 24.0);
    let year_step = day_step / 365.0;
    let sooner = default_price_or_intrinsic(
        input,
        input.spot,
        input.years - year_step,
        input.volatility,
        input.rate,
    )?;
    let theta = (sooner - mid) / day_step;

    let vol_step = 0.01;
    let vol_up = default_price_or_intrinsic(
        input,
        input.spot,
        input.years,
        input.volatility + vol_step,
        input.rate,
    )?;
    let vol_down = default_price_or_intrinsic(
        input,
        input.spot,
        input.years,
        input.volatility - vol_step,
        input.rate,
    )?;
    let vega = (vol_up - vol_down) / 2.0;

    let rate_step = 0.001;
    let rate_up = default_price_or_intrinsic(
        input,
        input.spot,
        input.years,
        input.volatility,
        input.rate + rate_step,
    )?;
    let rate_down = default_price_or_intrinsic(
        input,
        input.spot,
        input.years,
        input.volatility,
        input.rate - rate_step,
    )?;
    let rho = (rate_up - rate_down) / 2.0 / 0.1;

    Ok(Greeks {
        delta,
        gamma,
        vega,
        theta,
        rho,
    })
}

/// One Greek of the default model. Mirrors TS `greekDefault`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GreekName {
    Delta,
    Gamma,
    Vega,
    Theta,
    Rho,
}

/// One Greek of [`price_default`] with the same finite differences as [`greeks_default`],
/// so `greek_default(input, name)` equals the matching field of `greeks_default(input)`
/// while pricing only the bumps that Greek needs.
pub fn greek_default(input: &BlackScholesInput, name: GreekName) -> OptionResult<f64> {
    if input.years <= 0.0 {
        if name != GreekName::Delta {
            return Ok(0.0);
        }
        return Ok(match input.option_right {
            OptionRight::Call if input.spot >= input.strike => 1.0,
            OptionRight::Call => 0.0,
            OptionRight::Put if input.spot < input.strike => -1.0,
            OptionRight::Put => 0.0,
        });
    }
    validate_black_scholes_inputs(input)?;
    let price = |spot: f64, years: f64, volatility: f64, rate: f64| {
        default_price_or_intrinsic(input, spot, years, volatility, rate)
    };
    match name {
        GreekName::Delta | GreekName::Gamma => {
            let spot_step = 0.01;
            let up = price(input.spot + spot_step, input.years, input.volatility, input.rate)?;
            let down = price(input.spot - spot_step, input.years, input.volatility, input.rate)?;
            if name == GreekName::Delta {
                return Ok((up - down) / (2.0 * spot_step));
            }
            let mid = price(input.spot, input.years, input.volatility, input.rate)?;
            Ok((up - 2.0 * mid + down) / (spot_step * spot_step))
        }
        GreekName::Theta => {
            let days = input.years * 365.0;
            let day_step = (days / 24.0).min(1.0 / 24.0);
            let year_step = day_step / 365.0;
            let sooner = price(input.spot, input.years - year_step, input.volatility, input.rate)?;
            let current = price(input.spot, input.years, input.volatility, input.rate)?;
            Ok((sooner - current) / day_step)
        }
        GreekName::Vega => {
            let vol_step = 0.01;
            let vol_up = price(input.spot, input.years, input.volatility + vol_step, input.rate)?;
            let vol_down = price(input.spot, input.years, input.volatility - vol_step, input.rate)?;
            Ok((vol_up - vol_down) / 2.0)
        }
        GreekName::Rho => {
            let rate_step = 0.001;
            let rate_up = price(input.spot, input.years, input.volatility, input.rate + rate_step)?;
            let rate_down =
                price(input.spot, input.years, input.volatility, input.rate - rate_step)?;
            Ok((rate_up - rate_down) / 2.0 / 0.1)
        }
    }
}

/// Input of [`calibrate_iv_to_mark`]. The model always uses dividend yield 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrateIvToMarkInput {
    pub spot: f64,
    pub strike: f64,
    pub years: f64,
    pub rate: f64,
    pub option_right: OptionRight,
    pub mark: f64,
    #[serde(default)]
    pub fallback_iv: Option<f64>,
}

const MIN_CALIBRATION_VOL: f64 = 0.005;
const MAX_CALIBRATION_VOL: f64 = 5.0;
const CALIBRATION_PRICE_TOLERANCE: f64 = 1e-4;
const CALIBRATION_BISECTION_STEPS: usize = 40;
const CALIBRATION_FALLBACK_SEEDS: [f64; 6] = [0.25, 0.5, 0.15, 1.0, 0.08, 2.0];

fn calibration_price(input: &CalibrateIvToMarkInput, volatility: f64) -> Option<f64> {
    price_default(&BlackScholesInput {
        spot: input.spot,
        strike: input.strike,
        years: input.years,
        rate: input.rate,
        dividend_yield: 0.0,
        volatility,
        option_right: input.option_right.clone(),
    })
    .ok()
    .filter(|value| value.is_finite())
}

/// Implied volatility that makes the default model ([`price_default`], dividend yield 0)
/// reproduce `mark` within 1e-4.
///
/// Returns `fallback_iv` when it already prices within tolerance, when the mark cannot be
/// bracketed (at or below intrinsic, non-finite or non-positive inputs, `years <= 0`), or
/// when no finite model price is found. Same search as the TS `calibrateIvToMark`; the Rust
/// side keeps no memo cache because one solve costs microseconds here.
pub fn calibrate_iv_to_mark(input: &CalibrateIvToMarkInput) -> Option<f64> {
    let fallback_iv = input.fallback_iv;
    if !input.spot.is_finite()
        || input.spot <= 0.0
        || !input.strike.is_finite()
        || input.strike <= 0.0
        || !input.mark.is_finite()
        || input.mark <= 0.0
        || !input.years.is_finite()
        || input.years <= 0.0
        || !input.rate.is_finite()
    {
        return fallback_iv;
    }
    let mark = input.mark;
    let price_at = |volatility: f64| calibration_price(input, volatility);

    if let Some(iv) = fallback_iv.filter(|iv| *iv > 0.0) {
        if price_at(iv).is_some_and(|theo| (theo - mark).abs() <= CALIBRATION_PRICE_TOLERANCE) {
            return fallback_iv;
        }
    }

    let intrinsic = match input.option_right {
        OptionRight::Call => (input.spot - input.strike).max(0.0),
        OptionRight::Put => (input.strike - input.spot).max(0.0),
    };
    if mark <= intrinsic + CALIBRATION_PRICE_TOLERANCE {
        return fallback_iv;
    }

    let mut seeds = Vec::with_capacity(CALIBRATION_FALLBACK_SEEDS.len() + 1);
    if let Some(iv) =
        fallback_iv.filter(|iv| (MIN_CALIBRATION_VOL..=MAX_CALIBRATION_VOL).contains(iv))
    {
        seeds.push(iv);
    }
    seeds.extend_from_slice(&CALIBRATION_FALLBACK_SEEDS);
    let Some((seed, seed_price)) = seeds
        .into_iter()
        .find_map(|candidate| price_at(candidate).map(|price| (candidate, price)))
    else {
        return fallback_iv;
    };

    let mut lo = seed;
    let mut lo_diff = seed_price - mark;
    let mut hi = seed;
    let mut hi_diff = lo_diff;

    if lo_diff > 0.0 {
        let mut step = 0;
        while step < 16 && lo > MIN_CALIBRATION_VOL {
            step += 1;
            let next = (lo * 0.6).max(MIN_CALIBRATION_VOL);
            let Some(next_price) = price_at(next) else {
                // Bjerksund-Stensland can overflow deep in the money at very low volatility.
                // Probe toward `lo` for a finite lower bracket.
                let mut bad = next;
                let mut good = lo;
                for _ in 0..5 {
                    let mid_probe = (bad + good) / 2.0;
                    match price_at(mid_probe) {
                        None => bad = mid_probe,
                        Some(probe_price) => {
                            good = mid_probe;
                            lo = mid_probe;
                            lo_diff = probe_price - mark;
                            if lo_diff <= 0.0 {
                                break;
                            }
                        }
                    }
                }
                break;
            };
            hi = lo;
            hi_diff = lo_diff;
            lo = next;
            lo_diff = next_price - mark;
            if lo_diff <= 0.0 {
                break;
            }
        }
    } else if hi_diff < 0.0 {
        let mut step = 0;
        while step < 16 && hi < MAX_CALIBRATION_VOL {
            step += 1;
            let next = (hi * 1.8).min(MAX_CALIBRATION_VOL);
            let Some(next_price) = price_at(next) else {
                break;
            };
            lo = hi;
            lo_diff = hi_diff;
            hi = next;
            hi_diff = next_price - mark;
            if hi_diff >= 0.0 {
                break;
            }
        }
    }

    if lo_diff > 0.0 || hi_diff < 0.0 {
        return fallback_iv;
    }
    if lo_diff.abs() <= CALIBRATION_PRICE_TOLERANCE {
        return Some(lo);
    }
    if hi_diff.abs() <= CALIBRATION_PRICE_TOLERANCE {
        return Some(hi);
    }
    for _ in 0..CALIBRATION_BISECTION_STEPS {
        let mid_vol = (lo + hi) / 2.0;
        let Some(mid_price) = price_at(mid_vol) else {
            lo = mid_vol;
            continue;
        };
        let diff = mid_price - mark;
        if diff.abs() <= CALIBRATION_PRICE_TOLERANCE || hi - lo <= 1e-6 {
            return Some(mid_vol);
        }
        if diff > 0.0 {
            hi = mid_vol;
        } else {
            lo = mid_vol;
        }
    }
    Some((lo + hi) / 2.0)
}

pub fn intrinsic_value(spot: f64, strike: f64, option_right: &str) -> OptionResult<f64> {
    ensure_finite("spot", spot)?;
    ensure_positive("strike", strike)?;
    let option_right = parse_option_right(option_right)?;

    Ok(match option_right {
        OptionRight::Call => (spot - strike).max(0.0),
        OptionRight::Put => (strike - spot).max(0.0),
    })
}

pub fn extrinsic_value(
    option_price: f64,
    spot: f64,
    strike: f64,
    option_right: &str,
) -> OptionResult<f64> {
    ensure_finite("option_price", option_price)?;
    Ok((option_price - intrinsic_value(spot, strike, option_right)?).max(0.0))
}

pub fn contract_extrinsic_value(
    option_price: f64,
    spot: f64,
    contract: &OptionContract,
) -> OptionResult<f64> {
    extrinsic_value(
        option_price,
        spot,
        contract.strike,
        contract.option_right.as_str(),
    )
}

pub fn implied_volatility_black_scholes(
    input: &BlackScholesImpliedVolatilityInput,
) -> OptionResult<f64> {
    ensure_finite("target_price", input.target_price)?;
    let black_scholes_input = BlackScholesInput {
        spot: input.spot,
        strike: input.strike,
        years: input.years,
        rate: input.rate,
        dividend_yield: input.dividend_yield,
        volatility: 0.2,
        option_right: input.option_right.clone(),
    };
    validate_black_scholes_inputs(&black_scholes_input)?;
    let minimum_price = european_no_arbitrage_lower_bound(&black_scholes_input);
    if input.target_price + 1e-12 < minimum_price {
        return Err(OptionError::new(
            "invalid_pricing_input",
            format!(
                "target_price is below discounted no-arbitrage lower bound: {} < {minimum_price}",
                input.target_price
            ),
        ));
    }

    let lower_bound = input.lower_bound.unwrap_or(0.0001);
    let upper_bound = input.upper_bound.unwrap_or(5.0);
    ensure_positive("lower_bound", lower_bound)?;
    ensure_positive("upper_bound", upper_bound)?;
    if lower_bound >= upper_bound {
        return Err(OptionError::new(
            "invalid_pricing_input",
            format!("lower_bound must be less than upper_bound: {lower_bound} >= {upper_bound}"),
        ));
    }

    brent_solve(
        lower_bound,
        upper_bound,
        |volatility| {
            price_black_scholes_core(&BlackScholesInput {
                volatility,
                ..black_scholes_input.clone()
            }) - input.target_price
        },
        input.tolerance,
        input.max_iterations,
    )
}

pub fn implied_volatility_from_price(
    input: &BlackScholesImpliedVolatilityInput,
) -> OptionResult<f64> {
    ensure_finite("target_price", input.target_price)?;
    let black_scholes_input = BlackScholesInput {
        spot: input.spot,
        strike: input.strike,
        years: input.years,
        rate: input.rate,
        dividend_yield: input.dividend_yield,
        volatility: 0.2,
        option_right: input.option_right.clone(),
    };
    validate_black_scholes_inputs(&black_scholes_input)?;
    let minimum_price = european_no_arbitrage_lower_bound(&black_scholes_input)
        .max(intrinsic_value(
            input.spot,
            input.strike,
            input.option_right.as_str(),
        )?);
    if input.target_price + 1e-12 < minimum_price {
        return Err(OptionError::new(
            "invalid_pricing_input",
            format!(
                "target_price is below discounted no-arbitrage lower bound: {} < {minimum_price}",
                input.target_price
            ),
        ));
    }

    let lower_bound = input.lower_bound.unwrap_or(0.0001);
    let upper_bound = input.upper_bound.unwrap_or(20.0);
    ensure_positive("lower_bound", lower_bound)?;
    ensure_positive("upper_bound", upper_bound)?;
    if lower_bound >= upper_bound {
        return Err(OptionError::new(
            "invalid_pricing_input",
            format!("lower_bound must be less than upper_bound: {lower_bound} >= {upper_bound}"),
        ));
    }

    brent_solve(
        lower_bound,
        upper_bound,
        |volatility| {
            match price_default(&BlackScholesInput {
                volatility,
                ..black_scholes_input.clone()
            }) {
                Ok(price) => price - input.target_price,
                Err(_) => f64::NAN,
            }
        },
        input.tolerance,
        input.max_iterations,
    )
}
