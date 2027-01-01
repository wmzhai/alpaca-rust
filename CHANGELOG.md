# Changelog

## Unreleased

## v0.35.15 - 2027-01-01

- Add shared OptionStrat-caliber implied volatility calibration (`pricing::calibrate_iv_to_mark` / `pricing.calibrateIvToMark` and `analysis::calibrate_positions_to_mark` / `analysis.calibratePositionsToMark`) in both Rust and TypeScript `alpaca-option`: solves for IV against two-sided mid (or mark) under the default American model with `dividend_yield = 0` and the active/provided treasury curve, prioritizing each leg's quote-aligned `snapshot.underlying_price` and falling back to provider IV when unbracketable, with matching parity fixtures and spec docs.
- Accelerate `alpaca-option` strategy analysis in Rust and TypeScript: introduce single-Greek evaluation (`pricing::GreekName`, `pricing::greek_default`, `OptionStrategy::greek_at`), switch `theta_zero`, directional peak search, and target-delta strike lookup away from full 5-Greek finite differences, replace delta-based turning-point scans with a shared single-pass PnL-only characteristics scan (`break_even` / `peak` / `probability`) supporting `PriceSearch::{implied_move, samples}` (`profit_loss_scan_window` is now public), use exact knot linear interpolation for fully expired books, and memoize per-leg values within each `analyze_strategy` call.
- Standardize `alpaca-facade` snapshot and option-chain mapping on `dividend_yield = 0` using `pricing::calibrate_iv_to_mark`: remove `AlpacaDataConfig` and all `dividend_yield` parameters from `map_snapshot*`, `map_live_snapshots*`, `live_option_chain*`, and `apply_optionstrat_premium_model`, updating facade docs, spec, and tests.

## v0.35.14 - 2026-12-28

- Add fractional equity order support in `alpaca-trade`: change `SubmitOrderRequest::Simple.qty`, `SubmitOrderRequest::simple`, and `CreateRequest::simple` from `i32` to `Decimal`; force cancel-and-recreate transitions in `is_replace_compatible` when fractional quantities or `extended_hours` flags differ; tighten `CreateRequest::validate` for fractional/notional/MLEG order shapes; stop `WaitFor::Filled` early on failed-terminal statuses; add `AssetAttribute::HasOptionsExtendedHours` and `#[serde(other)] Unknown` for forward-compatible asset deserialization; and add a live Paper API fractional equity lifecycle contract test.
- Align `alpaca-mock` fractional and notional order behavior with official Alpaca Trading API rules: enforce account `fractional_trading`, per-symbol `MockAssetRules` (`fractionable` and `fractional_eh_enabled`, configurable via `with_asset_rules` and `POST /admin/assets/{symbol}`), option/MLEG integer quantity checks, fractional buy `$1.00` minimum cost basis, prohibition of fractional short selling, `qty_available` reservation across open closing orders, 9-decimal notional fill calculation, and official `PATCH /v2/orders/{id}` restrictions on fractional/notional orders; add integration coverage in `crates/alpaca-mock/tests/fractional_orders.rs`.

## v0.35.13 - 2026-12-25

- Pin the Rust toolchain to `1.101.0` (`rust-toolchain.toml`, workspace `rust-version`, and `github-pages.yml`) and upgrade `ts-rs` to `12.0` (updating `alpaca-option` TypeScript boundary tests to `Config::from_env()`).
- Replace `fs2` in `alpaca-trade` integration tests with Rust standard library `std::fs::File::lock()`, remove unused dev-dependencies from `alpaca-http` and `alpaca-mock`, and update workspace JavaScript tooling (`pnpm` `12.30.1`, `TypeScript` `7.1.2`, `React` `19.3.1`).

## v0.35.12 - 2026-12-20

- Upgrade `alpaca_option::iv_window::interpolate_term_iv` from linear-IV interpolation to total-variance (`sigma^2 * T`) linear interpolation with invalid-node filtering, calendar no-arbitrage non-negative variance-slope right extrapolation, and a zero-allocation fast path on sorted inputs; add `interpolate_term_iv_bounded` to cap extrapolation distance while preserving `TermIvQuality` (`Observed`, `Interpolated`, `Extrapolated`, `Unavailable`).

## v0.35.11 - 2026-12-19

