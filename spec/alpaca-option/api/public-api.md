# alpaca-option Public API

This document defines the current canonical public API for `alpaca-option`.

Notes:

- the document is grouped by semantic API area
- Rust and TypeScript may differ slightly in host-level input shapes; those differences are absorbed in the semantic description of each entry
- `pricing.gamma_black_scholes` is an explicit Rust-only host difference; the TypeScript companion does not expose a focused Gamma-only function
- if a host-specific signature differs from this document but preserves the same semantics, this document remains the canonical shared contract

## Global Constraints

- Rust uses `snake_case`
- TypeScript uses `camelCase`
- shared semantic modules should stay mirrored across Rust and TypeScript unless a host-specific difference is documented here
- each semantic capability keeps a single public name
- tolerance, fallback, and lenient parsing must converge inside the canonical API itself
- provider-specific logic does not enter the core public API
- Rust core may depend on `alpaca-core` for float and decimal helpers, but those low-level details do not become provider-facing API surface

## Root Exports

### Shared core modules

- `analysis`
- `chain`
- `contract`
- `display`
- `executionQuote` / `execution_quote`
- `expirationSelection` / `expiration_selection`
- `marketStructure` / `market_structure`
- `numeric`
- `optionStrategy` / `option_strategy`
- `payoff`
- `pricing`
- `probability`
- `rate`
- `snapshot`
- `url`

### Rust-only module with shared model types

- `liquidity`
  - Rust exposes constructors and aggregate helpers for liquidity data models.
  - TypeScript shares the liquidity model types through the root type exports.

### Shared types and errors

- `OptionError`
- Rust: `OptionResult`
- all core model types

### Shared namespace with a separate contract

- `math`
  - also exported from the root today
  - its stable mirrored contract is defined in `internal-math-kernels.md`

## Shared Types

### Scalar and enum semantics

- `OptionRight`: `call | put`
- `OptionRightCode`: `C | P`
- `OrderSide`: `buy | sell`
- `PositionSide`: `long | short`
- `ExecutionAction`: `open | close`
- `PositionIntent`: `buy_to_open | sell_to_open | buy_to_close | sell_to_close`
- `MoneynessLabel`: `itm | atm | otm`
- `AssignmentRiskLevel`: `danger | critical | high | medium | low | safe`

### Key structural types

- `OptionContract`
- `OptionQuote`
- `ContractDisplay`
- `Greeks`
- `BlackScholesInput`
- `BlackScholesImpliedVolatilityInput`
- `OptionSnapshot`
- `OptionPosition`
- `StrategyBreakEvenSideInput`
- `StrategyPnlPeakSearchInput`
- `StrategyPnlPeak`
- `ShortItmPosition`
- `StrategyLegInput`
- `QuotedLeg`
- `GreeksInput`
- `ExecutionSnapshot`
- `ExecutionLeg`
- `RollLegSelection`
- `RollRequest`
- `ExecutionLegInput`
- `ExecutionQuoteRange`
- `ScaledExecutionQuote`
- `ScaledExecutionQuoteRange`
- `ParsedOptionStratUrl`
- `OptionStratLegInput`
- `OptionStratStockInput`
- `OptionStratUrlInput`
- `OptionChain`
- `OptionChainRecord`
- `MarketStructureOptionRecord`
- `MarketStructureFilters`
- `MarketStructureLevel`
- `MarketStructureAnalysis`
- `LiquidityOptionData`
- `LiquidityStats`
- `LiquidityData`
- `LiquidityBatchResponse`
- `PayoffLegInput`
- `StrategyPnlInput`
- `StrategyBreakEvenInput`

Field-level definitions live in `../models/core-models.md`.

## Error Conventions

- Rust validation-oriented APIs usually return `OptionResult<T>` or `Option<T>`
- TypeScript validation-oriented APIs usually return `null`, or throw `OptionError` for strict numeric functions
- public capabilities with fallback behavior absorb that fallback internally; parallel helpers such as `OrNull`, `Lossy`, or `Safe` are intentionally not part of the contract

