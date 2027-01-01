import { clock as timeClock, expiration as timeExpiration, session as timeSession } from '@alpaca/time';

import { canonicalContract } from './contract';
import { fail } from './error';
import { roundHalfEven } from './numeric';
import { OptionStrategy, strategyLegValue, type PreparedStrategyLeg } from './optionStrategy';
import { chanceOfProfit, profitLossScanWindow } from './probability';
import { calibrateIvToMark } from './pricing';
import { activeRiskFreeRateCurve, rateOnCurve, type RiskFreeRatePoint } from './rate';
import { quoteMidOptionValue } from './snapshot';
import type { Greeks, OptionPosition, OptionRight, OptionStrategyCurvePoint } from './types';

const COST_TOLERANCE = 0.01;
const ZERO_THETA = 1e-9;
const NODE_DEDUPE = 1e-8;
const DEFAULT_SCAN_STEP = 1;
const DEFAULT_TOLERANCE = 1e-6;
const DEFAULT_MAX_ITERATIONS = 80;
const DEFAULT_MAX_SAMPLES = 4096;
const DEFAULT_THETA_PRECISION_SECONDS = 3600;
const DEFAULT_THETA_ITERATIONS = 64;
const DEFAULT_SCAN_SAMPLES = 500;
/** Forward-difference bump of the PnL slope, a tenth of the smallest quote tick. */
const DERIVATIVE_BUMP = 0.001;
const CONTRACT_MULTIPLIER = 100;

export type AnalysisSection =
  | 'mark'
  | 'greeks'
  | 'break_even'
  | 'curve'
  | 'peak'
  | 'probability'
  | 'theta_zero';

export type SectionStatus = 'not_requested' | 'ok' | 'unavailable' | 'budget_exhausted';
export type ValueSource = 'mid' | 'model';
export type RangeStatus = 'roots' | 'no_root_profit' | 'no_root_loss' | 'no_root_flat';
export type ThetaZeroKind =
  | 'found'
  | 'initially_non_positive'
  | 'no_crossing'
  | 'budget_exhausted'
  | 'unavailable';

export type StrategyAnalysisInput = {
  positions: OptionPosition[];
  qty?: number;
  stock_qty?: number;
  stock_cashflow?: string | number;
  entry_cost?: number | null;
  cashflow?: string | number | null;
  underlying_price: number;
  evaluation_time: string;
  dividend_yield?: number | null;
  rate?: number | null;
  rate_curve?: Array<{ years: number; rate: number }> | null;
};

export type PriceSearch = {
  lower_bound: number;
  upper_bound: number;
  scan_step?: number | null;
  nodes?: number[];
  tolerance?: number | null;
  max_iterations?: number | null;
  max_samples?: number | null;
  /**
   * One-sigma price move. When set, break_even, peak, and probability scan
   * `probability.profitLossScanWindow({ spot: underlying_price, impliedMove, strikes })`
   * instead of `[lower_bound, upper_bound]`. `curve` always uses the bounds.
   */
  implied_move?: number | null;
  /** Evenly spaced PnL samples of the break_even / peak / probability pass. Default 500. */
  samples?: number | null;
};

export type ProbabilityRequest = {
  horizon_days: number;
  volatility: number;
};

export type ThetaZeroSearch = {
  start_time: string;
  end_time: string;
  precision_seconds?: number | null;
  max_iterations?: number | null;
};

export type EvaluationRequest = {
  evaluation_time: string;
  iv_multiplier?: number | null;
};

export type StrategyAnalysisOptions = {
  sections?: AnalysisSection[];
  price_search?: PriceSearch | null;
  probability?: ProbabilityRequest | null;
  time_search?: ThetaZeroSearch | null;
  evaluations?: EvaluationRequest[];
};

export type DirectedRoot = {
  at: number;
  direction: 1 | -1;
};

export type ProfitRegion = {
  lower: number;
  upper: number;
  lower_is_window: boolean;
  upper_is_window: boolean;
};

export type BreakEvenSection = {
  points: DirectedRoot[];
  touches: number[];
  profit_regions: ProfitRegion[];
  range_status: RangeStatus;
  lower_truncated: boolean;
  upper_truncated: boolean;
  lower_unbounded: boolean;
  upper_unbounded: boolean;
};

export type PeakSection = {
  spot: number;
  pnl: number;
  at_boundary: boolean;
  window_limited: boolean;
  non_positive: boolean;
};

export type ThetaZeroSection = {
  kind: ThetaZeroKind;
  at?: string;
  days_from_start?: number;
  days_to_end?: number;
};

