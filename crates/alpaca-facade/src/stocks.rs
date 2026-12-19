use std::collections::{HashMap, HashSet};

use alpaca_data::Client;
use alpaca_data::stocks::{
    Bar, Snapshot, SnapshotsRequest, display_stock_symbol, preferred_feed as preferred_stock_feed,
};
use alpaca_time::{EquitySession, calendar, clock, range, session};
use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Normalized stock quote resolved for the current 24/5 U.S. equity session.
///
/// - During full equity market blackouts (`EquitySession::Closed`, e.g. Friday
///   after-hours close through Sunday overnight open, holidays, and post-early-close
///   blackouts), `price`, `bid`, and `ask` lock to the last completed regular-session
///   official close from the SIP feed.
/// - During active 24/5 overnight sessions (`EquitySession::Overnight`), fresh BOATS
///   events take precedence over SIP; stale BOATS snapshots from earlier sessions are
///   ignored in favor of SIP (or the last completed official close when no preceding
///   after-hours session occurred, such as Sunday 20:00 ET before the first overnight print).
/// - During premarket, regular, and after-hours sessions, live SIP quotes/trades are used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StockQuote {
    pub symbol: String,
    pub price: Decimal,
    pub bid: Option<Decimal>,
    pub ask: Option<Decimal>,
    pub open: Option<Decimal>,
    pub previous_close: Option<Decimal>,
    pub as_of: String,
    pub session: EquitySession,
}

#[derive(Clone, Copy)]
struct LiveEvent {
    price: Decimal,
    timestamp: Option<DateTime<FixedOffset>>,
}

#[derive(Clone, Copy)]
struct CloseMatch {
    price: Decimal,
    from_daily_bar: bool,
}

fn positive_decimal(value: Option<Decimal>) -> Option<Decimal> {
    value.filter(|price| *price > Decimal::ZERO)
}

fn parse_rfc3339_ts(raw: Option<&str>) -> Option<DateTime<FixedOffset>> {
    raw.and_then(|ts| DateTime::parse_from_rfc3339(ts.trim()).ok())
}

/// Extracts the canonical `YYYY-MM-DD` New York trading date from a bar timestamp.
#[must_use]
pub fn bar_trading_date(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(date) = clock::parse_date(trimmed) {
        return Some(date);
    }
    if let Some(date_part) = trimmed.strip_suffix("T00:00:00Z")
        && let Ok(date) = clock::parse_date(date_part)
    {
        return Some(date);
    }
    clock::parts(Some(trimmed)).ok().map(|parts| parts.date)
}

fn quote_spread_is_reasonable(bid: Decimal, ask: Decimal, mid: Decimal) -> bool {
    // Reject stub quotes wider than 5% when a trade price is available.
    (ask - bid) * Decimal::from(20u8) <= mid
}

fn extract_live_event(
    snapshot: &Snapshot,
    min_ts: Option<DateTime<FixedOffset>>,
) -> Option<LiveEvent> {
    let ts_allowed = |ts: Option<DateTime<FixedOffset>>| match min_ts {
        Some(min) => ts.is_some_and(|value| value >= min),
        None => true,
    };

    let trade = snapshot.latest_trade.as_ref().and_then(|trade| {
        let price = positive_decimal(trade.p)?;
        let ts = parse_rfc3339_ts(trade.t.as_deref());
        ts_allowed(ts).then_some(LiveEvent {
            price,
            timestamp: ts,
        })
    });

    let quote = snapshot.latest_quote.as_ref().and_then(|quote| {
        let bid = positive_decimal(quote.bp)?;
        let ask = positive_decimal(quote.ap)?;
        if bid > ask {
            return None;
        }
        let mid = (bid + ask) / Decimal::from(2u8);
        let ts = parse_rfc3339_ts(quote.t.as_deref());
        ts_allowed(ts).then_some((
            LiveEvent {
                price: mid,
                timestamp: ts,
            },
            quote_spread_is_reasonable(bid, ask, mid),
        ))
    });

    match (trade, quote) {
        (Some(trade), Some((quote, spread_ok))) => match (trade.timestamp, quote.timestamp) {
            (Some(tt), Some(qt)) if qt > tt && spread_ok => Some(quote),
            (None, Some(_)) if spread_ok => Some(quote),
            _ => Some(trade),
        },
        (Some(trade), None) => Some(trade),
        (None, Some((quote, _))) => Some(quote),
        (None, None) => None,
    }
}