## `contract`

### Responsibilities

- underlying-symbol normalization
- OCC-symbol validation, parsing, and construction
- canonical contract convergence

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `contract.normalize_underlying_symbol(symbol)` / `contract.normalizeUnderlyingSymbol(symbol)` | `string` | normalizes a display symbol into OCC form, for example `BRK.B -> BRKB` |
| `contract.is_occ_symbol(occ_symbol)` / `contract.isOccSymbol(occSymbol)` | `boolean` | whether the string is a parseable OCC symbol |
| `contract.parse_occ_symbol(occ_symbol)` / `contract.parseOccSymbol(occSymbol)` | `OptionContract \| null` | invalid OCC input returns an empty value; adjusted roots such as `TSLL1` stay on `occ_symbol`, and `underlying_symbol` is the listed stock `TSLL` |
| `contract.build_occ_symbol(underlying_symbol, expiration_date, strike, option_right)` / `contract.buildOccSymbol(underlyingSymbol, expirationDate, strike, optionRight)` | `string \| null` | automatically handles underlying normalization and `call/put/c/p`; invalid strike or right returns an empty value |
| `contract.canonical_contract(input)` / `contract.canonicalContract(input)` | `OptionContract \| null` | converges an OCC symbol, canonical contract, or legacy contract-like input into a standard contract |

## `pricing`

### Responsibilities

- default Bjerksund–Stensland 2002 price, central-difference Greeks, and IV
- European Black-Scholes-Merton price, Greeks, IV, and focused Rust-only Gamma
- intrinsic and extrinsic value
- contract-driven extrinsic value

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `pricing.price_default(input)` / `pricing.priceDefault(input)` | `number` | returns the default Bjerksund–Stensland 2002 price from `BlackScholesInput` |
| `pricing.price_black_scholes(input)` / `pricing.priceBlackScholes(input)` | `number` | returns the European Black-Scholes-Merton price from `BlackScholesInput` |
| Rust: `pricing.gamma_black_scholes(input)` | `number` | returns Gamma from `BlackScholesInput` without calculating price, normal CDF values, or the other Greeks; it uses the caller-supplied `rate` and the same validation contract as the full pricing APIs |
| `pricing.greeks_black_scholes(input)` / `pricing.greeksBlackScholes(input)` | `Greeks` | returns `delta/gamma/vega/theta/rho` from `BlackScholesInput` |
| `pricing.greeks_default(input)` / `pricing.greeksDefault(input)` | `Greeks` | central differences of the 2002 price; vega is per volatility point, theta is per day, rho is per 1% rate |
| `pricing.greek_default(input, name)` / `pricing.greekDefault(input, name)` | `number` | one `GreekName` (`delta/gamma/vega/theta/rho`) with the same finite differences as `greeks_default`, pricing only the bumps that Greek needs |
| `pricing.implied_volatility_from_price(input)` / `pricing.impliedVolatilityFromPrice(input)` | `number` | solves IV from a target option price with the 2002 price and the caller dividend yield |
| `pricing.calibrate_iv_to_mark(input)` / `pricing.calibrateIvToMark(input)` | `number \| null` | solves IV so the 2002 price at dividend yield 0 matches `mark` within 1e-4; returns `fallback_iv` when it already matches or the mark cannot be bracketed; TS memoizes results in a bounded cache |
| `pricing.intrinsic_value(spot, strike, option_right)` / `pricing.intrinsicValue(spot, strike, optionRight)` | `number` | returns intrinsic value |
| `pricing.extrinsic_value(option_price, spot, strike, option_right)` / `pricing.extrinsicValue(optionPrice, spot, strike, optionRight)` | `number` | returns `max(option_price - intrinsic_value, 0)` |
| `pricing.contract_extrinsic_value(option_price, spot, contract)` / `pricing.contractExtrinsicValue(optionPrice, spot, contract)` | `number \| null` | directly accepts canonical contract or legacy contract input and returns an empty value for invalid cases |

