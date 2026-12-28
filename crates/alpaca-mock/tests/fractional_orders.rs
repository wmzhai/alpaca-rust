use std::str::FromStr;

use alpaca_mock::{InstrumentSnapshot, MockAssetRules, MockServerState};
use alpaca_trade::Client;
use alpaca_trade::account_configurations::UpdateRequest as ConfigUpdateRequest;
use alpaca_trade::orders::{
    CreateRequest, GetRequest, OrderClass, OrderSide, OrderStatus, OrderType, ReplaceRequest,
    SubmitOrderRequest, SubmitOrderStyle, TimeInForce, TransitionOrderPolicy, TransitionResolution,
};
use alpaca_trade::positions::ClosePositionRequest;
use reqwest::StatusCode;
use rust_decimal::Decimal;
use serde_json::{Value, json};

const API_KEY: &str = "fractional-contract-key";
const SECRET_KEY: &str = "fractional-contract-secret";
const OPTION_SYMBOL: &str = "AAPL261228C00265000";

async fn post_order(http: &reqwest::Client, base_url: &str, body: Value) -> (StatusCode, Value) {
    let response = http
        .post(format!("{base_url}/v2/orders"))
        .header("apca-api-key-id", API_KEY)
        .header("apca-api-secret-key", SECRET_KEY)
        .json(&body)
        .send()
        .await
        .expect("order POST should complete");
    let status = response.status();
    let payload: Value = response
        .json()
        .await
        .expect("order POST response should be valid JSON");
    (status, payload)
}

async fn patch_order(
    http: &reqwest::Client,
    base_url: &str,
    order_id: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = http
        .patch(format!("{base_url}/v2/orders/{order_id}"))
        .header("apca-api-key-id", API_KEY)
        .header("apca-api-secret-key", SECRET_KEY)
        .json(&body)
        .send()
        .await
        .expect("order PATCH should complete");
    let status = response.status();
    let payload: Value = response
        .json()
        .await
        .expect("order PATCH response should be valid JSON");
    (status, payload)
}

fn trading_client(base_url: &str) -> Client {
    Client::builder()
        .api_key(API_KEY)
        .secret_key(SECRET_KEY)
        .base_url_str(base_url)
        .expect("mock base URL should parse")
        .build()
        .expect("trading client should build")
}