- Fix `alpaca-time` `after_hours_close` on early-close trading days to `17:00 ET` and enforce calendar-aware U.S. 24/5 overnight windows in `is_overnight_window` / `isOvernightWindow` so weekends, market holidays, and post-early-close hours no longer route to stale `BOATS` feeds; add `EquitySession` (`Premarket`, `Regular`, `AfterHours`, `Overnight`, `Closed`) and `equity_session_at` / `equity_session_now` / `is_equity_closed_at` / `is_equity_closed_now` in both Rust and `@alpaca/time`.
- Add unified 24/7 stock quote resolution (`StockQuote`, `resolve_stock_quote`, `fetch_stock_quotes`, `fetch_stock_quote`, and `AlpacaData::{stocks, stock, live_stock_quotes, live_stock_quote, watch_stocks, refresh_stocks}`) in `alpaca-facade`: lock closed-session prices to the last completed trading day's official SIP close (`daily_bar.c` with `prev_daily_bar.c` fallback), fetch `BOATS` + `SIP` concurrently during real overnight windows with session-start timestamp freshness and stub-quote filtering, and route `bars_request` and `snapshot_stock_prices` to `SIP`.

## v0.35.10 - 2026-12-17

- Include HTTP status, operation, and sanitized response body snippet in `alpaca_http::Error::HttpStatus` formatting to aid broker rejection diagnostics.
- Fail fast on definite HTTP 4xx (`400`/`403`/`422`) rejections in `alpaca_trade::orders::OrdersClient::create_resolved` with a single `recover_created_once` check instead of polling the full recovery backoff window.

## v0.35.9 - 2026-12-12

- Expand `DOTTED_SHARE_CLASSES` in `alpaca-data::symbols` to cover 14 dotted share classes (`BF.A`/`BF.B`, `BRK.A`/`BRK.B`, `CRD.A`/`CRD.B`, `CWEN.A`, `GEF.B`, `HEI.A`, `LEN.B`, `MOG.A`/`MOG.B`, `TAP.A`, `UHAL.B`).
- Preserve dotted stock roots in `display_stock_symbol` while normalizing OCC roots and adjusted delivery suffixes to dotless provider roots in `options_underlying_symbol`.

## v0.35.8 - 2026-12-08

- Group long-option exercise (`OPEXC`) with assignments. `option_records` now requests `OPEXC` beside `OPASN`, `OPEXP`, and `OPTRD`.

## v0.35.7 - 2026-11-29

- Keep NYSE holiday and early-close dates on the stack.
- `normal_cdf` returns immediately outside `[-38.5, 9)` and shortens the far-tail continued fraction. The checked grid stays within `1e-15` of the previous 200-step tail.
- Share one BJS-2002 `±tau` bivariate table for the process, and store reciprocal `cos²` weights.
- Prepare BJS-2002 call boundaries and European call terms once per leg. Puts still transform with the live spot.
- `OptionStrategy` caches prepared legs. `use_rate_curve` rebuilds valuation-only legs instead of dropping them. Non-finite years and negative spots fail closed.
- Cache identity includes option right and compares fields directly. A valuation-only strategy rejects `greeks_at`.

## v0.35.6 - 2026-11-29

- Pin the Rust toolchain to 1.100.1.
- Drop the duplicate `must_use` on mock position setup. `with_position_redis` stays crate-private with `PositionRedis`.
- Remove the unused `restore_positions` wrapper and the unused workspace `futures` dependency.
- Move `alpaca-time`'s `serde_json` dependency to dev-dependencies.

## v0.35.5 - 2026-11-27

- Slow the DynamicMarket ladder so opening and mid rungs wait longer. Wide Standard books add 45% and 55%. Wide Fast books add 60%. Narrow books still open at 50%.
- Same-cent rungs scan forward to the next distinct price. A widened book pauses instead of stepping through the natural price.
- Mild adverse drift below 60% stops at 60% or mid+1tick and sets `drift_accelerated`. That flag holds the defense rung until the move reaches the severe threshold. `initial_mid` stays fixed. A book that reaches 60% without that flag still jumps to 100% natural on a later mild move.

## v0.35.4 - 2026-11-26

- Add `DynamicMarket` Fast and Standard profiles, a locked initial mid and spread, and `step_dynamic_market`.
- The ladder stays a limit. Missing quotes pause. Zero fills use Recreate. Partial fills use Replace. After the last round the order is marked stalled.
- `restart` asks for one more high-band round and does not return to 40%.

## v0.35.3 - 2026-11-24

- Fix Bjerksund-Stensland 2002. `ht1` uses the time remaining `years - t1`, and `e4` uses `ln(spot * I1^2 / (I2^2 * H))`.
- The American value is at least the European value and intrinsic value.
- The at-the-money put 100/100/0.75y is 7.077381. A 180-day in-the-money put stays below the CRR price.
- Update the mixed-expiration payoff fixture to the corrected price.