## `probability`

### Responsibilities

- probability that the underlying finishes inside a range at expiration

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `probability.expiry_probability_in_range(...)` / `probability.expiryProbabilityInRange(input)` | `number` | zero-drift probability from spot, bounds, years, and volatility; rate and dividend yield are validated and do not enter `z` |
| Rust: `probability.expiry_probability_in_range_with_rate(...)` | `number` | explicit-rate Rust variant for callers that should not use the default curve |
| `probability.profit_loss_scan_window(spot, implied_move, strikes)` / `probability.profitLossScanWindow({ spot, impliedMove, strikes })` | `(lower, upper)` / `{ lower, upper }` | five implied moves around spot, floored at 0, widened to every positive strike |

## `rate`

### Responsibilities

- default risk-free rate curve
- years-to-rate interpolation for default Black-Scholes and strategy valuation paths

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `RiskFreeRatePoint` | model | curve point with `years` and annualized decimal `rate` |
| `DEFAULT_RISK_FREE_RATE_CURVE` | point list | static Treasury par yield curve used by default valuation paths |
| `risk_free_rate_for_years(years)` / `rate.riskFreeRateForYears(years)` | `number` | clamps below the shortest point, clamps above the longest point, linearly interpolates between adjacent points, and falls back to `DEFAULT_RISK_FREE_RATE` only for non-finite inputs |

## `analysis`

### Responsibilities

- annualized yield
- moneyness
- OTM percentage
- assignment risk
- remaining extrinsic and ITM classification for short legs
- strike for a target delta

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `analysis.annualized_premium_yield(...)` / `analysis.annualizedPremiumYield(...)` | `number` | annualized yield based on premium, capital base, and years |
| `analysis.annualized_premium_yield_days(...)` / `analysis.annualizedPremiumYieldDays(...)` | `number` | annualized yield based on calendar days |
| `analysis.calendar_forward_factor(...)` / `analysis.calendarForwardFactor(...)` | `number` | calendar-forward factor from near and far IV terms |
| `analysis.moneyness_ratio(spot, strike)` / `analysis.moneynessRatio(spot, strike)` | `number` | `spot / strike` |
| `analysis.moneyness_label(spot, strike, option_right, atm_band?)` / `analysis.moneynessLabel(spot, strike, optionRight, atmBand?)` | `MoneynessLabel` | returns `itm/atm/otm` |
| `analysis.otm_percent(spot, strike, option_right)` / `analysis.otmPercent(spot, strike, optionRight)` | `number` | positive means OTM and negative means ITM |
| `analysis.position_otm_percent(spot, position)` / `analysis.positionOtmPercent(spot, position)` | `number \| null` | directly accepts position-shaped or legacy contract-shaped input |
| `analysis.assignment_risk(extrinsic)` / `analysis.assignmentRisk(extrinsic)` | `AssignmentRiskLevel` | returns a risk tier based on remaining extrinsic value |
| `analysis.short_extrinsic_amount(spot, positions, structure_quantity?)` / `analysis.shortExtrinsicAmount(spot, positions, structureQuantity?)` | `number \| null` | totals the remaining extrinsic dollar amount across short legs |
| `analysis.short_itm_positions(spot, positions)` / `analysis.shortItmPositions(spot, positions)` | `ShortItmPosition[]` | returns all short option legs that are ITM at the current spot |
| `analysis.strike_for_target_delta(...)` / `analysis.strikeForTargetDelta(...)` | `number` | solves for the strike that matches a target delta |
| `analysis.analyze_strategy(input, options)` / `analysis.analyzeStrategy(input, options)` | `StrategyAnalysis` | prices any option list plus stock from `avg_cost`, explicit `entry_cost`, or authoritative `cashflow`; default sections are mark and greeks; break-even, curve, peak, probability, and theta-zero run only when requested; break-even, peak, and probability share one PnL-only scan (see core semantics) |
| `analysis.calibrate_positions_to_mark(positions, input)` / `analysis.calibratePositionsToMark(positions, input)` | `OptionPosition[]` | copies positions with `snapshot.implied_volatility` re-solved by `calibrate_iv_to_mark` against the two-sided mid, else a positive mark; legs without a usable quote keep the provider IV |
| `analysis.find_theta_zero(search, theta_at)` / `analysis.findThetaZero(search, thetaAt)` | `ThetaZeroSection` | binary-searches a caller-supplied theta over New York timestamps; one hour is the default precision |

