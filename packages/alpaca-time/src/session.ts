import { marketHoursForDate } from './calendar';
import { minutesFromHhmm, now, parts } from './clock';
import { addDays } from './range';
import type { EquitySession, HhmmString, MarketSession, TimestampParts } from './types';

function timestampParts(timestamp: string): TimestampParts {
  return parts(timestamp);
}

function isOvernightParts(parsed: TimestampParts): boolean {
  if (parsed.hour < 4) {
    const today = marketHoursForDate(parsed.date);
    if (!today.is_trading_date) {
      return false;
    }
    const prev = marketHoursForDate(addDays(parsed.date, -1));
    return !prev.is_early_close;
  }

  if (parsed.hour >= 20) {
    const today = marketHoursForDate(parsed.date);
    if (today.is_early_close) {
      return false;
    }
    const next = marketHoursForDate(addDays(parsed.date, 1));
    return next.is_trading_date;
  }

  return false;
}

export function marketSessionAt(timestamp: string): MarketSession {
  const parsed = timestampParts(timestamp);
  const hours = marketHoursForDate(parsed.date);

  if (!hours.is_trading_date) {
    return 'closed';
  }

  const minutes = minutesFromHhmm(parsed.hhmm_string);
  const premarketOpen = minutesFromHhmm(hours.premarket_open!);
  const regularOpen = minutesFromHhmm(hours.regular_open!);
  const regularClose = minutesFromHhmm(hours.regular_close!);
  const afterHoursClose = minutesFromHhmm(hours.after_hours_close!);

  if (minutes >= premarketOpen && minutes < regularOpen) {
    return 'premarket';
  }
  if (minutes >= regularOpen && minutes < regularClose) {
    return 'regular';
  }
  if (minutes >= regularClose && minutes < afterHoursClose) {
    return 'after_hours';
  }
  return 'closed';
}

export function equitySessionAt(timestamp: string): EquitySession {
  const parsed = timestampParts(timestamp);
  if (isOvernightParts(parsed)) {
    return 'overnight';
  }
  return marketSessionAt(parsed.timestamp);
}

export function isPremarketAt(timestamp: string): boolean {
  try {
    return marketSessionAt(timestamp) === 'premarket';
  } catch {
    return false;
  }
}

export function isRegularSessionAt(timestamp: string): boolean {
  try {
    return marketSessionAt(timestamp) === 'regular';
  } catch {
    return false;
  }
}

export function isAfterHoursAt(timestamp: string): boolean {
  try {
    return marketSessionAt(timestamp) === 'after_hours';
  } catch {
    return false;
  }
}

export function isEquityClosedAt(timestamp: string): boolean {
  try {
    return equitySessionAt(timestamp) === 'closed';
  } catch {
    return false;
  }
}

export function isInWindow(timestamp: string, start: HhmmString, end: HhmmString): boolean {
  try {
    const current = minutesFromHhmm(timestampParts(timestamp).hhmm_string);
    const startMinutes = minutesFromHhmm(start);
    const endMinutes = minutesFromHhmm(end);

    if (endMinutes < startMinutes) {
      return false;
    }

    return current >= startMinutes && current < endMinutes;
  } catch {
    return false;
  }
}

export function isOvernightWindow(timestamp: string): boolean {
  try {
    return isOvernightParts(timestampParts(timestamp));
  } catch {
    return false;
  }
}

export function equitySessionNow(): EquitySession {
  try {
    return equitySessionAt(now());
  } catch {
    return 'closed';
  }
}

export function isRegularSessionNow(): boolean {
  return isRegularSessionAt(now());
}

export function isOvernightNow(): boolean {
  return isOvernightWindow(now());
}

export function isEquityClosedNow(): boolean {
  return isEquityClosedAt(now());
}

export function isInWindowNow(start: HhmmString, end: HhmmString): boolean {
  return isInWindow(now(), start, end);
}