## v0.35.2 - 2026-11-24

- Off session, `live_option_chain` keeps using the close to invert IV. A caller-supplied live or extended price is not reused as that close. `live_option_chain_with_iv_price` reuses a price already taken from `get_prices_for_iv_calculation`.
- Off session, mapping skips the extra stock snapshot request when the snapshot only reads the IV price.
- Pin the Rust toolchain to 1.100.0.
- `@alpaca/option`: `normalInvCdf` returns the inverse standard normal CDF.
- Bump the package manager to pnpm 12.18.0.

## v0.35.1 - 2026-11-01

- Mock position import and restore use the same `mock-asset-` identity as fills. Rows left under the old symbol key are netted, including opposite signs, before the fill is applied. The surviving side keeps its own average cost.

## v0.35.0 - 2026-11-01

- `@alpaca/option`: `OptionStrategy.preparedLegs()` exposes each leg's prepared pricing inputs, `strategyLegValue(leg, price)` prices one prepared leg, and `entryValue()` returns the strategy's entry value. Callers can cache per-leg values and sum them in the same order as `markValueAt`.
- The mock stores each account's open positions in Redis and loads them when the process starts. `POST /admin/positions/import` replaces one account's positions. `POST /admin/positions/clear` removes every stored mock position.

## v0.34.6 - 2026-10-29

- `iv_window` / `ivWindow` shares the 365-day strict-less IV percentile, IV rank, term-curve interpolation quality, drawdown, EMA, Wilder ATR, IV momentum, and expected move. Replay drops samples after the as-of date and samples older than the lookback.

## v0.34.5 - 2026-10-27

- `POST /admin/accounts/import` sets an in-memory account's cash and the overview balances used by reconciliation. Later order imports keep that cash. Accounts that were not imported still start at 1,000,000.

## v0.34.4 - 2026-10-26

- `POST /admin/orders/import` writes resting equity limit orders straight into an in-memory mock account and keeps the supplied order id. The orders stay `new` with no fill, and later prices fill them under the existing limit rules.

## v0.34.3 - 2026-10-25

- Mock option and multi-leg fills move cash by the contract multiplier of 100. Equity fills stay one share per unit. This matches broker cash and order cashflow.
- Shared strategy analysis fixtures cover an unequal five-type book across expirations, and the same book after adding one long call. The historical cashflow stays fixed when that quantity changes.
- The PMCC model Greek fixture theta matches the one-sided hour-step default.
- Omitting `analyze_strategy` qty means each leg quantity is already the actual size. An explicit qty still scales that structure once.

## v0.34.2 - 2026-10-22

- `analyze_strategy` / `analyzeStrategy` prices an arbitrary option list plus stock from one shared input. Mark uses the existing two-sided mid inside the regular session and the model otherwise. Break-even, curve, peak, probability, and theta-zero are optional sections. Rust and TypeScript read the same fixture file.
- A profit pocket inside one price sample is found from a delta sign change. Probability uses that same refined peak, so the pocket is not reported as a zero chance.
- Cashflow and entry cost are compared after rounding to cents. A difference of one cent is consistent.
- `find_theta_zero` / `findThetaZero` searches a caller-supplied theta between two New York timestamps. The default precision is one hour.
- `snapshot.twoSidedMid` and `snapshot.quoteMidOptionValue` mirror the Rust quote-mid rule: round each live mid to cents, then multiply by the signed contract quantity.

## v0.34.1 - 2026-10-21

- Several-expiration profit and loss scans use five implied moves around the spot, then expand to every positive strike. The lower bound may be 0. The extrema also price the underlying at 0 and still approach 100 times spot. `price_default` / `priceDefault` returns the American intrinsic value at spot 0: a call is 0 and a put is the strike. European pricing and the other positive-input checks stay unchanged. Spot 0 is not a breakeven sample. One expiration still uses the strike knots, including 0.

## v0.34.0 - 2026-10-21

- The GitHub Release job accepts a changelog heading of `## vX.Y.Z` or `## vX.Y.Z - YYYY-MM-DD`. v0.33.7 through v0.33.9 failed that job because their headings include a date.
- Several-expiration profit and loss scans cover two nearest-expiration implied moves around the spot and the strikes. The lower bound is 0.1 when that span crosses zero. A non-finite sample is dropped. One expiration still prices the intrinsic knot at zero.

## v0.33.9 - 2026-10-20