export type StrategyAnalysis = {
  cost: string;
  option_cost: string;
  stock_cost: string;
  value: string | null;
  value_source: ValueSource | null;
  model_value: string | null;
  mid_value: string | null;
  pnl: string | null;
  mark_status: SectionStatus;
  greeks: Greeks | null;
  greeks_status: SectionStatus;
  break_even: BreakEvenSection | null;
  break_even_status: SectionStatus;
  curve: OptionStrategyCurvePoint[] | null;
  curve_status: SectionStatus;
  peak: PeakSection | null;
  peak_status: SectionStatus;
  probability: number | null;
  probability_status: SectionStatus;
  theta_zero: ThetaZeroSection | null;
  theta_zero_status: SectionStatus;
  evaluations?: StrategyAnalysis[];
};

type ResolvedBook = {
  optionCost: number;
  stockCost: number;
  totalCost: number;
  stockCashflow: number;
};

function money(value: number): string {
  const rounded = roundHalfEven(value, 2);
  if (rounded === 0) {
    return '0.00';
  }
  return rounded.toFixed(2);
}

function parseMoney(value: string | number | null | undefined, name: string): number | null {
  if (value == null || value === '') {
    return null;
  }
  const parsed = typeof value === 'number' ? value : Number(value);
  if (!Number.isFinite(parsed)) {
    fail('invalid_analysis_input', `${name} must be finite: ${value}`);
  }
  return roundHalfEven(parsed, 2);
}

function requestedSections(options: StrategyAnalysisOptions): Set<AnalysisSection> {
  const sections = options.sections ?? [];
  return new Set(sections.length === 0 ? ['mark', 'greeks'] : sections);
}

function legOptionCost(positions: readonly OptionPosition[], qty: number): number {
  let total = 0;
  for (const position of positions) {
    total += Number(position.avg_cost) * position.qty * 100;
  }
  return roundHalfEven(total * qty, 2);
}

// OptionStrategy always multiplies by a structure count. An omitted qty uses 1
// so the stored leg quantities are not scaled again.
function structureScale(qty: number | null | undefined): number {
  if (qty == null) {
    return 1;
  }
  if (!Number.isInteger(qty) || qty <= 0) {
    fail('invalid_analysis_input', `qty must be greater than zero: ${qty}`);
  }
  return qty;
}

function resolveBook(input: StrategyAnalysisInput): ResolvedBook {
  const scale = structureScale(input.qty);
  if (!Number.isFinite(input.underlying_price) || input.underlying_price < 0) {
    fail('invalid_analysis_input', `underlying_price must be non-negative: ${input.underlying_price}`);
  }
  if (input.rate != null && input.rate_curve != null) {
    fail('invalid_analysis_input', 'rate and rate_curve cannot both be set');
  }
  if (input.rate != null && (!Number.isFinite(input.rate) || input.rate <= 0 || input.rate >= 1)) {
    fail('invalid_analysis_input', `rate must be in (0, 1): ${input.rate}`);
  }
  if (input.rate_curve != null && input.rate_curve.length < 2) {
    fail('invalid_analysis_input', 'rate_curve must contain at least two points');
  }
  const stockCashflow = parseMoney(input.stock_cashflow, 'stock_cashflow') ?? 0;
  const stockCost = roundHalfEven(-stockCashflow, 2);
  const fromLegs = legOptionCost(input.positions, scale);
  const cashflow = parseMoney(input.cashflow, 'cashflow');
  const entryCost = input.entry_cost == null ? null : input.entry_cost;
  if (entryCost != null && !Number.isFinite(entryCost)) {
    fail('invalid_analysis_input', `entry_cost must be finite: ${entryCost}`);
  }
  let optionCost: number;
  let totalCost: number;
  if (cashflow != null && entryCost != null) {
    const fromCashflow = roundHalfEven(-cashflow, 2);
    const fromEntry = roundHalfEven(roundHalfEven(entryCost, 2) - stockCashflow, 2);
    const difference = roundHalfEven(Math.abs(fromCashflow - fromEntry), 2);
    if (difference > COST_TOLERANCE) {
      fail('inconsistent_strategy_cost', 'cashflow and entry_cost do not describe the same total cost');
    }
    totalCost = fromCashflow;
    optionCost = roundHalfEven(fromCashflow - stockCost, 2);
  } else if (cashflow != null) {
    totalCost = roundHalfEven(-cashflow, 2);
    optionCost = roundHalfEven(totalCost - stockCost, 2);
  } else if (entryCost != null) {
    optionCost = roundHalfEven(entryCost, 2);
    totalCost = roundHalfEven(optionCost + stockCost, 2);
  } else {
    optionCost = fromLegs;
    totalCost = roundHalfEven(fromLegs + stockCost, 2);
  }
  return { optionCost, stockCost, totalCost, stockCashflow };
}