## `payoff`

### Responsibilities

- single-leg expiration payoff
- multi-leg expiration payoff
- expiration break-even points

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `payoff.single_leg_payoff_at_expiry(input)` / `payoff.singleLegPayoffAtExpiry(input)` | `number` | single-leg expiration PnL |
| `payoff.strategy_payoff_at_expiry({ legs, underlying_price_at_expiry })` / `payoff.strategyPayoffAtExpiry({ legs, underlyingPriceAtExpiry })` | `number` | multi-leg expiration PnL |
| `payoff.break_even_points({ legs })` / `payoff.breakEvenPoints({ legs })` | `number[]` | sorted expiration break-even points |

## `option_strategy`

### Responsibilities

- strategy mark-to-market PnL
- strategy-level break-even search
- strategy-level reusable break-even and PnL peak search primitives
- strategy-level curve sampling
- strategy-level Greeks aggregation
- strategy-owned serializable state, quantity, valuation context, and build-stage position totals

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `option_strategy.strategy_pnl(input)` / `optionStrategy.strategyPnl(input)` | `number` | revalues the full position set at `evaluation_time`; expired legs use intrinsic value, live legs use BSM with a risk-free rate interpolated from each leg's remaining years; when `entry_cost` is omitted, the implementation sums `avg_entry_price * quantity * 100` for each leg and multiplies by strategy `qty` |
| `option_strategy.strategy_break_even_points(input)` / `optionStrategy.strategyBreakEvenPoints(input)` | `number[]` | searches for strategy-level PnL roots inside `[lower_bound, upper_bound]` using scan plus Brent refinement and returns sorted break-even points |
| `option_strategy.unique_break_even_points(points, tolerance)` / `optionStrategy.uniqueBreakEvenPoints(points, tolerance)` | `number[]` | filters non-finite values, deduplicates near-equal roots, and returns sorted break-even points |
| `OptionPosition::from_snapshot(...)` / position object helpers | `OptionPosition` | builds a canonical position from an `OptionSnapshot`, quantity, average cost, and leg type |
| `OptionPosition::with_model_inputs(...)` / `optionStrategy.optionPositionWithModelInputs(...)` | `OptionPosition` | returns a cloned position with runtime IV and optional underlying price set for model valuation |
| `OptionPosition::with_qty_multiplier(...)` / `optionStrategy.optionPositionWithQtyMultiplier(...)` | `OptionPosition` | returns a cloned position with quantity multiplied by a strategy quantity |
| `OptionPosition::effective_iv_or(...)` / `optionStrategy.optionPositionEffectiveIv(...)` | `number` | returns snapshot IV when valid, otherwise fallback IV, otherwise a default IV |
| `OptionStrategy` | class / struct | serializable strategy-owned state for positions, quantity, current underlying price, Greeks, cost, value, PnL, cashflow, spread, risk metrics, break-even fields, optional realtime peak fields, expirations, DTE, theta, score, rank, and URL; `underlying_price` is the only current-price field |
| `OptionStrategy::calculate_position_totals()` / `OptionStrategy.calculatePositionTotals()` | `StrategyPositionTotals` | aggregates value, cost, spread, and spread rate from instance `positions` and instance `qty`, and writes the aggregate display fields back to the instance |
| `OptionStrategy::calculate_cost_from_positions()` / `OptionStrategy.calculateCostFromPositions()` | `Decimal` / `number` | build/preview helper that explicitly overwrites instance `cost` from positions; runtime callers should preserve true database/order-derived cost instead |
| `OptionStrategy::calculate_value/pnl/spread/greeks()` / `OptionStrategy.calculateValue/Pnl/Spread/Greeks()` | field value | refreshes display metrics from current instance state without implicitly resetting entry cost |
| `OptionStrategy::find_break_even_left/right(input)` / `OptionStrategy.findBreakEvenLeft/Right(input)` | `number \| null` | scans from a strategy-selected pivot toward one boundary and refines the first finite PnL root found |
| `OptionStrategy::greek_at(price, name)` / `OptionStrategy.greekAt(price, name)` | `number` | one model Greek at `price`, equal to the matching `greeks_at` field (delta includes stock) |
| `OptionStrategy::maximize_pnl_in_range(...)` / `OptionStrategy.maximizePnlInRange(...)` | `StrategyPnlPeak` | finds the local maximum PnL point inside a supplied range |
| `OptionStrategy::pnl_peak_from_current(input)` / `OptionStrategy.pnlPeakFromCurrent(input)` | `StrategyPnlPeak \| null` | starts at the current price, follows the PnL-improving side, and returns the nearby positive PnL peak; it does not encode downstream strategy-specific BE/open-side orchestration |