fn extract_bar_fallback_price(snapshot: &Snapshot) -> Option<Decimal> {
    positive_decimal(snapshot.minute_bar.as_ref().and_then(|bar| bar.c))
        .or_else(|| positive_decimal(snapshot.session_close()))
        .or_else(|| positive_decimal(snapshot.previous_close()))
}

fn bar_close_with_date(bar: Option<&Bar>) -> Option<(Option<String>, Decimal)> {
    let bar = bar?;
    let close = positive_decimal(bar.c)?;
    let date = bar.t.as_deref().and_then(bar_trading_date);
    Some((date, close))
}

fn resolve_completed_close(snapshot: &Snapshot, at: &str) -> Option<CloseMatch> {
    let completed_date = calendar::last_completed_trading_date(Some(at)).ok();
    let daily = bar_close_with_date(snapshot.daily_bar.as_ref());
    let prev_daily = bar_close_with_date(snapshot.prev_daily_bar.as_ref());

    if let Some(target_date) = completed_date.as_deref() {
        if let Some((Some(bar_date), close)) = &daily
            && bar_date == target_date
        {
            return Some(CloseMatch {
                price: *close,
                from_daily_bar: true,
            });
        }
        if let Some((Some(bar_date), close)) = &prev_daily
            && bar_date == target_date
        {
            return Some(CloseMatch {
                price: *close,
                from_daily_bar: false,
            });
        }
    }

    let live_date = extract_live_event(snapshot, None)
        .and_then(|event| event.timestamp)
        .and_then(|ts| clock::parts(Some(&ts.to_rfc3339())).ok())
        .map(|parts| parts.date);

    if let Some((Some(bar_date), close)) = &daily
        && live_date
            .as_deref()
            .is_none_or(|live_date| bar_date.as_str() >= live_date)
    {
        return Some(CloseMatch {
            price: *close,
            from_daily_bar: true,
        });
    }

    if let Some((Some(bar_date), close)) = &prev_daily
        && live_date
            .as_deref()
            .is_none_or(|live_date| bar_date.as_str() >= live_date)
    {
        return Some(CloseMatch {
            price: *close,
            from_daily_bar: false,
        });
    }

    None
}

fn overnight_session_window(at: &str) -> Option<(DateTime<FixedOffset>, bool)> {
    let parts = clock::parts(Some(at)).ok()?;
    let start_date = if parts.hour >= 20 {
        parts.date
    } else if parts.hour < 4 {
        range::add_days(&parts.date, -1).ok()?
    } else {
        return None;
    };
    let had_preceding_after_hours = calendar::is_trading_date(&start_date);
    let start_utc = clock::to_utc_rfc3339(&format!("{start_date} 20:00:00")).ok()?;
    let start_ts = DateTime::parse_from_rfc3339(&start_utc).ok()?;
    Some((start_ts, had_preceding_after_hours))
}

fn today_regular_open(snapshot: Option<&Snapshot>, at: &str) -> Option<Decimal> {
    let today_date = clock::parts(Some(at)).ok().map(|parts| parts.date)?;
    let bar = snapshot?.daily_bar.as_ref()?;
    let is_today = bar
        .t
        .as_deref()
        .and_then(bar_trading_date)
        .is_some_and(|date| date == today_date);
    if !is_today {
        return None;
    }
    positive_decimal(bar.o)
}

fn quote_from_locked_close(
    symbol: &str,
    close: CloseMatch,
    regular_snap: &Snapshot,
    as_of: String,
    session: EquitySession,
) -> StockQuote {
    let previous_close = if close.from_daily_bar {
        positive_decimal(regular_snap.previous_close())
    } else {
        None
    };
    StockQuote {
        symbol: symbol.to_string(),
        price: close.price,
        bid: Some(close.price),
        ask: Some(close.price),
        open: None,
        previous_close,
        as_of,
        session,
    }
}

fn quote_from_live_snapshot(
    symbol: &str,
    snapshot: &Snapshot,
    previous_close: Option<Decimal>,
    open: Option<Decimal>,
    as_of: String,
    session: EquitySession,
) -> Option<StockQuote> {
    let price = extract_live_event(snapshot, None)
        .map(|event| event.price)
        .or_else(|| extract_bar_fallback_price(snapshot))?;
    Some(StockQuote {
        symbol: symbol.to_string(),
        price,
        bid: positive_decimal(snapshot.bid_price()),
        ask: positive_decimal(snapshot.ask_price()),
        open,
        previous_close,
        as_of,
        session,
    })
}

