use alpaca_option::math::american::{bjerksund_stensland_2002_price, tree_price};
use alpaca_option::numeric::bivariate_normal_cdf;
use alpaca_option::pricing::{greeks_default, price_black_scholes, price_default};
use alpaca_option::probability::expiry_probability_in_range_with_rate;
use alpaca_option::{
    BlackScholesInput, Greeks, OptionContract, OptionPosition, OptionQuote, OptionRight,
    OptionSnapshot, OptionStrategy, RiskFreeRatePoint, ValuationLeg,
};
use rust_decimal::Decimal;

fn sample(option_right: OptionRight, dividend_yield: f64) -> BlackScholesInput {
    BlackScholesInput {
        spot: 100.0,
        strike: 100.0,
        years: 0.75,
        rate: 0.05,
        dividend_yield,
        volatility: 0.25,
        option_right,
    }
}

#[test]
fn zero_dividend_call_matches_european() {
    let input = sample(OptionRight::Call, 0.0);
    let american = price_default(&input).expect("american call");
    let european = price_black_scholes(&input).expect("european call");
    assert!((american - european).abs() < 1e-8, "{american} vs {european}");
}

#[test]
fn zero_dividend_put_is_above_european() {
    let input = sample(OptionRight::Put, 0.0);
    let american = price_default(&input).expect("american put");
    let european = price_black_scholes(&input).expect("european put");
    assert!(american + 1e-8 >= european, "{american} vs {european}");
    assert!((american - 7.077_381).abs() < 1e-5, "{american}");
}

#[test]
fn spot_zero_is_the_american_intrinsic_value() {
    let mut input = sample(OptionRight::Call, 0.0);
    input.spot = 0.0;
    assert_eq!(price_default(&input).expect("call at zero"), 0.0);
    input.option_right = OptionRight::Put;
    assert_eq!(price_default(&input).expect("put at zero"), input.strike);
    input.spot = -1.0;
    assert!(price_default(&input).is_err());
    input.spot = 0.0;
    input.option_right = OptionRight::Call;
    assert!(price_black_scholes(&input).is_err());
}

#[test]
fn several_expirations_scan_five_moves_and_price_zero() {
    use alpaca_option::probability::profit_loss_bounds;
    use std::cell::RefCell;

    let seen = RefCell::new(Vec::new());
    let bounds = profit_loss_bounds(
        |price| {
            seen.borrow_mut().push(price);
            if price == 0.0 {
                -4153.0
            } else {
                -268.0
            }
        },
        160.0,
        &[115.0, 150.0],
        false,
        80.0,
        20,
    )
    .expect("bounds");
    assert!((bounds.min_pnl - -4153.0).abs() < 1e-9, "{}", bounds.min_pnl);
    let prices = seen.borrow();
    assert!(prices.iter().any(|price| *price == 0.0));
    assert!(prices.iter().any(|price| *price >= 160.0 * 100.0));
    let grid: Vec<f64> = prices
        .iter()
        .copied()
        .filter(|price| *price > 0.0 && *price < 1000.0)
        .collect();
    assert!(
        grid.iter().all(|price| *price <= 560.0 + 1e-6),
        "{grid:?}"
    );
}

#[test]
fn default_greeks_are_finite() {
    let greeks = greeks_default(&sample(OptionRight::Put, 0.0)).expect("greeks");
    assert!(greeks.delta.is_finite());
    assert!(greeks.gamma.is_finite());
    assert!(greeks.theta.is_finite());
    assert!(greeks.vega.is_finite());
    assert!(greeks.rho.is_finite());
}

#[test]
fn bivariate_orthant_matches_closed_form() {
    let actual = bivariate_normal_cdf(0.0, 0.0, 0.5);
    let expected = 0.25 + (0.5_f64.asin()) / (2.0 * std::f64::consts::PI);
    assert!((actual - expected).abs() < 1e-6, "{actual} vs {expected}");
}

#[test]
fn bjs2002_itm_put_stays_below_crr_and_above_intrinsic() {
    // 180 calendar days, deep in-the-money put. The flat boundary is a
    // suboptimal exercise policy, so BJS-2002 is a lower bound of the CRR price.
    let years = 180.0 / 365.0;
    let spot = 90.0;
    let strike = 100.0;
    let rate = 0.05;
    let dividend = 0.0;
    let volatility = 0.25;
    let bjs = bjerksund_stensland_2002_price(
        spot, strike, years, rate, dividend, volatility, "put",
    )
    .expect("bjs");
    let crr = tree_price(
        spot,
        strike,
        years,
        rate,
        dividend,
        volatility,
        "put",
        Some(2000),
        Some(true),
    )
    .expect("crr");
    let intrinsic = strike - spot;
    assert!(bjs + 1e-8 >= intrinsic, "bjs {bjs} intrinsic {intrinsic}");
    assert!(bjs <= crr + 1e-4, "bjs {bjs} crr {crr}");
    assert!((bjs - crr).abs() < 0.05, "bjs {bjs} crr {crr}");
    assert!((bjs - 11.582_657).abs() < 1e-5, "bjs {bjs} crr {crr}");
}