## `chain`

### Responsibilities

- filtering snapshots by contract criteria
- finding a single snapshot
- producing expiration-date lists

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `chain.list_snapshots(...)` / `chain.listSnapshots(...)` | `OptionSnapshot[]` | supports filtering by OCC symbol or by `expiration + strike + right`; preserves the original chain order |
| `chain.find_snapshot(...)` / `chain.findSnapshot(...)` | `OptionSnapshot \| null` | returns the first matching snapshot |
| `chain.expiration_dates(...)` / `chain.expirationDates(...)` | `{ expiration_date, calendar_days }[]` | auto-deduplicates and sorts by `calendar_days` and `expiration_date` |

## `execution_quote`

### Responsibilities

- unified quote extraction
- `ExecutionLeg` construction
- order-leg and roll-leg construction
- roll-request normalization
- best/worst quote ranges and limit prices derived from progress

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `execution_quote.quote(input)` / `executionQuote.quote(input)` | `OptionQuote \| null` | accepts `quote`, `snapshot`, `position`, `leg`, and legacy flat quote payloads |
| `execution_quote.limit_price(input)` / `executionQuote.limitPrice(input)` | `number` | accepts `execution.limit_price`, `price`, string values, and empty values |
| `execution_quote.leg_type(input)` / `executionQuote.legType(input)` | `string \| null` | normalizes `side + position_intent + contract` into `longcall/shortcall/longput/shortput` |
| `execution_quote.roll_request(input)` / `executionQuote.rollRequest(input)` | `RollRequest \| null` | accepts either `target_contract` or `new_strike + new_expiration` |
| `execution_quote.leg(input)` / `executionQuote.leg(input)` | `ExecutionLeg \| null` | canonical builder for a single execution leg |
| `execution_quote.order_legs(input)` / `executionQuote.orderLegs(input)` | `ExecutionLeg[]` | builds open or close legs from positions |
| `execution_quote.roll_legs(input)` / `executionQuote.rollLegs(input)` | `ExecutionLeg[]` | builds roll legs from old positions and a target snapshot |
| `execution_quote.best_worst(input, structure_quantity?)` / `executionQuote.bestWorst(input, structureQuantity?)` | `ScaledExecutionQuoteRange` | accepts positions or legs and returns the best/worst range |
| `execution_quote.scale_quote(input)` / `executionQuote.scaleQuote(input)` | `ScaledExecutionQuote` | scales a single price by structure quantity |
| `execution_quote.scale_quote_range(input)` / `executionQuote.scaleQuoteRange(input)` | `ScaledExecutionQuoteRange` | scales a range by structure quantity |
| `execution_quote.limit_quote_by_progress(input)` / `executionQuote.limitQuoteByProgress(input)` | `number` | `progress = 0` means best price and `1` means worst price; percentage-style inputs are also accepted |
| `execution_quote.progress_of_limit(input)` / `executionQuote.progressOfLimit(input)` | `number` | maps a limit quote back into `[0, 1]` progress |

