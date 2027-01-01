import * as optionContract from './contract';
import { fail } from './error';
import { bjerksundStensland2002Price } from './math/american';
import { brentSolve, normalCdf, normalPdf } from './numeric';
import type {
  BlackScholesImpliedVolatilityInput,
  BlackScholesInput,
  Greeks,
  OptionRight,
} from './types';

type ContractInput = optionContract.ContractInput;

function ensureFinite(name: string, value: number): void {
  if (!Number.isFinite(value)) {
    fail('invalid_pricing_input', `${name} must be finite: ${value}`);
  }
}

function ensurePositive(name: string, value: number): void {
  ensureFinite(name, value);
  if (value <= 0) {
    fail('invalid_pricing_input', `${name} must be greater than zero: ${value}`);
  }
}

function validateOptionRight(optionRight: OptionRight): OptionRight {
  if (optionRight !== 'call' && optionRight !== 'put') {
    fail('invalid_pricing_input', `invalid option right: ${optionRight}`);
  }
  return optionRight;
}

function validateBlackScholesInput(input: BlackScholesInput): OptionRight {
  ensurePositive('spot', input.spot);
  ensurePositive('strike', input.strike);
  ensurePositive('years', input.years);
  ensureFinite('rate', input.rate);
  ensureFinite('dividendYield', input.dividendYield);
  ensurePositive('volatility', input.volatility);
  return validateOptionRight(input.optionRight);
}

function d1d2(input: BlackScholesInput): { d1: number; d2: number } {
  const sqrtYears = Math.sqrt(input.years);
  const sigmaSqrtT = input.volatility * sqrtYears;
  const d1 = (Math.log(input.spot / input.strike)
    + (input.rate - input.dividendYield + 0.5 * input.volatility * input.volatility) * input.years)
    / sigmaSqrtT;
  return { d1, d2: d1 - sigmaSqrtT };
}

function priceBlackScholesCore(input: BlackScholesInput): number {
  const { d1, d2 } = d1d2(input);
  const discountSpot = Math.exp(-input.dividendYield * input.years);
  const discountStrike = Math.exp(-input.rate * input.years);

  if (input.optionRight === 'call') {
    return input.spot * discountSpot * normalCdf(d1)
      - input.strike * discountStrike * normalCdf(d2);
  }
  return input.strike * discountStrike * normalCdf(-d2)
    - input.spot * discountSpot * normalCdf(-d1);
}

function discountedForwardMinusStrike(input: Pick<BlackScholesInput, 'spot' | 'strike' | 'years' | 'rate' | 'dividendYield'>): number {
  return input.spot * Math.exp(-input.dividendYield * input.years)
    - input.strike * Math.exp(-input.rate * input.years);
}

function europeanNoArbitrageLowerBound(input: Pick<BlackScholesInput, 'spot' | 'strike' | 'years' | 'rate' | 'dividendYield' | 'optionRight'>): number {
  const parity = discountedForwardMinusStrike(input);
  return input.optionRight === 'call' ? Math.max(parity, 0) : Math.max(-parity, 0);
}

export function priceBlackScholes(input: BlackScholesInput): number {
  const optionRight = validateBlackScholesInput(input);
  return priceBlackScholesCore({ ...input, optionRight });
}

export function priceDefault(input: BlackScholesInput): number {
  if (input.spot === 0) {
    ensurePositive('strike', input.strike);
    ensurePositive('years', input.years);
    ensureFinite('rate', input.rate);
    ensureFinite('dividendYield', input.dividendYield);
    ensurePositive('volatility', input.volatility);
    const optionRight = validateOptionRight(input.optionRight);
    return optionRight === 'call' ? 0 : input.strike;
  }
  validateBlackScholesInput(input);
  return bjerksundStensland2002Price(input);
}

export function greeksBlackScholes(input: BlackScholesInput): Greeks {
  const optionRight = validateBlackScholesInput(input);
  const { d1, d2 } = d1d2(input);
  const sqrtYears = Math.sqrt(input.years);
  const sigmaSqrtT = input.volatility * sqrtYears;
  const expMinusQt = Math.exp(-input.dividendYield * input.years);
  const expMinusRt = Math.exp(-input.rate * input.years);
  const nd1 = normalCdf(d1);
  const nd2 = normalCdf(d2);
  const nMinusD1 = normalCdf(-d1);
  const nMinusD2 = normalCdf(-d2);
  const phiD1 = normalPdf(d1);

  const delta = optionRight === 'call' ? expMinusQt * nd1 : -expMinusQt * nMinusD1;
  const gamma = expMinusQt * phiD1 / (input.spot * sigmaSqrtT);
  const vega = input.spot * expMinusQt * phiD1 * sqrtYears / 100;
  const thetaAnnual = optionRight === 'call'
    ? -input.spot * expMinusQt * phiD1 * input.volatility / (2 * sqrtYears)
      - input.rate * input.strike * expMinusRt * nd2
      + input.dividendYield * input.spot * expMinusQt * nd1
    : -input.spot * expMinusQt * phiD1 * input.volatility / (2 * sqrtYears)
      + input.rate * input.strike * expMinusRt * nMinusD2
      - input.dividendYield * input.spot * expMinusQt * nMinusD1;
  const theta = thetaAnnual / 365;
  const rho = optionRight === 'call'
    ? input.strike * input.years * expMinusRt * nd2
    : -input.strike * input.years * expMinusRt * nMinusD2;

  return { delta, gamma, vega, theta, rho };
}