function buildStrategy(input: StrategyAnalysisInput, book: ResolvedBook): OptionStrategy {
  const strategy = OptionStrategy.prepare({
    positions: input.positions,
    qty: structureScale(input.qty),
    evaluation_time: input.evaluation_time.trim(),
    entry_cost: book.optionCost,
    dividend_yield: input.dividend_yield ?? null,
  });
  strategy.cost = book.optionCost;
  strategy.stock_qty = input.stock_qty ?? 0;
  strategy.stock_cashflow = book.stockCashflow;
  strategy.cashflow = -book.totalCost;
  strategy.underlying_price = input.underlying_price;
  if (input.rate_curve != null) {
    strategy.useRateCurve(input.rate_curve);
  } else if (input.rate != null) {
    const curve: RiskFreeRatePoint[] = [
      { years: 1 / 12, rate: input.rate },
      { years: 30, rate: input.rate },
    ];
    strategy.useRateCurve(curve);
  }
  return strategy;
}

function emptyAnalysis(book: ResolvedBook): StrategyAnalysis {
  return {
    cost: money(book.totalCost),
    option_cost: money(book.optionCost),
    stock_cost: money(book.stockCost),
    value: null,
    value_source: null,
    model_value: null,
    mid_value: null,
    pnl: null,
    mark_status: 'not_requested',
    greeks: null,
    greeks_status: 'not_requested',
    break_even: null,
    break_even_status: 'not_requested',
    curve: null,
    curve_status: 'not_requested',
    peak: null,
    peak_status: 'not_requested',
    probability: null,
    probability_status: 'not_requested',
    theta_zero: null,
    theta_zero_status: 'not_requested',
  };
}

function fillMark(
  analysis: StrategyAnalysis,
  input: StrategyAnalysisInput,
  evaluator: PnlEvaluator,
  book: ResolvedBook,
): void {
  const model = roundHalfEven(evaluator.markValueAt(input.underlying_price), 2);
  const stockValue = roundHalfEven((input.stock_qty ?? 0) * input.underlying_price, 2);
  const optionMid = quoteMidOptionValue(input.positions, structureScale(input.qty));
  const mid = optionMid == null ? null : roundHalfEven(optionMid + stockValue, 2);
  const regular = timeSession.isRegularSessionAt(input.evaluation_time.trim());
  const source: ValueSource = regular && mid != null ? 'mid' : 'model';
  const value = source === 'mid' && mid != null ? mid : model;
  analysis.model_value = money(model);
  analysis.mid_value = mid == null ? null : money(mid);
  analysis.value = money(value);
  analysis.value_source = source;
  analysis.pnl = money(roundHalfEven(value - book.totalCost, 2));
  analysis.mark_status = 'ok';
}

type SearchLimits = {
  step: number;
  tolerance: number;
  maxIterations: number;
  maxSamples: number;
  samples: number;
};

function validateSearch(search: PriceSearch): SearchLimits {
  if (!Number.isFinite(search.lower_bound) || search.lower_bound < 0) {
    fail('invalid_analysis_input', `lower_bound must be non-negative: ${search.lower_bound}`);
  }
  if (!Number.isFinite(search.upper_bound) || search.lower_bound >= search.upper_bound) {
    fail('invalid_analysis_input', `lower_bound must be less than upper_bound: ${search.lower_bound} >= ${search.upper_bound}`);
  }
  const step = search.scan_step ?? DEFAULT_SCAN_STEP;
  if (!Number.isFinite(step) || step <= 0) {
    fail('invalid_analysis_input', `scan_step must be positive: ${step}`);
  }
  const tolerance = search.tolerance ?? DEFAULT_TOLERANCE;
  if (!Number.isFinite(tolerance) || tolerance <= 0) {
    fail('invalid_analysis_input', `tolerance must be positive: ${tolerance}`);
  }
  const maxIterations = search.max_iterations ?? DEFAULT_MAX_ITERATIONS;
  if (!Number.isInteger(maxIterations) || maxIterations <= 0) {
    fail('invalid_analysis_input', 'max_iterations must be greater than zero');
  }
  const maxSamples = search.max_samples ?? DEFAULT_MAX_SAMPLES;
  if (!Number.isInteger(maxSamples) || maxSamples <= 0) {
    fail('invalid_analysis_input', 'max_samples must be greater than zero');
  }
  const samples = search.samples ?? DEFAULT_SCAN_SAMPLES;
  if (!Number.isInteger(samples) || samples < 2) {
    fail('invalid_analysis_input', `samples must be an integer of at least 2: ${samples}`);
  }
  if (search.implied_move != null && (!Number.isFinite(search.implied_move) || search.implied_move < 0)) {
    fail('invalid_analysis_input', `implied_move must be finite and non-negative: ${search.implied_move}`);
  }
  return { step, tolerance, maxIterations, maxSamples, samples };
}