/// Resolves a normalized `StockQuote` from SIP (`regular_snap`) and optional BOATS
/// (`overnight_snap`) snapshots at New York timestamp `at`.
#[must_use]
pub fn resolve_stock_quote(
    symbol: &str,
    regular_snap: Option<&Snapshot>,
    overnight_snap: Option<&Snapshot>,
    at: &str,
) -> Option<StockQuote> {
    let as_of = clock::parse_timestamp(at).unwrap_or_else(|_| at.to_string());
    let current_session = session::equity_session_at(&as_of).unwrap_or(EquitySession::Closed);

    match current_session {
        EquitySession::Closed => {
            let reg = regular_snap?;
            if let Some(close) = resolve_completed_close(reg, &as_of) {
                return Some(quote_from_locked_close(
                    symbol,
                    close,
                    reg,
                    as_of,
                    current_session,
                ));
            }
            quote_from_live_snapshot(
                symbol,
                reg,
                positive_decimal(reg.previous_close()),
                None,
                as_of,
                current_session,
            )
        }
        EquitySession::Overnight => {
            let (overnight_start_ts, had_preceding_after_hours) =
                overnight_session_window(&as_of)?;
            let previous_close = regular_snap
                .and_then(|snap| positive_decimal(snap.previous_close()))
                .or_else(|| overnight_snap.and_then(|snap| positive_decimal(snap.previous_close())));

            if let Some(ext) = overnight_snap
                && let Some(event) = extract_live_event(ext, Some(overnight_start_ts))
            {
                let bid = positive_decimal(ext.bid_price());
                let ask = positive_decimal(ext.ask_price());
                return Some(StockQuote {
                    symbol: symbol.to_string(),
                    price: event.price,
                    bid,
                    ask,
                    open: None,
                    previous_close,
                    as_of,
                    session: current_session,
                });
            }

            let reg = regular_snap?;
            if !had_preceding_after_hours
                && let Some(close) = resolve_completed_close(reg, &as_of)
            {
                return Some(quote_from_locked_close(
                    symbol,
                    close,
                    reg,
                    as_of,
                    current_session,
                ));
            }
            quote_from_live_snapshot(symbol, reg, previous_close, None, as_of, current_session)
        }
        EquitySession::Premarket | EquitySession::Regular | EquitySession::AfterHours => {
            let reg = regular_snap?;
            let open = today_regular_open(Some(reg), &as_of);
            let previous_close = positive_decimal(reg.previous_close());
            quote_from_live_snapshot(symbol, reg, previous_close, open, as_of, current_session)
        }
    }
}

pub(crate) fn normalize_stock_symbols<S: AsRef<str>>(symbols: &[S]) -> Vec<(String, String)> {
    let mut normalized = Vec::new();
    let mut seen = HashSet::new();
    for value in symbols {
        let trimmed = value.as_ref().trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            let resolved = display_stock_symbol(trimmed);
            normalized.push((trimmed.to_string(), resolved));
        }
    }
    normalized
}

pub(crate) fn unique_resolved_symbols(requested: &[(String, String)]) -> Vec<String> {
    let mut resolved = Vec::new();
    let mut seen = HashSet::new();
    for (_, symbol) in requested {
        if seen.insert(symbol.clone()) {
            resolved.push(symbol.clone());
        }
    }
    resolved
}