function defaultPriceOrIntrinsic(
  input: BlackScholesInput,
  spot: number,
  years: number,
  volatility: number,
  rate: number,
): number {
  if (years <= 0) {
    return intrinsicValue(spot, input.strike, input.optionRight);
  }
  return priceDefault({ ...input, spot, years, volatility, rate });
}

export type GreekName = 'delta' | 'gamma' | 'vega' | 'theta' | 'rho';

export function greekDefault(input: BlackScholesInput, name: GreekName): number {
  if (!(input.years > 0)) {
    if (name !== 'delta') {
      return 0;
    }
    if (input.optionRight === 'call') {
      return input.spot >= input.strike ? 1 : 0;
    }
    return input.spot < input.strike ? -1 : 0;
  }
  validateBlackScholesInput(input);
  if (name === 'delta' || name === 'gamma') {
    const spotStep = 0.01;
    const up = defaultPriceOrIntrinsic(input, input.spot + spotStep, input.years, input.volatility, input.rate);
    const down = defaultPriceOrIntrinsic(input, input.spot - spotStep, input.years, input.volatility, input.rate);
    if (name === 'delta') {
      return (up - down) / (2 * spotStep);
    }
    const mid = defaultPriceOrIntrinsic(input, input.spot, input.years, input.volatility, input.rate);
    return (up - 2 * mid + down) / (spotStep * spotStep);
  }
  if (name === 'theta') {
    const days = input.years * 365;
    const dayStep = Math.min(days / 24, 1 / 24);
    const yearStep = dayStep / 365;
    const sooner = defaultPriceOrIntrinsic(input, input.spot, input.years - yearStep, input.volatility, input.rate);
    const current = defaultPriceOrIntrinsic(input, input.spot, input.years, input.volatility, input.rate);
    return (sooner - current) / dayStep;
  }
  if (name === 'vega') {
    const volStep = 0.01;
    const volUp = defaultPriceOrIntrinsic(input, input.spot, input.years, input.volatility + volStep, input.rate);
    const volDown = defaultPriceOrIntrinsic(input, input.spot, input.years, input.volatility - volStep, input.rate);
    return (volUp - volDown) / 2;
  }
  const rateStep = 0.001;
  const rateUp = defaultPriceOrIntrinsic(input, input.spot, input.years, input.volatility, input.rate + rateStep);
  const rateDown = defaultPriceOrIntrinsic(input, input.spot, input.years, input.volatility, input.rate - rateStep);
  return (rateUp - rateDown) / 2 / 0.1;
}

export function greeksDefault(input: BlackScholesInput): Greeks {
  validateBlackScholesInput(input);
  return {
    delta: greekDefault(input, 'delta'),
    gamma: greekDefault(input, 'gamma'),
    vega: greekDefault(input, 'vega'),
    theta: greekDefault(input, 'theta'),
    rho: greekDefault(input, 'rho'),
  };
}

export function intrinsicValue(spot: number, strike: number, optionRight: OptionRight): number {
  ensureFinite('spot', spot);
  ensurePositive('strike', strike);
  validateOptionRight(optionRight);
  return optionRight === 'call'
    ? Math.max(spot - strike, 0)
    : Math.max(strike - spot, 0);
}

export function extrinsicValue(
  optionPrice: number,
  spot: number,
  strike: number,
  optionRight: OptionRight,
): number {
  ensureFinite('optionPrice', optionPrice);
  return Math.max(optionPrice - intrinsicValue(spot, strike, optionRight), 0);
}

export function contractExtrinsicValue(
  optionPriceInput: number | string | null,
  spotInput: number | string | null,
  contractInput?: ContractInput,
): number | null {
  const optionPrice = typeof optionPriceInput === 'number' ? optionPriceInput : Number(optionPriceInput);
  const spot = typeof spotInput === 'number' ? spotInput : Number(spotInput);
  const contract = optionContract.canonicalContract(contractInput);
  if (!Number.isFinite(optionPrice) || !Number.isFinite(spot) || !contract) {
    return null;
  }

  return extrinsicValue(optionPrice, spot, contract.strike, contract.option_right);
}