## `snapshot`

### Responsibilities

- extracting contracts from snapshots
- spread and spread percent
- basic snapshot validity
- liquidity classification

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `snapshot.contract(snapshot)` | `OptionContract \| null` | accepts both canonical and legacy `snapshot.contract` shapes |
| `snapshot.spread(snapshot)` | `number` | missing bid or ask is absorbed as `0` |
| `snapshot.spread_pct(snapshot)` / `snapshot.spreadPct(snapshot)` | `number` | returns `0` when the price is close to `0` |
| `snapshot.is_valid(snapshot)` / `snapshot.isValid(snapshot)` | `boolean` | returns `true` when the contract is valid and `asOf/timestamp` is non-empty |
| `snapshot.liquidity(snapshot)` | `boolean \| null` | combines spread, delta, and DTE into a liquidity classification |

## `url`

### Responsibilities

- OptionStrat underlying paths
- OptionStrat leg fragments, stock fragments, and full URLs
- URL merging
- URL and leg-fragment parsing

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `url.to_optionstrat_underlying_path(symbol)` / `url.toOptionstratUnderlyingPath(symbol)` | `string` | converts a display symbol into an OptionStrat path |
| `url.from_optionstrat_underlying_path(path)` / `url.fromOptionstratUnderlyingPath(path)` | `string` | converts an OptionStrat path back into a display symbol |
| `url.build_optionstrat_leg_fragment(input)` / `url.buildOptionstratLegFragment(input)` | `string \| null` | builds a single option-leg fragment |
| `url.build_optionstrat_stock_fragment(input)` / `url.buildOptionstratStockFragment(input)` | `string \| null` | builds a stock fragment |
| `url.build_optionstrat_url(input)` / `url.buildOptionstratUrl(input)` | `string \| null` | builds a full OptionStrat URL |
| `url.merge_optionstrat_urls(...)` / `url.mergeOptionstratUrls(...)` | `string \| null` | merges multiple URLs |
| `url.parse_optionstrat_url(url)` / `url.parseOptionstratUrl(url)` | `ParsedOptionStratUrl` | parses the base URL structure |
| `url.parse_optionstrat_leg_fragments(...)` / `url.parseOptionstratLegFragments(...)` | `StrategyLegInput[]` | parses leg fragments into canonical strategy legs |

## `display`

### Responsibilities

- strike formatting
- compact contract display
- option-right codes

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `display.format_strike(strike)` / `display.formatStrike(strike)` | `string` | removes insignificant trailing zeros |
| `display.position_strike(position)` / `display.positionStrike(position)` | `string` | returns `-` when the position cannot be parsed |
| `display.compact_contract(contract?, expiration_format?)` / `display.compactContract(contract?, expirationFormat?)` | `string` | returns values such as `615C@04-19`; returns `-` when parsing fails |
| `display.contract_display(contract?, expiration_format?)` / `display.contractDisplay(contract?, expirationFormat?)` | `ContractDisplay \| null` | returns `{ strike, expiration, compact, optionRightCode }` |
| `display.option_right_code(option_right)` / `display.optionRightCode(optionRight)` | `OptionRightCode` | `call -> C`, `put -> P` |

## `expiration_selection`

