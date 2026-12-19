use crate::calendar::{hhmm_to_total_minutes, market_hours_for_date};
use crate::clock::{now, parts};
use crate::error::TimeResult;
use crate::range::add_days;
use crate::types::{EquitySession, MarketSession, TimestampParts};

fn timestamp_parts(timestamp: &str) -> TimeResult<TimestampParts> {
    parts(Some(timestamp))
}

fn is_overnight_parts(parts: &TimestampParts) -> TimeResult<bool> {
    if parts.hour < 4 {
        let today = market_hours_for_date(&parts.date)?;
        if !today.is_trading_date {
            return Ok(false);
        }
        let prev_date = add_days(&parts.date, -1)?;
        let prev = market_hours_for_date(&prev_date)?;
        return Ok(!prev.is_early_close);
    }

    if parts.hour >= 20 {
        let today = market_hours_for_date(&parts.date)?;
        if today.is_early_close {
            return Ok(false);
        }
        let next_date = add_days(&parts.date, 1)?;
        let next = market_hours_for_date(&next_date)?;
        return Ok(next.is_trading_date);
    }

    Ok(false)
}

pub fn market_session_at(timestamp: &str) -> TimeResult<MarketSession> {
    let parts = timestamp_parts(timestamp)?;
    let hours = market_hours_for_date(&parts.date)?;

    if !hours.is_trading_date {
        return Ok(MarketSession::Closed);
    }

    let minutes = hhmm_to_total_minutes(&parts.hhmm_string)?;
    let premarket_open = hhmm_to_total_minutes(hours.premarket_open.as_deref().unwrap())?;
    let regular_open = hhmm_to_total_minutes(hours.regular_open.as_deref().unwrap())?;
    let regular_close = hhmm_to_total_minutes(hours.regular_close.as_deref().unwrap())?;
    let after_hours_close = hhmm_to_total_minutes(hours.after_hours_close.as_deref().unwrap())?;

    if minutes >= premarket_open && minutes < regular_open {
        Ok(MarketSession::Premarket)
    } else if minutes >= regular_open && minutes < regular_close {
        Ok(MarketSession::Regular)
    } else if minutes >= regular_close && minutes < after_hours_close {
        Ok(MarketSession::AfterHours)
    } else {
        Ok(MarketSession::Closed)
    }
}

pub fn equity_session_at(timestamp: &str) -> TimeResult<EquitySession> {
    let parts = timestamp_parts(timestamp)?;
    if is_overnight_parts(&parts)? {
        return Ok(EquitySession::Overnight);
    }

    Ok(match market_session_at(&parts.timestamp)? {
        MarketSession::Premarket => EquitySession::Premarket,
        MarketSession::Regular => EquitySession::Regular,
        MarketSession::AfterHours => EquitySession::AfterHours,
        MarketSession::Closed => EquitySession::Closed,
    })
}

pub fn is_premarket_at(timestamp: &str) -> bool {
    matches!(market_session_at(timestamp), Ok(MarketSession::Premarket))
}

pub fn is_regular_session_at(timestamp: &str) -> bool {
    matches!(market_session_at(timestamp), Ok(MarketSession::Regular))
}

pub fn is_after_hours_at(timestamp: &str) -> bool {
    matches!(market_session_at(timestamp), Ok(MarketSession::AfterHours))
}

pub fn is_equity_closed_at(timestamp: &str) -> bool {
    matches!(equity_session_at(timestamp), Ok(EquitySession::Closed))
}

pub fn is_in_window(timestamp: &str, start: &str, end: &str) -> bool {
    let Ok(parts) = timestamp_parts(timestamp) else {
        return false;
    };
    let Ok(current) = hhmm_to_total_minutes(&parts.hhmm_string) else {
        return false;
    };
    let Ok(start) = hhmm_to_total_minutes(start) else {
        return false;
    };
    let Ok(end) = hhmm_to_total_minutes(end) else {
        return false;
    };
    if end < start {
        return false;
    }
    current >= start && current < end
}

pub fn is_overnight_window(timestamp: &str) -> bool {
    timestamp_parts(timestamp)
        .and_then(|parts| is_overnight_parts(&parts))
        .unwrap_or(false)
}

pub fn equity_session_now() -> EquitySession {
    equity_session_at(&now()).unwrap_or(EquitySession::Closed)
}

pub fn is_regular_session_now() -> bool {
    is_regular_session_at(&now())
}

pub fn is_overnight_now() -> bool {
    is_overnight_window(&now())
}

pub fn is_equity_closed_now() -> bool {
    is_equity_closed_at(&now())
}

pub fn is_in_window_now(start: &str, end: &str) -> bool {
    is_in_window(&now(), start, end)
}