export function impliedVolatilityBlackScholes(input: BlackScholesImpliedVolatilityInput): number {
  ensureFinite('targetPrice', input.targetPrice);
  validateBlackScholesInput({ ...input, volatility: 0.2 });

  const minimumPrice = europeanNoArbitrageLowerBound({
    spot: input.spot,
    strike: input.strike,
    years: input.years,
    rate: input.rate,
    dividendYield: input.dividendYield,
    optionRight: input.optionRight,
  });
  if (input.targetPrice + 1e-12 < minimumPrice) {
    fail(
      'invalid_pricing_input',
      `targetPrice is below discounted no-arbitrage lower bound: ${input.targetPrice} < ${minimumPrice}`,
    );
  }

  const lowerBound = input.lowerBound ?? 0.0001;
  const upperBound = input.upperBound ?? 5.0;
  ensurePositive('lowerBound', lowerBound);
  ensurePositive('upperBound', upperBound);
  if (lowerBound >= upperBound) {
    fail('invalid_pricing_input', `lowerBound must be less than upperBound: ${lowerBound} >= ${upperBound}`);
  }

  return brentSolve(
    lowerBound,
    upperBound,
    (volatility) => priceBlackScholesCore({ ...input, volatility }) - input.targetPrice,
    input.tolerance,
    input.maxIterations,
  );
}

export type CalibrateIvToMarkInput = {
  spot: number;
  strike: number;
  years: number;
  rate: number;
  optionRight: OptionRight;
  mark: number;
  fallbackIv: number | null;
};

const MIN_CALIBRATION_VOL = 0.005;
const MAX_CALIBRATION_VOL = 5.0;
const CALIBRATION_PRICE_TOLERANCE = 1e-4;
const CALIBRATION_BISECTION_STEPS = 40;
const MAX_CALIBRATED_IV_ENTRIES = 2048;
const CALIBRATION_FALLBACK_SEEDS = [0.25, 0.5, 0.15, 1.0, 0.08, 2.0] as const;

const calibratedIvCache = new Map<string, number | null>();

function cacheCalibratedIv(key: string, value: number | null): number | null {
  if (calibratedIvCache.size >= MAX_CALIBRATED_IV_ENTRIES) {
    const oldest = calibratedIvCache.keys().next().value;
    if (oldest !== undefined) {
      calibratedIvCache.delete(oldest);
    }
  }
  calibratedIvCache.set(key, value);
  return value;
}

function calibrationPrice(input: CalibrateIvToMarkInput, volatility: number): number | null {
  try {
    const value = priceDefault({
      spot: input.spot,
      strike: input.strike,
      years: input.years,
      rate: input.rate,
      dividendYield: 0,
      volatility,
      optionRight: input.optionRight,
    });
    return Number.isFinite(value) ? value : null;
  } catch {
    return null;
  }
}