#[tokio::test]
async fn fractional_short_sell_and_qty_available_match_official_rules() {
    let state = MockServerState::new().with_market_snapshot(
        "ETHA",
        InstrumentSnapshot::equity(Decimal::new(3520, 2), Decimal::new(3522, 2)),
    );
    let server = alpaca_mock::spawn_test_server_with_state(state).await;
    let http = reqwest::Client::new();
    let trading = trading_client(&server.base_url);

    // 1. Fractional sell with no long position must fail with 422 (no fractional shorting).
    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "ETHA",
            "side": "sell",
            "qty": "0.5",
            "type": "limit",
            "limit_price": "50.00",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["message"], json!("fractional orders cannot be sold short"));

    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "ETHA",
            "side": "sell",
            "notional": "10",
            "type": "market",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["message"], json!("fractional orders cannot be sold short"));

    // 2. Buy 65.333333333 shares, verify position qty and qty_available.
    let buy = trading
        .orders()
        .create(CreateRequest {
            symbol: Some("ETHA".to_owned()),
            qty: Some(Decimal::from_str("65.333333333").unwrap()),
            side: Some(OrderSide::Buy),
            r#type: Some(OrderType::Market),
            time_in_force: Some(TimeInForce::Day),
            order_class: Some(OrderClass::Simple),
            ..CreateRequest::default()
        })
        .await
        .expect("fractional market buy should fill");
    assert_eq!(buy.status, OrderStatus::Filled);
    assert_eq!(buy.filled_qty, Decimal::from_str("65.333333333").unwrap());

    let pos = trading
        .positions()
        .get("ETHA")
        .await
        .expect("ETHA position should exist");
    assert_eq!(pos.qty, Decimal::from_str("65.333333333").unwrap());
    assert_eq!(
        pos.qty_available,
        Some(Decimal::from_str("65.333333333").unwrap())
    );

    // 3. Selling more than long position — fractional OR whole — must fail with 403.
    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "ETHA",
            "side": "sell",
            "qty": "70.5",
            "type": "limit",
            "limit_price": "50.00",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("insufficient qty available for order"),
        "unexpected message: {body}"
    );

    // Whole-share sell exceeding fractional long (e.g. hardcoded 100 vs 65.333333333) must also fail.
    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "ETHA",
            "side": "sell",
            "qty": "100",
            "type": "limit",
            "limit_price": "50.00",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("insufficient qty available for order"),
        "unexpected message: {body}"
    );

    // 4. Open resting sell reserves qty_available and blocks overlapping sells.
    let resting_sell = trading
        .orders()
        .create(CreateRequest {
            symbol: Some("ETHA".to_owned()),
            qty: Some(Decimal::from(40)),
            side: Some(OrderSide::Sell),
            r#type: Some(OrderType::Limit),
            time_in_force: Some(TimeInForce::Day),
            limit_price: Some(Decimal::from(50)),
            order_class: Some(OrderClass::Simple),
            ..CreateRequest::default()
        })
        .await
        .expect("resting sell within available qty should succeed");
    assert_eq!(resting_sell.status, OrderStatus::New);

    let pos_reserved = trading
        .positions()
        .get("ETHA")
        .await
        .expect("ETHA position should reflect reserved qty");
    assert_eq!(
        pos_reserved.qty_available,
        Some(Decimal::from_str("25.333333333").unwrap())
    );

    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "ETHA",
            "side": "sell",
            "qty": "30.5",
            "type": "limit",
            "limit_price": "50.00",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("available: 25.333333333"),
        "unexpected message: {body}"
    );

    // Dust fractional sell (< $1 value) against an existing long position is allowed.
    let dust_sell = trading
        .orders()
        .create(CreateRequest {
            symbol: Some("ETHA".to_owned()),
            qty: Some(Decimal::from_str("0.001").unwrap()),
            side: Some(OrderSide::Sell),
            r#type: Some(OrderType::Limit),
            time_in_force: Some(TimeInForce::Day),
            limit_price: Some(Decimal::from(50)),
            order_class: Some(OrderClass::Simple),
            ..CreateRequest::default()
        })
        .await
        .expect("dust fractional sell against long position should be accepted");
    trading
        .orders()
        .cancel(&dust_sell.id)
        .await
        .expect("dust sell should cancel");
    trading
        .orders()
        .cancel(&resting_sell.id)
        .await
        .expect("resting sell should cancel");

    // 5. Round up to exactly 100 whole shares, verify normalized position qty == 100.
    let top_up = trading
        .orders()
        .create(CreateRequest {
            symbol: Some("ETHA".to_owned()),
            qty: Some(Decimal::from_str("34.666666667").unwrap()),
            side: Some(OrderSide::Buy),
            r#type: Some(OrderType::Market),
            time_in_force: Some(TimeInForce::Day),
            order_class: Some(OrderClass::Simple),
            ..CreateRequest::default()
        })
        .await
        .expect("top-up fractional buy should fill");
    assert_eq!(top_up.status, OrderStatus::Filled);

    let rounded_pos = trading
        .positions()
        .get("ETHA")
        .await
        .expect("ETHA position should reach 100");
    assert_eq!(rounded_pos.qty, Decimal::from(100));
    assert_eq!(rounded_pos.qty.scale(), 0);
}