- Default theta is a one-sided step of at most one hour, `(price sooner - price now) / days`. At expiration, call delta is 1 at or above the strike and put delta is 0 there. Rust and TypeScript match.
- `profitLossBounds` / `profit_loss_bounds` finds the best and worst PnL. One expiration uses the strike knots out to 100 times spot and treats a still-sloping wing as unlimited. Several expirations use derivative zeros inside the five-move window and the value approached at 100 times spot.
- `strategyCollateral` / `strategy_collateral` returns dollar margin for naked shorts, cash-secured puts, credit spreads, short straddles and strangles, ratio spreads, synthetics, and combos. Other structures return nothing.
- `chanceOfProfit` / `chance_of_profit` turns any number of directed breakevens into one probability of profit. Each point adds or removes the zero-drift lognormal mass below it. `directedBreakEvens` and `polishedDirectedBreakEvens` supply the points and their directions. Rate and dividend stay out of this chance. Rust and TypeScript share the formula.
- `greekDefault` and `OptionStrategy.greekAt` price one of delta, gamma, vega, theta, or rho. The central-difference formulas match `greeksDefault`, including Rho per 1% rate. A host can draw the selected Greek without recomputing the other four.

## v0.33.8 - 2026-10-18

- Option activity reads requested for assignments and expirations also include `OPTRD`. `OptionActivityRecords` keeps those rows so a host can use the stock delivery quantity instead of assuming 100 shares per contract.

## v0.33.7 - 2026-10-15

- `OptionSnapshot` and `OptionChainRecord` carry `daily_volume` from the option snapshot daily bar volume. The TypeScript `OptionChainRecord` includes the same optional field.
- `OptionChainRecord` carries optional `open_interest`. Mapping a chain from snapshots leaves it unset so the host can fill the contracts API value.

## v0.33.6

- `bivariate_normal_cdf` and `bivariateNormalCdf` use a 16-point Gauss-Legendre rule on the Drezner-Wesolowsky arcsine integral. The 256-panel Simpson integrator is removed. Rust and TypeScript share the same nodes. Bjerksund-Stensland 2002 prices and default Greeks call this function.

## v0.33.5

- The default theoretical price is Bjerksund–Stensland 2002 through `price_default` / `priceDefault`. `price_black_scholes` remains the European formula. A call with zero dividend yield matches that European price. A put can include early-exercise value.
- Default Greeks are central differences of the 2002 price. Vega is per volatility point, theta is per day, and rho is per 1% rate. `greeks_black_scholes` stays analytical and European.
- `implied_volatility_from_price` inverts the 2002 price with the caller dividend yield. The default upper bound is 20. European inversion remains `implied_volatility_black_scholes`.
- Expiry probability uses zero drift, `z = ln(target / spot) / (σ √t)`. Rate and dividend yield are validated and do not enter `z`.

## v0.33.4

- `mergeOptionstratUrls` keeps stock fragments and combines the same underlying by share quantity and weighted average cost. Option legs stay separate. The TypeScript and Rust helpers match.
- Pin the package manager and the GitHub Pages workflow to pnpm 12.10.1.

## v0.33.3

- `options_underlying_symbol` and `display_stock_symbol` strip a trailing OCC adjustment digit, so stock lookups for `ETHA1` use the listed symbol `ETHA`.
- `parse_occ_symbol` and `parseOccSymbol` keep the original `occ_symbol` and set `underlying_symbol` to that listed stock. OptionStrat compact rebuild still uses the raw OCC prefix, and `build_occ_symbol` does not strip the digit.
- Historical stock bar payloads may omit `currency`. `BarsResponse` and `BarSingleResponse` default that field.

## v0.33.2

- Raised the workspace Rust version, toolchain pin, in-workspace crate pins, and GitHub Pages workflow to Rust 1.99.0.


## v0.33.1

- `alpaca-option` can install a process-wide Treasury curve. `risk_free_rate_for_years` uses that curve until `clear_risk_free_rate_curve`. `OptionStrategy::prepare` copies the active curve so one valuation does not observe a later replacement. The compiled fallback curve is the 2026-09-30 Treasury par yield curve. Each leg interpolates that curve by its own remaining maturity.

## v0.33.0

- `Asset` deserializes official payloads that omit optional `cusip`, `borrow_status`, and `attributes`.
- `alpaca-mock` forwards `GET /v2/assets` and `GET /v2/assets/{symbol_or_asset_id}` to the official Trading API and returns the upstream status and body unchanged. Keys prefixed with `PK` use Paper; other keys use the live Trading host.

## v0.32.9

- Moved the workspace HTTP client to `reqwest` 0.13.

## v0.32.8