/// Fetches normalized session-aware stock quotes directly from Alpaca without caching.
///
/// Uses SIP only during premarket, regular, after-hours, and closed blackouts;
/// fetches BOATS + SIP concurrently during active 24/5 overnight sessions.
pub async fn fetch_stock_quotes<S: AsRef<str>>(
    client: &Client,
    symbols: &[S],
) -> Result<HashMap<String, StockQuote>> {
    let requested = normalize_stock_symbols(symbols);
    if requested.is_empty() {
        return Ok(HashMap::new());
    }
    let resolved = unique_resolved_symbols(&requested);
    let now = clock::now();
    let current_session = session::equity_session_at(&now).unwrap_or(EquitySession::Closed);

    let (ext_snaps, reg_snaps) = if current_session == EquitySession::Overnight {
        let ext_client = client.stocks();
        let reg_client = client.stocks();
        let (ext_res, reg_res) = tokio::join!(
            ext_client.snapshots(SnapshotsRequest {
                symbols: resolved.clone(),
                feed: Some(preferred_stock_feed(true)),
                currency: None,
            }),
            reg_client.snapshots(SnapshotsRequest {
                symbols: resolved,
                feed: Some(preferred_stock_feed(false)),
                currency: None,
            })
        );
        let ext = ext_res.ok();
        let reg = match (reg_res, ext.is_some()) {
            (Ok(snaps), _) => Some(snaps),
            (Err(_), true) => None,
            (Err(error), false) => {
                return Err(error).context("failed to load stock snapshots via alpaca-data");
            }
        };
        (ext, reg)
    } else {
        let snaps = client
            .stocks()
            .snapshots(SnapshotsRequest {
                symbols: resolved,
                feed: Some(preferred_stock_feed(false)),
                currency: None,
            })
            .await
            .context("failed to load stock snapshots via alpaca-data")?;
        (None, Some(snaps))
    };

    Ok(requested
        .into_iter()
        .filter_map(|(original, resolved)| {
            let reg = reg_snaps
                .as_ref()
                .and_then(|map| map.get(&resolved).or_else(|| map.get(&original)));
            let ext = ext_snaps
                .as_ref()
                .and_then(|map| map.get(&resolved).or_else(|| map.get(&original)));
            let quote = resolve_stock_quote(&original, reg, ext, &now)?;
            Some((original, quote))
        })
        .collect())
}