function sampleCount(lower: number, upper: number, step: number): number {
  return Math.ceil((upper - lower) / step) + 1;
}

function optionRightOf(position: OptionPosition): OptionRight {
  return position.option_right ?? position.snapshot.contract.option_right;
}

function sign(value: number): -1 | 0 | 1 {
  if (value > 0) {
    return 1;
  }
  if (value < 0) {
    return -1;
  }
  return 0;
}

function sortedUnique(values: readonly number[]): number[] {
  const finite = values.filter((value) => Number.isFinite(value)).sort((left, right) => left - right);
  const unique: number[] = [];
  for (const value of finite) {
    const previous = unique[unique.length - 1];
    if (previous == null || Math.abs(previous - value) > NODE_DEDUPE) {
      unique.push(value);
    }
  }
  return unique;
}

/**
 * PnL of the analyzed book with a per-call cache of each leg's value, keyed by leg index and price.
 * Same arithmetic as `OptionStrategy.pnlAt`, so cached and uncached values are identical.
 */
class PnlEvaluator {
  private readonly legs: PreparedStrategyLeg[];
  private readonly caches: Map<number, number>[];
  private readonly qty: number;
  private readonly stockQty: number;
  private readonly entry: number;

  constructor(strategy: OptionStrategy) {
    this.legs = strategy.preparedLegs();
    this.caches = this.legs.map(() => new Map<number, number>());
    this.qty = strategy.qty;
    this.stockQty = strategy.stock_qty;
    this.entry = strategy.entryValue();
  }

  markValueAt(price: number): number {
    let total = 0;
    for (let index = 0; index < this.legs.length; index += 1) {
      const cache = this.caches[index]!;
      let value = cache.get(price);
      if (value === undefined) {
        const leg = this.legs[index]!;
        value = strategyLegValue(leg, price) * leg.qty * CONTRACT_MULTIPLIER;
        cache.set(price, value);
      }
      total += value;
    }
    if (this.legs.length === 0) {
      if (!Number.isFinite(price) || price < 0) {
        fail('invalid_strategy_payoff_input', `underlyingPrice must be non-negative: ${price}`);
      }
    }
    return total * this.qty + (Number.isFinite(price) ? this.stockQty * price : 0);
  }

  pnlAt(price: number): number {
    return this.markValueAt(price) - this.entry;
  }

  /** PnL, or NaN when the model cannot price `price`. */
  safePnlAt(price: number): number {
    try {
      return this.pnlAt(price);
    } catch {
      return Number.NaN;
    }
  }
}

type PnlNode = { at: number; pnl: number };

/** One PnL-only pass over the price window, shared by break_even, peak, and probability. */
type PnlCharacteristics = {
  lower: number;
  upper: number;
  nodes: PnlNode[];
  points: DirectedRoot[];
  maxSpot: number;
  maxValue: number;
  minValue: number;
};

function scanWindow(
  strategy: OptionStrategy,
  input: StrategyAnalysisInput,
  search: PriceSearch,
): { lower: number; upper: number } {
  if (search.implied_move == null) {
    return { lower: search.lower_bound, upper: search.upper_bound };
  }
  const strikes = strategy.positions
    .map((position) => position.strike ?? Number.NaN)
    .filter((strike) => Number.isFinite(strike));
  return profitLossScanWindow({ spot: input.underlying_price, impliedMove: search.implied_move, strikes });
}

function windowKnots(strategy: OptionStrategy, search: PriceSearch, lower: number, upper: number): number[] {
  const knots = [lower, upper];
  for (const position of strategy.positions) {
    const strike = position.strike;
    if (strike != null && strike > lower && strike < upper) {
      knots.push(strike);
    }
  }
  for (const node of search.nodes ?? []) {
    if (node > lower && node < upper) {
      knots.push(node);
    }
  }
  return knots;
}

/** Bisection of a sign change. `leftValue` and `rightValue` are already known and of opposite sign. */
function bisectSignChange(
  evaluate: (price: number) => number,
  left: number,
  right: number,
  leftValue: number,
  tolerance: number,
  maxIterations: number,
): number {
  let lower = left;
  let upper = right;
  const lowerSign = sign(leftValue);
  for (let iteration = 0; iteration < maxIterations && upper - lower > tolerance; iteration += 1) {
    const mid = (lower + upper) / 2;
    const value = evaluate(mid);
    if (!Number.isFinite(value) || value === 0) {
      return mid;
    }
    if (sign(value) === lowerSign) {
      lower = mid;
    } else {
      upper = mid;
    }
  }
  return (lower + upper) / 2;
}