- Raised the workspace Rust version, toolchain pin, and GitHub Pages workflow to Rust 1.98.1.
- Removed unused direct dependencies: `chrono` from `alpaca-option`, `futures` from `alpaca-facade`, and `url` from `alpaca-rest-http`.
- Aligned in-workspace crate version pins and public install snippets to `0.32.8`.

## v0.32.7

- Pin the workspace package manager to pnpm 12.6.0, allow the `core-js` and `esbuild` install scripts, and use pnpm 12.6.0 in the GitHub Pages workflow.

## v0.32.6

- `live_option_chain` keeps mapped option quotes when stock snapshot or close-price fetch fails after `chain_all`. A known underlying price is applied to every display symbol in that chain, including adjusted OCC roots such as `SOUN2`.

## v0.32.5

- DynamicLimit now keeps advancing `percentage_step` in the same interval when the rounded limit price is unchanged, until the price moves or the order becomes Limit. `continue_dynamic_*` ignores the interval so hosts can keep advancing after a clamp.

## v0.32.4

- Added `OptionSnapshot::two_sided_mid` and `quote_mid_option_value` so hosts can mark live option value from real bid/ask mids without reading the clock in `alpaca-option`.

## v0.32.3

- `CachedClient` stock, option, and bar entries now expire after a configurable `price_ttl` (default 15 seconds). Expired values and unavailable keys are refetched on the next read; `refresh_*` still updates subscribed keys immediately.
- `AlpacaData` enriched option cache uses the same price TTL as the underlying `CachedClient`.
- `AlpacaData::get_prices_for_iv_calculation` now reads live stock snapshots from the raw client during regular session instead of `CachedClient`, so Build and IV mapping cannot reuse a process-lifetime snapshot.

## v0.32.2

- DynamicMarket now keeps advancing `percentage_step` in the same interval when the rounded limit price is unchanged, until the price moves or the order becomes Market.

## v0.32.1

- Reformatted internal option, facade, and stock snapshot helpers without changing public APIs.

## v0.32.0

- Added `alpaca-data` crypto spot HTTP coverage for historical bars, quotes, and trades, plus latest bars, quotes, trades, orderbooks, and snapshots on `/v1beta3/crypto/{loc}/...`. `preferred_location()` defaults to Alpaca US. Crypto perpetual futures, websocket streams, and trading-side crypto APIs remain out of scope.
- Failed-terminal replacements now resolve to a still-active or filled direct predecessor (`new`, `accepted`, `partially_filled`, or `filled`) during both immediate replace completion and later `get_effective` synchronization. Callers must inspect `OriginalOrderTerminal` status instead of assuming the original is terminal.
- Outside regular session, option snapshot mapping ignores provider IV/Greeks even when they look valid. IV is inverted from bid/ask mid and `get_prices_for_iv_calculation`; snapshot Greeks and `underlying_price` use that same close-state stock. Bid/ask stay provider quotes. Regular-session valid provider IV/Greeks are unchanged.

## v0.31.6

- Added `alpaca-data::stocks::Snapshot::reference_price()` for the newer of last trade and an uncrossed quote midpoint, without changing `Snapshot::price()`.
- Added `alpaca_facade::live_option_chain` as a raw `chain_all` plus stateless mapping helper that fills missing IV-calculation prices without `CachedClient`.
- Raised the workspace Rust version and pinned toolchain and GitHub Pages builds to Rust `1.98.0`.

## v0.31.5

- Removed the unused `alpaca-trade` dependency from `alpaca-facade`.

## v0.31.4

- Treat Alpaca replace `422 order parameters are not changed` as a no-op success in `replace_resolved`, returning the current effective order instead of polling `recover_replace`.

## v0.31.3

- Distinguished cancellation after a partial fill from cancellation after a full fill, exposing broker fill evidence to callers so they do not promote unfilled canceled orders to fills.
- Restricted native price replacements to broker-replaceable active orders and prevented recreate transitions for canceled orders with fill evidence.

## v0.31.2

- Removed the account-level `structure_quantity` positions helper so consumers cannot infer a trade's order quantity by aggregating shared OCC positions across independent trades.

## v0.31.1

- Made direct replace and recreate transitions require a stable successor client order ID, recover an existing successor before broker mutation, validate replacement ancestry, and preserve a filled predecessor as the canonical result when a late rejected successor is observed.

## v0.31.0

