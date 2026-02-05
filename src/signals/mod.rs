use std::collections::{HashMap, VecDeque};

use ordered_float::OrderedFloat;
use serde::Serialize;

use crate::config::Config;
use crate::md::orderbook::{Level, MarketSnapshot, Side, Trade};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SpreadRegime {
    Tight,
    Normal,
    Wide,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct Signals {
    pub spread: Option<f64>,
    pub spread_bps: Option<f64>,
    pub spread_regime: SpreadRegime,
    pub obi: Option<f64>,
    pub microprice: Option<f64>,
    pub tfi: Option<f64>,
    pub volatility: Option<f64>,
    pub stuffing_score: f64,
    pub iceberg_score: f64,
    pub trade_count: usize,
}

pub struct SignalEngine {
    obi_levels: usize,
    tfi_window_ms: i64,
    vol_window_ms: i64,
    stuffing_window_ms: i64,
    trades: VecDeque<Trade>,
    mids: VecDeque<(i64, f64)>,
    last_trade_ts: Option<i64>,
    iceberg: IcebergTracker,
}

impl SignalEngine {
    pub fn new(config: &Config) -> Self {
        Self {
            obi_levels: config.obi_levels,
            tfi_window_ms: config.tfi_window_ms as i64,
            vol_window_ms: config.vol_window_ms as i64,
            stuffing_window_ms: config.stuffing_window_ms as i64,
            trades: VecDeque::new(),
            mids: VecDeque::new(),
            last_trade_ts: None,
            iceberg: IcebergTracker::new(
                config.iceberg_size_threshold,
                config.iceberg_min_updates,
            ),
        }
    }

    pub fn on_snapshot(&mut self, snapshot: &MarketSnapshot) -> Signals {
        if let Some(trade) = snapshot.last_trade.as_ref() {
            if self
                .last_trade_ts
                .map(|prev| trade.ts > prev)
                .unwrap_or(true)
            {
                self.trades.push_back(trade.clone());
                self.last_trade_ts = Some(trade.ts);
            }
        }

        let trade_cutoff = snapshot.ts - self.tfi_window_ms;
        while let Some(front) = self.trades.front() {
            if front.ts < trade_cutoff {
                self.trades.pop_front();
            } else {
                break;
            }
        }

        if let Some(mid) = snapshot.mid {
            self.mids.push_back((snapshot.ts, mid));
        }
        let mid_cutoff = snapshot.ts - self.vol_window_ms;
        while let Some((ts, _)) = self.mids.front() {
            if *ts < mid_cutoff {
                self.mids.pop_front();
            } else {
                break;
            }
        }

        let spread = snapshot.spread;
        let spread_bps = match (snapshot.spread, snapshot.mid) {
            (Some(spread), Some(mid)) if mid > 0.0 => Some(spread / mid * 10_000.0),
            _ => None,
        };
        let spread_regime = spread_bps
            .map(compute_spread_regime)
            .unwrap_or(SpreadRegime::Unknown);
        let obi = compute_obi(
            &snapshot.bids[..snapshot.bids.len().min(self.obi_levels)],
            &snapshot.asks[..snapshot.asks.len().min(self.obi_levels)],
        );
        let microprice = match (snapshot.best_bid, snapshot.best_ask) {
            (Some(bid), Some(ask)) => Some(compute_microprice(&bid, &ask)),
            _ => None,
        };
        let tfi = compute_tfi(&self.trades);
        let volatility = compute_volatility(&self.mids);
        let stuffing_score = stuffing_score(snapshot.book_updates_last_sec, self.stuffing_window_ms);
        let iceberg_score = self.iceberg.update(snapshot.ts, snapshot.bids.iter().chain(snapshot.asks.iter()));

        Signals {
            spread,
            spread_bps,
            spread_regime,
            obi,
            microprice,
            tfi,
            volatility,
            stuffing_score,
            iceberg_score,
            trade_count: self.trades.len(),
        }
    }
}

pub fn compute_spread_regime(spread_bps: f64) -> SpreadRegime {
    if spread_bps < 1.0 {
        SpreadRegime::Tight
    } else if spread_bps < 5.0 {
        SpreadRegime::Normal
    } else {
        SpreadRegime::Wide
    }
}

pub fn compute_obi(bids: &[Level], asks: &[Level]) -> Option<f64> {
    let bid_sum: f64 = bids.iter().map(|lvl| lvl.size).sum();
    let ask_sum: f64 = asks.iter().map(|lvl| lvl.size).sum();
    let denom = bid_sum + ask_sum;
    if denom > 0.0 {
        Some((bid_sum - ask_sum) / denom)
    } else {
        None
    }
}

pub fn compute_microprice(best_bid: &Level, best_ask: &Level) -> f64 {
    let denom = best_bid.size + best_ask.size;
    if denom > 0.0 {
        (best_bid.price * best_ask.size + best_ask.price * best_bid.size) / denom
    } else {
        (best_bid.price + best_ask.price) * 0.5
    }
}

pub fn compute_tfi(trades: &VecDeque<Trade>) -> Option<f64> {
    if trades.is_empty() {
        return None;
    }
    let mut signed = 0.0;
    let mut total = 0.0;
    for trade in trades {
        let qty = trade.qty;
        total += qty;
        signed += match trade.side {
            Side::Buy => qty,
            Side::Sell => -qty,
        };
    }
    if total > 0.0 {
        Some(signed / total)
    } else {
        None
    }
}

pub fn compute_volatility(mids: &VecDeque<(i64, f64)>) -> Option<f64> {
    if mids.len() < 3 {
        return None;
    }
    let mut returns = Vec::with_capacity(mids.len() - 1);
    let mut prev_mid: Option<f64> = None;
    for (_, mid) in mids.iter() {
        if let Some(prev) = prev_mid {
            if prev > 0.0 && *mid > 0.0 {
                returns.push((*mid / prev).ln());
            }
        }
        prev_mid = Some(*mid);
    }
    if returns.len() < 2 {
        return None;
    }
    let mean = returns.iter().sum::<f64>() / returns.len() as f64;
    let var = returns
        .iter()
        .map(|r| {
            let diff = r - mean;
            diff * diff
        })
        .sum::<f64>()
        / (returns.len() as f64 - 1.0);
    Some(var.sqrt())
}

pub fn stuffing_score(updates_last_sec: usize, window_ms: i64) -> f64 {
    if window_ms <= 0 {
        return 0.0;
    }
    updates_last_sec as f64 * (1_000.0 / window_ms as f64)
}

struct IcebergTracker {
    threshold: f64,
    min_updates: u64,
    levels: HashMap<OrderedFloat<f64>, IcebergLevel>,
    ttl_ms: i64,
}

impl IcebergTracker {
    fn new(threshold: f64, min_updates: u64) -> Self {
        Self {
            threshold,
            min_updates,
            levels: HashMap::new(),
            ttl_ms: 5_000,
        }
    }

    fn update<'a, I>(&mut self, ts: i64, levels: I) -> f64
    where
        I: Iterator<Item = &'a Level>,
    {
        for level in levels {
            if level.size < self.threshold {
                continue;
            }
            let key = OrderedFloat(level.price);
            let entry = self.levels.entry(key).or_insert(IcebergLevel {
                last_size: level.size,
                updates: 0,
                replenishments: 0,
                last_seen_ts: ts,
            });
            if level.size > entry.last_size * 1.05 {
                entry.replenishments += 1;
            }
            entry.last_size = level.size;
            entry.updates += 1;
            entry.last_seen_ts = ts;
        }

        let cutoff = ts - self.ttl_ms;
        self.levels.retain(|_, entry| entry.last_seen_ts >= cutoff);

        self.levels
            .values()
            .filter(|entry| entry.updates >= self.min_updates && entry.replenishments > 0)
            .count() as f64
    }
}

struct IcebergLevel {
    last_size: f64,
    updates: u64,
    replenishments: u64,
    last_seen_ts: i64,
}