#[test]
fn cached_delta_matches_full_greeks_and_prepare_valuation() {
    let expiration = "2026-12-18";
    let occ = alpaca_option::contract::build_occ_symbol("SPY", expiration, 100.0, "call").unwrap();
    let snapshot = OptionSnapshot {
        as_of: "2026-05-06 10:00:00".to_string(),
        contract: OptionContract {
            underlying_symbol: "SPY".to_string(),
            expiration_date: expiration.to_string(),
            strike: 100.0,
            option_right: OptionRight::Call,
            occ_symbol: occ,
        },
        quote: OptionQuote {
            bid: Some(8.0),
            ask: Some(8.2),
            mark: None,
            last: None,
        },
        greeks: Some(Greeks {
            delta: 0.6,
            gamma: 0.01,
            theta: -0.04,
            vega: 0.2,
            rho: 0.01,
        }),
        implied_volatility: Some(0.22),
        underlying_price: Some(105.0),
        daily_volume: None,
    };
    let position = OptionPosition::from_snapshot(&snapshot, 1, Decimal::new(810, 2), "longcall");
    let mut prepared = OptionStrategy::prepare(
        &[position.clone()],
        1,
        "2026-05-06 10:00:00",
        Some(810.0),
        Some(0.012),
    )
    .expect("prepare");
    let greeks = prepared.greeks_at(105.0).expect("greeks");
    let delta = prepared.delta_at(105.0).expect("delta");
    assert!((greeks.delta - delta).abs() <= 1e-9, "{greeks:?} vs {delta}");
    let (pnl, paired_delta) = prepared.pnl_and_delta_at(105.0).expect("pair");
    assert!((paired_delta - delta).abs() <= 1e-9);
    assert!((pnl - prepared.pnl_at(105.0).expect("pnl")).abs() <= 1e-6);

    let years = alpaca_time::expiration::years(expiration, Some("2026-05-06 10:00:00"), None);
    let mut valued = OptionStrategy::prepare_valuation(
        &[ValuationLeg {
            qty: 1.0,
            strike: 100.0,
            years,
            volatility: 0.22,
            option_right: OptionRight::Call,
        }],
        1,
        810.0,
        0.012,
        alpaca_option::rate::active_curve(),
    )
    .expect("valuation");
    assert!((valued.delta_at(105.0).expect("valued delta") - delta).abs() <= 1e-8);
    assert!((valued.pnl_at(105.0).expect("valued pnl") - pnl).abs() <= 1e-6);
    assert!(valued.greeks_at(105.0).is_err());
    let shifted = vec![
        RiskFreeRatePoint { years: 0.0, rate: 0.02 },
        RiskFreeRatePoint { years: 30.0, rate: 0.08 },
    ];
    valued.use_rate_curve(&shifted).expect("curve");
    let shifted_pnl = valued.pnl_at(105.0).expect("shifted pnl");
    assert!((shifted_pnl - pnl).abs() > 1e-4, "curve change did not move pnl");
    assert!(valued.delta_at(105.0).expect("shifted delta").is_finite());
    prepared.use_rate_curve(&shifted).expect("prepared curve");
    assert!(
        (prepared.pnl_at(105.0).expect("prepared shifted") - shifted_pnl).abs() <= 1e-6
    );
    let empty = OptionStrategy::default();
    let mut untouched = empty.clone();
    untouched.use_rate_curve(&shifted).expect("empty curve");
    assert_eq!(untouched.pnl_at(105.0).expect("empty pnl"), empty.pnl_at(105.0).expect("base"));
    let mut unprepared_with_raw_position = OptionStrategy::default();
    unprepared_with_raw_position.positions.push(position);
    unprepared_with_raw_position
        .use_rate_curve(&shifted)
        .expect("unprepared curve");
    assert!(OptionStrategy::prepare_valuation(
        &[ValuationLeg {
            qty: 1.0,
            strike: 100.0,
            years: f64::NAN,
            volatility: 0.22,
            option_right: OptionRight::Call,
        }],
        1,
        810.0,
        0.012,
        alpaca_option::rate::active_curve(),
    )
    .is_err());
    assert!(valued.delta_at(0.005).is_err());
}

#[test]
fn probability_ignores_rate_and_dividend() {
    let base = expiry_probability_in_range_with_rate(100.0, 80.0, 120.0, 0.5, 0.01, 0.0, 0.2)
        .expect("base");
    let shifted =
        expiry_probability_in_range_with_rate(100.0, 80.0, 120.0, 0.5, 0.08, 0.03, 0.2)
            .expect("shifted");
    assert!((base - shifted).abs() < 1e-12);
}