- Added a 10-second live-market-data poller to `alpaca-mock` for resting `Day`/`GTC` simple stock, simple option, and option `MLEG` limit orders, with independent batched stock/option snapshots, override precedence, retry-on-failure behavior, post-I/O state rechecks, and exactly-once fill accounting.
- Documented that Paper order-ID pagination can return arbitrary overlapping windows, requiring stable duplicates to be merged by broker order ID and changing duplicates to be resolved with exact lookups.
- Reconciled cached stock and raw option snapshots against each captured requested set, removing requested-but-omitted stale values, exposing unavailable counts, ignoring unexpected response keys, and preserving all cache state when the provider returns an error.
- Propagated enriched option and bar refresh failures to hosts, aligned successful-empty timestamps, and serialized facade option watch, miss, rebuild, OptionStrat resolution, and clear operations behind one lifecycle gate so an in-flight refresh cannot undo a completed clear.
- Added deterministic runtime stock-market controls to `alpaca-mock`: `POST /admin/market-data/stocks/{symbol}` updates a controlled stock snapshot and fills newly marketable open equity limit orders once, while `GET /v2/stocks/{symbol}/snapshot` exposes that snapshot through `alpaca-data` clients with configurable base URLs.
- Added a Rust-only `alpaca-option` Black-Scholes Gamma API that preserves the existing pricing validation and rate contract while avoiding price, normal CDF, and full-Greeks calculations.
- Switched all `alpaca-mock` parent and nested order IDs to raw UUID v4 values and added cross-account create/replace regression coverage, preventing concurrent virtual accounts from generating colliding broker order IDs.
- Resolved failed-terminal replacements to their filled predecessors during both immediate replace completion and later effective-order synchronization, preventing rejected replacements from hiding real fills.
- Added a standalone `alpaca-mock` replacement-race fixture and network regression coverage for the broker ordering race.

## v0.30.0

- Aligned the adopted non-crypto Trading REST surface with Alpaca Trading API `2.0.1`, binding all 38 adopted operations to their exact source, mock route, request, response, status, and network-scenario contracts.
- Added the distinct activity-by-type endpoint, typed asset/calendar/clock/portfolio contracts, order cursors and nested reads, advanced order instructions, corrected position-close responses, complete watchlist lifecycles, and option exercise/do-not-exercise support.
- Added `SubmitOrderRequest` builders for client order IDs and explicit simple-order position intent.
- Made client-ID creates recoverable after ambiguous request failures with recovered-order shape validation.
- Made strict recreate transitions require a stable client order ID and preserve parent or nested child fill evidence instead of creating a duplicate replacement.
- Aligned fractional-share order validation with observed Paper behavior: create requests accept `day` market, limit, stop, and stop-limit orders, while replacement quantities remain whole-share only.
- Replaced recursive order legs with typed `OrderLeg` values, made order reads accept an explicit `GetRequest`, reused `Order` for position-close responses, and aligned public account, asset, position, and watchlist fields with current requiredness and typed values.
- Expanded `alpaca-mock` into a stateful HTTP implementation for all 38 adopted operations, including assets, option contracts, calendars, clocks, portfolio history, configurations, watchlists, strict order status codes, and position instructions.
- Replaced local, fixture-based, silent-skip, and in-process API-crate tests with fail-fast network-only suites that exercise canonical APIs or a standalone mock service through the public clients. Thirty-seven operations completed full Paper/mock scenario closure; do-not-exercise has a verified raw Paper strict-empty `200` and a passing mock scenario, while its Paper exact-scenario cleanup replay remains explicitly unclaimed.
- Updated the crate README, Trading coverage baseline, testing guide, mainline guide, and resource references for the new contracts and migration points.

## v0.29.0

- Aligned the adopted surface with Alpaca Market Data API `1.1`, including conditional dispatch to all eight single-symbol stock routes while preserving the canonical public request and response APIs.
- Expanded Corporate Actions with typed regions, all 15 action types, currency, ISIN, subtype, partial-call, reorganization, and nested stock-movement fields plus complete pagination merging.
- Strengthened Market Data coverage auditing and real Paper-key integration tests, while deferring Index endpoints until the required entitlement is available.
- Raised the workspace Rust version and pinned toolchain and GitHub Pages builds to Rust `1.97.0`.

## v0.28.0

- Added `dealer_view` market-structure exposure mode alongside the existing `gex_proxy` mode.
- Added mode-aware market-structure analysis options in the Rust crate and TypeScript package while preserving `gex_proxy` as the default.
- Changed market-structure call and put wall selection to rank by absolute gamma strength so dealer-view sign reversal does not fall back to open interest.
- Removed deprecated PDT/DTBP fields from the `alpaca-trade` account and account-configuration models after Alpaca removed them from Trading API responses.
- Added `crypto_status` to the `alpaca-trade` account model and aligned `alpaca-mock` account responses plus API coverage metadata with the current Trading API schema.