function pnlCharacteristics(
  strategy: OptionStrategy,
  evaluator: PnlEvaluator,
  window: { lower: number; upper: number },
  search: PriceSearch,
  limits: SearchLimits,
): PnlCharacteristics {
  const { lower, upper } = window;
  const { tolerance, maxIterations } = limits;
  const pnl = (price: number) => evaluator.safePnlAt(price);
  // Every leg already expired: the payoff is piecewise linear between strikes,
  // so the knots alone give exact extremes and break-evens.
  const linear = strategy.positions.every((position) => (position.valuation_years ?? 0) <= 0);
  let nodes: PnlNode[];
  if (linear) {
    nodes = sortedUnique(windowKnots(strategy, search, lower, upper)).map((at) => ({ at, pnl: pnl(at) }));
  } else {
    const count = limits.samples;
    const step = (upper - lower) / (count - 1);
    const grid: number[] = windowKnots(strategy, search, lower, upper);
    for (let index = 1; index < count - 1; index += 1) {
      grid.push(lower + index * step);
    }
    const slope = (price: number, value: number) => (pnl(price + DERIVATIVE_BUMP) - value) / DERIVATIVE_BUMP;
    const slopeSign = (value: number) => (Math.abs(value) <= tolerance ? 0 : sign(value));
    nodes = [];
    const extrema: number[] = [];
    let previous: { at: number; sign: -1 | 1 } | null = null;
    for (const at of sortedUnique(grid)) {
      const value = pnl(at);
      if (!Number.isFinite(value)) {
        previous = null;
        continue;
      }
      nodes.push({ at, pnl: value });
      const gradient = slope(at, value);
      if (!Number.isFinite(gradient)) {
        previous = null;
        continue;
      }
      const current = slopeSign(gradient);
      if (current === 0) {
        continue;
      }
      if (previous != null && previous.sign !== current) {
        extrema.push(bisectSignChange(
          (price) => {
            const gradientAt = slope(price, pnl(price));
            return Math.abs(gradientAt) <= tolerance ? 0 : gradientAt;
          },
          previous.at,
          at,
          previous.sign,
          tolerance,
          maxIterations,
        ));
      }
      previous = { at, sign: current };
    }
    for (const at of extrema) {
      const value = pnl(at);
      if (Number.isFinite(value)) {
        nodes.push({ at, pnl: value });
      }
    }
    nodes.sort((left, right) => left.at - right.at);
  }

  const points: DirectedRoot[] = [];
  const duplicateGap = Math.max(tolerance, 1e-4);
  let last: PnlNode | null = null;
  let firstZero: number | null = null;
  for (const node of nodes) {
    const current = sign(node.pnl);
    if (current === 0) {
      if (last != null && firstZero == null) {
        firstZero = node.at;
      }
      continue;
    }
    const lastSign = last == null ? 0 : sign(last.pnl);
    if (last != null && lastSign !== current) {
      const at = firstZero ?? (linear
        ? last.at - (last.pnl * (node.at - last.at)) / (node.pnl - last.pnl)
        : bisectSignChange(pnl, last.at, node.at, last.pnl, tolerance, maxIterations));
      const previous = points[points.length - 1];
      if (previous == null || Math.abs(previous.at - at) > duplicateGap) {
        points.push({ at, direction: current > lastSign ? 1 : -1 });
      }
    }
    last = node;
    firstZero = null;
  }

  let maxSpot = lower;
  let maxValue = Number.NEGATIVE_INFINITY;
  let minValue = Number.POSITIVE_INFINITY;
  for (const node of nodes) {
    if (node.pnl > maxValue) {
      maxSpot = node.at;
      maxValue = node.pnl;
    }
    if (node.pnl < minValue) {
      minValue = node.pnl;
    }
  }
  if (nodes.length === 0) {
    fail('invalid_analysis_input', 'PnL is unavailable across the whole price window');
  }
  return { lower, upper, nodes, points, maxSpot, maxValue, minValue };
}

function terminalSlopes(strategy: OptionStrategy): { lower: number; upper: number } {
  let callQty = 0;
  let putQty = 0;
  for (const position of strategy.positions) {
    const signed = position.qty * strategy.qty;
    if (optionRightOf(position) === 'call') {
      callQty += signed;
    } else {
      putQty += signed;
    }
  }
  return {
    lower: strategy.stock_qty - 100 * putQty,
    upper: strategy.stock_qty + 100 * callQty,
  };
}