#[tokio::test]
async fn fractional_account_asset_cost_and_shape_gates_match_official_rules() {
    let state = MockServerState::new()
        .with_market_snapshot(
            "ETHA",
            InstrumentSnapshot::equity(Decimal::new(3520, 2), Decimal::new(3522, 2)),
        )
        .with_market_snapshot(
            "RDACU",
            InstrumentSnapshot::equity(Decimal::from(10), Decimal::from(10)),
        )
        .with_market_snapshot(
            "QNTU",
            InstrumentSnapshot::equity(Decimal::from(10), Decimal::from(10)),
        )
        .with_market_snapshot(
            OPTION_SYMBOL,
            InstrumentSnapshot::option(Decimal::new(100, 2), Decimal::new(110, 2)),
        )
        .with_asset_rules(
            "RDACU",
            MockAssetRules {
                fractionable: false,
                fractional_eh_enabled: false,
            },
        )
        .with_asset_rules(
            "QNTU",
            MockAssetRules {
                fractionable: true,
                fractional_eh_enabled: false,
            },
        );
    let server = alpaca_mock::spawn_test_server_with_state(state).await;
    let http = reqwest::Client::new();
    let trading = trading_client(&server.base_url);

    // Asset overrides are visible through GET /v2/assets/{symbol}.
    let rdacu = trading
        .assets()
        .get("RDACU")
        .await
        .expect("overridden asset RDACU should load");
    assert!(!rdacu.fractionable);
    let qntu = trading
        .assets()
        .get("QNTU")
        .await
        .expect("overridden asset QNTU should load");
    assert!(qntu.fractionable);

    // Non-fractionable asset rejects fractional qty and notional with 403.
    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "RDACU",
            "side": "buy",
            "qty": "1.5",
            "type": "limit",
            "limit_price": "1.00",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["message"], json!("asset \"RDACU\" is not fractionable"));

    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "RDACU",
            "side": "buy",
            "notional": "10",
            "type": "market",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["message"], json!("asset \"RDACU\" is not fractionable"));

    // Asset without fractional_eh_enabled allows regular fractional buy, rejects extended_hours=true.
    let regular_qntu = trading
        .orders()
        .create(CreateRequest {
            symbol: Some("QNTU".to_owned()),
            qty: Some(Decimal::from_str("1.5").unwrap()),
            side: Some(OrderSide::Buy),
            r#type: Some(OrderType::Limit),
            time_in_force: Some(TimeInForce::Day),
            limit_price: Some(Decimal::ONE),
            extended_hours: Some(false),
            order_class: Some(OrderClass::Simple),
            ..CreateRequest::default()
        })
        .await
        .expect("regular fractional order on QNTU should succeed");
    assert_eq!(regular_qntu.status, OrderStatus::New);

    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "QNTU",
            "side": "buy",
            "qty": "1.5",
            "type": "limit",
            "limit_price": "1.00",
            "time_in_force": "day",
            "extended_hours": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        body["message"],
        json!("asset \"QNTU\" is not enabled for fractional trading during extended hours")
    );

    // Minimum cost basis ($1) for fractional buy uses market price; whole-share buy exempt.
    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "ETHA",
            "side": "buy",
            "qty": "0.01",
            "type": "limit",
            "limit_price": "1.00",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        body["message"],
        json!("cost basis must be >= minimal amount of order 1")
    );

    let (status, _) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "ETHA",
            "side": "buy",
            "qty": "1",
            "type": "limit",
            "limit_price": "0.50",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Options cannot use fractional qty or notional.
    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": OPTION_SYMBOL,
            "side": "buy",
            "qty": "1.5",
            "type": "limit",
            "limit_price": "0.50",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["message"],
        json!("qty must be integer for options trading")
    );

    // Unsupported order_class, order_type, TIF, and notional constraints return 422.
    for (label, payload, expected_substring) in [
        (
            "fractional bracket",
            json!({
                "symbol": "ETHA", "side": "buy", "qty": "1.5", "type": "limit",
                "limit_price": "1.00", "time_in_force": "day", "order_class": "bracket",
                "take_profit": { "limit_price": "2.00" }, "stop_loss": { "stop_price": "0.50" }
            }),
            "order_class=simple",
        ),
        (
            "fractional trailing_stop",
            json!({
                "symbol": "ETHA", "side": "buy", "qty": "1.5", "type": "trailing_stop",
                "trail_percent": "5", "time_in_force": "day"
            }),
            "market, limit, stop, or stop_limit",
        ),
        (
            "fractional gtc",
            json!({
                "symbol": "ETHA", "side": "buy", "qty": "1.5", "type": "limit",
                "limit_price": "1.00", "time_in_force": "gtc"
            }),
            "day",
        ),
        (
            "notional below 1.00",
            json!({
                "symbol": "ETHA", "side": "buy", "notional": "0.50",
                "type": "market", "time_in_force": "day"
            }),
            ">= 1.00",
        ),
        (
            "notional > 2 decimals",
            json!({
                "symbol": "ETHA", "side": "buy", "notional": "10.123",
                "type": "market", "time_in_force": "day"
            }),
            "2 decimal places",
        ),
        (
            "notional gtc",
            json!({
                "symbol": "ETHA", "side": "buy", "notional": "10.00",
                "type": "market", "time_in_force": "gtc"
            }),
            "notional orders must be DAY orders",
        ),
    ] {
        let (status, body) = post_order(&http, &server.base_url, payload).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "case: {label}");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .to_ascii_lowercase()
                .contains(&expected_substring.to_ascii_lowercase()),
            "case {label} unexpected message: {body}"
        );
    }

    // Account configuration fractional_trading=false blocks fractional and notional orders with 403.
    trading
        .account_configurations()
        .update(ConfigUpdateRequest {
            fractional_trading: Some(false),
            ..ConfigUpdateRequest::default()
        })
        .await
        .expect("account configuration update should succeed");

    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "ETHA",
            "side": "buy",
            "qty": "1.5",
            "type": "limit",
            "limit_price": "1.00",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        body["message"],
        json!("fractional trading is disabled for this account")
    );

    let (status, body) = post_order(
        &http,
        &server.base_url,
        json!({
            "symbol": "ETHA",
            "side": "buy",
            "notional": "10.00",
            "type": "market",
            "time_in_force": "day"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        body["message"],
        json!("fractional trading is disabled for this account")
    );

    // Admin endpoint /admin/assets/{symbol} updates asset rules dynamically.
    let admin_resp = http
        .post(format!("{}/admin/assets/etha", server.base_url))
        .json(&json!({ "fractionable": false, "fractional_eh_enabled": false }))
        .send()
        .await
        .expect("admin asset rules request should succeed");
    assert_eq!(admin_resp.status(), StatusCode::OK);
    let etha = trading
        .assets()
        .get("ETHA")
        .await
        .expect("overridden ETHA asset should load");
    assert!(!etha.fractionable);
}

#[tokio::test]
async fn fractional_and_notional_replace_transition_and_close_match_official_rules() {
    let state = MockServerState::new().with_market_snapshot(
        "ETHA",
        InstrumentSnapshot::equity(Decimal::new(3500, 2), Decimal::new(3500, 2)),
    );
    let server = alpaca_mock::spawn_test_server_with_state(state.clone()).await;
    let http = reqwest::Client::new();
    let trading = trading_client(&server.base_url);

    // 1. Resting fractional limit order: price-only PATCH succeeds, qty PATCH fails.
    let frac_order = trading
        .orders()
        .create(CreateRequest {
            symbol: Some("ETHA".to_owned()),
            qty: Some(Decimal::from_str("1.5").unwrap()),
            side: Some(OrderSide::Buy),
            r#type: Some(OrderType::Limit),
            time_in_force: Some(TimeInForce::Day),
            limit_price: Some(Decimal::from(10)),
            extended_hours: Some(true),
            order_class: Some(OrderClass::Simple),
            ..CreateRequest::default()
        })
        .await
        .expect("resting fractional limit buy should succeed");
    assert_eq!(frac_order.status, OrderStatus::New);

    let (status, body) = patch_order(
        &http,
        &server.base_url,
        &frac_order.id,
        json!({ "qty": "2" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["message"],
        json!("cannot replace qty in fractional order")
    );

    let (status, _) = patch_order(
        &http,
        &server.base_url,
        &frac_order.id,
        json!({ "qty": "1.8" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let replaced = trading
        .orders()
        .replace(
            &frac_order.id,
            ReplaceRequest {
                limit_price: Some(Decimal::from(11)),
                ..ReplaceRequest::default()
            },
        )
        .await
        .expect("price-only PATCH on New fractional order should succeed");
    assert_eq!(replaced.qty, Some(Decimal::from_str("1.5").unwrap()));
    assert_eq!(replaced.limit_price, Some(Decimal::from(11)));
    assert_eq!(replaced.replaces.as_deref(), Some(frac_order.id.as_str()));

    // 2. SDK transition_resolved recreates fractional order cleanly when changing qty/price.
    let outcome = trading
        .orders()
        .transition_resolved(
            &replaced.id,
            SubmitOrderRequest::simple(
                "ETHA",
                Decimal::from_str("2.25").unwrap(),
                OrderSide::Buy,
                SubmitOrderStyle::Limit {
                    limit_price: Decimal::from(12),
                },
                Some(TimeInForce::Day),
                Some(true),
            )
            .with_client_order_id("frac-transition-recreate"),
            TransitionOrderPolicy::Auto,
        )
        .await
        .expect("fractional transition_resolved should recreate");
    let TransitionResolution::NewOrder {
        resolved,
        recreated,
    } = outcome
    else {
        panic!("expected NewOrder outcome");
    };
    let order = resolved.order;
    assert!(recreated);
    assert_eq!(order.qty, Some(Decimal::from_str("2.25").unwrap()));
    assert_eq!(order.limit_price, Some(Decimal::from(12)));
    trading
        .orders()
        .cancel(&order.id)
        .await
        .expect("recreated fractional order should cancel");

    // 3. Notional limit order: accepted on create, rejects PATCH limit_price, fills at 9dp on price cross.
    let notional_limit = trading
        .orders()
        .create(CreateRequest {
            symbol: Some("ETHA".to_owned()),
            notional: Some(Decimal::from(100)),
            side: Some(OrderSide::Buy),
            r#type: Some(OrderType::Limit),
            time_in_force: Some(TimeInForce::Day),
            limit_price: Some(Decimal::from(30)),
            order_class: Some(OrderClass::Simple),
            ..CreateRequest::default()
        })
        .await
        .expect("notional limit buy should succeed");
    assert_eq!(notional_limit.status, OrderStatus::New);
    assert_eq!(notional_limit.notional, Some(Decimal::from(100)));
    assert!(notional_limit.qty.is_none());

    let (status, body) = patch_order(
        &http,
        &server.base_url,
        &notional_limit.id,
        json!({ "limit_price": "31.00" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["message"],
        json!("cannot replace limit_price in notional limit order")
    );

    let (status, body) = patch_order(
        &http,
        &server.base_url,
        &notional_limit.id,
        json!({ "client_order_id": "notional-noop-cid" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["message"], json!("order parameters are not changed"));

    // Cross the notional limit price to $30.00 -> fills 100 / 30 = 3.333333333 shares (9dp).
    let fill_resp = state
        .set_runtime_stock_price("ETHA", Decimal::from(30))
        .expect("runtime price update should succeed");
    assert_eq!(fill_resp.filled_order_ids, vec![notional_limit.id.clone()]);
    let filled_notional = trading
        .orders()
        .get(&notional_limit.id, GetRequest::default())
        .await
        .expect("filled notional order should load");
    assert_eq!(filled_notional.status, OrderStatus::Filled);
    assert!(filled_notional.qty.is_none());
    assert_eq!(
        filled_notional.filled_qty,
        Decimal::from_str("3.333333333").unwrap()
    );

    // 4. Close fractional position via DELETE /v2/positions/{symbol}.
    let closed = trading
        .positions()
        .close("ETHA", ClosePositionRequest::default())
        .await
        .expect("closing fractional position should succeed");
    assert_eq!(closed.status, OrderStatus::Filled);
    assert_eq!(closed.filled_qty, Decimal::from_str("3.333333333").unwrap());
    assert!(
        trading
            .positions()
            .list()
            .await
            .expect("positions should list")
            .is_empty()
    );
}