## v0.27.2

- Fixed `alpaca-mock` to reject non-positive simple order and replace `limit_price` values while preserving negative `mleg` credit limit prices.
- Added regression coverage for simple create/replace rejection and `mleg` credit limit acceptance.

## v0.27.1

- Preserved signed OptionStrat URL premiums in the Rust and TypeScript helpers so calibrated residual legs can emit costs such as `@-1.92`.
- Added public API boundary coverage for building, parsing, and merging signed OptionStrat premiums.

## v0.27.0

- Bumped the publishable Rust workspace, website metadata, generated docs metadata, and public install snippets to `0.27.0`.
- Updated the public `alpaca-trade` reference to document the current activity, order lifecycle, and position reconciliation helpers.
- Updated the public `alpaca-option` reference and API spec to cover market structure, liquidity model types, risk-free-rate exports, option-strategy state, and numeric search helpers.
- Aligned testing, examples, troubleshooting, and release docs with the current mainline test names, mock lifecycle example, pnpm website build command, and publishing order.

## v0.26.1

- Added a static Treasury risk-free-rate curve and wired Black-Scholes defaults, option strategy mark/Greeks, and probability calculations to use term-specific rates.
- Added matching TypeScript rate exports for `@alpaca/option`.
- Reworked OptionStrat URL imports to use URL premiums as IV calculation inputs and repair per-leg IV/Greeks with explicit pricing references.
- Preserved caller-supplied option valuation spot prices while mapping live snapshots, only fetching missing symbols through the IV calculation price source.
- Added SMH diagonal fixed-IV payoff regression coverage.

- Fixed non-regular option valuation stock prices to fetch completed trading-day closes from SIP regular-session bars, avoiding BOATS overnight daily timestamps being filtered out as the wrong date.
- Added `AlpacaData::get_prices_for_iv_calculation` as the single Decimal stock-price source for IV and Greeks calculation, using realtime stock snapshots during regular sessions and one batched daily-bars request outside regular sessions.
- Reworked facade option snapshot mapping so underlying spot references flow through Decimal maps and only convert to `f64` at the `alpaca-option` pricing boundary.
- Changed option market data mirror Greeks and implied volatility to deserialize as finite `f64` values instead of `Decimal`, keeping fixed-precision decimals for prices and cash-like fields.
- Aligned `alpaca-facade` option snapshot fallback pricing so repaired IV and Greeks use explicit pricing references: regular-session repair uses realtime stock snapshots, while non-regular repair uses the latest stock daily-bar close at the last completed trading-day close timestamp.
- Documented the new pricing-reference helpers and daily-bars-only non-regular close behavior.
- Raised the repository Rust toolchain, workspace `rust-version`, and GitHub Actions Rust setup to `1.96.0`.
- Normalized `Execution` order prices to two decimal places for limit, dynamic-limit, and dynamic-market flows before submission or progress reporting.
- Updated OptionStrat URL helpers to accept signed short quantities such as `.IWM260605C285x-2@0.9` while preserving legacy `-.CONTRACTx2` parsing.
- Changed generated short option-leg fragments to the signed-quantity form `.CONTRACTx-2@...` in the Rust and TypeScript helpers.

## v0.26.0

- Bumped the entire publishable workspace to `0.26.0` and aligned all in-workspace dependency pins.
- Updated all public versioned snippets and release metadata (README/docs/release checklist/website metadata).
- Regenerated doc metadata output to keep docs pages consistent with the new version.

## v0.25.4

- Added realtime option strategy peak fields for exposing current-curve maximum profit price, profit, and unit mark value.
- Reworked `OptionStrategy` realtime PnL peak search to scan the full configured price interval and refine the best candidate, avoiding local-peak misses on diagonal/calendar curves.
- Mirrored the peak search and serialization changes in the TypeScript package and documented the expanded public API.

## v0.25.3

- Added shared `OptionPosition` helpers for snapshot-based construction, model input overrides, quantity scaling, and effective IV fallback.
- Extended `OptionStrategy` with serializable strategy-owned state fields plus reusable break-even search, PnL peak search, and break-even de-duplication primitives for downstream strategy implementations.
- Mirrored the new option strategy helpers in the TypeScript package and documented the expanded `alpaca-option` public API.

## v0.25.2