function profitRegions(
  evaluator: PnlEvaluator,
  scan: PnlCharacteristics,
  tolerance: number,
): { regions: ProfitRegion[]; status: RangeStatus } {
  const points = scan.points;
  if (points.length === 0) {
    const mid = (scan.lower + scan.upper) / 2;
    const pnl = evaluator.pnlAt(mid);
    const status: RangeStatus = pnl > tolerance
      ? 'no_root_profit'
      : pnl < -tolerance
        ? 'no_root_loss'
        : 'no_root_flat';
    return {
      status,
      regions: status === 'no_root_profit'
        ? [{
          lower: scan.lower,
          upper: scan.upper,
          lower_is_window: true,
          upper_is_window: true,
        }]
        : [],
    };
  }

  const regions: ProfitRegion[] = [];
  let inProfit = points[0]!.direction < 0;
  let left = scan.lower;
  for (const point of points) {
    if (inProfit && point.at > left) {
      regions.push({
        lower: left,
        upper: point.at,
        lower_is_window: Math.abs(left - scan.lower) <= NODE_DEDUPE,
        upper_is_window: false,
      });
    }
    inProfit = !inProfit;
    left = point.at;
  }
  if (inProfit && scan.upper > left) {
    regions.push({
      lower: left,
      upper: scan.upper,
      lower_is_window: false,
      upper_is_window: true,
    });
  }
  return { regions, status: 'roots' };
}

function breakEvenSection(
  strategy: OptionStrategy,
  evaluator: PnlEvaluator,
  scan: PnlCharacteristics,
  tolerance: number,
): BreakEvenSection {
  const touches = scan.nodes.filter((node) => Math.abs(node.pnl) <= tolerance).map((node) => node.at);
  const { regions, status } = profitRegions(evaluator, scan, tolerance);
  const slopes = terminalSlopes(strategy);
  return {
    points: scan.points.map((point) => ({ at: point.at, direction: point.direction })),
    touches,
    profit_regions: regions,
    range_status: status,
    lower_truncated: regions.some((region) => region.lower_is_window),
    upper_truncated: regions.some((region) => region.upper_is_window),
    lower_unbounded: slopes.lower < 0,
    upper_unbounded: slopes.upper > 0,
  };
}

function peakSection(scan: PnlCharacteristics, tolerance: number): PeakSection {
  return {
    spot: scan.maxSpot,
    pnl: scan.maxValue,
    at_boundary: Math.abs(scan.maxSpot - scan.lower) <= tolerance
      || Math.abs(scan.maxSpot - scan.upper) <= tolerance,
    window_limited: true,
    non_positive: scan.maxValue <= tolerance,
  };
}

function fillProbability(
  analysis: StrategyAnalysis,
  input: StrategyAnalysisInput,
  options: StrategyAnalysisOptions,
  evaluator: PnlEvaluator,
  scan: PnlCharacteristics,
): void {
  const request = options.probability;
  if (request == null
    || !Number.isFinite(request.horizon_days)
    || request.horizon_days <= 0
    || !Number.isFinite(request.volatility)
    || request.volatility <= 0
    || input.underlying_price <= 0) {
    analysis.probability_status = 'unavailable';
    return;
  }
  analysis.probability = chanceOfProfit({
    spot: input.underlying_price,
    days: request.horizon_days,
    volatility: request.volatility,
    breakevens: scan.points,
    maxProfit: scan.maxValue,
    minPnl: scan.minValue,
    pnlWithoutBreakEven: evaluator.pnlAt(input.underlying_price),
  });
  analysis.probability_status = 'ok';
}

