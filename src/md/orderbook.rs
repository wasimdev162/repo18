use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use ordered_float::OrderedFloat;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Buy,
    Sell,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Side::Buy => write!(f, "buy"),
            Side::Sell => write!(f, "sell"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Level {
    pub price: f64,
    pub size: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trade {
    pub ts: i64,
    pub price: f64,
    pub qty: f64,
    pub side: Side,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MarketDataEvent {
    OrderBookSnapshot {
        ts: i64,
        bids: Vec<Level>,
        asks: Vec<Level>,
    },
    OrderBookDelta {
        ts: i64,
        bids: Vec<Level>,
        asks: Vec<Level>,
    },
    Trade {
        ts: i64,
        price: f64,
        qty: f64,
        side: Side,
    },
}

impl MarketDataEvent {
    pub fn ts(&self) -> i64 {
        match self {
            MarketDataEvent::OrderBookSnapshot { ts, .. } => *ts,
            MarketDataEvent::OrderBookDelta { ts, .. } => *ts,
            MarketDataEvent::Trade { ts, .. } => *ts,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MarketSnapshot {
    pub ts: i64,
    pub best_bid: Option<Level>,
    pub best_ask: Option<Level>,
    pub mid: Option<f64>,
    pub spread: Option<f64>,
    pub bids: Vec<Level>,
    pub asks: Vec<Level>,
    pub last_trade: Option<Trade>,
    pub book_updates_last_sec: usize,
}

#[derive(Debug, Clone)]
pub struct OrderBook {
    bids: BTreeMap<OrderedFloat<f64>, f64>,
    asks: BTreeMap<OrderedFloat<f64>, f64>,
    depth: usize,
}

impl OrderBook {
    pub fn new(depth: usize) -> Self {
        Self {
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
            depth: depth.max(1),
        }
    }

    pub fn apply_snapshot(&mut self, bids: Vec<Level>, asks: Vec<Level>) {
        self.bids.clear();
        self.asks.clear();
        self.apply_levels(true, bids);
        self.apply_levels(false, asks);
        self.trim();
    }

    pub fn apply_delta(&mut self, bids: Vec<Level>, asks: Vec<Level>) {
        self.apply_levels(true, bids);
        self.apply_levels(false, asks);
        self.trim();
    }

    pub fn best_bid(&self) -> Option<Level> {
        self.bids
            .iter()
            .next_back()
            .map(|(price, size)| Level {
                price: price.0,
                size: *size,
            })
    }

    pub fn best_ask(&self) -> Option<Level> {
        self.asks.iter().next().map(|(price, size)| Level {
            price: price.0,
            size: *size,
        })
    }

    pub fn top_levels(&self) -> (Vec<Level>, Vec<Level>) {
        let bids = self
            .bids
            .iter()
            .rev()
            .take(self.depth)
            .map(|(price, size)| Level {
                price: price.0,
                size: *size,
            })
            .collect();
        let asks = self
            .asks
            .iter()
            .take(self.depth)
            .map(|(price, size)| Level {
                price: price.0,
                size: *size,
            })
            .collect();
        (bids, asks)
    }

    fn apply_levels(&mut self, is_bid: bool, levels: Vec<Level>) {
        let book = if is_bid { &mut self.bids } else { &mut self.asks };
        for level in levels {
            let key = OrderedFloat(level.price);
            if level.size <= 0.0 {
                book.remove(&key);
            } else {
                book.insert(key, level.size);
            }
        }
    }

    fn trim(&mut self) {
        while self.bids.len() > self.depth {
            let remove_key = self.bids.keys().next().cloned();
            if let Some(key) = remove_key {
                self.bids.remove(&key);
            }
        }
        while self.asks.len() > self.depth {
            let remove_key = self.asks.keys().next_back().cloned();
            if let Some(key) = remove_key {
                self.asks.remove(&key);
            }
        }
    }
}

#[derive(Debug)]
pub struct MarketState {
    pub book: OrderBook,
    pub trades: VecDeque<Trade>,
    pub trade_capacity: usize,
    pub book_update_ts: VecDeque<i64>,
    pub update_window_ms: i64,
    pub last_ts: i64,
}

impl MarketState {
    pub fn new(depth: usize, trade_capacity: usize, update_window_ms: i64) -> Self {
        Self {
            book: OrderBook::new(depth),
            trades: VecDeque::with_capacity(trade_capacity),
            trade_capacity,
            book_update_ts: VecDeque::new(),
            update_window_ms,
            last_ts: 0,
        }
    }

    pub fn apply_event(&mut self, event: MarketDataEvent) {
        match event {
            MarketDataEvent::OrderBookSnapshot { ts, bids, asks } => {
                self.book.apply_snapshot(bids, asks);
                self.record_update(ts);
                self.last_ts = ts;
            }
            MarketDataEvent::OrderBookDelta { ts, bids, asks } => {
                self.book.apply_delta(bids, asks);
                self.record_update(ts);
                self.last_ts = ts;
            }
            MarketDataEvent::Trade { ts, price, qty, side } => {
                let trade = Trade { ts, price, qty, side };
                if self.trades.len() >= self.trade_capacity {
                    self.trades.pop_front();
                }
                self.trades.push_back(trade);
                self.last_ts = ts;
            }
        }
    }

    pub fn snapshot(&self) -> MarketSnapshot {
        let best_bid = self.book.best_bid();
        let best_ask = self.book.best_ask();
        let mid = match (best_bid, best_ask) {
            (Some(bid), Some(ask)) => Some((bid.price + ask.price) * 0.5),
            _ => None,
        };
        let spread = match (best_bid, best_ask) {
            (Some(bid), Some(ask)) => Some(ask.price - bid.price),
            _ => None,
        };
        let (bids, asks) = self.book.top_levels();
        let last_trade = self.trades.back().cloned();

        MarketSnapshot {
            ts: self.last_ts,
            best_bid,
            best_ask,
            mid,
            spread,
            bids,
            asks,
            last_trade,
            book_updates_last_sec: self.book_update_ts.len(),
        }
    }

    fn record_update(&mut self, ts: i64) {
        self.book_update_ts.push_back(ts);
        let cutoff = ts - self.update_window_ms;
        while let Some(front) = self.book_update_ts.front() {
            if *front < cutoff {
                self.book_update_ts.pop_front();
            } else {
                break;
            }
        }
    }
}