- Simplified option strategy valuation inputs so public payoff, break-even, curve, and model Greeks APIs use `OptionPosition` directly.
- Added a root `VERSION` file initialized from the current workspace version.
- Removed the `alpaca-facade` option-chain convenience API so option-chain callers use the lower-level `alpaca-data` client directly.
- Added default risk-free rate semantics for option pricing helpers and related probability/payoff flows.
- Bumped the full Rust workspace, website package metadata, generated docs metadata, release checklist, and public install snippets to `0.25.2`.

## v0.25.1

- Bumped the full Rust workspace, website package metadata, and public install snippets to `0.25.1`.
- Fixed stale documentation site examples that still showed older crate versions on Getting Started and Installation pages.
- Kept GitHub Pages deployment in the tag-only release flow while aligning release guards to `main`.
- Added exact option expiration request support so option-data callers can request a specific contract expiration instead of only range-style filtering.
- Exported shared stock symbol helpers from `alpaca-trade` for downstream strategy and application code.
- Improved live tooling dotenv discovery by walking parent directories for the workspace environment file.
- Reduced generated TypeScript binding noise for option positions and tightened OptionStrat parsing around implicit quantities and non-custom build URLs.
- Carried forward the release workflow guard fix so tag releases validate against `main`, matching the current repository default branch.

## v0.24.8

- Removed publish-time version pins from cross-crate `dev-dependencies` so release packaging no longer forms a registry cycle between `alpaca-rest-http`, `alpaca-data`, `alpaca-trade`, and `alpaca-mock`.
- Simplified the release pipeline to focus on docs generation, site builds, and crate publication, leaving full Rust compilation and test coverage outside the release path.
- Rolled the partially published `v0.24.7` attempt forward into the next patch release so all public crates can ship from one clean source version.

## v0.24.7

- Aligned the repository toolchain override with the published workspace floor by changing `rust-toolchain.toml` from `1.95.0` to `1.94.1` and installing `rustfmt` there as well.
- Rolled the failed `v0.24.6` tag attempt forward into the next patch release so the release workflow can execute from a corrected tagged commit.

## v0.24.6

- Lowered the library workspace `rust-version` floor from `1.95.0` to `1.94.1` after confirming the published Rust crates still build and pass their key tests on `1.94.1`.
- Fixed the release workflow Rust toolchain setup so `cargo fmt --check` runs with the required `rustfmt` component installed.
- Rolled the failed `v0.24.5` tag attempt forward into the next patch release so the release workflow can rerun from a corrected tagged commit.

## v0.24.5

- Reorganized the public documentation and website around the current three-layer Rust workspace: foundation SDK crates, semantic crates, and the `alpaca-facade` composition layer.
- Added publish-ready crate metadata and public READMEs for `alpaca-time`, `alpaca-option`, and `alpaca-facade`.
- Clarified that the TypeScript workspace packages are optional plus features for repo consumers, not the primary published system surface.
- Extended the release checklist, docs metadata generation, and GitHub release automation to cover all eight published Rust crates.
- Removed the remaining product-specific Rust export hooks from the published crates and aligned the workspace toward the `0.24.5` release line.

## v0.24.4

- Added a workspace installer script for running `alpaca-mock` as a local user service on macOS and Ubuntu.
- Documented the service installer in the root README, installation guide, mock server guide, and crate README.

## v0.24.3

- Fixed the tag release workflow so GitHub Release notes are extracted without the shell heredoc parsing failure seen in prior tags.
- Added a concrete patch-release runbook that captures version bumps, preflight checks, verification commands, and recovery steps for future `alpaca-rust` releases.

## v0.24.2

- Fixed the release workflow YAML so GitHub Actions can load the tag-only pipeline and publish crates from a valid workflow definition.

## v0.24.1

- Fixed the tag-release publish workflow so the crates.io publish step can resolve crate versions without a shell heredoc parsing failure.

## v0.24.0

- Migrated the public documentation site to the Docusaurus workspace layout with unified `alpaca-rust` branding and multi-crate docs.rs navigation.
- Consolidated release automation into one tag-only GitHub Actions workflow that validates the workspace, publishes crates in dependency order, deploys GitHub Pages, and creates the GitHub Release.
- Added release guards that require tags to point at `main` and match the workspace version before publish steps can run.

## v0.23.8

- Prepared the initial public `alpaca-rust` workspace release line.
- Added publish-ready package metadata for `alpaca-core`, `alpaca-rest-http`, `alpaca-data`, `alpaca-trade`, and `alpaca-mock`.
- Added public README, license files, and crate-level documentation baselines.
- Expanded public documentation to describe implemented API coverage, unsupported scopes, and crate boundaries.
- Added resource-level reference guides plus installation, testing, mock-server, and troubleshooting documentation.
