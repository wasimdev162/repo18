use std::collections::VecDeque;

use crate::md::orderbook::{Level, Side, Trade};
use crate::signals::{compute_microprice, compute_obi, compute_spread_regime, compute_tfi, compute_volatility, SpreadRegime, SignalEngine};

#[test]
fn test_obi() {
    let bids = vec![
        Level { price: 100.0, size: 2.0 },
        Level { price: 99.0, size: 1.0 },
    ];
    let asks = vec![Level { price: 101.0, size: 1.0 }];
    let obi = compute_obi(&bids, &asks).unwrap();
    let expected = (3.0 - 1.0) / 4.0;
    assert!((obi - expected).abs() < 1e-9);
}

#[test]
fn test_microprice() {
    let bid = Level {
        price: 100.0,
        size: 2.0,
    };
    let ask = Level {
        price: 101.0,
        size: 1.0,
    };
    let micro = compute_microprice(&bid, &ask);
    let expected = (100.0 * 1.0 + 101.0 * 2.0) / 3.0;
    assert!((micro - expected).abs() < 1e-9);
}

#[test]
fn test_spread_regime() {
    assert_eq!(compute_spread_regime(0.5), SpreadRegime::Tight);
    assert_eq!(compute_spread_regime(2.0), SpreadRegime::Normal);
    assert_eq!(compute_spread_regime(7.0), SpreadRegime::Wide);
}

#[test]
fn test_tfi() {
    let mut trades = VecDeque::new();
    trades.push_back(Trade {
        ts: 1,
        price: 100.0,
        qty: 2.0,
        side: Side::Buy,
    });
    trades.push_back(Trade {
        ts: 2,
        price: 100.1,
        qty: 1.0,
        side: Side::Sell,
    });
    let tfi = compute_tfi(&trades).unwrap();
    let expected = (2.0 - 1.0) / 3.0;
    assert!((tfi - expected).abs() < 1e-9);
}

#[test]
fn test_volatility() {
    let mut mids = VecDeque::new();
    mids.push_back((1, 100.0));
    mids.push_back((2, 101.0));
    mids.push_back((3, 99.0));
    let vol = compute_volatility(&mids).unwrap();
    assert!(vol > 0.0);
}

#[test]
fn test_signal_engine_basic() {
    let config = crate::config::Config::default_for_tests();
    let mut engine = SignalEngine::new(&config);
    let snapshot = crate::md::orderbook::MarketSnapshot {
        ts: 1,
        best_bid: Some(Level { price: 100.0, size: 2.0 }),
        best_ask: Some(Level { price: 100.5, size: 1.0 }),
        mid: Some(100.25),
        spread: Some(0.5),
        bids: vec![Level { price: 100.0, size: 2.0 }],
        asks: vec![Level { price: 100.5, size: 1.0 }],
        last_trade: Some(Trade { ts: 1, price: 100.4, qty: 0.5, side: Side::Buy }),
        book_updates_last_sec: 5,
    };
    let signals = engine.on_snapshot(&snapshot);
    assert!(signals.obi.is_some());
    assert!(signals.microprice.is_some());
}
