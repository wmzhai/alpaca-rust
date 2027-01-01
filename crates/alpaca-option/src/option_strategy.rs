use crate::contract;
use crate::error::{OptionError, OptionResult};
use crate::numeric;
use crate::pricing;
use crate::rate::{self, RiskFreeRatePoint};
use crate::snapshot;
use crate::types::{
    Greeks, OptionContract, OptionPosition, OptionRight, OptionStrategyCurvePoint,
    OptionStrategyInput, StrategyBreakEvenInput, StrategyBreakEvenSideInput, StrategyPnlInput,
    StrategyPnlPeak, StrategyPnlPeakSearchInput, StrategyPositionTotals,
};
use alpaca_time::clock;
use alpaca_time::expiration;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use ts_rs::TS;

const CONTRACT_MULTIPLIER: f64 = 100.0;

#[derive(Clone, Debug, PartialEq)]
struct PreparedRateCurve(Arc<[RiskFreeRatePoint]>);

#[derive(Clone, Debug)]
struct CachedValuationLeg {
    qty: f64,
    strike: f64,
    years: f64,
    volatility: f64,
    option_right: OptionRight,
    contract: String,
    model: crate::math::american::PreparedDefaultModel,
}

impl CachedValuationLeg {
    fn matches_position(&self, position: &OptionPosition) -> bool {
        let volatility_matches = self.years <= 0.0
            || same_bits(self.volatility, position.snapshot.implied_volatility);
        self.contract == position.contract
            && self.qty == f64::from(position.qty)
            && position.option_right.as_ref() == Some(&self.option_right)
            && same_bits(self.strike, position.strike)
            && same_bits(self.years, position.valuation_years)
            && volatility_matches
    }
}

fn same_bits(left: f64, right: Option<f64>) -> bool {
    right.is_some_and(|value| value.to_bits() == left.to_bits())
}

#[derive(Clone, Debug, Default)]
struct ValuationCache {
    ready: bool,
    /// `false` means the cache is the pricing source, even if `positions` is empty.
    /// `true` means the cache must still match the current positions.
    follows_positions: bool,
    legs: Vec<CachedValuationLeg>,
}

/// Skipped by `PartialEq`, serde, and ts-rs. Rebuilt by `prepare` and `use_rate_curve`.
#[derive(Clone, Debug)]
struct EqSkip<T>(T);

impl<T> PartialEq for EqSkip<T> {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl<T: Default> Default for EqSkip<T> {
    fn default() -> Self {
        Self(T::default())
    }
}

/// One already-parsed leg for [`OptionStrategy::prepare_valuation`].
#[derive(Clone, Debug)]
pub struct ValuationLeg {
    pub qty: f64,
    pub strike: f64,
    pub years: f64,
    pub volatility: f64,
    pub option_right: OptionRight,
}

impl Default for PreparedRateCurve {
    fn default() -> Self {
        Self(rate::active_curve())
    }
}

impl std::ops::Deref for PreparedRateCurve {
    type Target = [RiskFreeRatePoint];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

mod decimal_number_contract {
    pub use alpaca_core::decimal::number_contract::deserialize;
    pub use alpaca_core::decimal::number_contract::serialize_decimal as serialize;
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct OptionStrategy {
    #[serde(default)]
    #[ts(type = "Array<import('@alpaca/option').OptionPosition>")]
    pub positions: Vec<OptionPosition>,
    pub qty: i32,
    pub underlying_price: f64,
    #[serde(default)]
    #[ts(type = "import('@alpaca/option').Greeks")]
    pub greeks: Greeks,
    #[serde(with = "decimal_number_contract")]
    #[ts(type = "number")]
    pub cost: Decimal,
    #[serde(with = "decimal_number_contract")]
    #[ts(type = "number")]
    pub value: Decimal,
    #[serde(with = "decimal_number_contract")]
    #[ts(type = "number")]
    pub pnl: Decimal,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alpaca_core::decimal::number_contract::option_decimal"
    )]
    #[ts(optional, type = "number")]
    pub cashflow: Option<Decimal>,
    #[serde(default)]
    pub stock_qty: i32,
    #[serde(default, with = "decimal_number_contract")]
    #[ts(type = "number")]
    pub stock_cashflow: Decimal,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alpaca_core::decimal::number_contract::option_decimal"
    )]
    #[ts(optional, type = "number")]
    pub spread: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub spread_rate: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alpaca_core::decimal::number_contract::option_decimal"
    )]
    #[ts(optional, type = "number")]
    pub max_profit: Option<Decimal>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alpaca_core::decimal::number_contract::option_decimal"
    )]
    #[ts(optional, type = "number")]
    pub max_loss: Option<Decimal>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alpaca_core::decimal::number_contract::option_decimal"
    )]
    #[ts(optional, type = "number")]
    pub buying_power: Option<Decimal>,
    #[serde(default)]
    pub break_even_points: Vec<f64>,
    #[serde(default)]
    pub realtime_break_even_points: Vec<f64>,
    #[serde(default)]
    pub break_even_low_open: bool,
    #[serde(default)]
    pub break_even_high_open: bool,
    #[serde(default)]
    pub break_even_low_distance_percent: f64,
    #[serde(default)]
    pub break_even_high_distance_percent: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alpaca_core::decimal::number_contract::option_decimal"
    )]
    #[ts(optional, type = "number")]
    pub break_even_width: Option<Decimal>,
    #[serde(default)]
    pub break_even_width_percent: f64,
    #[serde(default)]
    pub realtime_break_even_low_open: bool,
    #[serde(default)]
    pub realtime_break_even_high_open: bool,
    #[serde(default)]
    pub realtime_break_even_low_distance_percent: f64,
    #[serde(default)]
    pub realtime_break_even_high_distance_percent: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alpaca_core::decimal::number_contract::option_decimal"
    )]
    #[ts(optional, type = "number")]
    pub realtime_break_even_width: Option<Decimal>,
    #[serde(default)]
    pub realtime_break_even_width_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub realtime_max_profit_price: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alpaca_core::decimal::number_contract::option_decimal"
    )]
    #[ts(optional, type = "number")]
    pub realtime_max_profit: Option<Decimal>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alpaca_core::decimal::number_contract::option_decimal"
    )]
    #[ts(optional, type = "number")]
    pub realtime_max_profit_unit_value: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pnl_at_expire: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub short_expire_delta: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub short_expiration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub long_expiration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub short_dte: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub long_dte: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub win_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub theta_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub theta_total: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rank: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub url: Option<String>,
    #[serde(skip)]
    #[ts(skip)]
    entry_cost: f64,
    #[serde(skip)]
    #[ts(skip)]
    dividend_yield: f64,
    #[serde(skip)]
    #[ts(skip)]
    rate_curve: PreparedRateCurve,
    #[serde(skip)]
    #[ts(skip)]
    valuation: EqSkip<ValuationCache>,
}

fn ensure_finite(code: &'static str, name: &str, value: f64) -> OptionResult<()> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(OptionError::new(
            code,
            format!("{name} must be finite: {value}"),
        ))
    }
}

fn ensure_positive(code: &'static str, name: &str, value: f64) -> OptionResult<()> {
    ensure_finite(code, name, value)?;
    if value > 0.0 {
        Ok(())
    } else {
        Err(OptionError::new(
            code,
            format!("{name} must be greater than zero: {value}"),
        ))
    }
}

impl OptionStrategy {
    fn position_contract(position: &OptionPosition) -> OptionResult<OptionContract> {
        contract::parse_occ_symbol(position.occ_symbol()).ok_or_else(|| {
            OptionError::new(
                "invalid_occ_symbol",
                format!("invalid occ symbol: {}", position.occ_symbol()),
            )
        })
    }