### Responsibilities

- weekly expiration selection
- standard monthly expirations

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `expiration_selection.nearest_weekly_expiration(anchor_date)` / `expirationSelection.nearestWeeklyExpiration(anchorDate)` | `string` | returns the nearest weekly expiration in the week containing the anchor date |
| `expiration_selection.weekly_expirations_between(start_date, end_date)` / `expirationSelection.weeklyExpirationsBetween(startDate, endDate)` | `string[]` | returns weekly expirations inside the range |
| `expiration_selection.standard_monthly_expiration(year, month)` / `expirationSelection.standardMonthlyExpiration(year, month)` | `string` | returns the standard third Friday expiration |

## `numeric`

### Responsibilities

- normal-distribution helpers
- rounding
- `linspace`
- Brent solving

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `numeric.normal_cdf(x)` / `numeric.normalCdf(x)` | `number` | standard normal CDF |
| `numeric.normal_pdf(x)` / `numeric.normalPdf(x)` | `number` | standard normal PDF |
| `numeric.round(value, decimals)` | `number` | rounds to a fixed number of decimal places |
| `numeric.linspace(start, end, count)` | `number[]` | generates an evenly spaced sequence |
| `numeric.brent_solve(...)` / `numeric.brentSolve(...)` | `number` | Brent root finding |
| `numeric.refine_bracketed_root(...)` / `numeric.refineBracketedRoot(...)` | `number` | root refinement for already bracketed functions |
| `numeric.evaluate_points(points, evaluate)` / `numeric.evaluatePoints(points, evaluate)` | `number[]` | evaluates a function at finite points and rejects non-finite outputs |
| `numeric.scan_range_extrema(...)` / `numeric.scanRangeExtrema(...)` | `RangeExtrema` | scans a range for minimum and maximum evaluated values |

## `market_structure`

### Responsibilities

- gamma-exposure calculation
- filtering market-structure records
- strike-level aggregation

### API

| API | Returns | Semantics |
| --- | --- | --- |
| `market_structure.gamma_exposure(record, underlying_price)` / `marketStructure.gammaExposure(record, underlyingPrice)` | `number \| null` | computes signed gamma exposure, positive for calls and negative for puts |
| `market_structure.gamma_exposure_with_mode(record, underlying_price, mode)` / `marketStructure.gammaExposure(record, underlyingPrice, mode)` | `number \| null` | computes signed gamma exposure using either `gex_proxy` or `dealer_view` mode |
| `market_structure.filter_market_structure_records(records, filters)` / `marketStructure.filterMarketStructureRecords(records, filters)` | `MarketStructureOptionRecord[]` | applies expiration, right, strike, DTE, and open-interest filters |
| `market_structure.analyze_market_structure(records)` / `marketStructure.analyzeMarketStructure(records)` | `MarketStructureAnalysis` | aggregates records into strike levels, exposure totals, put/call ratios, and warning labels |
| `market_structure.analyze_market_structure_with_options(records, options)` / `marketStructure.analyzeMarketStructure(records, options)` | `MarketStructureAnalysis` | aggregates records into strike levels using the selected exposure mode |

## `liquidity`

Rust exposes a `liquidity` module for constructing and aggregating
`LiquidityOptionData`, `LiquidityStats`, `LiquidityData`, and
`LiquidityBatchResponse`. TypeScript exposes the same model types from the root
package types but does not currently expose a dedicated `liquidity` namespace.

## `math`

The `math` namespace is currently exposed from the root and includes:

- `math.black76`
- `math.bachelier`
- `math.american`
- `math.barrier`
- `math.geometricAsian` / `math.geometric_asian`

Its stable mirrored contract is documented separately in `internal-math-kernels.md`.

## Adapter Boundary

Alpaca-specific mapping capabilities are intentionally not part of the core public API. Their contract lives in:

- `../../alpaca-facade/api/alpaca-adapter-api.md`
