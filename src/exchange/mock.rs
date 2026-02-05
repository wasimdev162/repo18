use std::collections::{HashMap, VecDeque};
use std::sync::{atomic::{AtomicU64, Ordering}, Arc};

use tokio::sync::Mutex;

use crate::exchange::{Exchange, Fill, OrderRequest, OrderResponse, OrderStatus, ReplaceRequest};

#[derive(Clone, Default)]
pub struct MockExchange {
    state: Arc<Mutex<MockState>>,
    next_id: Arc<AtomicU64>,
}

#[derive(Default)]
struct MockState {
    orders: HashMap<String, OrderResponse>,
    fills: VecDeque<Fill>,
}

impl MockExchange {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn record_fill(&self, fill: Fill) {
        let mut state = self.state.lock().await;
        state.fills.push_back(fill);
    }

    fn next_order_id(&self) -> String {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        format!("mock-{}", id)
    }
}

#[async_trait::async_trait]
impl Exchange for MockExchange {
    async fn place_order(&self, req: OrderRequest) -> anyhow::Result<OrderResponse> {
        let order_id = self.next_order_id();
        let response = OrderResponse {
            order_id: order_id.clone(),
            client_order_id: Some(req.client_order_id),
            status: OrderStatus::Open,
            price: req.price,
            qty: req.qty,
            side: req.side,
            symbol: req.symbol,
        };
        let mut state = self.state.lock().await;
        state.orders.insert(order_id, response.clone());
        Ok(response)
    }

    async fn cancel_order(
        &self,
        _symbol: &str,
        order_id: Option<&str>,
        client_order_id: Option<&str>,
    ) -> anyhow::Result<()> {
        let mut state = self.state.lock().await;
        if let Some(id) = order_id {
            if let Some(order) = state.orders.get_mut(id) {
                order.status = OrderStatus::Canceled;
            }
        } else if let Some(client_id) = client_order_id {
            for order in state.orders.values_mut() {
                if order.client_order_id.as_deref() == Some(client_id) {
                    order.status = OrderStatus::Canceled;
                }
            }
        }
        Ok(())
    }

    async fn replace_order(&self, req: ReplaceRequest) -> anyhow::Result<OrderResponse> {
        let mut state = self.state.lock().await;
        let mut target_id: Option<String> = None;
        if let Some(id) = req.order_id.as_deref() {
            target_id = Some(id.to_string());
        } else if let Some(client_id) = req.client_order_id.as_deref() {
            for (id, order) in state.orders.iter() {
                if order.client_order_id.as_deref() == Some(client_id) {
                    target_id = Some(id.clone());
                    break;
                }
            }
        }
        let order_id = target_id.unwrap_or_else(|| self.next_order_id());
        let order = state.orders.entry(order_id.clone()).or_insert(OrderResponse {
            order_id: order_id.clone(),
            client_order_id: req.client_order_id.clone(),
            status: OrderStatus::Open,
            price: req.new_price,
            qty: req.new_qty.unwrap_or(0.0),
            side: req.side,
            symbol: req.symbol.clone(),
        });
        if let Some(price) = req.new_price {
            order.price = Some(price);
        }
        if let Some(qty) = req.new_qty {
            order.qty = qty;
        }
        order.status = OrderStatus::Open;
        Ok(order.clone())
    }

    async fn get_open_orders(&self, _symbol: &str) -> anyhow::Result<Vec<OrderResponse>> {
        let state = self.state.lock().await;
        Ok(state
            .orders
            .values()
            .filter(|order| matches!(order.status, OrderStatus::New | OrderStatus::Open | OrderStatus::PartiallyFilled))
            .cloned()
            .collect())
    }

    async fn get_recent_fills(
        &self,
        _symbol: &str,
        since_ts: Option<i64>,
    ) -> anyhow::Result<Vec<Fill>> {
        let state = self.state.lock().await;
        Ok(state
            .fills
            .iter()
            .filter(|fill| since_ts.map(|ts| fill.ts >= ts).unwrap_or(true))
            .cloned()
            .collect())
    }

    async fn cancel_all(&self, _symbol: &str) -> anyhow::Result<()> {
        let mut state = self.state.lock().await;
        for order in state.orders.values_mut() {
            order.status = OrderStatus::Canceled;
        }
        Ok(())
    }
}