function solveIvToMark(input: CalibrateIvToMarkInput): number | null {
  const { mark, fallbackIv } = input;
  const priceAt = (volatility: number) => calibrationPrice(input, volatility);

  if (fallbackIv != null && fallbackIv > 0) {
    const theo = priceAt(fallbackIv);
    if (theo != null && Math.abs(theo - mark) <= CALIBRATION_PRICE_TOLERANCE) {
      return fallbackIv;
    }
  }

  const intrinsic = intrinsicValue(input.spot, input.strike, input.optionRight);
  if (mark <= intrinsic + CALIBRATION_PRICE_TOLERANCE) {
    return fallbackIv;
  }

  let seed: number | null = null;
  let seedPrice: number | null = null;
  const candidateSeeds = fallbackIv != null && fallbackIv >= MIN_CALIBRATION_VOL && fallbackIv <= MAX_CALIBRATION_VOL
    ? [fallbackIv, ...CALIBRATION_FALLBACK_SEEDS]
    : [...CALIBRATION_FALLBACK_SEEDS];
  for (const candidate of candidateSeeds) {
    const value = priceAt(candidate);
    if (value != null) {
      seed = candidate;
      seedPrice = value;
      break;
    }
  }
  if (seed == null || seedPrice == null) {
    return fallbackIv;
  }

  let lo = seed;
  let loDiff = seedPrice - mark;
  let hi = seed;
  let hiDiff = loDiff;

  if (loDiff > 0) {
    for (let step = 0; step < 16 && lo > MIN_CALIBRATION_VOL; step += 1) {
      const next = Math.max(MIN_CALIBRATION_VOL, lo * 0.6);
      const nextPrice = priceAt(next);
      if (nextPrice == null) {
        // Bjerksund-Stensland can overflow deep in the money at very low volatility.
        // Probe toward `lo` for a finite lower bracket.
        let bad = next;
        let good = lo;
        for (let probe = 0; probe < 5; probe += 1) {
          const midProbe = (bad + good) / 2;
          const probePrice = priceAt(midProbe);
          if (probePrice == null) {
            bad = midProbe;
          } else {
            good = midProbe;
            lo = midProbe;
            loDiff = probePrice - mark;
            if (loDiff <= 0) {
              break;
            }
          }
        }
        break;
      }
      hi = lo;
      hiDiff = loDiff;
      lo = next;
      loDiff = nextPrice - mark;
      if (loDiff <= 0) {
        break;
      }
    }
  } else if (hiDiff < 0) {
    for (let step = 0; step < 16 && hi < MAX_CALIBRATION_VOL; step += 1) {
      const next = Math.min(MAX_CALIBRATION_VOL, hi * 1.8);
      const nextPrice = priceAt(next);
      if (nextPrice == null) {
        break;
      }
      lo = hi;
      loDiff = hiDiff;
      hi = next;
      hiDiff = nextPrice - mark;
      if (hiDiff >= 0) {
        break;
      }
    }
  }

  if (loDiff > 0 || hiDiff < 0) {
    return fallbackIv;
  }
  if (Math.abs(loDiff) <= CALIBRATION_PRICE_TOLERANCE) {
    return lo;
  }
  if (Math.abs(hiDiff) <= CALIBRATION_PRICE_TOLERANCE) {
    return hi;
  }

  for (let iter = 0; iter < CALIBRATION_BISECTION_STEPS; iter += 1) {
    const midVol = (lo + hi) / 2;
    const midPrice = priceAt(midVol);
    if (midPrice == null) {
      lo = midVol;
      continue;
    }
    const diff = midPrice - mark;
    if (Math.abs(diff) <= CALIBRATION_PRICE_TOLERANCE || hi - lo <= 1e-6) {
      return midVol;
    }
    if (diff > 0) {
      hi = midVol;
    } else {
      lo = midVol;
    }
  }
  return (lo + hi) / 2;
}

/**
 * Implied volatility that makes the default model (`priceDefault`, dividend yield 0)
 * reproduce `mark` within 1e-4.
 *
 * Returns `fallbackIv` when it already prices within tolerance, when the mark cannot be
 * bracketed (at or below intrinsic, non-finite or non-positive inputs, `years <= 0`),
 * or when no finite model price is found. Results are memoized in a bounded FIFO cache.
 */
export function calibrateIvToMark(input: CalibrateIvToMarkInput): number | null {
  const { spot, strike, years, rate, mark, fallbackIv } = input;
  if (
    !Number.isFinite(spot)
    || !(spot > 0)
    || !Number.isFinite(strike)
    || !(strike > 0)
    || !Number.isFinite(mark)
    || !(mark > 0)
    || !Number.isFinite(years)
    || !(years > 0)
    || !Number.isFinite(rate)
    || (input.optionRight !== 'call' && input.optionRight !== 'put')
  ) {
    return fallbackIv;
  }
  const key = `${input.optionRight}|${strike}|${years}|${rate}|${spot}|${mark}|${fallbackIv}`;
  const cached = calibratedIvCache.get(key);
  if (cached !== undefined) {
    return cached;
  }
  return cacheCalibratedIv(key, solveIvToMark(input));
}

export function impliedVolatilityFromPrice(input: BlackScholesImpliedVolatilityInput): number {
  ensureFinite('targetPrice', input.targetPrice);
  validateBlackScholesInput({ ...input, volatility: 0.2 });

  const minimumPrice = Math.max(
    europeanNoArbitrageLowerBound({
      spot: input.spot,
      strike: input.strike,
      years: input.years,
      rate: input.rate,
      dividendYield: input.dividendYield,
      optionRight: input.optionRight,
    }),
    intrinsicValue(input.spot, input.strike, input.optionRight),
  );
  if (input.targetPrice + 1e-12 < minimumPrice) {
    fail(
      'invalid_pricing_input',
      `targetPrice is below discounted no-arbitrage lower bound: ${input.targetPrice} < ${minimumPrice}`,
    );
  }

  const lowerBound = input.lowerBound ?? 0.0001;
  const upperBound = input.upperBound ?? 20.0;
  ensurePositive('lowerBound', lowerBound);
  ensurePositive('upperBound', upperBound);
  if (lowerBound >= upperBound) {
    fail('invalid_pricing_input', `lowerBound must be less than upperBound: ${lowerBound} >= ${upperBound}`);
  }

  return brentSolve(
    lowerBound,
    upperBound,
    (volatility) => priceDefault({ ...input, volatility }) - input.targetPrice,
    input.tolerance,
    input.maxIterations,
  );
}
