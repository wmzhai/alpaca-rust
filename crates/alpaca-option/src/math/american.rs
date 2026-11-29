use crate::error::{OptionError, OptionResult};
use crate::math::round_to_fixture_years;
use crate::numeric::{self, normal_cdf, normal_pdf};
use crate::types::OptionRight;
use serde::{Deserialize, Serialize};

const DISCRETE_DIVIDEND_TIME_STEPS_PER_YEAR: f64 = 300.0;
const DISCRETE_DIVIDEND_SPACE_STEPS: usize = 300;

fn ensure_finite(name: &str, value: f64) -> OptionResult<()> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(OptionError::new(
            "invalid_math_input",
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
            "invalid_math_input",
            format!("{name} must be greater than zero: {value}"),
        ))
    }
}

fn parse_option_right(option_right: &str) -> OptionResult<OptionRight> {
    OptionRight::from_str(option_right).map_err(|_| {
        OptionError::new(
            "invalid_math_input",
            format!("invalid option right: {option_right}"),
        )
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CashDividend {
    pub time: f64,
    pub amount: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CashDividendModel {
    Spot,
    Escrowed,
}

impl CashDividendModel {
    fn parse(input: &str) -> OptionResult<Self> {
        match input {
            "spot" => Ok(Self::Spot),
            "escrowed" => Ok(Self::Escrowed),
            _ => Err(OptionError::new(
                "invalid_math_input",
                format!("invalid cash_dividend_model: {input}"),
            )),
        }
    }
}

fn validate_inputs(
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    dividend_yield: f64,
    volatility: f64,
    option_right: &str,
) -> OptionResult<OptionRight> {
    ensure_positive("spot", spot)?;
    ensure_positive("strike", strike)?;
    ensure_positive("years", years)?;
    ensure_finite("rate", rate)?;
    ensure_finite("dividend_yield", dividend_yield)?;
    ensure_positive("volatility", volatility)?;
    parse_option_right(option_right)
}

fn carry(rate: f64, dividend_yield: f64) -> f64 {
    rate - dividend_yield
}

fn discount(rate: f64, years: f64) -> f64 {
    (-rate * years).exp()
}

fn intrinsic(option_right: &OptionRight, spot: f64, strike: f64) -> f64 {
    match option_right {
        OptionRight::Call => (spot - strike).max(0.0),
        OptionRight::Put => (strike - spot).max(0.0),
    }
}

fn gbs_d1_d2(spot: f64, strike: f64, years: f64, carry: f64, volatility: f64) -> (f64, f64) {
    let sqrt_years = years.sqrt();
    let sigma_sqrt_t = volatility * sqrt_years;
    let d1 =
        ((spot / strike).ln() + (carry + 0.5 * volatility * volatility) * years) / sigma_sqrt_t;
    (d1, d1 - sigma_sqrt_t)
}

fn gbs_price(
    option_right: &OptionRight,
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    carry: f64,
    volatility: f64,
) -> f64 {
    let dividend_discount = ((carry - rate) * years).exp();
    let risk_free_discount = discount(rate, years);
    if volatility == 0.0 {
        let forward = spot * (carry * years).exp();
        return risk_free_discount
            * match option_right {
                OptionRight::Call => (forward - strike).max(0.0),
                OptionRight::Put => (strike - forward).max(0.0),
            };
    }

    let sign = match option_right {
        OptionRight::Call => 1.0,
        OptionRight::Put => -1.0,
    };
    let (d1, d2) = gbs_d1_d2(spot, strike, years, carry, volatility);
    sign * (spot * dividend_discount * normal_cdf(sign * d1)
        - strike * risk_free_discount * normal_cdf(sign * d2))
}

fn critical_price(
    option_right: &OptionRight,
    strike: f64,
    years: f64,
    rate: f64,
    dividend_yield: f64,
    volatility: f64,
    tolerance: f64,
) -> OptionResult<f64> {
    let variance = volatility * volatility * years;
    let risk_free_discount = discount(rate, years);
    if risk_free_discount > 1.0 + 1e-12 {
        return Err(OptionError::new(
            "unsupported_math_input",
            "american approximation does not support negative rates",
        ));
    }
    let dividend_discount = (-dividend_yield * years).exp();
    let sqrt_variance = variance.sqrt();
    let n = 2.0 * (dividend_discount / risk_free_discount).ln() / variance;
    let m = -2.0 * risk_free_discount.ln() / variance;
    let carry_term = (dividend_discount / risk_free_discount).ln();

    let (qu, su, h, mut si) = match option_right {
        OptionRight::Call => {
            let qu = (-(n - 1.0) + ((n - 1.0) * (n - 1.0) + 4.0 * m).sqrt()) / 2.0;
            let su = strike / (1.0 - 1.0 / qu);
            let h = -(carry_term + 2.0 * sqrt_variance) * strike / (su - strike);
            let si = strike + (su - strike) * (1.0 - h.exp());
            (qu, su, h, si)
        }
        OptionRight::Put => {
            let qu = (-(n - 1.0) - ((n - 1.0) * (n - 1.0) + 4.0 * m).sqrt()) / 2.0;
            let su = strike / (1.0 - 1.0 / qu);
            let h = (carry_term - 2.0 * sqrt_variance) * strike / (strike - su);
            let si = su + (strike - su) * h.exp();
            (qu, su, h, si)
        }
    };
    let _ = (qu, su, h);

    let kappa = if (risk_free_discount - 1.0).abs() > 1e-12 {
        -2.0 * risk_free_discount.ln() / (variance * (1.0 - risk_free_discount))
    } else {
        2.0 / variance
    };

    let mut forward_si = si * dividend_discount / risk_free_discount;
    let mut d1 = (forward_si / strike).ln() / sqrt_variance + 0.5 * sqrt_variance;
    let mut temp = gbs_price(
        option_right,
        si,
        strike,
        years,
        rate,
        carry(rate, dividend_yield),
        volatility,
    );

    match option_right {
        OptionRight::Call => {
            let q = (-(n - 1.0) + ((n - 1.0) * (n - 1.0) + 4.0 * kappa).sqrt()) / 2.0;
            let mut lhs = si - strike;
            let mut rhs = temp + (1.0 - dividend_discount * normal_cdf(d1)) * si / q;
            let mut bi = dividend_discount * normal_cdf(d1) * (1.0 - 1.0 / q)
                + (1.0 - dividend_discount * normal_pdf(d1) / sqrt_variance) / q;

            while (lhs - rhs).abs() / strike > tolerance {
                si = (strike + rhs - bi * si) / (1.0 - bi);
                forward_si = si * dividend_discount / risk_free_discount;
                d1 = (forward_si / strike).ln() / sqrt_variance + 0.5 * sqrt_variance;
                lhs = si - strike;
                temp = gbs_price(
                    option_right,
                    si,
                    strike,
                    years,
                    rate,
                    carry(rate, dividend_yield),
                    volatility,
                );
                rhs = temp + (1.0 - dividend_discount * normal_cdf(d1)) * si / q;
                bi = dividend_discount * normal_cdf(d1) * (1.0 - 1.0 / q)
                    + (1.0 - dividend_discount * normal_pdf(d1) / sqrt_variance) / q;
            }
        }
        OptionRight::Put => {
            let q = (-(n - 1.0) - ((n - 1.0) * (n - 1.0) + 4.0 * kappa).sqrt()) / 2.0;
            let mut lhs = strike - si;
            let mut rhs = temp - (1.0 - dividend_discount * normal_cdf(-d1)) * si / q;
            let mut bi = -dividend_discount * normal_cdf(-d1) * (1.0 - 1.0 / q)
                - (1.0 + dividend_discount * normal_pdf(d1) / sqrt_variance) / q;

            while (lhs - rhs).abs() / strike > tolerance {
                si = (strike - rhs + bi * si) / (1.0 + bi);
                forward_si = si * dividend_discount / risk_free_discount;
                d1 = (forward_si / strike).ln() / sqrt_variance + 0.5 * sqrt_variance;
                lhs = strike - si;
                temp = gbs_price(
                    option_right,
                    si,
                    strike,
                    years,
                    rate,
                    carry(rate, dividend_yield),
                    volatility,
                );
                rhs = temp - (1.0 - dividend_discount * normal_cdf(-d1)) * si / q;
                bi = -dividend_discount * normal_cdf(-d1) * (1.0 - 1.0 / q)
                    - (1.0 + dividend_discount * normal_pdf(d1) / sqrt_variance) / q;
            }
        }
    }

    Ok(si)
}

fn bs1993_phi(
    spot: f64,
    years: f64,
    gamma: f64,
    h: f64,
    i: f64,
    rate: f64,
    carry: f64,
    volatility: f64,
) -> f64 {
    let sqrt_years = years.sqrt();
    let sigma_sq = volatility * volatility;
    let lambda_term = (-rate + gamma * carry + 0.5 * gamma * (gamma - 1.0) * sigma_sq) * years;
    let d =
        -((spot / h).ln() + (carry + (gamma - 0.5) * sigma_sq) * years) / (volatility * sqrt_years);
    let kappa = 2.0 * carry / sigma_sq + 2.0 * gamma - 1.0;
    lambda_term.exp()
        * spot.powf(gamma)
        * (normal_cdf(d)
            - (i / spot).powf(kappa)
                * normal_cdf(d - 2.0 * (i / spot).ln() / (volatility * sqrt_years)))
}

fn bs1993_call_price(
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    carry: f64,
    volatility: f64,
) -> f64 {
    if carry >= rate {
        return gbs_price(
            &OptionRight::Call,
            spot,
            strike,
            years,
            rate,
            carry,
            volatility,
        );
    }

    let sigma_sq = volatility * volatility;
    let beta = (0.5 - carry / sigma_sq)
        + ((carry / sigma_sq - 0.5) * (carry / sigma_sq - 0.5) + 2.0 * rate / sigma_sq).sqrt();
    let b_infinity = beta / (beta - 1.0) * strike;
    let b0 = strike.max(rate / (rate - carry) * strike);
    let ht = -(carry * years + 2.0 * volatility * years.sqrt()) * b0 / (b_infinity - b0);
    let i = b0 + (b_infinity - b0) * (1.0 - ht.exp());
    let alpha = (i - strike) * i.powf(-beta);
    if spot >= i {
        return spot - strike;
    }

    alpha * spot.powf(beta) - alpha * bs1993_phi(spot, years, beta, i, i, rate, carry, volatility)
        + bs1993_phi(spot, years, 1.0, i, i, rate, carry, volatility)
        - bs1993_phi(spot, years, 1.0, strike, i, rate, carry, volatility)
        - strike * bs1993_phi(spot, years, 0.0, i, i, rate, carry, volatility)
        + strike * bs1993_phi(spot, years, 0.0, strike, i, rate, carry, volatility)
}

#[derive(Clone, Debug)]
struct PreparedBs2002Gamma {
    drift_t1_norm: f64,
    drift_years_norm: f64,
    exp_lambda_t1: f64,
    exp_lambda_years: f64,
    kappa: f64,
    i1_over_i2_pow_kappa: f64,
}

impl PreparedBs2002Gamma {
    fn prepare(
        gamma: f64,
        t1: f64,
        years: f64,
        rate: f64,
        carry: f64,
        sigma_sq: f64,
        inv_vol_sqrt_t1: f64,
        inv_vol_sqrt_years: f64,
        i1_over_i2: f64,
    ) -> Self {
        let drift_rate = carry + (gamma - 0.5) * sigma_sq;
        let lambda = -rate + gamma * carry + 0.5 * gamma * (gamma - 1.0) * sigma_sq;
        let kappa = 2.0 * carry / sigma_sq + (2.0 * gamma - 1.0);
        Self {
            drift_t1_norm: drift_rate * t1 * inv_vol_sqrt_t1,
            drift_years_norm: drift_rate * years * inv_vol_sqrt_years,
            exp_lambda_t1: (lambda * t1).exp(),
            exp_lambda_years: (lambda * years).exp(),
            kappa,
            i1_over_i2_pow_kappa: i1_over_i2.powf(kappa),
        }
    }
}

struct Bs2002SpotTerms {
    z_s_i2_t1: f64,
    z_s_i1_t1: f64,
    z_i2sq_si1_t1: f64,
    z_e1_i1: f64,
    z_e2_i1: f64,
    z_e1_k: f64,
    z_e2_k: f64,
    z_e3_k: f64,
    z_e4_k: f64,
    pos_quad: &'static numeric::BivariateQuadrature,
    neg_quad: &'static numeric::BivariateQuadrature,
}

#[derive(Clone, Debug)]
struct PreparedBs2002Call {
    strike: f64,
    beta: f64,
    i1: f64,
    i2: f64,
    alpha1: f64,
    alpha2: f64,
    sigma_sqrt_t: f64,
    inv_vol_sqrt_t1: f64,
    inv_vol_sqrt_years: f64,
    drift_eu_norm: f64,
    discount_dividend: f64,
    discount_rate: f64,
    ln_strike: f64,
    ln_i1: f64,
    ln_i2: f64,
    ln_i2_sq_over_i1: f64,
    ln_i2_sq_over_strike: f64,
    ln_i1_sq_over_strike: f64,
    ln_i1_sq_over_i2_sq_strike: f64,
    gamma_beta: PreparedBs2002Gamma,
    gamma_one: PreparedBs2002Gamma,
    gamma_zero: PreparedBs2002Gamma,
}

impl PreparedBs2002Call {
    fn prepare(strike: f64, years: f64, rate: f64, carry: f64, volatility: f64) -> Option<Self> {
        if carry >= rate || volatility <= 0.0 || years <= 0.0 {
            return None;
        }
        let sigma_sq = volatility * volatility;
        let beta = (0.5 - carry / sigma_sq)
            + ((carry / sigma_sq - 0.5) * (carry / sigma_sq - 0.5) + 2.0 * rate / sigma_sq).sqrt();
        if beta <= 1.0 {
            return None;
        }
        let b_infinity = beta / (beta - 1.0) * strike;
        let b0 = strike.max(rate / (rate - carry) * strike);
        let gap = b_infinity - b0;
        if !gap.is_finite() || gap.abs() < 1e-12 || b0 <= 0.0 {
            return None;
        }

        let t1 = 0.5 * (5.0_f64.sqrt() - 1.0) * years;
        // Eq. (5): the intermediate flat boundary uses time-to-go (T - t1), not t1.
        let tau1 = years - t1;
        let sqrt_years = years.sqrt();
        let ht1 = -(carry * tau1 + 2.0 * volatility * tau1.sqrt()) * strike * strike / (gap * b0);
        let ht2 = -(carry * years + 2.0 * volatility * sqrt_years) * strike * strike / (gap * b0);
        let i1 = b0 + gap * (1.0 - ht1.exp());
        let i2 = b0 + gap * (1.0 - ht2.exp());
        if !i1.is_finite() || !i2.is_finite() || i1 <= 0.0 || i2 <= 0.0 {
            return None;
        }
        let alpha1 = (i1 - strike) * i1.powf(-beta);
        let alpha2 = (i2 - strike) * i2.powf(-beta);
        let sigma_sqrt_t = volatility * sqrt_years;
        let vol_sqrt_t1 = volatility * t1.sqrt();
        if sigma_sqrt_t <= 0.0 || vol_sqrt_t1 <= 0.0 {
            return None;
        }
        let inv_vol_sqrt_years = 1.0 / sigma_sqrt_t;
        let inv_vol_sqrt_t1 = 1.0 / vol_sqrt_t1;
        let i1_over_i2 = i1 / i2;
        let ln_strike = strike.ln();
        let ln_i1 = i1.ln();
        let ln_i2 = i2.ln();
        Some(Self {
            strike,
            beta,
            i1,
            i2,
            alpha1,
            alpha2,
            sigma_sqrt_t,
            inv_vol_sqrt_t1,
            inv_vol_sqrt_years,
            drift_eu_norm: (carry + 0.5 * sigma_sq) * years * inv_vol_sqrt_years,
            discount_dividend: ((carry - rate) * years).exp(),
            discount_rate: discount(rate, years),
            ln_strike,
            ln_i1,
            ln_i2,
            ln_i2_sq_over_i1: (i2 * i2 / i1).ln(),
            ln_i2_sq_over_strike: (i2 * i2 / strike).ln(),
            ln_i1_sq_over_strike: (i1 * i1 / strike).ln(),
            ln_i1_sq_over_i2_sq_strike: (i1 * i1 / (i2 * i2 * strike)).ln(),
            gamma_beta: PreparedBs2002Gamma::prepare(
                beta,
                t1,
                years,
                rate,
                carry,
                sigma_sq,
                inv_vol_sqrt_t1,
                inv_vol_sqrt_years,
                i1_over_i2,
            ),
            gamma_one: PreparedBs2002Gamma::prepare(
                1.0,
                t1,
                years,
                rate,
                carry,
                sigma_sq,
                inv_vol_sqrt_t1,
                inv_vol_sqrt_years,
                i1_over_i2,
            ),
            gamma_zero: PreparedBs2002Gamma::prepare(
                0.0,
                t1,
                years,
                rate,
                carry,
                sigma_sq,
                inv_vol_sqrt_t1,
                inv_vol_sqrt_years,
                i1_over_i2,
            ),
        })
    }

    fn eval_psi_unit(
        gamma: &PreparedBs2002Gamma,
        neg_d: [f64; 4],
        cdf_neg_d: [f64; 4],
        r2_pow: f64,
        r1_pow: f64,
        z_e: [f64; 4],
        known_cdf_neg_e1: Option<f64>,
        pos_quad: &numeric::BivariateQuadrature,
        neg_quad: &numeric::BivariateQuadrature,
    ) -> f64 {
        let t1 = if neg_d[0] <= -8.0 {
            0.0
        } else {
            numeric::bivariate_normal_cdf_prepared(
                neg_d[0],
                -z_e[0] - gamma.drift_years_norm,
                cdf_neg_d[0],
                known_cdf_neg_e1,
                pos_quad,
            )
        };
        let t2 = if neg_d[1] <= -8.0 {
            0.0
        } else {
            r2_pow
                * numeric::bivariate_normal_cdf_prepared(
                    neg_d[1],
                    -z_e[1] - gamma.drift_years_norm,
                    cdf_neg_d[1],
                    None,
                    pos_quad,
                )
        };
        let t3 = if neg_d[2] <= -8.0 {
            0.0
        } else {
            r1_pow
                * numeric::bivariate_normal_cdf_prepared(
                    neg_d[2],
                    -z_e[2] - gamma.drift_years_norm,
                    cdf_neg_d[2],
                    None,
                    neg_quad,
                )
        };
        let t4 = if neg_d[3] <= -8.0 {
            0.0
        } else {
            gamma.i1_over_i2_pow_kappa
                * numeric::bivariate_normal_cdf_prepared(
                    neg_d[3],
                    -z_e[3] - gamma.drift_years_norm,
                    cdf_neg_d[3],
                    None,
                    neg_quad,
                )
        };
        gamma.exp_lambda_years * (t1 - t2 - t3 + t4)
    }

    fn eval_full_gamma_unit(
        gamma: &PreparedBs2002Gamma,
        terms: &Bs2002SpotTerms,
        r2_pow: f64,
        r1_pow: f64,
        known_cdf_neg_e1_k: Option<f64>,
    ) -> f64 {
        let neg_d = [
            -terms.z_s_i1_t1 - gamma.drift_t1_norm,
            -terms.z_i2sq_si1_t1 - gamma.drift_t1_norm,
            -terms.z_s_i1_t1 + gamma.drift_t1_norm,
            -terms.z_i2sq_si1_t1 + gamma.drift_t1_norm,
        ];
        let cdf_neg_d = [
            normal_cdf(neg_d[0]),
            normal_cdf(neg_d[1]),
            if neg_d[2] > -8.0 {
                normal_cdf(neg_d[2])
            } else {
                0.0
            },
            if neg_d[3] > -8.0 {
                normal_cdf(neg_d[3])
            } else {
                0.0
            },
        ];
        let phi_i2 = gamma.exp_lambda_t1
            * (normal_cdf(-terms.z_s_i2_t1 - gamma.drift_t1_norm)
                - r2_pow * normal_cdf(terms.z_s_i2_t1 - gamma.drift_t1_norm));
        let phi_i1 = gamma.exp_lambda_t1 * (cdf_neg_d[0] - r2_pow * cdf_neg_d[1]);
        let psi_i1 = Self::eval_psi_unit(
            gamma,
            neg_d,
            cdf_neg_d,
            r2_pow,
            r1_pow,
            [terms.z_e1_i1, terms.z_e2_i1, -terms.z_e1_i1, -terms.z_e2_i1],
            None,
            terms.pos_quad,
            terms.neg_quad,
        );
        let psi_k = Self::eval_psi_unit(
            gamma,
            neg_d,
            cdf_neg_d,
            r2_pow,
            r1_pow,
            [terms.z_e1_k, terms.z_e2_k, terms.z_e3_k, terms.z_e4_k],
            known_cdf_neg_e1_k,
            terms.pos_quad,
            terms.neg_quad,
        );
        phi_i2 - phi_i1 + psi_i1 - psi_k
    }

    fn price(&self, spot: f64) -> f64 {
        let ln_spot = spot.ln();
        let z_e1_k = (ln_spot - self.ln_strike) * self.inv_vol_sqrt_years;
        let d1_eu = z_e1_k + self.drift_eu_norm;
        let d2_eu = d1_eu - self.sigma_sqrt_t;
        let cdf_d1_eu = normal_cdf(d1_eu);
        let cdf_d2_eu = normal_cdf(d2_eu);
        let european = spot * self.discount_dividend * cdf_d1_eu
            - self.strike * self.discount_rate * cdf_d2_eu;
        if spot >= self.i2 {
            return (spot - self.strike).max(european);
        }

        let ln_s_i1 = ln_spot - self.ln_i1;
        let ln_i2sq_si1 = self.ln_i2_sq_over_i1 - ln_spot;
        let terms = Bs2002SpotTerms {
            z_s_i2_t1: (ln_spot - self.ln_i2) * self.inv_vol_sqrt_t1,
            z_s_i1_t1: ln_s_i1 * self.inv_vol_sqrt_t1,
            z_i2sq_si1_t1: ln_i2sq_si1 * self.inv_vol_sqrt_t1,
            z_e1_i1: ln_s_i1 * self.inv_vol_sqrt_years,
            z_e2_i1: ln_i2sq_si1 * self.inv_vol_sqrt_years,
            z_e1_k,
            z_e2_k: (self.ln_i2_sq_over_strike - ln_spot) * self.inv_vol_sqrt_years,
            z_e3_k: (self.ln_i1_sq_over_strike - ln_spot) * self.inv_vol_sqrt_years,
            z_e4_k: (ln_spot + self.ln_i1_sq_over_i2_sq_strike) * self.inv_vol_sqrt_years,
            pos_quad: numeric::bjs_quadrature(true),
            neg_quad: numeric::bjs_quadrature(false),
        };

        let r2 = self.i2 / spot;
        let r1 = self.i1 / spot;
        let r2_k0 = r2.powf(self.gamma_zero.kappa);
        let r2_k1 = r2_k0 * r2 * r2;
        let r2_kb = r2.powf(self.gamma_beta.kappa);
        let r1_k0 = r1.powf(self.gamma_zero.kappa);
        let r1_k1 = r1_k0 * r1 * r1;

        let g_beta = &self.gamma_beta;
        let neg_d_b = [
            -terms.z_s_i1_t1 - g_beta.drift_t1_norm,
            -terms.z_i2sq_si1_t1 - g_beta.drift_t1_norm,
            -terms.z_s_i1_t1 + g_beta.drift_t1_norm,
            -terms.z_i2sq_si1_t1 + g_beta.drift_t1_norm,
        ];
        let cdf_neg_d_b = [
            normal_cdf(neg_d_b[0]),
            normal_cdf(neg_d_b[1]),
            if neg_d_b[2] > -8.0 {
                normal_cdf(neg_d_b[2])
            } else {
                0.0
            },
            if neg_d_b[3] > -8.0 {
                normal_cdf(neg_d_b[3])
            } else {
                0.0
            },
        ];
        let r1_kb = if neg_d_b[2] > -8.0 {
            r1.powf(g_beta.kappa)
        } else {
            0.0
        };
        let phi_b_i2 = g_beta.exp_lambda_t1
            * (normal_cdf(-terms.z_s_i2_t1 - g_beta.drift_t1_norm)
                - r2_kb * normal_cdf(terms.z_s_i2_t1 - g_beta.drift_t1_norm));
        let phi_b_i1 = g_beta.exp_lambda_t1 * (cdf_neg_d_b[0] - r2_kb * cdf_neg_d_b[1]);
        let psi_b_i1 = Self::eval_psi_unit(
            g_beta,
            neg_d_b,
            cdf_neg_d_b,
            r2_kb,
            r1_kb,
            [terms.z_e1_i1, terms.z_e2_i1, -terms.z_e1_i1, -terms.z_e2_i1],
            None,
            terms.pos_quad,
            terms.neg_quad,
        );
        let beta_part = spot.powf(self.beta)
            * (self.alpha2 - self.alpha2 * phi_b_i2 + self.alpha1 * (phi_b_i1 - psi_b_i1));

        let one_part = spot
            * Self::eval_full_gamma_unit(
                &self.gamma_one,
                &terms,
                r2_k1,
                r1_k1,
                Some(1.0 - cdf_d1_eu),
            );
        let zero_part = -self.strike
            * Self::eval_full_gamma_unit(
                &self.gamma_zero,
                &terms,
                r2_k0,
                r1_k0,
                Some(1.0 - cdf_d2_eu),
            );

        let value = beta_part + one_part + zero_part;
        value.max(european).max(spot - self.strike)
    }
}

fn bs2002_call_price(
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    carry: f64,
    volatility: f64,
) -> f64 {
    let Some(prepared) = PreparedBs2002Call::prepare(strike, years, rate, carry, volatility) else {
        return gbs_price(
            &OptionRight::Call,
            spot,
            strike,
            years,
            rate,
            carry,
            volatility,
        );
    };
    prepared.price(spot)
}

#[derive(Clone, Debug)]
struct PreparedEuropeanCall {
    strike: f64,
    ln_strike: f64,
    sigma_sqrt_t: f64,
    inv_sigma_sqrt_t: f64,
    drift_norm: f64,
    discount_dividend: f64,
    discount_rate: f64,
}

impl PreparedEuropeanCall {
    fn prepare(strike: f64, years: f64, rate: f64, carry: f64, volatility: f64) -> Self {
        let sigma_sq = volatility * volatility;
        let sigma_sqrt_t = volatility * years.sqrt();
        let inv_sigma_sqrt_t = 1.0 / sigma_sqrt_t;
        Self {
            strike,
            ln_strike: strike.ln(),
            sigma_sqrt_t,
            inv_sigma_sqrt_t,
            drift_norm: (carry + 0.5 * sigma_sq) * years * inv_sigma_sqrt_t,
            discount_dividend: ((carry - rate) * years).exp(),
            discount_rate: discount(rate, years),
        }
    }

    fn price(&self, spot: f64) -> f64 {
        let d1 = (spot.ln() - self.ln_strike) * self.inv_sigma_sqrt_t + self.drift_norm;
        let d2 = d1 - self.sigma_sqrt_t;
        spot * self.discount_dividend * normal_cdf(d1)
            - self.strike * self.discount_rate * normal_cdf(d2)
    }
}

/// Spot-independent default-model inputs. Puts keep the live transform because
/// the transformed strike is the varying spot.
#[derive(Clone, Debug)]
pub(crate) struct PreparedDefaultModel {
    right: OptionRight,
    strike: f64,
    years: f64,
    rate: f64,
    dividend_yield: f64,
    volatility: f64,
    call: Option<PreparedBs2002Call>,
    european: Option<PreparedEuropeanCall>,
}

impl PreparedDefaultModel {
    pub(crate) fn prepare(
        strike: f64,
        years: f64,
        rate: f64,
        dividend_yield: f64,
        volatility: f64,
        right: OptionRight,
    ) -> OptionResult<Self> {
        if years <= 0.0 {
            return Ok(Self {
                right,
                strike,
                years,
                rate,
                dividend_yield,
                volatility,
                call: None,
                european: None,
            });
        }
        let carry = carry(rate, dividend_yield);
        let call = match right {
            OptionRight::Call => PreparedBs2002Call::prepare(strike, years, rate, carry, volatility),
            OptionRight::Put => None,
        };
        let european = if call.is_none()
            && matches!(right, OptionRight::Call)
            && volatility > 0.0
        {
            Some(PreparedEuropeanCall::prepare(
                strike, years, rate, carry, volatility,
            ))
        } else {
            None
        };
        Ok(Self {
            right,
            strike,
            years,
            rate,
            dividend_yield,
            volatility,
            call,
            european,
        })
    }

    pub(crate) fn price(&self, spot: f64) -> OptionResult<f64> {
        if !spot.is_finite() || spot < 0.0 {
            return Err(OptionError::new(
                "invalid_math_input",
                format!("spot must be finite and non-negative: {spot}"),
            ));
        }
        if spot == 0.0 {
            return Ok(match self.right {
                OptionRight::Call => 0.0,
                OptionRight::Put => self.strike,
            });
        }
        if self.years <= 0.0 {
            return crate::pricing::intrinsic_value(spot, self.strike, self.right.as_str());
        }
        if let Some(call) = &self.call {
            return Ok(call.price(spot));
        }
        if let Some(european) = &self.european {
            return Ok(european.price(spot));
        }
        bjerksund_stensland_2002_price(
            spot,
            self.strike,
            self.years,
            self.rate,
            self.dividend_yield,
            self.volatility,
            self.right.as_str(),
        )
    }

    pub(crate) fn delta(&self, spot: f64) -> OptionResult<f64> {
        if self.years <= 0.0 {
            let delta = match self.right {
                OptionRight::Call if spot >= self.strike => 1.0,
                OptionRight::Call => 0.0,
                OptionRight::Put if spot < self.strike => -1.0,
                OptionRight::Put => 0.0,
            };
            return Ok(delta);
        }
        let spot_step = 0.01;
        let up = self.price(spot + spot_step)?;
        let down = self.price(spot - spot_step)?;
        Ok((up - down) / (2.0 * spot_step))
    }

    pub(crate) fn price_and_delta(&self, spot: f64) -> OptionResult<(f64, f64)> {
        if self.years <= 0.0 {
            return Ok((self.price(spot)?, self.delta(spot)?));
        }
        let spot_step = 0.01;
        let up = self.price(spot + spot_step)?;
        let down = self.price(spot - spot_step)?;
        let mid = self.price(spot)?;
        Ok((mid, (up - down) / (2.0 * spot_step)))
    }
}

fn ju_quadratic_price_inner(
    option_right: &OptionRight,
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    dividend_yield: f64,
    volatility: f64,
) -> OptionResult<f64> {
    let dividend_discount = (-dividend_yield * years).exp();
    if dividend_discount >= 1.0 && matches!(option_right, OptionRight::Call) {
        return Ok(gbs_price(
            option_right,
            spot,
            strike,
            years,
            rate,
            carry(rate, dividend_yield),
            volatility,
        ));
    }

    let variance = volatility * volatility * years;
    let sqrt_variance = variance.sqrt();
    let risk_free_discount = discount(rate, years);
    if risk_free_discount > 1.0 + 1e-12 {
        return Err(OptionError::new(
            "unsupported_math_input",
            "ju quadratic approximation does not support negative rates",
        ));
    }

    let european_price = gbs_price(
        option_right,
        spot,
        strike,
        years,
        rate,
        carry(rate, dividend_yield),
        volatility,
    );
    let sk = critical_price(
        option_right,
        strike,
        years,
        rate,
        dividend_yield,
        volatility,
        1e-6,
    )?;
    let forward_sk = sk * dividend_discount / risk_free_discount;
    let alpha = -2.0 * risk_free_discount.ln() / variance;
    let beta = 2.0 * (dividend_discount / risk_free_discount).ln() / variance;
    let h = 1.0 - risk_free_discount;
    if h.abs() < 1e-12 || risk_free_discount.ln().abs() < 1e-12 {
        return barone_adesi_whaley_price(
            spot,
            strike,
            years,
            rate,
            dividend_yield,
            volatility,
            option_right.as_str(),
        );
    }

    let phi = match option_right {
        OptionRight::Call => 1.0,
        OptionRight::Put => -1.0,
    };
    let temp_root = ((beta - 1.0) * (beta - 1.0) + (4.0 * alpha) / h).sqrt();
    let lambda = (-(beta - 1.0) + phi * temp_root) / 2.0;
    let lambda_prime = -phi * alpha / (h * h * temp_root);
    let black_sk = gbs_price(
        option_right,
        sk,
        strike,
        years,
        rate,
        carry(rate, dividend_yield),
        volatility,
    );
    let h_a = phi * (sk - strike) - black_sk;
    let d1_sk = ((forward_sk / strike).ln() + 0.5 * variance) / sqrt_variance;
    let d2_sk = d1_sk - sqrt_variance;
    let v_e_h = forward_sk * normal_pdf(d1_sk) / (alpha * sqrt_variance)
        - phi * forward_sk * normal_cdf(phi * d1_sk) * dividend_discount.ln()
            / risk_free_discount.ln()
        + phi * strike * normal_cdf(phi * d2_sk);
    let denominator = 2.0 * lambda + beta - 1.0;
    let b = (1.0 - h) * alpha * lambda_prime / (2.0 * denominator);
    let c =
        -((1.0 - h) * alpha / denominator) * (v_e_h / h_a + 1.0 / h + lambda_prime / denominator);
    let spot_ratio = (spot / sk).ln();
    let chi = spot_ratio * (b * spot_ratio + c);

    if phi * (sk - spot) > 0.0 {
        Ok(european_price + h_a * (spot / sk).powf(lambda) / (1.0 - chi))
    } else {
        Ok(phi * (spot - strike))
    }
}

pub fn tree_price(
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    dividend_yield: f64,
    volatility: f64,
    option_right: &str,
    steps: Option<usize>,
    use_richardson: Option<bool>,
) -> OptionResult<f64> {
    let option_right = validate_inputs(
        spot,
        strike,
        years,
        rate,
        dividend_yield,
        volatility,
        option_right,
    )?;

    if matches!(option_right, OptionRight::Call) && dividend_yield <= 0.0 {
        return Ok(gbs_price(
            &option_right,
            spot,
            strike,
            years,
            rate,
            carry(rate, dividend_yield),
            volatility,
        ));
    }

    let tree_once = |steps: usize| -> OptionResult<f64> {
        if steps < 2 {
            return Err(OptionError::new(
                "invalid_math_input",
                "steps must be at least 2",
            ));
        }
        let dt = years / steps as f64;
        let growth = ((rate - dividend_yield) * dt).exp();
        let up = (volatility * dt.sqrt()).exp();
        let down = 1.0 / up;
        let probability = (growth - down) / (up - down);
        if !(0.0..1.0).contains(&probability) {
            return Err(OptionError::new(
                "invalid_math_input",
                "tree probability is out of bounds",
            ));
        }

        let discount_step = (-rate * dt).exp();
        let mut values = (0..=steps)
            .map(|index| {
                let stock = spot * down.powf((steps - index) as f64) * up.powf(index as f64);
                intrinsic(&option_right, stock, strike)
            })
            .collect::<Vec<_>>();

        for level in (1..=steps).rev() {
            for index in 0..level {
                let continuation = discount_step
                    * (probability * values[index + 1] + (1.0 - probability) * values[index]);
                let stock = spot * down.powf((level - 1 - index) as f64) * up.powf(index as f64);
                let exercise = intrinsic(&option_right, stock, strike);
                values[index] = continuation.max(exercise);
            }
        }

        Ok(values[0])
    };

    let mut base_steps = steps.unwrap_or(4000).max(200);
    if base_steps % 2 == 1 {
        base_steps += 1;
    }

    let coarse = tree_once(base_steps)?;
    if !use_richardson.unwrap_or(true) {
        return Ok(coarse);
    }
    let fine = tree_once(base_steps * 2)?;
    Ok(2.0 * fine - coarse)
}

pub fn barone_adesi_whaley_price(
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    dividend_yield: f64,
    volatility: f64,
    option_right: &str,
) -> OptionResult<f64> {
    let option_right = validate_inputs(
        spot,
        strike,
        years,
        rate,
        dividend_yield,
        volatility,
        option_right,
    )?;
    let carry = carry(rate, dividend_yield);
    if matches!(option_right, OptionRight::Call) && carry >= rate {
        return Ok(gbs_price(
            &option_right,
            spot,
            strike,
            years,
            rate,
            carry,
            volatility,
        ));
    }

    let variance = volatility * volatility * years;
    let sqrt_variance = variance.sqrt();
    let risk_free_discount = discount(rate, years);
    if risk_free_discount > 1.0 + 1e-12 {
        return Err(OptionError::new(
            "unsupported_math_input",
            "barone-adesi-whaley does not support negative rates",
        ));
    }
    let dividend_discount = (-dividend_yield * years).exp();
    let sk = critical_price(
        &option_right,
        strike,
        years,
        rate,
        dividend_yield,
        volatility,
        1e-6,
    )?;
    let forward_sk = sk * dividend_discount / risk_free_discount;
    let d1 = (forward_sk / strike).ln() / sqrt_variance + 0.5 * sqrt_variance;
    let n = 2.0 * (dividend_discount / risk_free_discount).ln() / variance;
    let kappa = if (risk_free_discount - 1.0).abs() > 1e-12 {
        -2.0 * risk_free_discount.ln() / (variance * (1.0 - risk_free_discount))
    } else {
        2.0 / variance
    };

    match option_right {
        OptionRight::Call => {
            let q = (-(n - 1.0) + ((n - 1.0) * (n - 1.0) + 4.0 * kappa).sqrt()) / 2.0;
            let a = (sk / q) * (1.0 - dividend_discount * normal_cdf(d1));
            if spot < sk {
                Ok(
                    gbs_price(&option_right, spot, strike, years, rate, carry, volatility)
                        + a * (spot / sk).powf(q),
                )
            } else {
                Ok(spot - strike)
            }
        }
        OptionRight::Put => {
            let q = (-(n - 1.0) - ((n - 1.0) * (n - 1.0) + 4.0 * kappa).sqrt()) / 2.0;
            let a = -(sk / q) * (1.0 - dividend_discount * normal_cdf(-d1));
            if spot > sk {
                Ok(
                    gbs_price(&option_right, spot, strike, years, rate, carry, volatility)
                        + a * (spot / sk).powf(q),
                )
            } else {
                Ok(strike - spot)
            }
        }
    }
}

pub fn bjerksund_stensland_1993_price(
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    dividend_yield: f64,
    volatility: f64,
    option_right: &str,
) -> OptionResult<f64> {
    let option_right = validate_inputs(
        spot,
        strike,
        years,
        rate,
        dividend_yield,
        volatility,
        option_right,
    )?;
    let carry = carry(rate, dividend_yield);
    Ok(match option_right {
        OptionRight::Call => bs1993_call_price(spot, strike, years, rate, carry, volatility),
        OptionRight::Put => {
            bs1993_call_price(strike, spot, years, dividend_yield, -carry, volatility)
        }
    })
}

pub fn bjerksund_stensland_2002_price(
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    dividend_yield: f64,
    volatility: f64,
    option_right: &str,
) -> OptionResult<f64> {
    let option_right = validate_inputs(
        spot,
        strike,
        years,
        rate,
        dividend_yield,
        volatility,
        option_right,
    )?;
    let carry = carry(rate, dividend_yield);
    Ok(match option_right {
        OptionRight::Call => bs2002_call_price(spot, strike, years, rate, carry, volatility),
        OptionRight::Put => {
            bs2002_call_price(strike, spot, years, dividend_yield, -carry, volatility)
        }
    })
}

pub fn ju_quadratic_price(
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    dividend_yield: f64,
    volatility: f64,
    option_right: &str,
) -> OptionResult<f64> {
    let option_right = validate_inputs(
        spot,
        strike,
        years,
        rate,
        dividend_yield,
        volatility,
        option_right,
    )?;
    ju_quadratic_price_inner(
        &option_right,
        spot,
        strike,
        years,
        rate,
        dividend_yield,
        volatility,
    )
}

fn validate_cash_dividends(
    dividends: &[CashDividend],
    years: f64,
) -> OptionResult<Vec<CashDividend>> {
    if dividends.is_empty() {
        return Err(OptionError::new(
            "invalid_math_input",
            "dividends must not be empty",
        ));
    }

    let mut normalized = dividends.to_vec();
    normalized.sort_by(|left, right| left.time.total_cmp(&right.time));

    let mut rounded: Vec<CashDividend> = Vec::with_capacity(normalized.len());
    for dividend in normalized {
        ensure_positive("dividend.time", dividend.time)?;
        ensure_positive("dividend.amount", dividend.amount)?;
        let rounded_time = round_to_fixture_years(dividend.time);
        if rounded_time > years {
            return Err(OptionError::new(
                "invalid_math_input",
                format!("dividend.time exceeds years: {} > {}", rounded_time, years),
            ));
        }
        if let Some(last) = rounded.last_mut() {
            if (last.time - rounded_time).abs() <= 1e-12 {
                last.amount += dividend.amount;
                continue;
            }
        }
        rounded.push(CashDividend {
            time: rounded_time,
            amount: dividend.amount,
        });
    }

    Ok(rounded)
}

fn remaining_escrow_balance(dividends: &[CashDividend], rate: f64, time: f64) -> f64 {
    dividends
        .iter()
        .filter(|dividend| dividend.time + 1e-12 >= time)
        .map(|dividend| dividend.amount * (-rate * (dividend.time - time)).exp())
        .sum()
}

fn interpolate_linear(x_grid: &[f64], y_grid: &[f64], x: f64) -> f64 {
    if x <= x_grid[0] {
        return y_grid[0];
    }
    if x >= x_grid[x_grid.len() - 1] {
        return y_grid[y_grid.len() - 1];
    }

    let upper = x_grid.partition_point(|value| *value <= x);
    let lower = upper - 1;
    let x0 = x_grid[lower];
    let x1 = x_grid[upper];
    let y0 = y_grid[lower];
    let y1 = y_grid[upper];
    y0 + (y1 - y0) * (x - x0) / (x1 - x0)
}

fn actual_spot(
    state_spot: f64,
    rate: f64,
    time: f64,
    dividends: &[CashDividend],
    model: CashDividendModel,
) -> f64 {
    match model {
        CashDividendModel::Spot => state_spot,
        CashDividendModel::Escrowed => state_spot + remaining_escrow_balance(dividends, rate, time),
    }
}

fn dividend_step_value(
    x_grid: &[f64],
    values_after: &[f64],
    strike: f64,
    option_right: &OptionRight,
    rate: f64,
    dividend_time: f64,
    dividend_amount: f64,
    dividends: &[CashDividend],
    model: CashDividendModel,
) -> Vec<f64> {
    let balance = remaining_escrow_balance(dividends, rate, dividend_time);
    x_grid
        .iter()
        .map(|state_spot| {
            let continuation = match model {
                CashDividendModel::Spot => interpolate_linear(
                    x_grid,
                    values_after,
                    (state_spot - dividend_amount).max(x_grid[0]),
                ),
                CashDividendModel::Escrowed => {
                    interpolate_linear(x_grid, values_after, *state_spot)
                }
            };
            let exercise = intrinsic(
                option_right,
                match model {
                    CashDividendModel::Spot => *state_spot,
                    CashDividendModel::Escrowed => state_spot + balance,
                },
                strike,
            );
            continuation.max(exercise)
        })
        .collect()
}

fn implicit_crank_nicolson_step(
    x_grid: &[f64],
    values: &[f64],
    dt: f64,
    strike: f64,
    option_right: &OptionRight,
    rate: f64,
    volatility: f64,
    dividends: &[CashDividend],
    model: CashDividendModel,
    time: f64,
) -> OptionResult<Vec<f64>> {
    let dx = x_grid[1] - x_grid[0];
    let last = x_grid.len() - 1;
    let balance = match model {
        CashDividendModel::Spot => 0.0,
        CashDividendModel::Escrowed => remaining_escrow_balance(dividends, rate, time),
    };
    let lower_boundary = intrinsic(
        option_right,
        match model {
            CashDividendModel::Spot => 0.0,
            CashDividendModel::Escrowed => balance,
        },
        strike,
    );
    let upper_boundary = intrinsic(option_right, x_grid[last] + balance, strike);

    let mut lower = vec![0.0; last - 1];
    let mut diag = vec![0.0; last - 1];
    let mut upper = vec![0.0; last - 1];
    let mut rhs = vec![0.0; last - 1];

    for index in 1..last {
        let state_spot = x_grid[index];
        let diffusion = 0.5 * volatility * volatility * state_spot * state_spot / (dx * dx);
        let drift = 0.5 * rate * state_spot / dx;
        let left = diffusion - drift;
        let center = -2.0 * diffusion - rate;
        let right = diffusion + drift;

        let row = index - 1;
        lower[row] = -0.5 * dt * left;
        diag[row] = 1.0 - 0.5 * dt * center;
        upper[row] = -0.5 * dt * right;
        rhs[row] = (1.0 + 0.5 * dt * center) * values[index]
            + 0.5 * dt * (left * values[index - 1] + right * values[index + 1]);
    }

    rhs[0] -= lower[0] * lower_boundary;
    rhs[last - 2] -= upper[last - 2] * upper_boundary;

    for row in 1..last - 1 {
        let weight = lower[row] / diag[row - 1];
        diag[row] -= weight * upper[row - 1];
        rhs[row] -= weight * rhs[row - 1];
    }

    let mut next = vec![0.0; x_grid.len()];
    next[0] = lower_boundary;
    next[last] = upper_boundary;
    next[last - 1] = rhs[last - 2] / diag[last - 2];

    for row in (0..last - 2).rev() {
        next[row + 1] = (rhs[row] - upper[row] * next[row + 2]) / diag[row];
    }

    for index in 1..last {
        let exercise = intrinsic(
            option_right,
            actual_spot(x_grid[index], rate, time, dividends, model),
            strike,
        );
        next[index] = next[index].max(exercise);
    }

    Ok(next)
}

pub fn discrete_dividend_price(
    spot: f64,
    strike: f64,
    years: f64,
    rate: f64,
    volatility: f64,
    option_right: &str,
    cash_dividend_model: &str,
    dividends: &[CashDividend],
) -> OptionResult<f64> {
    ensure_positive("spot", spot)?;
    ensure_positive("strike", strike)?;
    ensure_positive("years", years)?;
    ensure_finite("rate", rate)?;
    ensure_positive("volatility", volatility)?;
    let option_right = parse_option_right(option_right)?;
    let model = CashDividendModel::parse(cash_dividend_model)?;
    let years = round_to_fixture_years(years);
    let dividends = validate_cash_dividends(dividends, years)?;

    let initial_balance = match model {
        CashDividendModel::Spot => 0.0,
        CashDividendModel::Escrowed => remaining_escrow_balance(&dividends, rate, 0.0),
    };
    let state_spot = spot - initial_balance;
    if state_spot <= 0.0 {
        return Err(OptionError::new(
            "invalid_math_input",
            "spot minus escrowed dividends must remain positive",
        ));
    }

    let reference_spot = spot
        .max(strike)
        .max(state_spot + remaining_escrow_balance(&dividends, rate, 0.0));
    let state_upper = (reference_spot * 4.0).max(1.0);
    let dx = state_upper / DISCRETE_DIVIDEND_SPACE_STEPS as f64;
    let x_grid = (0..=DISCRETE_DIVIDEND_SPACE_STEPS)
        .map(|index| index as f64 * dx)
        .collect::<Vec<_>>();

    let mut values = x_grid
        .iter()
        .map(|state| intrinsic(&option_right, *state, strike))
        .collect::<Vec<_>>();

    let mut event_times = dividends
        .iter()
        .filter(|dividend| dividend.time > 0.0 && dividend.time < years)
        .map(|dividend| dividend.time)
        .collect::<Vec<_>>();
    event_times.sort_by(|left, right| left.total_cmp(right));
    event_times.dedup_by(|left, right| (*left - *right).abs() <= 1e-12);

    let mut timeline = Vec::with_capacity(event_times.len() + 2);
    timeline.push(0.0);
    timeline.extend(event_times);
    timeline.push(years);

    for segment in (0..timeline.len() - 1).rev() {
        let start = timeline[segment];
        let end = timeline[segment + 1];

        if segment + 1 < timeline.len() - 1 {
            let dividend = dividends
                .iter()
                .find(|dividend| (dividend.time - end).abs() <= 1e-12)
                .expect("timeline dividend should exist");
            values = dividend_step_value(
                &x_grid,
                &values,
                strike,
                &option_right,
                rate,
                end,
                dividend.amount,
                &dividends,
                model,
            );
        }

        let sub_steps = ((end - start) * DISCRETE_DIVIDEND_TIME_STEPS_PER_YEAR)
            .round()
            .max(1.0) as usize;
        let dt = (end - start) / sub_steps as f64;

        for step in 0..sub_steps {
            let time = end - (step + 1) as f64 * dt;
            values = implicit_crank_nicolson_step(
                &x_grid,
                &values,
                dt,
                strike,
                &option_right,
                rate,
                volatility,
                &dividends,
                model,
                time,
            )?;
        }
    }

    Ok(interpolate_linear(&x_grid, &values, state_spot))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bs2002_psi_reference(
        spot: f64,
        years: f64,
        gamma: f64,
        h: f64,
        i2: f64,
        i1: f64,
        t1: f64,
        rate: f64,
        carry: f64,
        volatility: f64,
    ) -> f64 {
        let sigma_sq = volatility * volatility;
        let vol_sqrt_t1 = volatility * t1.sqrt();
        let vol_sqrt_years = volatility * years.sqrt();
        let drift_t1 = (carry + (gamma - 0.5) * sigma_sq) * t1;
        let drift_years = (carry + (gamma - 0.5) * sigma_sq) * years;
        let d1 = ((spot / i1).ln() + drift_t1) / vol_sqrt_t1;
        let d2 = ((i2 * i2 / (spot * i1)).ln() + drift_t1) / vol_sqrt_t1;
        let d3 = ((spot / i1).ln() - drift_t1) / vol_sqrt_t1;
        let d4 = ((i2 * i2 / (spot * i1)).ln() - drift_t1) / vol_sqrt_t1;
        let e1 = ((spot / h).ln() + drift_years) / vol_sqrt_years;
        let e2 = ((i2 * i2 / (spot * h)).ln() + drift_years) / vol_sqrt_years;
        let e3 = ((i1 * i1 / (spot * h)).ln() + drift_years) / vol_sqrt_years;
        let e4 = ((spot * i1 * i1 / (i2 * i2 * h)).ln() + drift_years) / vol_sqrt_years;
        let tau = (t1 / years).sqrt();
        let lambda = -rate + gamma * carry + 0.5 * gamma * (gamma - 1.0) * sigma_sq;
        let kappa = 2.0 * carry / sigma_sq + (2.0 * gamma - 1.0);

        (lambda * years).exp()
            * spot.powf(gamma)
            * (numeric::bivariate_normal_cdf(-d1, -e1, tau)
                - (i2 / spot).powf(kappa) * numeric::bivariate_normal_cdf(-d2, -e2, tau)
                - (i1 / spot).powf(kappa) * numeric::bivariate_normal_cdf(-d3, -e3, -tau)
                + (i1 / i2).powf(kappa) * numeric::bivariate_normal_cdf(-d4, -e4, -tau))
    }

    fn bs2002_call_reference(
        spot: f64,
        strike: f64,
        years: f64,
        rate: f64,
        carry: f64,
        volatility: f64,
    ) -> f64 {
        let european = gbs_price(
            &OptionRight::Call,
            spot,
            strike,
            years,
            rate,
            carry,
            volatility,
        );
        if carry >= rate {
            return european;
        }
        let sigma_sq = volatility * volatility;
        let beta = (0.5 - carry / sigma_sq)
            + ((carry / sigma_sq - 0.5) * (carry / sigma_sq - 0.5) + 2.0 * rate / sigma_sq).sqrt();
        if beta <= 1.0 {
            return european;
        }
        let b_infinity = beta / (beta - 1.0) * strike;
        let b0 = strike.max(rate / (rate - carry) * strike);
        let gap = b_infinity - b0;
        let t1 = 0.5 * (5.0_f64.sqrt() - 1.0) * years;
        let tau1 = years - t1;
        let ht1 = -(carry * tau1 + 2.0 * volatility * tau1.sqrt()) * strike * strike / (gap * b0);
        let ht2 = -(carry * years + 2.0 * volatility * years.sqrt()) * strike * strike / (gap * b0);
        let i1 = b0 + gap * (1.0 - ht1.exp());
        let i2 = b0 + gap * (1.0 - ht2.exp());
        let alpha1 = (i1 - strike) * i1.powf(-beta);
        let alpha2 = (i2 - strike) * i2.powf(-beta);
        if spot >= i2 {
            return (spot - strike).max(european);
        }
        let value = alpha2 * spot.powf(beta)
            - alpha2 * bs1993_phi(spot, t1, beta, i2, i2, rate, carry, volatility)
            + bs1993_phi(spot, t1, 1.0, i2, i2, rate, carry, volatility)
            - bs1993_phi(spot, t1, 1.0, i1, i2, rate, carry, volatility)
            - strike * bs1993_phi(spot, t1, 0.0, i2, i2, rate, carry, volatility)
            + strike * bs1993_phi(spot, t1, 0.0, i1, i2, rate, carry, volatility)
            + alpha1 * bs1993_phi(spot, t1, beta, i1, i2, rate, carry, volatility)
            - alpha1 * bs2002_psi_reference(spot, years, beta, i1, i2, i1, t1, rate, carry, volatility)
            + bs2002_psi_reference(spot, years, 1.0, i1, i2, i1, t1, rate, carry, volatility)
            - bs2002_psi_reference(spot, years, 1.0, strike, i2, i1, t1, rate, carry, volatility)
            - strike * bs2002_psi_reference(spot, years, 0.0, i1, i2, i1, t1, rate, carry, volatility)
            + strike
                * bs2002_psi_reference(spot, years, 0.0, strike, i2, i1, t1, rate, carry, volatility);
        value.max(european).max(spot - strike)
    }

    #[test]
    fn prepared_bs2002_call_matches_reference_across_dividend_grid() {
        let cases = [
            (100.0, 0.15, 0.045, 0.015, 0.18),
            (100.0, 0.75, 0.05, 0.03, 0.25),
            (550.0, 1.5, 0.042, 0.013, 0.22),
            (180.0, 0.05, 0.04, 0.06, 0.35),
        ];
        for (strike, years, rate, dividend, vol) in cases {
            let carry = rate - dividend;
            let prepared = PreparedBs2002Call::prepare(strike, years, rate, carry, vol)
                .expect("prepared bjs2002 call");
            for mult in [0.5, 0.8, 0.95, 1.0, 1.05, 1.2, 1.6, 2.5] {
                let spot = strike * mult;
                let actual = prepared.price(spot);
                let expected = bs2002_call_reference(spot, strike, years, rate, carry, vol);
                let tolerance = spot.max(strike) * 1e-13;
                assert!(
                    (actual - expected).abs() <= tolerance,
                    "strike={strike} spot={spot} years={years} div={dividend}: actual={actual} expected={expected} diff={}",
                    (actual - expected).abs()
                );
            }
        }
    }
}