export function findThetaZero(
  search: ThetaZeroSearch,
  thetaAt: (timestamp: string) => number | null,
): ThetaZeroSection {
  const precision = search.precision_seconds ?? DEFAULT_THETA_PRECISION_SECONDS;
  const maxIterations = search.max_iterations ?? DEFAULT_THETA_ITERATIONS;
  if (!Number.isInteger(precision) || precision <= 0) {
    fail('invalid_analysis_input', `precision_seconds must be positive: ${precision}`);
  }
  if (!Number.isInteger(maxIterations) || maxIterations <= 0) {
    fail('invalid_analysis_input', 'max_iterations must be greater than zero');
  }
  let startTime: string;
  let endTime: string;
  try {
    startTime = timeClock.parseTimestamp(search.start_time.trim());
    endTime = timeClock.parseTimestamp(search.end_time.trim());
  } catch (error) {
    fail('invalid_analysis_input', `invalid theta zero time: ${String(error)}`);
  }
  const startUnix = timeClock.unixSeconds(startTime);
  const endUnix = timeClock.unixSeconds(endTime);
  if (endUnix <= startUnix) {
    return { kind: 'no_crossing' };
  }
  const read = (timestamp: string): number | null => {
    const theta = thetaAt(timestamp);
    return theta != null && Number.isFinite(theta) ? theta : null;
  };
  const initial = read(startTime);
  if (initial == null) {
    return { kind: 'unavailable' };
  }
  if (initial <= ZERO_THETA) {
    return { kind: 'initially_non_positive' };
  }
  const ending = read(endTime);
  if (ending == null) {
    return { kind: 'unavailable' };
  }
  if (ending >= -ZERO_THETA) {
    return { kind: 'no_crossing' };
  }
  let low = startUnix;
  let high = endUnix;
  let iterations = 0;
  while (high - low > precision) {
    if (iterations >= maxIterations) {
      return { kind: 'budget_exhausted' };
    }
    iterations += 1;
    const mid = low + Math.trunc((high - low) / 2);
    const theta = read(timeClock.fromUnixSeconds(mid));
    if (theta == null) {
      return { kind: 'unavailable' };
    }
    if (theta > ZERO_THETA) {
      low = mid;
    } else {
      high = mid;
    }
  }
  const at = timeClock.fromUnixSeconds(high);
  const daysFromStart = timeClock.fractionalDaysBetween(startTime, at);
  const daysToEnd = timeClock.fractionalDaysBetween(at, endTime);
  if (daysFromStart == null || daysToEnd == null) {
    fail('invalid_analysis_input', 'theta zero day count failed');
  }
  return {
    kind: 'found',
    at,
    days_from_start: daysFromStart,
    days_to_end: daysToEnd,
  };
}

function analyzeInner(
  input: StrategyAnalysisInput,
  options: StrategyAnalysisOptions,
  includeEvaluations: boolean,
): StrategyAnalysis {
  const requested = requestedSections(options);
  const wants = (section: AnalysisSection) => requested.has(section);
  const book = resolveBook(input);
  const strategy = buildStrategy(input, book);
  const analysis = emptyAnalysis(book);
  const evaluator = new PnlEvaluator(strategy);
  if (wants('mark')) {
    fillMark(analysis, input, evaluator, book);
  }
  if (wants('greeks')) {
    analysis.greeks = strategy.greeksAt(input.underlying_price);
    analysis.greeks_status = 'ok';
  }
  if (wants('break_even') || wants('curve') || wants('peak') || wants('probability')) {
    const search = options.price_search;
    if (search == null) {
      fail('invalid_analysis_input', 'price_search is required for break_even, curve, peak, or probability');
    }
    const limits = validateSearch(search);
    if (wants('curve')) {
      if (sampleCount(search.lower_bound, search.upper_bound, limits.step) > limits.maxSamples) {
        analysis.curve_status = 'budget_exhausted';
      } else {
        analysis.curve = strategy.sampleCurve({
          lower_bound: search.lower_bound,
          upper_bound: search.upper_bound,
          step: limits.step,
        });
        analysis.curve_status = 'ok';
      }
    }
    if (wants('break_even') || wants('peak') || wants('probability')) {
      if (limits.samples > limits.maxSamples) {
        if (wants('break_even')) {
          analysis.break_even_status = 'budget_exhausted';
        }
        if (wants('peak')) {
          analysis.peak_status = 'budget_exhausted';
        }
        if (wants('probability')) {
          analysis.probability_status = 'budget_exhausted';
        }
      } else {
        const window = scanWindow(strategy, input, search);
        const scan = pnlCharacteristics(strategy, evaluator, window, search, limits);
        if (wants('break_even')) {
          analysis.break_even = breakEvenSection(strategy, evaluator, scan, limits.tolerance);
          analysis.break_even_status = 'ok';
        }
        if (wants('peak')) {
          analysis.peak = peakSection(scan, limits.tolerance);
          analysis.peak_status = 'ok';
        }
        if (wants('probability')) {
          fillProbability(analysis, input, options, evaluator, scan);
        }
      }
    }
  }
  if (wants('theta_zero')) {
    const search = options.time_search;
    if (search == null) {
      fail('invalid_analysis_input', 'time_search is required for theta_zero');
    }
    const section = findThetaZero(search, (timestamp) => {
      try {
        const timed: StrategyAnalysisInput = { ...input, evaluation_time: timestamp, positions: input.positions.map((position) => ({ ...position, snapshot: { ...position.snapshot } })) };
        return buildStrategy(timed, book).greekAt(input.underlying_price, 'theta');
      } catch {
        return null;
      }
    });
    analysis.theta_zero = section;
    analysis.theta_zero_status = section.kind === 'budget_exhausted'
      ? 'budget_exhausted'
      : section.kind === 'unavailable'
        ? 'unavailable'
        : 'ok';
  }
  if (includeEvaluations) {
    const evaluations: StrategyAnalysis[] = [];
    for (const evaluation of options.evaluations ?? []) {
      const positions = input.positions.map((position) => ({
        ...position,
        snapshot: {
          ...position.snapshot,
          implied_volatility: evaluation.iv_multiplier == null || position.snapshot.implied_volatility == null
            ? position.snapshot.implied_volatility
            : position.snapshot.implied_volatility * evaluation.iv_multiplier,
        },
      }));
      if (evaluation.iv_multiplier != null && (!Number.isFinite(evaluation.iv_multiplier) || evaluation.iv_multiplier <= 0)) {
        fail('invalid_analysis_input', `iv_multiplier must be positive: ${evaluation.iv_multiplier}`);
      }
      evaluations.push(analyzeInner(
        { ...input, positions, evaluation_time: evaluation.evaluation_time },
        { ...options, evaluations: [] },
        false,
      ));
    }
    if (evaluations.length > 0) {
      analysis.evaluations = evaluations;
    }
  }
  return analysis;
}

