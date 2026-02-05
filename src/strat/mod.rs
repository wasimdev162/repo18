use serde::Serialize;

use crate::config::Config;
use crate::exec::OrderState;
use crate::exchange::OrderSide;
use crate::md::orderbook::MarketSnapshot;
use crate::signals::{Signals, SpreadRegime};

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionAction {
    PostMaker,
    Replace,
    Cancel,
    CrossTaker,
    Hold,
}

#[derive(Debug, Clone, Serialize)]
pub struct Decision {
    pub action: DecisionAction,
    pub side: Option<OrderSide>,
    pub price: Option<f64>,
    pub qty: Option<f64>,
    pub reason: String,
}

pub struct DecisionEngine {
    max_spread_bps: f64,
    toxic_tfi: f64,
    stale_ms: i64,
    order_qty: f64,
    obi_threshold: f64,
    tfi_threshold: f64,
    aggressive_tfi: f64,
}

impl DecisionEngine {
    pub fn new(config: &Config) -> Self {
        Self {
            max_spread_bps: config.decision_spread_bps_max,
            toxic_tfi: config.decision_tfi_toxic,
            stale_ms: config.decision_stale_ms as i64,
            order_qty: config.order_qty,
            obi_threshold: 0.05,
            tfi_threshold: 0.1,
            aggressive_tfi: 0.8,
        }
    }

    pub fn decide(
        &self,
        snapshot: &MarketSnapshot,
        signals: &Signals,
        open_order: Option<&OrderState>,
    ) -> Decision {
        let now_ts = snapshot.ts;
        let spread_bps = signals.spread_bps.unwrap_or(0.0);

        if signals.tfi.map(|tfi| tfi.abs() > self.toxic_tfi).unwrap_or(false) {
            if open_order.is_some() {
                return Decision {
                    action: DecisionAction::Cancel,
                    side: None,
                    price: None,
                    qty: None,
                    reason: "toxic_flow_cancel".to_string(),
                };
            }
            return Decision {
                action: DecisionAction::Hold,
                side: None,
                price: None,
                qty: None,
                reason: "toxic_flow_hold".to_string(),
            };
        }

        if spread_bps > self.max_spread_bps {
            if open_order.is_some() {
                return Decision {
                    action: DecisionAction::Cancel,
                    side: None,
                    price: None,
                    qty: None,
                    reason: "spread_too_wide".to_string(),
                };
            }
            return Decision {
                action: DecisionAction::Hold,
                side: None,
                price: None,
                qty: None,
                reason: "spread_too_wide".to_string(),
            };
        }

        let desired_side = self.infer_side(signals);

        if let Some(order) = open_order {
            if let Some(desired) = desired_side {
                if desired != order.side {
                    return Decision {
                        action: DecisionAction::Cancel,
                        side: None,
                        price: None,
                        qty: None,
                        reason: "side_flip_cancel".to_string(),
                    };
                }
            }

            let is_stale = now_ts.saturating_sub(order.updated_ts) > self.stale_ms;
            if is_stale {
                let price = match order.side {
                    OrderSide::Buy => snapshot.best_bid.as_ref().map(|lvl| lvl.price),
                    OrderSide::Sell => snapshot.best_ask.as_ref().map(|lvl| lvl.price),
                };
                return Decision {
                    action: DecisionAction::Replace,
                    side: Some(order.side),
                    price,
                    qty: Some(order.qty),
                    reason: "stale_replace".to_string(),
                };
            }

            if signals
                .tfi
                .map(|tfi| tfi.abs() > self.aggressive_tfi)
                .unwrap_or(false)
            {
                let price = match order.side {
                    OrderSide::Buy => snapshot.best_ask.as_ref().map(|lvl| lvl.price),
                    OrderSide::Sell => snapshot.best_bid.as_ref().map(|lvl| lvl.price),
                };
                return Decision {
                    action: DecisionAction::CrossTaker,
                    side: Some(order.side),
                    price,
                    qty: Some(order.qty),
                    reason: "aggressive_cross".to_string(),
                };
            }

            return Decision {
                action: DecisionAction::Hold,
                side: Some(order.side),
                price: order.price,
                qty: Some(order.qty),
                reason: "hold_open_order".to_string(),
            };
        }

        if let Some(side) = desired_side {
            let price = match side {
                OrderSide::Buy => snapshot.best_bid.as_ref().map(|lvl| lvl.price),
                OrderSide::Sell => snapshot.best_ask.as_ref().map(|lvl| lvl.price),
            };
            return Decision {
                action: DecisionAction::PostMaker,
                side: Some(side),
                price,
                qty: Some(self.order_qty),
                reason: match signals.spread_regime {
                    SpreadRegime::Tight => "maker_tight_spread".to_string(),
                    SpreadRegime::Normal => "maker_normal_spread".to_string(),
                    SpreadRegime::Wide => "maker_wide_spread".to_string(),
                    SpreadRegime::Unknown => "maker_unknown_spread".to_string(),
                },
            };
        }

        Decision {
            action: DecisionAction::Hold,
            side: None,
            price: None,
            qty: None,
            reason: "no_edge".to_string(),
        }
    }

    fn infer_side(&self, signals: &Signals) -> Option<OrderSide> {
        if let Some(obi) = signals.obi {
            if obi > self.obi_threshold {
                return Some(OrderSide::Buy);
            }
            if obi < -self.obi_threshold {
                return Some(OrderSide::Sell);
            }
        }

        if let Some(tfi) = signals.tfi {
            if tfi > self.tfi_threshold {
                return Some(OrderSide::Buy);
            }
            if tfi < -self.tfi_threshold {
                return Some(OrderSide::Sell);
            }
        }

        None
    }
}