    fn validate_position(position: &OptionPosition, contract: &OptionContract) -> OptionResult<()> {
        ensure_positive(
            "invalid_strategy_payoff_input",
            "contract.strike",
            contract.strike,
        )?;
        if position.qty == 0 {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                "quantity must not be zero",
            ));
        }
        ensure_finite(
            "invalid_strategy_payoff_input",
            "avg_cost",
            position.avg_cost(),
        )?;
        if let Some(implied_volatility) = position
            .snapshot_ref()
            .and_then(|snapshot| snapshot.implied_volatility)
        {
            ensure_finite(
                "invalid_strategy_payoff_input",
                "implied_volatility",
                implied_volatility,
            )?;
        }
        if let Some(snapshot) = position.snapshot_ref() {
            ensure_finite(
                "invalid_strategy_payoff_input",
                "mark_price",
                snapshot.price(),
            )?;
            ensure_finite(
                "invalid_strategy_payoff_input",
                "reference_underlying_price",
                snapshot.underlying_price(),
            )?;
        }
        Ok(())
    }

    fn valuation_years(expiration_date: &str, evaluation_time: &str) -> OptionResult<f64> {
        expiration::close(expiration_date).map_err(|error| {
            OptionError::new(
                "invalid_strategy_payoff_input",
                format!("invalid expiration context for {expiration_date}: {error}"),
            )
        })?;
        Ok(expiration::years(
            expiration_date,
            Some(evaluation_time),
            None,
        ))
    }

    fn validate_strategy_qty(qty: i32) -> OptionResult<i32> {
        if qty > 0 {
            Ok(qty)
        } else {
            Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!("qty must be greater than zero: {qty}"),
            ))
        }
    }

    fn entry_cost_from_positions(
        positions: &[OptionPosition],
        qty: i32,
        entry_cost: Option<f64>,
    ) -> OptionResult<f64> {
        if let Some(entry_cost) = entry_cost {
            ensure_finite("invalid_strategy_payoff_input", "entry_cost", entry_cost)?;
            return Ok(entry_cost);
        }

        let mut total = 0.0;
        for position in positions {
            total += position.avg_cost() * f64::from(position.qty) * CONTRACT_MULTIPLIER;
        }
        Ok(total * f64::from(qty))
    }

    fn prepare_context(
        positions: &[OptionPosition],
        qty: i32,
        evaluation_time: &str,
        entry_cost: Option<f64>,
        dividend_yield: Option<f64>,
    ) -> OptionResult<(Vec<OptionPosition>, f64, f64)> {
        let dividend_yield = dividend_yield.unwrap_or(0.0);
        ensure_finite(
            "invalid_strategy_payoff_input",
            "dividend_yield",
            dividend_yield,
        )?;

        clock::parse_timestamp(evaluation_time).map_err(|error| {
            OptionError::new(
                "invalid_strategy_payoff_input",
                format!("invalid evaluation_time: {error}"),
            )
        })?;

        let qty = Self::validate_strategy_qty(qty)?;
        let entry_cost = Self::entry_cost_from_positions(positions, qty, entry_cost)?;
        let mut prepared = Vec::with_capacity(positions.len());
        for position in positions {
            let contract = Self::position_contract(position)?;
            Self::validate_position(position, &contract)?;
            let years = Self::valuation_years(&contract.expiration_date, evaluation_time)?;
            if years > 0.0 {
                let implied_volatility = position
                    .snapshot_ref()
                    .and_then(|snapshot| snapshot.implied_volatility)
                    .ok_or_else(|| {
                        OptionError::new(
                            "invalid_strategy_payoff_input",
                            format!(
                                "implied_volatility is required before expiration: {}",
                                position.occ_symbol()
                            ),
                        )
                    })?;
                ensure_positive(
                    "invalid_strategy_payoff_input",
                    "implied_volatility",
                    implied_volatility,
                )?;
            }

            let mut prepared_position = position.clone();
            prepared_position.option_right = Some(contract.option_right);
            prepared_position.strike = Some(contract.strike);
            prepared_position.valuation_years = Some(years);
            prepared.push(prepared_position);
        }

        Ok((prepared, entry_cost, dividend_yield))
    }

    fn prepared_option_right(position: &OptionPosition) -> OptionResult<OptionRight> {
        position.option_right.clone().ok_or_else(|| {
            OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "option_right is required on prepared position: {}",
                    position.occ_symbol()
                ),
            )
        })
    }

    fn prepared_strike(position: &OptionPosition) -> OptionResult<f64> {
        position.strike.ok_or_else(|| {
            OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "strike is required on prepared position: {}",
                    position.occ_symbol()
                ),
            )
        })
    }

    fn prepared_years(position: &OptionPosition) -> OptionResult<f64> {
        position.valuation_years.ok_or_else(|| {
            OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "valuation_years is required on prepared position: {}",
                    position.occ_symbol()
                ),
            )
        })
    }

    fn prepared_implied_volatility(position: &OptionPosition) -> OptionResult<f64> {
        position
            .snapshot_ref()
            .and_then(|snapshot| snapshot.implied_volatility)
            .ok_or_else(|| {
                OptionError::new(
                    "invalid_strategy_payoff_input",
                    format!(
                        "implied_volatility is required before expiration: {}",
                        position.occ_symbol()
                    ),
                )
            })
    }

    fn mark_value_prepared(
        positions: &[OptionPosition],
        underlying_price: f64,
        dividend_yield: f64,
        rate_curve: &[RiskFreeRatePoint],
    ) -> OptionResult<f64> {
        ensure_finite(
            "invalid_strategy_payoff_input",
            "underlying_price",
            underlying_price,
        )?;
        if underlying_price < 0.0 {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!("underlying_price must be non-negative: {underlying_price}"),
            ));
        }
        let mut total = 0.0;
        for position in positions {
            let option_right = Self::prepared_option_right(position)?;
            let strike = Self::prepared_strike(position)?;
            let years = Self::prepared_years(position)?;
            let option_value = if years <= 0.0 {
                pricing::intrinsic_value(underlying_price, strike, option_right.as_str())?
            } else {
                pricing::price_default(&crate::BlackScholesInput {
                    spot: underlying_price,
                    strike,
                    years,
                    rate: rate::rate_on_curve(rate_curve, years),
                    dividend_yield,
                    volatility: Self::prepared_implied_volatility(position)?,
                    option_right,
                })?
            };
            total += option_value * f64::from(position.qty) * CONTRACT_MULTIPLIER;
        }
        Ok(total)
    }

    fn expiry_intrinsic_greeks(
        underlying_price: f64,
        strike: f64,
        option_right: &OptionRight,
    ) -> Greeks {
        let delta = match option_right {
            OptionRight::Call if underlying_price >= strike => 1.0,
            OptionRight::Call => 0.0,
            OptionRight::Put if underlying_price < strike => -1.0,
            OptionRight::Put => 0.0,
        };

        Greeks {
            delta,
            ..Default::default()
        }
    }

    fn greeks_prepared(
        positions: &[OptionPosition],
        underlying_price: f64,
        dividend_yield: f64,
        rate_curve: &[RiskFreeRatePoint],
    ) -> OptionResult<Greeks> {
        ensure_positive(
            "invalid_strategy_payoff_input",
            "underlying_price",
            underlying_price,
        )?;
        let mut total = Greeks::default();
        for position in positions {
            let option_right = Self::prepared_option_right(position)?;
            let strike = Self::prepared_strike(position)?;
            let years = Self::prepared_years(position)?;
            let greeks = if years <= 0.0 {
                Self::expiry_intrinsic_greeks(underlying_price, strike, &option_right)
            } else {
                pricing::greeks_default(&crate::BlackScholesInput {
                    spot: underlying_price,
                    strike,
                    years,
                    rate: rate::rate_on_curve(rate_curve, years),
                    dividend_yield,
                    volatility: Self::prepared_implied_volatility(position)?,
                    option_right,
                })?
            };

            let quantity = f64::from(position.qty);
            total.delta += greeks.delta * quantity * CONTRACT_MULTIPLIER;
            total.gamma += greeks.gamma * quantity * CONTRACT_MULTIPLIER;
            total.vega += greeks.vega * quantity * CONTRACT_MULTIPLIER;
            total.theta += greeks.theta * quantity * CONTRACT_MULTIPLIER;
            total.rho += greeks.rho * quantity * CONTRACT_MULTIPLIER;
        }

        Ok(total)
    }

    fn position_totals_for(positions: &[OptionPosition], qty: i32) -> StrategyPositionTotals {
        let quantity = Decimal::from(qty);
        let quantity_abs = Decimal::from(qty.unsigned_abs());
        let mut value = Decimal::ZERO;
        let mut cost = Decimal::ZERO;
        let mut spread = Decimal::ZERO;

        for position in positions {
            value += position.value();
            cost += position.cost();

            let spread_per_contract =
                alpaca_core::decimal::from_f64(snapshot::spread(&position.snapshot), 2);
            spread += spread_per_contract
                * Decimal::from(position.qty.unsigned_abs())
                * Decimal::from(100);
        }

        value *= quantity;
        cost *= quantity;
        spread *= quantity_abs;

        let cost_f64 = cost.to_f64().unwrap_or(0.0);
        let spread_rate = if cost_f64.abs() > 1e-10 {
            let spread_f64 = spread.to_f64().unwrap_or(0.0);
            Some(spread_f64 / cost_f64.abs())
        } else {
            None
        };

        StrategyPositionTotals {
            value,
            cost,
            spread,
            spread_rate,
        }
    }

    fn validate_break_even_params(
        lower_bound: f64,
        upper_bound: f64,
        scan_step: Option<f64>,
        tolerance: Option<f64>,
        max_iterations: Option<usize>,
    ) -> OptionResult<(f64, f64, usize)> {
        ensure_finite("invalid_strategy_payoff_input", "lower_bound", lower_bound)?;
        ensure_finite("invalid_strategy_payoff_input", "upper_bound", upper_bound)?;
        if lower_bound >= upper_bound {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "lower_bound must be less than upper_bound: {lower_bound} >= {upper_bound}"
                ),
            ));
        }

        let tolerance = tolerance.unwrap_or(1e-9);
        ensure_positive("invalid_strategy_payoff_input", "tolerance", tolerance)?;
        let scan_step = scan_step.unwrap_or(1.0);
        ensure_positive("invalid_strategy_payoff_input", "scan_step", scan_step)?;
        let max_iterations = max_iterations.unwrap_or(100);
        if max_iterations == 0 {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                "max_iterations must be greater than zero",
            ));
        }

        Ok((tolerance, scan_step, max_iterations))
    }

    fn validate_break_even_bracket_params(
        lower_bound: f64,
        upper_bound: f64,
        tolerance: Option<f64>,
        max_iterations: Option<usize>,
    ) -> OptionResult<(f64, usize)> {
        ensure_finite("invalid_strategy_payoff_input", "lower_bound", lower_bound)?;
        ensure_finite("invalid_strategy_payoff_input", "upper_bound", upper_bound)?;
        if lower_bound >= upper_bound {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "lower_bound must be less than upper_bound: {lower_bound} >= {upper_bound}"
                ),
            ));
        }

        let tolerance = tolerance.unwrap_or(1e-9);
        ensure_positive("invalid_strategy_payoff_input", "tolerance", tolerance)?;
        let max_iterations = max_iterations.unwrap_or(100);
        if max_iterations == 0 {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                "max_iterations must be greater than zero",
            ));
        }

        Ok((tolerance, max_iterations))
    }

    pub fn expiration_time(positions: &[OptionPosition]) -> OptionResult<String> {
        let mut expiration_dates = Vec::with_capacity(positions.len());
        for position in positions {
            let contract = Self::position_contract(position)?;
            if !contract.expiration_date.trim().is_empty() {
                expiration_dates.push(contract.expiration_date);
            }
        }
        let expiration_date = expiration_dates
            .iter()
            .map(String::as_str)
            .min()
            .ok_or_else(|| {
                OptionError::new(
                    "invalid_strategy_payoff_input",
                    "at least one position with expiration_date is required",
                )
            })?;

        expiration::close(expiration_date).map_err(|error| {
            OptionError::new(
                "invalid_strategy_payoff_input",
                format!("invalid expiration context for {expiration_date}: {error}"),
            )
        })
    }

    /// Replace the curve copied at `prepare`. Later active-curve installs do not affect it.
    pub fn use_rate_curve(&mut self, curve: &[RiskFreeRatePoint]) -> OptionResult<()> {
        validate_rate_curve(curve)?;
        let next_curve = PreparedRateCurve(Arc::<[RiskFreeRatePoint]>::from(curve));
        let next_valuation = if !self.valuation.0.ready {
            ValuationCache::default()
        } else if !self.valuation.0.follows_positions {
            self.build_valuation_cache_from_legs(&next_curve)?
        } else {
            self.build_valuation_cache_from_positions(&next_curve)?
        };
        self.rate_curve = next_curve;
        self.valuation = EqSkip(next_valuation);
        Ok(())
    }

    pub fn from_input(input: &OptionStrategyInput) -> OptionResult<Self> {
        let evaluation_time = input
            .evaluation_time
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .map(Ok)
            .unwrap_or_else(|| Self::expiration_time(&input.positions))?;

        Self::prepare(
            &input.positions,
            input.qty,
            &evaluation_time,
            input.entry_cost,
            input.dividend_yield,
        )
    }

    pub fn prepare(
        positions: &[OptionPosition],
        qty: i32,
        evaluation_time: &str,
        entry_cost: Option<f64>,
        dividend_yield: Option<f64>,
    ) -> OptionResult<Self> {
        let (prepared, entry_cost, dividend_yield) =
            Self::prepare_context(positions, qty, evaluation_time, entry_cost, dividend_yield)?;
        let mut strategy = Self {
            positions: prepared,
            qty,
            underlying_price: 0.0,
            greeks: Greeks::default(),
            cost: alpaca_core::decimal::from_f64(entry_cost, 2),
            value: Decimal::ZERO,
            pnl: Decimal::ZERO,
            cashflow: None,
            stock_qty: 0,
            stock_cashflow: Decimal::ZERO,
            spread: None,
            spread_rate: None,
            max_profit: None,
            max_loss: None,
            buying_power: None,
            break_even_points: Vec::new(),
            realtime_break_even_points: Vec::new(),
            break_even_low_open: false,
            break_even_high_open: false,
            break_even_low_distance_percent: 0.0,
            break_even_high_distance_percent: 0.0,
            break_even_width: None,
            break_even_width_percent: 0.0,
            realtime_break_even_low_open: false,
            realtime_break_even_high_open: false,
            realtime_break_even_low_distance_percent: 0.0,
            realtime_break_even_high_distance_percent: 0.0,
            realtime_break_even_width: None,
            realtime_break_even_width_percent: 0.0,
            realtime_max_profit_price: None,
            realtime_max_profit: None,
            realtime_max_profit_unit_value: None,
            pnl_at_expire: None,
            short_expire_delta: None,
            short_expiration: None,
            long_expiration: None,
            short_dte: None,
            long_dte: None,
            win_rate: None,
            theta_rate: None,
            theta_total: None,
            score: None,
            rank: None,
            url: None,
            entry_cost,
            dividend_yield,
            rate_curve: PreparedRateCurve(rate::active_curve()),
            valuation: EqSkip::default(),
        };
        strategy.valuation =
            EqSkip(strategy.build_valuation_cache_from_positions(&strategy.rate_curve)?);
        strategy.calculate_value();
        strategy.calculate_spread();
        strategy.calculate_pnl();
        Ok(strategy)
    }

    pub fn pnl_at(&self, underlying_price: f64) -> OptionResult<f64> {
        Ok(self.mark_value_at(underlying_price)?
            - self.effective_entry_cost().to_f64().unwrap_or(0.0))
    }

    pub fn mark_value_at(&self, underlying_price: f64) -> OptionResult<f64> {
        let option_value = if self.valuation_cache_current() {
            self.cached_option_value(underlying_price)?
        } else {
            Self::mark_value_prepared(
                &self.positions,
                underlying_price,
                self.dividend_yield,
                &self.rate_curve,
            )?
        };
        Ok(option_value * f64::from(self.qty) + self.stock_value_at_f64(underlying_price))
    }

    /// Model delta at `underlying_price`, including strategy quantity and stock.
    pub fn delta_at(&self, underlying_price: f64) -> OptionResult<f64> {
        let mut delta = if self.valuation_cache_current() {
            self.cached_option_delta(underlying_price)?
        } else {
            Self::finite_difference_delta(
                &self.positions,
                underlying_price,
                self.dividend_yield,
                &self.rate_curve,
            )?
        };
        delta *= f64::from(self.qty);
        delta += f64::from(self.stock_qty);
        Ok(delta)
    }

    /// PnL and model delta from one three-price finite difference per live leg.
    pub fn pnl_and_delta_at(&self, underlying_price: f64) -> OptionResult<(f64, f64)> {
        if !self.valuation_cache_current() {
            let (option_value, option_delta) = Self::finite_difference_price_and_delta(
                &self.positions,
                underlying_price,
                self.dividend_yield,
                &self.rate_curve,
            )?;
            let mark =
                option_value * f64::from(self.qty) + self.stock_value_at_f64(underlying_price);
            let pnl = mark - self.effective_entry_cost().to_f64().unwrap_or(0.0);
            let delta = option_delta * f64::from(self.qty) + f64::from(self.stock_qty);
            return Ok((pnl, delta));
        }
        let (option_value, option_delta) = self.cached_option_price_and_delta(underlying_price)?;
        let mark = option_value * f64::from(self.qty) + self.stock_value_at_f64(underlying_price);
        let pnl = mark - self.effective_entry_cost().to_f64().unwrap_or(0.0);
        let delta = option_delta * f64::from(self.qty) + f64::from(self.stock_qty);
        Ok((pnl, delta))
    }

    /// Build a pricing-only strategy from parsed legs and a shared curve.
    ///
    /// Skips snapshot clones, OCC parsing, the process-wide curve lock, and the
    /// quote value / spread / pnl rollup. `positions` stays empty; mark and delta
    /// read the leg cache.
    pub fn prepare_valuation(
        legs: &[ValuationLeg],
        qty: i32,
        entry_cost: f64,
        dividend_yield: f64,
        rate_curve: Arc<[RiskFreeRatePoint]>,
    ) -> OptionResult<Self> {
        let qty = Self::validate_strategy_qty(qty)?;
        ensure_finite("invalid_strategy_payoff_input", "entry_cost", entry_cost)?;
        ensure_finite(
            "invalid_strategy_payoff_input",
            "dividend_yield",
            dividend_yield,
        )?;
        validate_rate_curve(&rate_curve)?;
        let mut strategy = Self {
            positions: Vec::new(),
            qty,
            underlying_price: 0.0,
            greeks: Greeks::default(),
            cost: alpaca_core::decimal::from_f64(entry_cost, 2),
            value: Decimal::ZERO,
            pnl: Decimal::ZERO,
            cashflow: None,
            stock_qty: 0,
            stock_cashflow: Decimal::ZERO,
            spread: None,
            spread_rate: None,
            max_profit: None,
            max_loss: None,
            buying_power: None,
            break_even_points: Vec::new(),
            realtime_break_even_points: Vec::new(),
            break_even_low_open: false,
            break_even_high_open: false,
            break_even_low_distance_percent: 0.0,
            break_even_high_distance_percent: 0.0,
            break_even_width: None,
            break_even_width_percent: 0.0,
            realtime_break_even_low_open: false,
            realtime_break_even_high_open: false,
            realtime_break_even_low_distance_percent: 0.0,
            realtime_break_even_high_distance_percent: 0.0,
            realtime_break_even_width: None,
            realtime_break_even_width_percent: 0.0,
            realtime_max_profit_price: None,
            realtime_max_profit: None,
            realtime_max_profit_unit_value: None,
            pnl_at_expire: None,
            short_expire_delta: None,
            short_expiration: None,
            long_expiration: None,
            short_dte: None,
            long_dte: None,
            win_rate: None,
            theta_rate: None,
            theta_total: None,
            score: None,
            rank: None,
            url: None,
            entry_cost,
            dividend_yield,
            rate_curve: PreparedRateCurve(rate_curve),
            valuation: EqSkip::default(),
        };
        let mut cached = Vec::with_capacity(legs.len());
        for leg in legs {
            ensure_finite("invalid_strategy_payoff_input", "leg.qty", leg.qty)?;
            if leg.qty == 0.0 {
                return Err(OptionError::new(
                    "invalid_strategy_payoff_input",
                    "quantity must not be zero",
                ));
            }
            cached.push(Self::cached_leg(
                leg.qty,
                leg.strike,
                leg.years,
                leg.volatility,
                leg.option_right.clone(),
                dividend_yield,
                &strategy.rate_curve,
                "",
            )?);
        }
        strategy.valuation = EqSkip(ValuationCache {
            ready: true,
            follows_positions: false,
            legs: cached,
        });
        Ok(strategy)
    }

    fn cached_leg(
        qty: f64,
        strike: f64,
        years: f64,
        volatility: f64,
        option_right: OptionRight,
        dividend_yield: f64,
        rate_curve: &[RiskFreeRatePoint],
        contract: &str,
    ) -> OptionResult<CachedValuationLeg> {
        ensure_finite("invalid_strategy_payoff_input", "years", years)?;
        ensure_positive("invalid_strategy_payoff_input", "contract.strike", strike)?;
        let volatility = if years <= 0.0 { 0.0 } else { volatility };
        if years > 0.0 {
            ensure_positive(
                "invalid_strategy_payoff_input",
                "implied_volatility",
                volatility,
            )?;
        }
        let rate = if years <= 0.0 {
            0.0
        } else {
            rate::rate_on_curve(rate_curve, years)
        };
        Ok(CachedValuationLeg {
            qty,
            strike,
            years,
            volatility,
            option_right: option_right.clone(),
            contract: contract.to_string(),
            model: crate::math::american::PreparedDefaultModel::prepare(
                strike,
                years,
                rate,
                dividend_yield,
                volatility,
                option_right,
            )?,
        })
    }

    fn build_valuation_cache_from_legs(
        &self,
        rate_curve: &[RiskFreeRatePoint],
    ) -> OptionResult<ValuationCache> {
        let mut legs = Vec::with_capacity(self.valuation.0.legs.len());
        for leg in &self.valuation.0.legs {
            legs.push(Self::cached_leg(
                leg.qty,
                leg.strike,
                leg.years,
                leg.volatility,
                leg.option_right.clone(),
                self.dividend_yield,
                rate_curve,
                &leg.contract,
            )?);
        }
        Ok(ValuationCache {
            ready: true,
            follows_positions: false,
            legs,
        })
    }

    fn build_valuation_cache_from_positions(
        &self,
        rate_curve: &[RiskFreeRatePoint],
    ) -> OptionResult<ValuationCache> {
        if self.positions.is_empty() {
            return Ok(ValuationCache::default());
        }
        let mut legs = Vec::with_capacity(self.positions.len());
        for position in &self.positions {
            let option_right = Self::prepared_option_right(position)?;
            let strike = Self::prepared_strike(position)?;
            let years = Self::prepared_years(position)?;
            let volatility = if years <= 0.0 {
                0.0
            } else {
                Self::prepared_implied_volatility(position)?
            };
            legs.push(Self::cached_leg(
                f64::from(position.qty),
                strike,
                years,
                volatility,
                option_right,
                self.dividend_yield,
                rate_curve,
                &position.contract,
            )?);
        }
        Ok(ValuationCache {
            ready: true,
            follows_positions: true,
            legs,
        })
    }

    fn valuation_cache_current(&self) -> bool {
        let cache = &self.valuation.0;
        if !cache.ready {
            return false;
        }
        if !cache.follows_positions {
            return true;
        }
        cache.legs.len() == self.positions.len()
            && cache
                .legs
                .iter()
                .zip(&self.positions)
                .all(|(leg, position)| leg.matches_position(position))
    }

    fn finite_difference_delta(
        positions: &[OptionPosition],
        underlying_price: f64,
        dividend_yield: f64,
        rate_curve: &[RiskFreeRatePoint],
    ) -> OptionResult<f64> {
        Self::finite_difference_eval(
            positions,
            underlying_price,
            dividend_yield,
            rate_curve,
            false,
        )
        .map(|(_, delta)| delta)
    }

    fn finite_difference_price_and_delta(
        positions: &[OptionPosition],
        underlying_price: f64,
        dividend_yield: f64,
        rate_curve: &[RiskFreeRatePoint],
    ) -> OptionResult<(f64, f64)> {
        Self::finite_difference_eval(
            positions,
            underlying_price,
            dividend_yield,
            rate_curve,
            true,
        )
    }

    fn finite_difference_eval(
        positions: &[OptionPosition],
        underlying_price: f64,
        dividend_yield: f64,
        rate_curve: &[RiskFreeRatePoint],
        include_value: bool,
    ) -> OptionResult<(f64, f64)> {
        ensure_positive(
            "invalid_strategy_payoff_input",
            "underlying_price",
            underlying_price,
        )?;
        let step = 0.01;
        let mut value = 0.0;
        let mut delta = 0.0;
        for position in positions {
            let option_right = Self::prepared_option_right(position)?;
            let strike = Self::prepared_strike(position)?;
            let years = Self::prepared_years(position)?;
            let quantity = f64::from(position.qty) * CONTRACT_MULTIPLIER;
            if years <= 0.0 {
                if include_value {
                    let price =
                        pricing::intrinsic_value(underlying_price, strike, option_right.as_str())?;
                    value += price * quantity;
                }
                let leg_delta = match option_right {
                    OptionRight::Call if underlying_price >= strike => 1.0,
                    OptionRight::Call => 0.0,
                    OptionRight::Put if underlying_price < strike => -1.0,
                    OptionRight::Put => 0.0,
                };
                delta += leg_delta * quantity;
                continue;
            }
            let volatility = Self::prepared_implied_volatility(position)?;
            let rate = rate::rate_on_curve(rate_curve, years);
            let input = crate::BlackScholesInput {
                spot: underlying_price,
                strike,
                years,
                rate,
                dividend_yield,
                volatility,
                option_right,
            };
            if include_value {
                value += pricing::price_default(&input)? * quantity;
            }
            let up = pricing::price_default(&crate::BlackScholesInput {
                spot: underlying_price + step,
                ..input.clone()
            })?;
            let down = pricing::price_default(&crate::BlackScholesInput {
                spot: underlying_price - step,
                ..input
            })?;
            delta += ((up - down) / (2.0 * step)) * quantity;
        }
        Ok((value, delta))
    }

    fn cached_option_value(&self, underlying_price: f64) -> OptionResult<f64> {
        ensure_finite(
            "invalid_strategy_payoff_input",
            "underlying_price",
            underlying_price,
        )?;
        if underlying_price < 0.0 {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!("underlying_price must be non-negative: {underlying_price}"),
            ));
        }
        let mut total = 0.0;
        for leg in &self.valuation.0.legs {
            total += leg.model.price(underlying_price)? * leg.qty * CONTRACT_MULTIPLIER;
        }
        Ok(total)
    }

    fn cached_option_delta(&self, underlying_price: f64) -> OptionResult<f64> {
        ensure_positive(
            "invalid_strategy_payoff_input",
            "underlying_price",
            underlying_price,
        )?;
        let mut total = 0.0;
        for leg in &self.valuation.0.legs {
            total += leg.model.delta(underlying_price)? * leg.qty * CONTRACT_MULTIPLIER;
        }
        Ok(total)
    }

    fn cached_option_price_and_delta(&self, underlying_price: f64) -> OptionResult<(f64, f64)> {
        ensure_positive(
            "invalid_strategy_payoff_input",
            "underlying_price",
            underlying_price,
        )?;
        let mut value = 0.0;
        let mut delta = 0.0;
        for leg in &self.valuation.0.legs {
            let (leg_price, leg_delta) = leg.model.price_and_delta(underlying_price)?;
            let quantity = leg.qty * CONTRACT_MULTIPLIER;
            value += leg_price * quantity;
            delta += leg_delta * quantity;
        }
        Ok((value, delta))
    }

    pub fn positions(&self) -> &[OptionPosition] {
        &self.positions
    }

    pub fn qty_or_one(&self) -> i32 {
        self.qty.max(1)
    }

    pub fn underlying_price_f64(&self) -> Option<f64> {
        (self.underlying_price.is_finite() && self.underlying_price > 0.0)
            .then_some(self.underlying_price)
    }

    fn effective_entry_cost(&self) -> Decimal {
        self.cashflow
            .map(|cashflow| -cashflow)
            .unwrap_or(self.cost - self.stock_cashflow)
    }

    fn sync_entry_cost_from_state(&mut self) {
        self.entry_cost = self.effective_entry_cost().to_f64().unwrap_or(0.0);
    }

    fn stock_value_at_f64(&self, underlying_price: f64) -> f64 {
        if underlying_price.is_finite() {
            f64::from(self.stock_qty) * underlying_price
        } else {
            0.0
        }
    }

    fn stock_value_at_current_price(&self) -> Decimal {
        if self.underlying_price.is_finite() {
            alpaca_core::decimal::from_f64(self.stock_value_at_f64(self.underlying_price), 2)
        } else {
            Decimal::ZERO
        }
    }

    pub fn calculate_position_totals(&mut self) -> StrategyPositionTotals {
        let totals = self.position_totals();
        self.value = totals.value + self.stock_value_at_current_price();
        self.cost = totals.cost;
        self.entry_cost = totals.cost.to_f64().unwrap_or(0.0);
        self.spread = Some(totals.spread);
        self.spread_rate = totals.spread_rate;
        self.pnl = self.value - self.cost;
        totals
    }

    pub fn calculate_cost_from_positions(&mut self) -> Decimal {
        let totals = self.position_totals();
        self.cost = totals.cost;
        self.entry_cost = totals.cost.to_f64().unwrap_or(0.0);
        self.cost
    }

    pub fn calculate_value(&mut self) -> Decimal {
        self.value = self.position_totals().value + self.stock_value_at_current_price();
        self.value
    }

    pub fn calculate_pnl(&mut self) -> Decimal {
        self.sync_entry_cost_from_state();
        self.pnl = self.value - self.effective_entry_cost();
        self.pnl
    }

    pub fn calculate_spread(&mut self) -> Option<Decimal> {
        let totals = self.position_totals();
        self.spread = Some(totals.spread);
        self.spread_rate = totals.spread_rate;
        self.spread
    }

    pub fn calculate_greeks(&mut self) -> OptionResult<Greeks> {
        if self.underlying_price > 0.0 {
            self.greeks = self.greeks_at(self.underlying_price)?;
        } else {
            self.greeks = if self.positions.is_empty() {
                Greeks::default()
            } else {
                Self::aggregate_snapshot_greeks(&self.positions, self.qty)?
            };
            self.greeks.delta += f64::from(self.stock_qty);
        }
        Ok(self.greeks.clone())
    }

    pub fn calculate_expire_pnl(&mut self) -> OptionResult<Option<f64>> {
        self.sync_entry_cost_from_state();
        if self.underlying_price <= 0.0 {
            self.pnl_at_expire = None;
            return Ok(None);
        }
        let pnl = self.pnl_at(self.underlying_price)?;
        self.pnl_at_expire = Some(pnl);
        Ok(self.pnl_at_expire)
    }

    pub fn calculate_short_expire_delta(&mut self) -> OptionResult<Option<f64>> {
        if self.underlying_price <= 0.0 {
            self.short_expire_delta = None;
            return Ok(None);
        }
        let mut delta = 0.0;
        for position in &self.positions {
            if position.qty >= 0 {
                continue;
            }
            let option_right = Self::prepared_option_right(position)?;
            let strike = Self::prepared_strike(position)?;
            let greeks =
                Self::expiry_intrinsic_greeks(self.underlying_price, strike, &option_right);
            delta +=
                greeks.delta * f64::from(position.qty) * CONTRACT_MULTIPLIER * f64::from(self.qty);
        }
        self.short_expire_delta = Some(delta);
        Ok(self.short_expire_delta)
    }

    pub fn calculate_break_even_points(
        &mut self,
        lower_bound: f64,
        upper_bound: f64,
        scan_step: Option<f64>,
        tolerance: Option<f64>,
        max_iterations: Option<usize>,
    ) -> OptionResult<Vec<f64>> {
        self.sync_entry_cost_from_state();
        self.break_even_points = self.break_even_points(
            lower_bound,
            upper_bound,
            scan_step,
            tolerance,
            max_iterations,
        )?;
        Ok(self.break_even_points.clone())
    }

    pub fn calculate_realtime_break_even_points(
        &mut self,
        current_price: f64,
        left_boundary: f64,
        right_boundary: f64,
        step_hint: Option<f64>,
        tolerance: Option<f64>,
        max_search_steps: Option<usize>,
    ) -> OptionResult<Vec<f64>> {
        self.sync_entry_cost_from_state();
        let peak = self.pnl_peak_from_current(&StrategyPnlPeakSearchInput {
            current_price,
            step_hint,
            left_boundary,
            right_boundary,
            tolerance,
            max_search_steps,
        })?;
        let Some(peak) = peak else {
            self.realtime_break_even_points.clear();
            return Ok(Vec::new());
        };

        let tolerance = tolerance.unwrap_or(1e-6);
        let low = self.break_even_between(
            left_boundary,
            peak.spot,
            Some(tolerance),
            Some(max_search_steps.unwrap_or(100)),
        )?;
        let high = self.break_even_between(
            peak.spot,
            right_boundary,
            Some(tolerance),
            Some(max_search_steps.unwrap_or(100)),
        )?;
        self.realtime_break_even_points =
            unique_break_even_points([low, high].into_iter().flatten(), tolerance);
        Ok(self.realtime_break_even_points.clone())
    }

    fn prepared_greeks_at(&self, underlying_price: f64) -> OptionResult<Greeks> {
        Self::greeks_prepared(
            &self.positions,
            underlying_price,
            self.dividend_yield,
            &self.rate_curve,
        )
    }

    pub fn sample_curve(
        &self,
        lower_bound: f64,
        upper_bound: f64,
        step: f64,
    ) -> OptionResult<Vec<OptionStrategyCurvePoint>> {
        ensure_finite("invalid_strategy_payoff_input", "lower_bound", lower_bound)?;
        ensure_finite("invalid_strategy_payoff_input", "upper_bound", upper_bound)?;
        if lower_bound < 0.0 {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!("lower_bound must be non-negative: {lower_bound}"),
            ));
        }
        if lower_bound >= upper_bound {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "lower_bound must be less than upper_bound: {lower_bound} >= {upper_bound}"
                ),
            ));
        }
        ensure_positive("invalid_strategy_payoff_input", "step", step)?;

        let mut points = Vec::new();
        let mut underlying_price = lower_bound;
        loop {
            let mark_value = self.mark_value_at(underlying_price)?;
            points.push(OptionStrategyCurvePoint {
                underlying_price,
                mark_value,
                pnl: mark_value - self.effective_entry_cost().to_f64().unwrap_or(0.0),
            });

            if underlying_price >= upper_bound {
                break;
            }

            let next = (underlying_price + step).min(upper_bound);
            if next <= underlying_price {
                return Err(OptionError::new(
                    "invalid_strategy_payoff_input",
                    "step did not advance strategy curve scan",
                ));
            }
            underlying_price = next;
        }

        Ok(points)
    }

    pub fn break_even_between(
        &self,
        lower_bound: f64,
        upper_bound: f64,
        tolerance: Option<f64>,
        max_iterations: Option<usize>,
    ) -> OptionResult<Option<f64>> {
        let (tolerance, max_iterations) = Self::validate_break_even_bracket_params(
            lower_bound,
            upper_bound,
            tolerance,
            max_iterations,
        )?;

        let lower_value = self.pnl_at(lower_bound)?;
        let upper_value = self.pnl_at(upper_bound)?;
        self.break_even_between_with_values(
            lower_bound,
            upper_bound,
            lower_value,
            upper_value,
            Some(tolerance),
            Some(max_iterations),
        )
    }

    /// Same root as [`Self::break_even_between`] when the endpoint PnLs are already known.
    pub fn break_even_between_with_values(
        &self,
        lower_bound: f64,
        upper_bound: f64,
        lower_value: f64,
        upper_value: f64,
        tolerance: Option<f64>,
        max_iterations: Option<usize>,
    ) -> OptionResult<Option<f64>> {
        let (tolerance, max_iterations) = Self::validate_break_even_bracket_params(
            lower_bound,
            upper_bound,
            tolerance,
            max_iterations,
        )?;
        ensure_finite(
            "invalid_strategy_payoff_input",
            "lower_value",
            lower_value,
        )?;
        ensure_finite(
            "invalid_strategy_payoff_input",
            "upper_value",
            upper_value,
        )?;
        if lower_value.abs() <= tolerance {
            return Ok(Some(lower_bound));
        }
        if upper_value.abs() <= tolerance {
            return Ok(Some(upper_bound));
        }
        if lower_value.signum() == upper_value.signum() {
            return Ok(None);
        }

        numeric::brent_solve_with_values(
            lower_bound,
            upper_bound,
            Some((lower_value, upper_value)),
            |spot| self.pnl_at(spot),
            Some(tolerance),
            Some(max_iterations),
        )
        .map(Some)
    }

    pub fn find_break_even_left(
        &self,
        input: &StrategyBreakEvenSideInput,
    ) -> OptionResult<Option<f64>> {
        self.find_break_even_toward(input.pivot, input.boundary, -input.scan_step.abs(), input)
    }

    pub fn find_break_even_right(
        &self,
        input: &StrategyBreakEvenSideInput,
    ) -> OptionResult<Option<f64>> {
        self.find_break_even_toward(input.pivot, input.boundary, input.scan_step.abs(), input)
    }

    fn find_break_even_toward(
        &self,
        pivot: f64,
        boundary: f64,
        signed_step: f64,
        input: &StrategyBreakEvenSideInput,
    ) -> OptionResult<Option<f64>> {
        let tolerance = input.tolerance.unwrap_or(1e-6);
        let max_iterations = input.max_iterations.unwrap_or(100);

        ensure_finite("invalid_strategy_payoff_input", "pivot", pivot)?;
        ensure_finite("invalid_strategy_payoff_input", "boundary", boundary)?;
        ensure_positive(
            "invalid_strategy_payoff_input",
            "scan_step",
            input.scan_step.abs(),
        )?;
        ensure_positive("invalid_strategy_payoff_input", "tolerance", tolerance)?;
        if max_iterations == 0 {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                "max_iterations must be greater than zero",
            ));
        }
        if (signed_step < 0.0 && boundary >= pivot) || (signed_step > 0.0 && boundary <= pivot) {
            return Ok(None);
        }

        let mut previous = pivot;
        let mut previous_value = self.pnl_at(previous)?;
        if previous_value.abs() <= tolerance {
            return Ok(Some(previous));
        }

        loop {
            let next = if signed_step < 0.0 {
                (previous + signed_step).max(boundary)
            } else {
                (previous + signed_step).min(boundary)
            };
            let next_value = self.pnl_at(next)?;
            if next_value.abs() <= tolerance {
                return Ok(Some(next));
            }
            if next_value.signum() != previous_value.signum() {
                let low = previous.min(next);
                let high = previous.max(next);
                return self.break_even_between(low, high, Some(tolerance), Some(max_iterations));
            }
            if next == boundary {
                break;
            }
            previous = next;
            previous_value = next_value;
        }

        Ok(None)
    }

    pub fn break_even_points(
        &self,
        lower_bound: f64,
        upper_bound: f64,
        scan_step: Option<f64>,
        tolerance: Option<f64>,
        max_iterations: Option<usize>,
    ) -> OptionResult<Vec<f64>> {
        let (tolerance, scan_step, max_iterations) = Self::validate_break_even_params(
            lower_bound,
            upper_bound,
            scan_step,
            tolerance,
            max_iterations,
        )?;

        let mut roots = Vec::new();
        let mut previous_spot = lower_bound;
        let mut previous_value = self.pnl_at(previous_spot)?;
        if previous_value.abs() <= tolerance {
            push_unique_root(&mut roots, previous_spot, tolerance * 10.0);
        }

        let mut current_spot = (previous_spot + scan_step).min(upper_bound);
        while current_spot <= upper_bound {
            let current_value = self.pnl_at(current_spot)?;
            let root = if current_value.abs() <= tolerance {
                Some(current_spot)
            } else if previous_value.abs() <= tolerance {
                Some(previous_spot)
            } else if previous_value.signum() != current_value.signum() {
                Some(numeric::refine_bracketed_root(
                    previous_spot,
                    current_spot,
                    |spot| self.pnl_at(spot),
                    Some(tolerance),
                    Some(max_iterations),
                )?)
            } else {
                None
            };

            if let Some(root) = root {
                push_unique_root(&mut roots, root, tolerance * 10.0);
            }

            if current_spot >= upper_bound {
                break;
            }
            previous_spot = current_spot;
            previous_value = current_value;
            current_spot = (current_spot + scan_step).min(upper_bound);
        }

        roots.sort_by(|left, right| left.partial_cmp(right).unwrap());
        Ok(roots)
    }

    pub fn maximize_pnl_in_range(
        &self,
        lower_bound: f64,
        upper_bound: f64,
        iterations: usize,
    ) -> OptionResult<StrategyPnlPeak> {
        ensure_finite("invalid_strategy_payoff_input", "lower_bound", lower_bound)?;
        ensure_finite("invalid_strategy_payoff_input", "upper_bound", upper_bound)?;
        if lower_bound >= upper_bound {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "lower_bound must be less than upper_bound: {lower_bound} >= {upper_bound}"
                ),
            ));
        }
        if iterations == 0 {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                "iterations must be greater than zero",
            ));
        }

        let mut left = lower_bound;
        let mut right = upper_bound;
        for _ in 0..iterations {
            let third = (right - left) / 3.0;
            let mid_left = left + third;
            let mid_right = right - third;
            let left_value = self.pnl_at(mid_left)?;
            let right_value = self.pnl_at(mid_right)?;

            if left_value < right_value {
                left = mid_left;
            } else {
                right = mid_right;
            }
        }

        let spot = (left + right) / 2.0;
        let pnl = self.pnl_at(spot)?;
        ensure_finite("invalid_strategy_payoff_input", "peak.pnl", pnl)?;
        Ok(StrategyPnlPeak { spot, pnl })
    }

    fn pnl_peak_at(&self, spot: f64) -> OptionResult<StrategyPnlPeak> {
        let pnl = self.pnl_at(spot)?;
        ensure_finite("invalid_strategy_payoff_input", "peak.pnl", pnl)?;
        Ok(StrategyPnlPeak { spot, pnl })
    }

    fn peak_delta_tolerance(tolerance: f64) -> f64 {
        (tolerance * CONTRACT_MULTIPLIER).sqrt().clamp(1e-4, 0.5)
    }

    fn directional_peak_step(
        base_step: f64,
        current_price: f64,
        delta: f64,
        remaining: f64,
    ) -> f64 {
        let delta_scale = (delta.abs() / CONTRACT_MULTIPLIER).sqrt().clamp(0.25, 4.0);
        let spot_cap = current_price.max(1.0) * 0.10;
        (base_step * delta_scale)
            .clamp(0.01, spot_cap)
            .min(remaining)
    }

    fn pnl_peak_from_delta_bracket(
        &self,
        lower_bound: f64,
        upper_bound: f64,
        lower_delta: f64,
        upper_delta: f64,
        delta_tolerance: f64,
    ) -> OptionResult<StrategyPnlPeak> {
        if lower_bound >= upper_bound {
            return self.pnl_peak_at(lower_bound);
        }
        if lower_delta.abs() <= delta_tolerance {
            return self.pnl_peak_at(lower_bound);
        }
        if upper_delta.abs() <= delta_tolerance {
            return self.pnl_peak_at(upper_bound);
        }

        if lower_delta * upper_delta < 0.0 {
            if let Ok(spot) = numeric::refine_bracketed_root(
                lower_bound,
                upper_bound,
                |spot| self.delta_at(spot),
                Some(delta_tolerance),
                Some(40),
            ) {
                return self.pnl_peak_at(spot);
            }
        }

        self.maximize_pnl_in_range(lower_bound, upper_bound, 40)
    }

    pub fn pnl_peak_from_current(
        &self,
        input: &StrategyPnlPeakSearchInput,
    ) -> OptionResult<Option<StrategyPnlPeak>> {
        let (peak, tolerance) = self.pnl_peak_from_current_unfiltered(input)?;
        if peak.pnl <= tolerance {
            Ok(None)
        } else {
            Ok(Some(peak))
        }
    }

    /// Finds the best PnL point from the current spot without filtering out
    /// break-even-or-worse peaks.
    pub fn pnl_peak_from_current_including_non_positive(
        &self,
        input: &StrategyPnlPeakSearchInput,
    ) -> OptionResult<StrategyPnlPeak> {
        self.pnl_peak_from_current_unfiltered(input)
            .map(|(peak, _)| peak)
    }

    fn pnl_peak_from_current_unfiltered(
        &self,
        input: &StrategyPnlPeakSearchInput,
    ) -> OptionResult<(StrategyPnlPeak, f64)> {
        ensure_positive(
            "invalid_strategy_payoff_input",
            "current_price",
            input.current_price,
        )?;
        ensure_positive(
            "invalid_strategy_payoff_input",
            "left_boundary",
            input.left_boundary,
        )?;
        if input.left_boundary >= input.current_price {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "left_boundary must be less than current_price: {} >= {}",
                    input.left_boundary, input.current_price
                ),
            ));
        }
        ensure_finite(
            "invalid_strategy_payoff_input",
            "right_boundary",
            input.right_boundary,
        )?;
        if input.right_boundary <= input.current_price {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "right_boundary must be greater than current_price: {} <= {}",
                    input.right_boundary, input.current_price
                ),
            ));
        }
        if input.right_boundary <= input.left_boundary {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                format!(
                    "right_boundary must be greater than left_boundary: {} <= {}",
                    input.right_boundary, input.left_boundary
                ),
            ));
        }
        let tolerance = input.tolerance.unwrap_or(1e-6);
        ensure_positive("invalid_strategy_payoff_input", "tolerance", tolerance)?;
        let max_search_steps = input.max_search_steps.unwrap_or(512);
        if max_search_steps == 0 {
            return Err(OptionError::new(
                "invalid_strategy_payoff_input",
                "max_search_steps must be greater than zero",
            ));
        }

        let base_step = input
            .step_hint
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or((input.current_price * 0.005).clamp(0.1, 5.0))
            .clamp(0.05, input.current_price.max(1.0) * 0.10);
        let delta_tolerance = Self::peak_delta_tolerance(tolerance);
        let (current_pnl, current_delta) = self.pnl_and_delta_at(input.current_price)?;
        ensure_finite("invalid_strategy_payoff_input", "current_pnl", current_pnl)?;
        ensure_finite(
            "invalid_strategy_payoff_input",
            "current_delta",
            current_delta,
        )?;
        let current_peak = StrategyPnlPeak {
            spot: input.current_price,
            pnl: current_pnl,
        };

        if current_delta.abs() <= delta_tolerance {
            let lower = (input.current_price - base_step).max(input.left_boundary);
            let upper = (input.current_price + base_step).min(input.right_boundary);
            let peak = if lower < upper {
                let local_peak = self.maximize_pnl_in_range(lower, upper, 40)?;
                if local_peak.pnl > current_peak.pnl + tolerance {
                    local_peak
                } else {
                    current_peak
                }
            } else {
                current_peak
            };
            return Ok((peak, tolerance));
        }

        let direction = current_delta.signum();
        let boundary = if direction > 0.0 {
            input.right_boundary
        } else {
            input.left_boundary
        };
        let mut previous_spot = input.current_price;
        let mut previous_delta = current_delta;
        let mut previous_peak = current_peak;
        let mut best_peak = previous_peak;

        for _ in 0..max_search_steps {
            let remaining = if direction > 0.0 {
                boundary - previous_spot
            } else {
                previous_spot - boundary
            };
            if remaining <= tolerance {
                break;
            }

            let step = Self::directional_peak_step(
                base_step,
                input.current_price,
                previous_delta,
                remaining,
            );
            let next_spot = previous_spot + direction * step;
            if (next_spot - previous_spot).abs() <= f64::EPSILON {
                break;
            }

            let (next_pnl, next_delta) = self.pnl_and_delta_at(next_spot)?;
            ensure_finite("invalid_strategy_payoff_input", "next_pnl", next_pnl)?;
            ensure_finite("invalid_strategy_payoff_input", "next_delta", next_delta)?;
            let next_peak = StrategyPnlPeak {
                spot: next_spot,
                pnl: next_pnl,
            };
            if next_peak.pnl > best_peak.pnl + tolerance {
                best_peak = next_peak;
            }

            let lower = previous_spot.min(next_spot);
            let upper = previous_spot.max(next_spot);
            if next_delta.abs() <= delta_tolerance || previous_delta * next_delta < 0.0 {
                let peak = self.pnl_peak_from_delta_bracket(
                    lower,
                    upper,
                    if lower == previous_spot {
                        previous_delta
                    } else {
                        next_delta
                    },
                    if upper == previous_spot {
                        previous_delta
                    } else {
                        next_delta
                    },
                    delta_tolerance,
                )?;
                return Ok((peak, tolerance));
            }

            if next_peak.pnl + tolerance < previous_peak.pnl {
                let peak = self.maximize_pnl_in_range(lower, upper, 40)?;
                return Ok((peak, tolerance));
            }

            if (next_spot - boundary).abs() <= tolerance {
                break;
            }

            previous_spot = next_spot;
            previous_delta = next_delta;
            previous_peak = next_peak;
        }

        Ok((best_peak, tolerance))
    }

    pub fn aggregate_snapshot_greeks(
        positions: &[OptionPosition],
        qty: i32,
    ) -> OptionResult<Greeks> {
        let qty = Self::validate_strategy_qty(qty)?;
        let mut total = Greeks::default();

        for position in positions {
            let quantity = f64::from(position.qty);
            let greeks = position.snapshot.greeks_or_default();
            total.delta += greeks.delta * quantity * CONTRACT_MULTIPLIER;
            total.gamma += greeks.gamma * quantity * CONTRACT_MULTIPLIER;
            total.vega += greeks.vega * quantity * CONTRACT_MULTIPLIER;
            total.theta += greeks.theta * quantity * CONTRACT_MULTIPLIER;
            total.rho += greeks.rho * quantity * CONTRACT_MULTIPLIER;
        }

        let qty = f64::from(qty);
        total.delta *= qty;
        total.gamma *= qty;
        total.vega *= qty;
        total.theta *= qty;
        total.rho *= qty;

        Ok(total)
    }

    pub fn greeks_at(&self, underlying_price: f64) -> OptionResult<Greeks> {
        if self.valuation_cache_current() && !self.valuation.0.follows_positions {
            return Err(OptionError::new(
                "valuation_only_strategy",
                "prepare_valuation stores no positions; use delta_at for model delta",
            ));
        }
        let mut total = self.prepared_greeks_at(underlying_price)?;

        let qty = f64::from(self.qty);
        total.delta *= qty;
        total.gamma *= qty;
        total.vega *= qty;
        total.theta *= qty;
        total.rho *= qty;
        total.delta += f64::from(self.stock_qty);

        Ok(total)
    }

    pub fn position_totals(&self) -> StrategyPositionTotals {
        Self::position_totals_for(&self.positions, self.qty)
    }

    /// One model Greek at `underlying_price`, equal to the matching `greeks_at` field
    /// (delta includes stock) while pricing only the bumps that Greek needs.
    pub fn greek_at(&self, underlying_price: f64, name: pricing::GreekName) -> OptionResult<f64> {
        if self.valuation_cache_current() && !self.valuation.0.follows_positions {
            if name == pricing::GreekName::Delta {
                return self.delta_at(underlying_price);
            }
            return Err(OptionError::new(
                "valuation_only_strategy",
                "prepare_valuation stores no positions; use delta_at for model delta",
            ));
        }
        ensure_positive(
            "invalid_strategy_payoff_input",
            "underlying_price",
            underlying_price,
        )?;
        let mut total = 0.0;
        for position in &self.positions {
            let option_right = Self::prepared_option_right(position)?;
            let strike = Self::prepared_strike(position)?;
            let years = Self::prepared_years(position)?;
            let greek = if years <= 0.0 {
                let greeks = Self::expiry_intrinsic_greeks(underlying_price, strike, &option_right);
                match name {
                    pricing::GreekName::Delta => greeks.delta,
                    pricing::GreekName::Gamma => greeks.gamma,
                    pricing::GreekName::Vega => greeks.vega,
                    pricing::GreekName::Theta => greeks.theta,
                    pricing::GreekName::Rho => greeks.rho,
                }
            } else {
                pricing::greek_default(
                    &crate::BlackScholesInput {
                        spot: underlying_price,
                        strike,
                        years,
                        rate: rate::rate_on_curve(&self.rate_curve, years),
                        dividend_yield: self.dividend_yield,
                        volatility: Self::prepared_implied_volatility(position)?,
                        option_right,
                    },
                    name,
                )?
            };
            total += greek * f64::from(position.qty) * CONTRACT_MULTIPLIER;
        }
        total *= f64::from(self.qty);
        if name == pricing::GreekName::Delta {
            total += f64::from(self.stock_qty);
        }
        Ok(total)
    }

    /// Number of option legs `leg_value_at` can price.
    pub(crate) fn leg_count(&self) -> usize {
        if self.valuation_cache_current() {
            self.valuation.0.legs.len()
        } else {
            self.positions.len()
        }
    }

    /// Per-contract value times signed leg qty times the contract multiplier for leg `index`,
    /// the exact term `mark_value_at` sums before scaling by `qty`.
    pub(crate) fn leg_value_at(&self, index: usize, underlying_price: f64) -> OptionResult<f64> {
        if self.valuation_cache_current() {
            let leg = &self.valuation.0.legs[index];
            return Ok(leg.model.price(underlying_price)? * leg.qty * CONTRACT_MULTIPLIER);
        }
        let position = &self.positions[index];
        let option_right = Self::prepared_option_right(position)?;
        let strike = Self::prepared_strike(position)?;
        let years = Self::prepared_years(position)?;
        let option_value = if years <= 0.0 {
            pricing::intrinsic_value(underlying_price, strike, option_right.as_str())?
        } else {
            pricing::price_default(&crate::BlackScholesInput {
                spot: underlying_price,
                strike,
                years,
                rate: rate::rate_on_curve(&self.rate_curve, years),
                dividend_yield: self.dividend_yield,
                volatility: Self::prepared_implied_volatility(position)?,
                option_right,
            })?
        };
        Ok(option_value * f64::from(position.qty) * CONTRACT_MULTIPLIER)
    }

    /// The amount `pnl_at` subtracts from `mark_value_at`.
    pub(crate) fn entry_value_f64(&self) -> f64 {
        self.effective_entry_cost().to_f64().unwrap_or(0.0)
    }

    /// Stock value term of `mark_value_at`.
    pub(crate) fn stock_value_f64(&self, underlying_price: f64) -> f64 {
        self.stock_value_at_f64(underlying_price)
    }

    pub fn aggregate_model_greeks(
        positions: &[OptionPosition],
        underlying_price: f64,
        evaluation_time: &str,
        dividend_yield: Option<f64>,
        qty: i32,
    ) -> OptionResult<Greeks> {
        Self::prepare(positions, qty, evaluation_time, Some(0.0), dividend_yield)?
            .greeks_at(underlying_price)
    }
}