export function analyzeStrategy(
  input: StrategyAnalysisInput,
  options: StrategyAnalysisOptions = {},
): StrategyAnalysis {
  return analyzeInner(input, options, true);
}

export type CalibratePositionsToMarkInput = {
  underlying_price: number;
  evaluation_time: string;
  /** Treasury curve used for each leg's rate. Absent uses the active curve, like `OptionStrategy.prepare`. */
  rate_curve?: readonly RiskFreeRatePoint[] | null;
};

/** Two-sided mid when bid and ask are both positive, else a positive mark, else null. */
function calibrationTarget(position: OptionPosition): number | null {
  const quote = position.snapshot?.quote;
  if (quote == null) {
    return null;
  }
  const { bid, ask, mark } = quote;
  if (bid != null && ask != null && Number.isFinite(bid) && Number.isFinite(ask) && bid > 0 && ask > 0) {
    return (bid + ask) / 2;
  }
  if (mark != null && Number.isFinite(mark) && mark > 0) {
    return mark;
  }
  return null;
}

/**
 * Copies of `positions` whose `snapshot.implied_volatility` is re-solved with
 * `pricing.calibrateIvToMark` (dividend yield 0) against each leg's quote.
 * The target is the two-sided mid, else a positive mark; a leg without either,
 * an unparsable contract, or an unbracketable mark keeps its provider IV.
 * Years and rates follow `OptionStrategy`: expiration close minus `evaluation_time`,
 * and `rate_curve` (or the active curve) at those years.
 */
export function calibratePositionsToMark(
  positions: readonly OptionPosition[],
  input: CalibratePositionsToMarkInput,
): OptionPosition[] {
  let curve: readonly RiskFreeRatePoint[] = activeRiskFreeRateCurve();
  if (input.rate_curve != null) {
    if (input.rate_curve.length < 2) {
      fail('invalid_analysis_input', 'rate_curve must contain at least two points');
    }
    let previousYears = Number.NEGATIVE_INFINITY;
    for (const point of input.rate_curve) {
      if (!Number.isFinite(point.years) || point.years <= previousYears) {
        fail('invalid_analysis_input', `rate_curve years must be finite and strictly increasing: ${point.years}`);
      }
      if (!Number.isFinite(point.rate) || point.rate <= 0 || point.rate >= 1) {
        fail('invalid_analysis_input', `rate_curve rate must be in (0, 1): ${point.rate}`);
      }
      previousYears = point.years;
    }
    curve = input.rate_curve;
  }
  const evaluationTime = input.evaluation_time.trim();
  return positions.map((position) => {
    const target = calibrationTarget(position);
    const contract = canonicalContract(position);
    if (target == null || contract == null) {
      return position;
    }
    let years: number;
    try {
      years = timeExpiration.years(contract.expiration_date, evaluationTime);
    } catch {
      return position;
    }
    const fallbackIv = position.snapshot.implied_volatility ?? null;
    const quotedSpot = position.snapshot.underlying_price;
    const impliedVolatility = calibrateIvToMark({
      // The spot the quote was taken against (e.g. the close off hours), else the book spot.
      spot: quotedSpot != null && Number.isFinite(quotedSpot) && quotedSpot > 0 ? quotedSpot : input.underlying_price,
      strike: contract.strike,
      years,
      rate: rateOnCurve(curve, years),
      optionRight: contract.option_right,
      mark: target,
      fallbackIv,
    });
    return {
      ...position,
      snapshot: { ...position.snapshot, implied_volatility: impliedVolatility },
    };
  });
}