/// Fetches a single normalized session-aware stock quote directly from Alpaca.
pub async fn fetch_stock_quote(client: &Client, symbol: &str) -> Result<StockQuote> {
    let symbol = symbol.trim().to_ascii_uppercase();
    anyhow::ensure!(!symbol.is_empty(), "stock symbol must not be empty");
    let mut quotes = fetch_stock_quotes(client, std::slice::from_ref(&symbol)).await?;
    quotes
        .remove(&symbol)
        .with_context(|| format!("stock quote unavailable for {symbol}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alpaca_data::stocks::{Quote, Trade};

    fn dec(value: i64, scale: u32) -> Decimal {
        Decimal::new(value, scale)
    }

    fn friday_sip_snapshot() -> Snapshot {
        Snapshot {
            daily_bar: Some(Bar {
                t: Some("2026-12-18T05:00:00Z".to_string()),
                o: Some(dec(66488, 2)),
                c: Some(dec(67790, 2)),
                ..Bar::default()
            }),
            prev_daily_bar: Some(Bar {
                t: Some("2026-12-17T05:00:00Z".to_string()),
                c: Some(dec(66739, 2)),
                ..Bar::default()
            }),
            latest_trade: Some(Trade {
                t: Some("2026-12-19T00:59:59Z".to_string()), // Fri 19:59:59 ET
                p: Some(dec(67926, 2)),
                ..Trade::default()
            }),
            latest_quote: Some(Quote {
                t: Some("2026-12-19T00:59:58Z".to_string()),
                bp: Some(dec(67926, 2)),
                ap: Some(dec(67929, 2)),
                ..Quote::default()
            }),
            ..Snapshot::default()
        }
    }

    fn stale_friday_am_boats_snapshot() -> Snapshot {
        Snapshot {
            daily_bar: Some(Bar {
                t: Some("2026-12-18T01:00:00Z".to_string()),
                c: Some(dec(66261, 2)),
                ..Bar::default()
            }),
            latest_trade: Some(Trade {
                t: Some("2026-12-18T08:58:49Z".to_string()), // Fri 03:58:49 ET
                p: Some(dec(66261, 2)),
                ..Trade::default()
            }),
            latest_quote: Some(Quote {
                t: Some("2026-12-18T09:00:00Z".to_string()),
                bp: Some(dec(65710, 2)),
                ap: Some(dec(66400, 2)),
                ..Quote::default()
            }),
            ..Snapshot::default()
        }
    }

    #[test]
    fn weekend_blackout_locks_to_friday_official_close_and_ignores_after_hours_and_stale_boats() {
        let sip = friday_sip_snapshot();
        let stale_boats = stale_friday_am_boats_snapshot();

        for ts in [
            "2026-12-18 20:00:00", // Friday after-hours just ended
            "2026-12-19 00:15:00", // Saturday early morning
            "2026-12-19 14:00:00", // Saturday afternoon
            "2026-12-19 22:00:00", // Saturday night
            "2026-12-20 19:59:59", // Sunday right before overnight open
        ] {
            let quote = resolve_stock_quote("QQQ", Some(&sip), Some(&stale_boats), ts)
                .expect("weekend quote should resolve");
            assert_eq!(quote.session, EquitySession::Closed, "ts={ts}");
            assert_eq!(quote.price, dec(67790, 2), "ts={ts}");
            assert_eq!(quote.bid, Some(dec(67790, 2)), "ts={ts}");
            assert_eq!(quote.ask, Some(dec(67790, 2)), "ts={ts}");
            assert_eq!(quote.open, None, "ts={ts}");
            assert_eq!(quote.previous_close, Some(dec(66739, 2)), "ts={ts}");
        }
    }

    #[test]
    fn friday_after_hours_before_2000_keeps_live_after_hours_price() {
        let sip = friday_sip_snapshot();
        let quote = resolve_stock_quote("QQQ", Some(&sip), None, "2026-12-18 19:59:59")
            .expect("after-hours quote should resolve");
        assert_eq!(quote.session, EquitySession::AfterHours);
        assert_eq!(quote.price, dec(67926, 2));
        assert_eq!(quote.open, Some(dec(66488, 2)));
        assert_eq!(quote.previous_close, Some(dec(66739, 2)));
    }

    #[test]
    fn sunday_overnight_uses_fresh_boats_and_locks_to_friday_close_when_boats_is_stale() {
        let sip = friday_sip_snapshot();
        let stale_boats = stale_friday_am_boats_snapshot();

        // Sunday 20:05 ET: BOATS still has Friday 03:58 ET -> lock seamlessly to Friday close.
        let before_first_print = resolve_stock_quote(
            "QQQ",
            Some(&sip),
            Some(&stale_boats),
            "2026-12-20 20:05:00",
        )
        .expect("quote should resolve");
        assert_eq!(before_first_print.session, EquitySession::Overnight);
        assert_eq!(before_first_print.price, dec(67790, 2));
        assert_eq!(before_first_print.previous_close, Some(dec(66739, 2)));

        // Sunday 20:05 ET: BOATS prints at Sunday 20:04 ET (2026-12-21T01:04:00Z) -> use BOATS.
        let fresh_boats = Snapshot {
            latest_trade: Some(Trade {
                t: Some("2026-12-21T01:04:00Z".to_string()),
                p: Some(dec(68150, 2)),
                ..Trade::default()
            }),
            latest_quote: Some(Quote {
                t: Some("2026-12-21T01:04:01Z".to_string()),
                bp: Some(dec(68140, 2)),
                ap: Some(dec(68160, 2)),
                ..Quote::default()
            }),
            ..Snapshot::default()
        };
        let active = resolve_stock_quote(
            "QQQ",
            Some(&sip),
            Some(&fresh_boats),
            "2026-12-20 20:05:00",
        )
        .expect("active overnight quote should resolve");
        assert_eq!(active.session, EquitySession::Overnight);
        assert_eq!(active.price, dec(68150, 2));
        assert_eq!(active.bid, Some(dec(68140, 2)));
        assert_eq!(active.ask, Some(dec(68160, 2)));
        assert_eq!(active.previous_close, Some(dec(66739, 2)));
    }

    #[test]
    fn weekday_overnight_with_stale_boats_falls_back_to_same_day_sip_after_hours() {
        let mon_sip = Snapshot {
            daily_bar: Some(Bar {
                t: Some("2026-12-21T05:00:00Z".to_string()),
                c: Some(dec(68000, 2)),
                ..Bar::default()
            }),
            prev_daily_bar: Some(Bar {
                t: Some("2026-12-18T05:00:00Z".to_string()),
                c: Some(dec(67790, 2)),
                ..Bar::default()
            }),
            latest_trade: Some(Trade {
                t: Some("2026-12-22T00:55:00Z".to_string()), // Mon 19:55 ET
                p: Some(dec(68320, 2)),
                ..Trade::default()
            }),
            ..Snapshot::default()
        };
        let stale_boats = stale_friday_am_boats_snapshot();
        let quote = resolve_stock_quote(
            "QQQ",
            Some(&mon_sip),
            Some(&stale_boats),
            "2026-12-21 20:05:00",
        )
        .expect("weekday overnight fallback should resolve");
        assert_eq!(quote.session, EquitySession::Overnight);
        assert_eq!(quote.price, dec(68320, 2));
    }

    #[test]
    fn weekend_matches_rolled_prev_daily_bar_and_preserves_synthetic_mock_snapshots() {
        // Rolled over: daily_bar missing, prev_daily_bar carries Friday's date.
        let rolled = Snapshot {
            prev_daily_bar: Some(Bar {
                t: Some("2026-12-18T05:00:00Z".to_string()),
                c: Some(dec(72739, 2)),
                ..Bar::default()
            }),
            latest_trade: Some(Trade {
                t: Some("2026-12-19T00:59:00Z".to_string()),
                p: Some(dec(72850, 2)),
                ..Trade::default()
            }),
            ..Snapshot::default()
        };
        let quote = resolve_stock_quote("SPY", Some(&rolled), None, "2026-12-20 12:00:00")
            .expect("rolled close should resolve");
        assert_eq!(quote.price, dec(72739, 2));
        assert_eq!(quote.previous_close, None);

        // Synthetic mock snapshot (no bar timestamps) preserves live mock prices on weekends.
        let mock_snap = Snapshot {
            latest_trade: Some(Trade {
                t: Some("2026-12-19T06:00:00Z".to_string()),
                p: Some(dec(15050, 2)),
                ..Trade::default()
            }),
            latest_quote: Some(Quote {
                t: Some("2026-12-19T06:00:00Z".to_string()),
                bp: Some(dec(15040, 2)),
                ap: Some(dec(15060, 2)),
                ..Quote::default()
            }),
            prev_daily_bar: Some(Bar {
                c: Some(dec(15050, 2)),
                ..Bar::default()
            }),
            ..Snapshot::default()
        };
        let mock_quote = resolve_stock_quote("GRID", Some(&mock_snap), None, "2026-12-19 01:00:00")
            .expect("mock snapshot should resolve");
        assert_eq!(mock_quote.price, dec(15050, 2));
        assert_eq!(mock_quote.bid, Some(dec(15040, 2)));
        assert_eq!(mock_quote.ask, Some(dec(15060, 2)));
    }

    #[test]
    fn wide_stub_quote_does_not_override_valid_trade_price() {
        let snap = Snapshot {
            latest_trade: Some(Trade {
                t: Some("2026-12-21T01:30:00Z".to_string()), // Sun 20:30 ET
                p: Some(dec(45891, 2)),
                ..Trade::default()
            }),
            latest_quote: Some(Quote {
                t: Some("2026-12-21T01:31:00Z".to_string()), // Newer stub quote: 360 / 473
                bp: Some(dec(36000, 2)),
                ap: Some(dec(47300, 2)),
                ..Quote::default()
            }),
            ..Snapshot::default()
        };
        let quote = resolve_stock_quote("SMH", None, Some(&snap), "2026-12-20 20:32:00")
            .expect("trade should win over wide stub quote");
        assert_eq!(quote.price, dec(45891, 2));
    }

    #[test]
    fn holiday_and_early_close_blackouts_lock_to_completed_official_close() {
        // Black Friday 2026-11-27 closes regular at 13:00 and after-hours at 17:00.
        let bf_sip = Snapshot {
            daily_bar: Some(Bar {
                t: Some("2026-11-27T05:00:00Z".to_string()),
                c: Some(dec(60000, 2)),
                ..Bar::default()
            }),
            latest_trade: Some(Trade {
                t: Some("2026-11-27T21:55:00Z".to_string()), // 16:55 ET
                p: Some(dec(60250, 2)),
                ..Trade::default()
            }),
            ..Snapshot::default()
        };
        let before_cutoff = resolve_stock_quote("SPY", Some(&bf_sip), None, "2026-11-27 16:59:00")
            .expect("before 17:00 early-close after-hours end");
        assert_eq!(before_cutoff.session, EquitySession::AfterHours);
        assert_eq!(before_cutoff.price, dec(60250, 2));

        let after_cutoff = resolve_stock_quote("SPY", Some(&bf_sip), None, "2026-11-27 17:00:00")
            .expect("at 17:00 early-close blackout");
        assert_eq!(after_cutoff.session, EquitySession::Closed);
        assert_eq!(after_cutoff.price, dec(60000, 2));
    }
}