fn validate_rate_curve(curve: &[RiskFreeRatePoint]) -> OptionResult<()> {
    if curve.len() < 2 {
        return Err(OptionError::new(
            "invalid_risk_free_rate_curve",
            "risk-free curve must contain at least two points",
        ));
    }
    let mut previous_years = f64::NEG_INFINITY;
    for point in curve {
        if !point.years.is_finite() || point.years <= previous_years {
            return Err(OptionError::new(
                "invalid_risk_free_rate_curve",
                format!(
                    "curve years must be finite and strictly increasing: {}",
                    point.years
                ),
            ));
        }
        if !point.rate.is_finite() || point.rate <= 0.0 || point.rate >= 1.0 {
            return Err(OptionError::new(
                "invalid_risk_free_rate_curve",
                format!("curve rate must be in (0, 1): {}", point.rate),
            ));
        }
        previous_years = point.years;
    }
    Ok(())
}

fn push_unique_root(roots: &mut Vec<f64>, root: f64, tolerance: f64) {
    if roots
        .iter()
        .any(|existing| (*existing - root).abs() <= tolerance)
    {
        return;
    }
    roots.push(root);
}

pub fn unique_break_even_points(points: impl IntoIterator<Item = f64>, tolerance: f64) -> Vec<f64> {
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
        tolerance
    } else {
        1e-6
    };
    let mut unique = Vec::new();
    for point in points {
        if !point.is_finite() {
            continue;
        }
        if unique
            .iter()
            .any(|existing: &f64| (*existing - point).abs() <= tolerance * 10.0)
        {
            continue;
        }
        unique.push(point);
    }
    unique.sort_by(|left, right| left.total_cmp(right));
    unique
}

pub fn strategy_pnl(input: &StrategyPnlInput) -> OptionResult<f64> {
    OptionStrategy::prepare(
        &input.positions,
        input.qty,
        &input.evaluation_time,
        input.entry_cost,
        input.dividend_yield,
    )?
    .pnl_at(input.underlying_price)
}

pub fn strategy_break_even_points(input: &StrategyBreakEvenInput) -> OptionResult<Vec<f64>> {
    OptionStrategy::prepare(
        &input.positions,
        input.qty,
        &input.evaluation_time,
        input.entry_cost,
        input.dividend_yield,
    )?
    .break_even_points(
        input.lower_bound,
        input.upper_bound,
        input.scan_step,
        input.tolerance,
        input.max_iterations,
    )
}
